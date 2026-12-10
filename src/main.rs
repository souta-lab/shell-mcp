//! shell-mcp: a deliberately minimal MCP server with exactly one tool,
//! `run_shell`, running with the full OS permissions of the server process.
//! There is no allowlist, no sandbox and no confirmation step. Access to the
//! endpoint is equivalent to shell access to the host.

use axum::{
    body::Bytes,
    extract::{Form, State},
    http::{header, HeaderMap, StatusCode},
    response::{Html, IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
#[cfg(unix)]
use std::io::Read as _;
use tokio::io::AsyncReadExt as _;

const SUPPORTED_PROTOCOLS: [&str; 3] = ["2025-06-18", "2025-03-26", "2024-11-05"];
const ICON_SVG: &str = include_str!("../assets/logo.svg");
const ICON_PNG_512: &[u8] = include_bytes!("../assets/icon-512.png");
const MAX_OUTPUT_PER_STREAM: usize = 16 * 1024 * 1024; // 16 MiB retained per stream
const CODE_TTL_SECS: u64 = 600; // 10 minutes
const DEFAULT_ACCESS_TTL_SECS: u64 = 2_592_000; // 30 days

// ---------------------------------------------------------------- config

#[derive(Clone)]
struct Config {
    token: Option<String>,
    owner_password: Option<String>,
    public_url: Option<String>,
    default_timeout_ms: u64,
    access_token_ttl_secs: u64,
    state_file: PathBuf,
    tailscale_funnel: bool,
    cloudflare_tunnel: bool,
}

fn env_flag(name: &str) -> bool {
    matches!(
        std::env::var(name).ok().as_deref(),
        Some("1") | Some("true") | Some("yes")
    )
}

fn home_dir() -> Option<PathBuf> {
    // HOME on Unix; USERPROFILE on Windows (HOME is normally unset there).
    for var in ["HOME", "USERPROFILE"] {
        if let Ok(v) = std::env::var(var) {
            if !v.is_empty() {
                return Some(PathBuf::from(v));
            }
        }
    }
    None
}

fn default_state_file() -> PathBuf {
    #[cfg(windows)]
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        if !local.is_empty() {
            return PathBuf::from(local).join("shell-mcp/state.json");
        }
    }
    if let Some(home) = home_dir() {
        return home.join(".local/state/shell-mcp/state.json");
    }
    PathBuf::from("shell-mcp-state.json")
}

fn state_file_from_env() -> PathBuf {
    match std::env::var("SHELL_MCP_STATE_FILE") {
        Ok(s) if !s.is_empty() => {
            let rest = s.strip_prefix("~/").or_else(|| s.strip_prefix("~\\"));
            if let Some(rest) = rest {
                if let Some(home) = home_dir() {
                    return home.join(rest);
                }
            }
            PathBuf::from(s)
        }
        _ => default_state_file(),
    }
}

impl Config {
    fn from_env() -> Self {
        let token = std::env::var("SHELL_MCP_TOKEN").ok().filter(|s| !s.is_empty());
        let owner_password = std::env::var("SHELL_MCP_OWNER_PASSWORD")
            .ok()
            .filter(|s| !s.is_empty())
            .or_else(|| token.clone());
        Config {
            token,
            owner_password,
            public_url: std::env::var("SHELL_MCP_PUBLIC_URL")
                .ok()
                .filter(|s| !s.is_empty())
                .map(|s| s.trim_end_matches('/').to_string()),
            default_timeout_ms: std::env::var("SHELL_MCP_DEFAULT_TIMEOUT_MS")
                .ok()
                .and_then(|s| s.parse().ok())
                .unwrap_or(120_000),
            access_token_ttl_secs: std::env::var("SHELL_MCP_ACCESS_TOKEN_TTL_SECS")
                .ok()
                .and_then(|s| s.parse().ok())
                .unwrap_or(DEFAULT_ACCESS_TTL_SECS),
            state_file: state_file_from_env(),
            tailscale_funnel: env_flag("SHELL_MCP_TAILSCALE_FUNNEL"),
            cloudflare_tunnel: env_flag("SHELL_MCP_CLOUDFLARE_TUNNEL"),
        }
    }
}

// ---------------------------------------------------------------- oauth store

#[derive(Clone, Serialize, Deserialize)]
struct Client {
    client_id: String,
    client_secret: Option<String>,
    redirect_uris: Vec<String>,
    client_name: Option<String>,
    grant_types: Vec<String>,
    response_types: Vec<String>,
    token_endpoint_auth_method: String,
    issued_at: u64,
}

#[derive(Clone)]
struct AuthCode {
    client_id: String,
    redirect_uri: String,
    code_challenge: Option<String>,
    code_challenge_method: Option<String>,
    expires_at: u64,
}

#[derive(Clone, Serialize, Deserialize)]
struct AccessToken {
    client_id: String,
    expires_at: u64,
}

#[derive(Default)]
struct OAuthStore {
    clients: HashMap<String, Client>,
    codes: HashMap<String, AuthCode>,
    access_tokens: HashMap<String, AccessToken>,
    refresh_tokens: HashMap<String, String>, // refresh token -> client_id
}

/// What survives a restart: dynamically registered clients, refresh
/// tokens and access tokens. Access tokens are persisted because some
/// clients (Gemini's web connector) do not silently refresh on a 401 —
/// losing them on restart would force a full re-authorization. Expired
/// access tokens are dropped when the state is loaded. Only short-lived
/// authorization codes stay in memory.
#[derive(Serialize, Deserialize, Default)]
struct PersistedState {
    clients: Vec<Client>,
    refresh_tokens: HashMap<String, String>,
    #[serde(default)]
    access_tokens: HashMap<String, AccessToken>,
}

impl OAuthStore {
    fn load(path: &PathBuf) -> Self {
        let mut store = OAuthStore::default();
        match std::fs::read(path) {
            Ok(bytes) => match serde_json::from_slice::<PersistedState>(&bytes) {
                Ok(p) => {
                    for c in p.clients {
                        store.clients.insert(c.client_id.clone(), c);
                    }
                    store.refresh_tokens = p.refresh_tokens;
                    let now = unix_now();
                    store.access_tokens = p
                        .access_tokens
                        .into_iter()
                        .filter(|(_, at)| at.expires_at > now)
                        .collect();
                    eprintln!(
                        "shell-mcp: loaded {} client(s), {} refresh token(s), {} access token(s) from {}",
                        store.clients.len(),
                        store.refresh_tokens.len(),
                        store.access_tokens.len(),
                        path.display()
                    );
                }
                Err(e) => {
                    eprintln!(
                        "shell-mcp: warning: state file {} is unreadable ({e}); starting fresh",
                        path.display()
                    );
                }
            },
            Err(_) => {
                eprintln!("shell-mcp: no state file at {} yet", path.display());
            }
        }
        store
    }
}

/// Snapshot the persisted parts of the store and write them to the state
/// file (0600, via a temp file + rename so a crash cannot leave it torn).
fn persist_state(st: &AppState) {
    let snapshot = {
        let store = st.oauth.lock().unwrap();
        let now = unix_now();
        PersistedState {
            clients: store.clients.values().cloned().collect(),
            refresh_tokens: store.refresh_tokens.clone(),
            access_tokens: store
                .access_tokens
                .iter()
                .filter(|(_, at)| at.expires_at > now)
                .map(|(t, at)| (t.clone(), at.clone()))
                .collect(),
        }
    };
    let path = &st.cfg.state_file;
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            let _ = std::fs::create_dir_all(parent);
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt as _;
                let _ = std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700));
            }
        }
    }
    let data = match serde_json::to_string_pretty(&snapshot) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("shell-mcp: warning: failed to serialize state: {e}");
            return;
        }
    };
    let tmp = path.with_extension("json.tmp");
    if let Err(e) = std::fs::write(&tmp, data) {
        eprintln!("shell-mcp: warning: failed to write {}: {e}", tmp.display());
        return;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
    }
    if let Err(e) = std::fs::rename(&tmp, path) {
        eprintln!(
            "shell-mcp: warning: failed to persist state to {}: {e}",
            path.display()
        );
    }
}

#[derive(Clone)]
struct AppState {
    cfg: Arc<Config>,
    oauth: Arc<Mutex<OAuthStore>>,
}

// ---------------------------------------------------------------- helpers

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[cfg(unix)]
fn random_bytes(n: usize) -> Vec<u8> {
    let mut buf = vec![0u8; n];
    let mut f = std::fs::File::open("/dev/urandom").expect("/dev/urandom must be readable");
    f.read_exact(&mut buf).expect("/dev/urandom read failed");
    buf
}

#[cfg(windows)]
fn random_bytes(n: usize) -> Vec<u8> {
    // BCryptGenRandom with the system-preferred RNG, called directly via
    // FFI so Windows support needs no extra crate.
    #[link(name = "bcrypt")]
    extern "system" {
        fn BCryptGenRandom(
            algorithm: *mut std::ffi::c_void,
            buffer: *mut u8,
            len: u32,
            flags: u32,
        ) -> i32;
    }
    const BCRYPT_USE_SYSTEM_PREFERRED_RNG: u32 = 0x0000_0002;
    let mut buf = vec![0u8; n];
    let status = unsafe {
        BCryptGenRandom(
            std::ptr::null_mut(),
            buf.as_mut_ptr(),
            buf.len() as u32,
            BCRYPT_USE_SYSTEM_PREFERRED_RNG,
        )
    };
    assert_eq!(status, 0, "BCryptGenRandom failed: {status:#x}");
    buf
}

fn b64url(data: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(data)
}

fn random_token() -> String {
    b64url(&random_bytes(32))
}

fn pkce_s256(verifier: &str) -> String {
    b64url(&Sha256::digest(verifier.as_bytes()))
}

fn verify_pkce(challenge: &str, method: &str, verifier: &str) -> bool {
    match method {
        "S256" => pkce_s256(verifier) == challenge,
        "plain" => verifier == challenge,
        _ => false,
    }
}

fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

/// Public base URL of this server: SHELL_MCP_PUBLIC_URL if set, otherwise
/// derived from (forwarded) request headers.
fn base_url(cfg: &Config, headers: &HeaderMap) -> String {
    if let Some(u) = &cfg.public_url {
        return u.clone();
    }
    let get = |name: &str| {
        headers
            .get(name)
            .and_then(|v| v.to_str().ok())
            .map(|s| s.split(',').next().unwrap_or(s).trim().to_string())
    };
    let proto = get("x-forwarded-proto").unwrap_or_else(|| "http".to_string());
    let host = get("x-forwarded-host")
        .or_else(|| get("host"))
        .unwrap_or_else(|| "127.0.0.1:3000".to_string());
    format!("{proto}://{host}")
}

fn bearer_token(headers: &HeaderMap) -> Option<String> {
    let v = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
    let rest = v.strip_prefix("Bearer ").or_else(|| v.strip_prefix("bearer "))?;
    let t = rest.trim();
    if t.is_empty() {
        None
    } else {
        Some(t.to_string())
    }
}

fn is_authorized(state: &AppState, headers: &HeaderMap) -> bool {
    let Some(tok) = bearer_token(headers) else {
        return false;
    };
    if let Some(static_tok) = &state.cfg.token {
        if tok == *static_tok {
            return true;
        }
    }
    let store = state.oauth.lock().unwrap();
    match store.access_tokens.get(&tok) {
        Some(at) => at.expires_at > unix_now(),
        None => false,
    }
}

// ---------------------------------------------------------------- tunnels
//
// Optional exposure helpers, both opt-in and both shelling out to the
// vendor CLI (no extra dependencies). Failure is never fatal: log a
// warning and keep serving locally.

/// `tailscale funnel --bg <port>`, then read our own DNSName from
/// `tailscale status --json`. Returns the public base URL on success.
async fn start_tailscale_funnel(port: u16) -> Option<String> {
    let run = |args: Vec<String>| async move {
        let fut = tokio::process::Command::new("tailscale")
            .args(&args)
            .output();
        match tokio::time::timeout(Duration::from_secs(20), fut).await {
            Ok(Ok(out)) => Some(out),
            Ok(Err(e)) => {
                eprintln!("shell-mcp: warning: failed to run `tailscale {}`: {e}", args.join(" "));
                None
            }
            Err(_) => {
                eprintln!("shell-mcp: warning: `tailscale {}` timed out", args.join(" "));
                None
            }
        }
    };
    let out = run(vec!["funnel".into(), "--bg".into(), port.to_string()]).await?;
    if !out.status.success() {
        eprintln!(
            "shell-mcp: warning: `tailscale funnel --bg {port}` failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
        return None;
    }
    let out = run(vec!["status".into(), "--json".into()]).await?;
    let v: Value = serde_json::from_slice(&out.stdout).ok()?;
    let dns = v.get("Self")?.get("DNSName")?.as_str()?.trim_end_matches('.');
    if dns.is_empty() {
        return None;
    }
    Some(format!("https://{dns}"))
}

fn find_trycloudflare_url(line: &str) -> Option<String> {
    let start = line.find("https://")?;
    let rest = &line[start..];
    let end = rest
        .find(|c: char| c.is_whitespace() || c == '|' || c == '"' || c == '\'')
        .unwrap_or(rest.len());
    let url = rest[..end].trim_end_matches('/');
    if url.contains(".trycloudflare.com") {
        Some(url.to_string())
    } else {
        None
    }
}

/// `cloudflared tunnel --url http://127.0.0.1:<port>` (quick tunnel, no
/// account). The child is kept alive by a supervisor task for the life of
/// the server; its output is drained so it never blocks on a full pipe.
async fn start_cloudflare_tunnel(port: u16) -> Option<String> {
    use tokio::io::{AsyncBufReadExt as _, BufReader};
    let mut child = match tokio::process::Command::new("cloudflared")
        .args([
            "tunnel",
            "--url",
            &format!("http://127.0.0.1:{port}"),
        ])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true)
        .spawn()
    {
        Ok(c) => c,
        Err(e) => {
            eprintln!("shell-mcp: warning: failed to run `cloudflared`: {e}");
            return None;
        }
    };
    let (tx, mut rx) = tokio::sync::mpsc::channel::<String>(64);
    if let Some(out) = child.stdout.take() {
        let tx = tx.clone();
        tokio::spawn(async move {
            let mut lines = BufReader::new(out).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                if tx.send(line).await.is_err() {
                    break;
                }
            }
        });
    }
    if let Some(err) = child.stderr.take() {
        let tx = tx.clone();
        tokio::spawn(async move {
            let mut lines = BufReader::new(err).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                if tx.send(line).await.is_err() {
                    break;
                }
            }
        });
    }
    drop(tx);
    // Supervisor: owns the child (kill_on_drop) and drains its output.
    let (url_tx, url_rx) = tokio::sync::oneshot::channel::<Option<String>>();
    tokio::spawn(async move {
        let _child = child;
        let mut url_tx = Some(url_tx);
        while let Some(line) = rx.recv().await {
            if url_tx.is_some() {
                if let Some(url) = find_trycloudflare_url(&line) {
                    if let Some(tx) = url_tx.take() {
                        let _ = tx.send(Some(url));
                    }
                }
            }
        }
        if let Some(tx) = url_tx.take() {
            let _ = tx.send(None);
        }
        // cloudflared exited; nothing else to do.
        eprintln!("shell-mcp: warning: cloudflared exited");
    });
    match tokio::time::timeout(Duration::from_secs(30), url_rx).await {
        Ok(Ok(url)) => url,
        _ => {
            eprintln!("shell-mcp: warning: cloudflared did not report a tunnel URL within 30s");
            None
        }
    }
}

// ---------------------------------------------------------------- main

#[tokio::main]
async fn main() {
    let mut cfg = Config::from_env();
    let host = std::env::var("HOST").unwrap_or_else(|_| "127.0.0.1".to_string());
    let port: u16 = std::env::var("PORT")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(3000);
    let store = OAuthStore::load(&cfg.state_file);
    // Opt-in tunnel exposure. A tunnel's URL becomes the public base URL
    // (OAuth issuer) only when SHELL_MCP_PUBLIC_URL is not set; an
    // explicitly configured URL always wins. Tailscale first: its URL is
    // stable across restarts, a quick tunnel's is not.
    if cfg.tailscale_funnel {
        match start_tailscale_funnel(port).await {
            Some(url) => {
                eprintln!("shell-mcp: tailscale funnel serving port {port} at {url}");
                if cfg.public_url.is_none() {
                    cfg.public_url = Some(url);
                }
            }
            None => eprintln!("shell-mcp: warning: tailscale funnel unavailable; serving locally only"),
        }
    }
    if cfg.cloudflare_tunnel {
        match start_cloudflare_tunnel(port).await {
            Some(url) => {
                eprintln!("shell-mcp: cloudflare quick tunnel at {url} (URL changes every restart; web connectors must be re-registered)");
                if cfg.public_url.is_none() {
                    cfg.public_url = Some(url);
                }
            }
            None => eprintln!("shell-mcp: warning: cloudflare tunnel unavailable; serving locally only"),
        }
    }
    let state = AppState {
        cfg: Arc::new(cfg),
        oauth: Arc::new(Mutex::new(store)),
    };

    let mcp_methods = post(mcp_post)
        .get(|| async { StatusCode::METHOD_NOT_ALLOWED })
        .delete(|| async { StatusCode::METHOD_NOT_ALLOWED });

    let app = Router::new()
        .route("/health", get(|| async { "ok" }))
        .route(
            "/icon.svg",
            get(|| async { ([(header::CONTENT_TYPE, "image/svg+xml")], ICON_SVG) }),
        )
        .route(
            "/icon-512.png",
            get(|| async { ([(header::CONTENT_TYPE, "image/png")], ICON_PNG_512) }),
        )
        .route(
            "/favicon.ico",
            get(|| async { ([(header::CONTENT_TYPE, "image/png")], ICON_PNG_512) }),
        )
        .route("/mcp", mcp_methods)
        .route(
            "/.well-known/oauth-protected-resource",
            get(protected_resource_metadata),
        )
        .route(
            "/.well-known/oauth-authorization-server",
            get(authorization_server_metadata),
        )
        .route("/register", post(register_client))
        .route("/authorize", get(authorize_get).post(authorize_post))
        .route("/token", post(token_endpoint))
        .with_state(state);

    let addr = format!("{host}:{port}");
    let listener = tokio::net::TcpListener::bind(&addr)
        .await
        .unwrap_or_else(|e| panic!("failed to bind {addr}: {e}"));
    eprintln!("shell-mcp listening on http://{addr}/mcp");
    axum::serve(listener, app).await.unwrap();
}

// ---------------------------------------------------------------- metadata

async fn protected_resource_metadata(State(st): State<AppState>, headers: HeaderMap) -> Response {
    let base = base_url(&st.cfg, &headers);
    Json(json!({
        "resource": format!("{base}/mcp"),
        "authorization_servers": [base],
        "bearer_methods_supported": ["header"],
    }))
    .into_response()
}

async fn authorization_server_metadata(
    State(st): State<AppState>,
    headers: HeaderMap,
) -> Response {
    let base = base_url(&st.cfg, &headers);
    Json(json!({
        "issuer": base,
        "authorization_endpoint": format!("{base}/authorize"),
        "token_endpoint": format!("{base}/token"),
        "registration_endpoint": format!("{base}/register"),
        "response_types_supported": ["code"],
        "grant_types_supported": ["authorization_code", "refresh_token"],
        "code_challenge_methods_supported": ["S256", "plain"],
        "token_endpoint_auth_methods_supported": ["none", "client_secret_post", "client_secret_basic"],
    }))
    .into_response()
}

// ---------------------------------------------------------------- DCR (RFC 7591)

async fn register_client(State(st): State<AppState>, body: Bytes) -> Response {
    let v: Value = match serde_json::from_slice(&body) {
        Ok(v) => v,
        Err(e) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({"error": "invalid_client_metadata", "error_description": e.to_string()})),
            )
                .into_response();
        }
    };
    let str_list = |key: &str| -> Vec<String> {
        v.get(key)
            .and_then(|a| a.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(|s| s.to_string()))
                    .collect()
            })
            .unwrap_or_default()
    };
    let auth_method = v
        .get("token_endpoint_auth_method")
        .and_then(|x| x.as_str())
        .unwrap_or("client_secret_basic")
        .to_string();
    let client_secret = if auth_method == "none" {
        None
    } else {
        Some(random_token())
    };
    let client = Client {
        client_id: b64url(&random_bytes(16)),
        client_secret: client_secret.clone(),
        redirect_uris: str_list("redirect_uris"),
        client_name: v
            .get("client_name")
            .and_then(|x| x.as_str())
            .map(|s| s.to_string()),
        grant_types: {
            let g = str_list("grant_types");
            if g.is_empty() {
                vec!["authorization_code".to_string()]
            } else {
                g
            }
        },
        response_types: {
            let r = str_list("response_types");
            if r.is_empty() {
                vec!["code".to_string()]
            } else {
                r
            }
        },
        token_endpoint_auth_method: auth_method.clone(),
        issued_at: unix_now(),
    };
    let mut resp = json!({
        "client_id": client.client_id,
        "redirect_uris": client.redirect_uris,
        "grant_types": client.grant_types,
        "response_types": client.response_types,
        "token_endpoint_auth_method": client.token_endpoint_auth_method,
        "client_id_issued_at": client.issued_at,
    });
    if let Some(name) = &client.client_name {
        resp["client_name"] = json!(name);
    }
    if let Some(secret) = &client_secret {
        resp["client_secret"] = json!(secret);
    }
    let id = client.client_id.clone();
    st.oauth.lock().unwrap().clients.insert(id, client);
    persist_state(&st);
    (StatusCode::CREATED, Json(resp)).into_response()
}

// ---------------------------------------------------------------- authorize

#[derive(Deserialize, Default)]
struct AuthorizeParams {
    response_type: Option<String>,
    client_id: Option<String>,
    redirect_uri: Option<String>,
    state: Option<String>,
    code_challenge: Option<String>,
    code_challenge_method: Option<String>,
    // POST only:
    password: Option<String>,
}

fn validate_authorize(
    st: &AppState,
    p: &AuthorizeParams,
) -> Result<(String, String), (StatusCode, String)> {
    if p.response_type.as_deref() != Some("code") {
        return Err((
            StatusCode::BAD_REQUEST,
            "only response_type=code is supported".to_string(),
        ));
    }
    let client_id = p
        .client_id
        .clone()
        .ok_or((StatusCode::BAD_REQUEST, "missing client_id".to_string()))?;
    let redirect_uri = p
        .redirect_uri
        .clone()
        .ok_or((StatusCode::BAD_REQUEST, "missing redirect_uri".to_string()))?;
    let store = st.oauth.lock().unwrap();
    let client = store
        .clients
        .get(&client_id)
        .ok_or((StatusCode::BAD_REQUEST, "unknown client_id".to_string()))?;
    if !client.redirect_uris.iter().any(|u| u == &redirect_uri) {
        return Err((
            StatusCode::BAD_REQUEST,
            "redirect_uri does not match a registered URI".to_string(),
        ));
    }
    Ok((client_id, redirect_uri))
}

async fn authorize_get(
    State(st): State<AppState>,
    axum::extract::Query(p): axum::extract::Query<AuthorizeParams>,
) -> Response {
    if let Err((code, msg)) = validate_authorize(&st, &p) {
        return (code, msg).into_response();
    }
    let hidden = |name: &str, val: &Option<String>| match val {
        Some(v) => format!(
            "<input type=\"hidden\" name=\"{name}\" value=\"{}\">",
            html_escape(v)
        ),
        None => String::new(),
    };
    let html = format!(
        "<!DOCTYPE html><html><head><meta charset=\"utf-8\"><title>shell-mcp authorize</title></head>\
<body><h1>shell-mcp</h1>\
<p><strong>Warning:</strong> authorizing this client gives it full shell access to this machine.</p>\
<form method=\"POST\" action=\"/authorize\">\
{rt}{cid}{ruri}{state}{cc}{ccm}\
<label>Owner password: <input type=\"password\" name=\"password\" autofocus></label>\
<button type=\"submit\">Authorize</button></form></body></html>",
        rt = hidden("response_type", &p.response_type),
        cid = hidden("client_id", &p.client_id),
        ruri = hidden("redirect_uri", &p.redirect_uri),
        state = hidden("state", &p.state),
        cc = hidden("code_challenge", &p.code_challenge),
        ccm = hidden("code_challenge_method", &p.code_challenge_method),
    );
    Html(html).into_response()
}

async fn authorize_post(State(st): State<AppState>, Form(p): Form<AuthorizeParams>) -> Response {
    let (client_id, redirect_uri) = match validate_authorize(&st, &p) {
        Ok(v) => v,
        Err((code, msg)) => return (code, msg).into_response(),
    };
    let expected = st.cfg.owner_password.clone().unwrap_or_default();
    let given = p.password.clone().unwrap_or_default();
    if expected.is_empty() || given != expected {
        return (
            StatusCode::UNAUTHORIZED,
            Html("<!DOCTYPE html><html><body><h1>shell-mcp</h1><p>Wrong password.</p></body></html>".to_string()),
        )
            .into_response();
    }
    let code = random_token();
    {
        let mut store = st.oauth.lock().unwrap();
        store.codes.insert(
            code.clone(),
            AuthCode {
                client_id,
                redirect_uri: redirect_uri.clone(),
                code_challenge: p.code_challenge.clone(),
                code_challenge_method: p.code_challenge_method.clone(),
                expires_at: unix_now() + CODE_TTL_SECS,
            },
        );
    }
    let sep = if redirect_uri.contains('?') { '&' } else { '?' };
    let mut location = format!("{redirect_uri}{sep}code={code}");
    if let Some(s) = &p.state {
        location.push_str(&format!("&state={}", url_encode(s)));
    }
    let mut resp = Response::new(axum::body::Body::empty());
    *resp.status_mut() = StatusCode::FOUND;
    resp.headers_mut()
        .insert(header::LOCATION, location.parse().unwrap());
    resp
}

/// Minimal percent-encoding for query parameter values.
fn url_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

// ---------------------------------------------------------------- token

#[derive(Deserialize, Default)]
struct TokenParams {
    grant_type: Option<String>,
    code: Option<String>,
    redirect_uri: Option<String>,
    client_id: Option<String>,
    client_secret: Option<String>,
    code_verifier: Option<String>,
    refresh_token: Option<String>,
}

fn token_error(error: &str, description: &str) -> Response {
    (
        StatusCode::BAD_REQUEST,
        Json(json!({"error": error, "error_description": description})),
    )
        .into_response()
}

/// Extract client credentials from the form body and/or HTTP Basic header.
fn client_credentials(headers: &HeaderMap, p: &TokenParams) -> (Option<String>, Option<String>) {
    let mut id = p.client_id.clone();
    let mut secret = p.client_secret.clone();
    if id.is_none() {
        if let Some(v) = headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
        {
            if let Some(b64) = v.strip_prefix("Basic ") {
                use base64::engine::general_purpose::STANDARD;
                if let Ok(bytes) = STANDARD.decode(b64.trim()) {
                    if let Ok(s) = String::from_utf8(bytes) {
                        if let Some((i, sec)) = s.split_once(':') {
                            id = Some(i.to_string());
                            if secret.is_none() && !sec.is_empty() {
                                secret = Some(sec.to_string());
                            }
                        }
                    }
                }
            }
        }
    }
    (id, secret)
}

fn issue_tokens(st: &AppState, client_id: &str) -> Value {
    let access = random_token();
    let refresh = random_token();
    let ttl = st.cfg.access_token_ttl_secs;
    {
        let mut store = st.oauth.lock().unwrap();
        store.access_tokens.insert(
            access.clone(),
            AccessToken {
                client_id: client_id.to_string(),
                expires_at: unix_now() + ttl,
            },
        );
        store
            .refresh_tokens
            .insert(refresh.clone(), client_id.to_string());
    }
    // The new pair must survive restarts (rotation included): some
    // clients treat a dead access token as "re-authorize from scratch",
    // so both tokens are persisted, not just the refresh token.
    persist_state(st);
    json!({
        "access_token": access,
        "token_type": "Bearer",
        "expires_in": ttl,
        "refresh_token": refresh,
    })
}

async fn token_endpoint(
    State(st): State<AppState>,
    headers: HeaderMap,
    Form(p): Form<TokenParams>,
) -> Response {
    match p.grant_type.as_deref() {
        Some("authorization_code") => {
            let (client_id, client_secret) = client_credentials(&headers, &p);
            let Some(client_id) = client_id else {
                return token_error("invalid_client", "missing client_id");
            };
            let Some(code_str) = p.code.clone() else {
                return token_error("invalid_grant", "missing code");
            };
            // Client lookup + secret check (only if the client has a secret).
            {
                let store = st.oauth.lock().unwrap();
                let Some(client) = store.clients.get(&client_id) else {
                    return token_error("invalid_client", "unknown client_id");
                };
                if let Some(expected) = &client.client_secret {
                    if client_secret.as_deref() != Some(expected.as_str()) {
                        return token_error("invalid_client", "bad client_secret");
                    }
                }
            }
            // Codes are single-use: remove up front.
            let code = {
                let mut store = st.oauth.lock().unwrap();
                store.codes.remove(&code_str)
            };
            let Some(code) = code else {
                return token_error("invalid_grant", "unknown or already-used code");
            };
            if code.expires_at <= unix_now() {
                return token_error("invalid_grant", "code expired");
            }
            if code.client_id != client_id {
                return token_error("invalid_grant", "code was issued to a different client");
            }
            if p.redirect_uri.as_deref() != Some(code.redirect_uri.as_str()) {
                return token_error("invalid_grant", "redirect_uri mismatch");
            }
            if let Some(challenge) = &code.code_challenge {
                let method = code
                    .code_challenge_method
                    .as_deref()
                    .unwrap_or("plain");
                let Some(verifier) = p.code_verifier.as_deref() else {
                    return token_error("invalid_grant", "missing code_verifier");
                };
                if !verify_pkce(challenge, method, verifier) {
                    return token_error("invalid_grant", "PKCE verification failed");
                }
            }
            Json(issue_tokens(&st, &client_id)).into_response()
        }
        Some("refresh_token") => {
            let Some(refresh) = p.refresh_token.clone() else {
                return token_error("invalid_grant", "missing refresh_token");
            };
            let client_id = {
                let mut store = st.oauth.lock().unwrap();
                store.refresh_tokens.remove(&refresh) // rotation: old token dies here
            };
            let Some(client_id) = client_id else {
                return token_error("invalid_grant", "unknown refresh_token");
            };
            Json(issue_tokens(&st, &client_id)).into_response()
        }
        _ => token_error("unsupported_grant_type", "unsupported grant_type"),
    }
}

// ---------------------------------------------------------------- MCP endpoint

fn tool_definition() -> Value {
    json!({
        "name": "run_shell",
        "description": "Execute an arbitrary shell command with the full OS permissions of the server process. No allowlist, no sandbox, no confirmation. Returns stdout, stderr, exit code or signal, duration, timed_out and truncated flags.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "command": {"type": "string", "description": "Command string to execute."},
                "shell": {"type": "string", "description": "Shell executable/path (e.g. bash, zsh, pwsh, cmd.exe). Defaults to $SHELL or /bin/bash on Unix, cmd.exe on Windows. POSIX shells are invoked as `<shell> -c <command>`, pwsh/powershell with `-Command`, cmd.exe with `/C`."},
                "cwd": {"type": "string", "description": "Working directory. Defaults to the server process working directory."},
                "env": {"type": "object", "additionalProperties": {"type": "string"}, "description": "Environment variables merged over the inherited environment."},
                "timeoutMs": {"type": "integer", "description": "Timeout in milliseconds. 0 means no timeout. There is no hard maximum."}
            },
            "required": ["command"]
        }
    })
}

fn rpc_result(id: Value, result: Value) -> Response {
    Json(json!({"jsonrpc": "2.0", "id": id, "result": result})).into_response()
}

fn rpc_error(id: Value, code: i64, message: &str) -> Response {
    Json(json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}}))
        .into_response()
}

async fn mcp_post(State(st): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
    if !is_authorized(&st, &headers) {
        let base = base_url(&st.cfg, &headers);
        let mut resp = (
            StatusCode::UNAUTHORIZED,
            Json(json!({"error": "unauthorized"})),
        )
            .into_response();
        resp.headers_mut().insert(
            header::WWW_AUTHENTICATE,
            format!(
                "Bearer resource_metadata=\"{base}/.well-known/oauth-protected-resource\""
            )
            .parse()
            .unwrap(),
        );
        return resp;
    }

    let v: Value = match serde_json::from_slice(&body) {
        Ok(v) => v,
        Err(e) => {
            return rpc_error(Value::Null, -32700, &format!("parse error: {e}"));
        }
    };
    let obj = match v.as_object() {
        Some(o) => o,
        None => return rpc_error(Value::Null, -32600, "expected a JSON-RPC object"),
    };
    // Notifications carry no `id` member: acknowledge with 202 and no body.
    if !obj.contains_key("id") {
        return StatusCode::ACCEPTED.into_response();
    }
    let id = obj.get("id").cloned().unwrap_or(Value::Null);
    let method = obj.get("method").and_then(|m| m.as_str()).unwrap_or("");
    let params = obj.get("params").cloned().unwrap_or(Value::Null);

    match method {
        "initialize" => {
            let requested = params
                .get("protocolVersion")
                .and_then(|p| p.as_str())
                .unwrap_or("");
            let negotiated = if SUPPORTED_PROTOCOLS.contains(&requested) {
                requested
            } else {
                SUPPORTED_PROTOCOLS[0]
            };
            let base = base_url(&st.cfg, &headers);
            rpc_result(
                id,
                json!({
                    "protocolVersion": negotiated,
                    "capabilities": {"tools": {}},
                    "serverInfo": {
                        "name": "shell-mcp",
                        "version": env!("CARGO_PKG_VERSION"),
                        "icons": [
                            {"src": format!("{base}/icon.svg"), "mimeType": "image/svg+xml"},
                            {"src": format!("{base}/icon-512.png"), "mimeType": "image/png", "sizes": ["512x512"]},
                        ],
                    },
                }),
            )
        }
        "ping" => rpc_result(id, json!({})),
        "tools/list" => rpc_result(id, json!({"tools": [tool_definition()]})),
        "tools/call" => {
            let name = params.get("name").and_then(|n| n.as_str()).unwrap_or("");
            if name != "run_shell" {
                return rpc_error(id, -32602, &format!("unknown tool: {name}"));
            }
            let args = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            let (text, is_error) = run_shell(&args, st.cfg.default_timeout_ms).await;
            rpc_result(
                id,
                json!({
                    "content": [{"type": "text", "text": text}],
                    "isError": is_error,
                }),
            )
        }
        _ => rpc_error(id, -32601, &format!("method not found: {method}")),
    }
}

// ---------------------------------------------------------------- run_shell

async fn read_capped<R: tokio::io::AsyncRead + Unpin + Send + 'static>(
    mut reader: R,
) -> (Vec<u8>, bool) {
    let mut kept: Vec<u8> = Vec::new();
    let mut truncated = false;
    let mut buf = [0u8; 8192];
    loop {
        match reader.read(&mut buf).await {
            Ok(0) => break,
            Ok(n) => {
                let chunk = &buf[..n];
                if kept.len() < MAX_OUTPUT_PER_STREAM {
                    let room = MAX_OUTPUT_PER_STREAM - kept.len();
                    let take = room.min(chunk.len());
                    kept.extend_from_slice(&chunk[..take]);
                    if take < chunk.len() {
                        truncated = true;
                    }
                } else {
                    truncated = true;
                }
                // Beyond the cap we keep draining and discard, so the child
                // never blocks on a full pipe.
            }
            Err(_) => break,
        }
    }
    (kept, truncated)
}

/// Default shell when `shell` is not given: `$SHELL` or `/bin/bash` on
/// Unix, `cmd.exe` on Windows (always present; pass `shell: "pwsh"` for
/// PowerShell).
#[cfg(unix)]
fn default_shell() -> String {
    std::env::var("SHELL")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "/bin/bash".to_string())
}

#[cfg(windows)]
fn default_shell() -> String {
    "cmd.exe".to_string()
}

async fn run_shell(args: &Value, default_timeout_ms: u64) -> (String, bool) {
    let Some(command) = args.get("command").and_then(|c| c.as_str()) else {
        return ("missing required argument: command".to_string(), true);
    };
    let shell = args
        .get("shell")
        .and_then(|s| s.as_str())
        .map(|s| s.to_string())
        .unwrap_or_else(default_shell);
    let flag = {
        let file_name = shell.rsplit(['/', '\\']).next().unwrap_or(&shell);
        let lower = file_name.to_ascii_lowercase();
        if lower.starts_with("pwsh") || lower.starts_with("powershell") {
            "-Command"
        } else if lower.starts_with("cmd") {
            "/C"
        } else {
            "-c"
        }
    };
    let timeout_ms = args
        .get("timeoutMs")
        .and_then(|t| t.as_u64())
        .unwrap_or(default_timeout_ms);

    let mut cmd = tokio::process::Command::new(&shell);
    cmd.arg(flag).arg(command);
    if let Some(cwd) = args.get("cwd").and_then(|c| c.as_str()) {
        cmd.current_dir(cwd);
    }
    if let Some(env_obj) = args.get("env").and_then(|e| e.as_object()) {
        for (k, v) in env_obj {
            if let Some(vs) = v.as_str() {
                cmd.env(k, vs);
            }
        }
    }
    cmd.stdout(std::process::Stdio::piped());
    cmd.stderr(std::process::Stdio::piped());
    cmd.stdin(std::process::Stdio::null());
    // Own session/process group so a timeout can kill the whole tree.
    #[cfg(unix)]
    unsafe {
        use std::os::unix::process::CommandExt as _;
        cmd.as_std_mut().pre_exec(|| {
            if libc::setsid() == -1 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }

    let started = Instant::now();
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            return (format!("failed to spawn {shell}: {e}"), true);
        }
    };
    let pid = child.id().unwrap_or(0);
    let out_task = tokio::spawn(read_capped(child.stdout.take().unwrap()));
    let err_task = tokio::spawn(read_capped(child.stderr.take().unwrap()));

    let mut timed_out = false;
    let status = if timeout_ms == 0 {
        child.wait().await
    } else {
        match tokio::time::timeout(Duration::from_millis(timeout_ms), child.wait()).await {
            Ok(r) => r,
            Err(_) => {
                timed_out = true;
                // Kill the whole tree, not just the shell: Unix via the
                // process group, Windows via `taskkill /T` (no job-object
                // crate needed). Fall back to killing the direct child if
                // taskkill is unavailable or fails.
                #[cfg(unix)]
                if pid > 0 {
                    unsafe {
                        libc::killpg(pid as libc::pid_t, libc::SIGKILL);
                    }
                }
                #[cfg(windows)]
                {
                    let killed_tree = pid > 0
                        && tokio::process::Command::new("taskkill")
                            .args(["/PID", &pid.to_string(), "/T", "/F"])
                            .stdout(std::process::Stdio::null())
                            .stderr(std::process::Stdio::null())
                            .status()
                            .await
                            .map(|s| s.success())
                            .unwrap_or(false);
                    if !killed_tree {
                        let _ = child.kill().await;
                    }
                }
                child.wait().await
            }
        }
    };
    let duration_ms = started.elapsed().as_millis();
    let (out_bytes, out_trunc) = out_task.await.unwrap_or_default();
    let (err_bytes, err_trunc) = err_task.await.unwrap_or_default();
    let truncated = out_trunc || err_trunc;

    let (exit_desc, is_error) = match status {
        Ok(s) => {
            #[cfg(unix)]
            {
                use std::os::unix::process::ExitStatusExt as _;
                if let Some(sig) = s.signal() {
                    (format!("signal: {sig}"), false)
                } else {
                    (format!("exit_code: {}", s.code().unwrap_or(-1)), false)
                }
            }
            #[cfg(not(unix))]
            {
                (format!("exit_code: {}", s.code().unwrap_or(-1)), false)
            }
        }
        Err(e) => (format!("wait failed: {e}"), true),
    };
    if is_error {
        return (exit_desc, true);
    }

    let text = format!(
        "stdout:\n{}\nstderr:\n{}\n{}\nduration_ms: {}\ntimed_out: {}\ntruncated: {}",
        String::from_utf8_lossy(&out_bytes),
        String::from_utf8_lossy(&err_bytes),
        exit_desc,
        duration_ms,
        timed_out,
        truncated,
    );
    (text, false)
}

// ---------------------------------------------------------------- tests

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn b64url_is_url_safe_and_unpadded() {
        assert_eq!(b64url(&[0xfb, 0xff, 0xfe]), "-__-");
        assert_eq!(b64url(b"a"), "YQ");
        assert!(!b64url(&random_bytes(64)).contains(['+', '/', '='].as_ref()));
    }

    #[test]
    fn pkce_s256_matches_rfc7636_vector() {
        // RFC 7636 appendix B test vector.
        let verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
        let challenge = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM";
        assert_eq!(pkce_s256(verifier), challenge);
        assert!(verify_pkce(challenge, "S256", verifier));
        assert!(!verify_pkce(challenge, "S256", "wrong-verifier"));
    }

    #[test]
    fn persisted_state_roundtrips_clients_and_refresh_tokens() {
        let client = Client {
            client_id: "cid".to_string(),
            client_secret: None,
            redirect_uris: vec!["https://example.com/cb".to_string()],
            client_name: Some("Gemini".to_string()),
            grant_types: vec!["authorization_code".to_string(), "refresh_token".to_string()],
            response_types: vec!["code".to_string()],
            token_endpoint_auth_method: "none".to_string(),
            issued_at: 42,
        };
        let mut refresh = HashMap::new();
        refresh.insert("rtok".to_string(), "cid".to_string());
        let state = PersistedState {
            clients: vec![client],
            refresh_tokens: refresh,
            access_tokens: HashMap::new(),
        };
        let text = serde_json::to_string(&state).unwrap();
        let back: PersistedState = serde_json::from_str(&text).unwrap();
        assert_eq!(back.clients.len(), 1);
        assert_eq!(back.clients[0].client_id, "cid");
        assert_eq!(back.clients[0].redirect_uris[0], "https://example.com/cb");
        assert_eq!(back.refresh_tokens.get("rtok").map(|s| s.as_str()), Some("cid"));
    }

    #[test]
    fn access_tokens_survive_reload_and_expired_ones_are_dropped() {
        // Simulate: tokens are issued, persisted, and the process restarts
        // (state file is loaded again). A still-valid access token must be
        // usable afterwards; an expired one must be gone.
        let now = unix_now();
        let mut access = HashMap::new();
        access.insert(
            "still-valid".to_string(),
            AccessToken {
                client_id: "cid".to_string(),
                expires_at: now + 3600,
            },
        );
        access.insert(
            "already-expired".to_string(),
            AccessToken {
                client_id: "cid".to_string(),
                expires_at: now.saturating_sub(1),
            },
        );
        let state = PersistedState {
            clients: vec![],
            refresh_tokens: HashMap::new(),
            access_tokens: access,
        };
        let path = std::env::temp_dir().join(format!(
            "shell-mcp-test-state-{}.json",
            std::process::id()
        ));
        std::fs::write(&path, serde_json::to_string(&state).unwrap()).unwrap();
        let store = OAuthStore::load(&path);
        let _ = std::fs::remove_file(&path);
        assert!(store.access_tokens.contains_key("still-valid"));
        assert!(!store.access_tokens.contains_key("already-expired"));
        let at = &store.access_tokens["still-valid"];
        assert_eq!(at.client_id, "cid");
        assert!(at.expires_at > unix_now());
    }

    #[test]
    fn old_state_file_without_access_tokens_still_loads() {
        // State files written before access-token persistence have no
        // `access_tokens` key; serde defaults must keep them readable.
        let text = r#"{"clients":[],"refresh_tokens":{"rtok":"cid"}}"#;
        let back: PersistedState = serde_json::from_str(text).unwrap();
        assert!(back.access_tokens.is_empty());
        assert_eq!(back.refresh_tokens.get("rtok").map(|s| s.as_str()), Some("cid"));
    }

    #[test]
    fn trycloudflare_url_is_extracted_from_cloudflared_output() {
        let line = "2026-12-10T00:00:00Z INF |  https://brave-otter-1234.trycloudflare.com  |";
        assert_eq!(
            find_trycloudflare_url(line).as_deref(),
            Some("https://brave-otter-1234.trycloudflare.com")
        );
        assert_eq!(find_trycloudflare_url("INF Starting tunnel"), None);
        assert_eq!(
            find_trycloudflare_url("see https://developers.cloudflare.com for docs"),
            None
        );
    }

    #[test]
    fn pkce_plain() {
        assert!(verify_pkce("abc123", "plain", "abc123"));
        assert!(!verify_pkce("abc123", "plain", "abc124"));
        assert!(!verify_pkce("abc123", "bogus", "abc123"));
    }
}
