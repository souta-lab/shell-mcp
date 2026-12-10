<p align="center">
  <img src="assets/logo.svg" width="120" alt="shell-mcp">
</p>

<h1 align="center">shell-mcp</h1>

<p align="center"><strong>One tool. Maximum permissions.</strong></p>

<p align="center">
  Just a shell wearing an MCP server's clothes.<br>
  The only tool is <code>run_shell</code>. Everything else is bash's job.
</p>

<p align="center">
  <a href="https://github.com/souta-lab/shell-mcp/blob/main/LICENSE"><img src="https://img.shields.io/github/license/souta-lab/shell-mcp" alt="License: MIT"></a>
  <a href="https://github.com/souta-lab/shell-mcp/releases"><img src="https://img.shields.io/github/v/release/souta-lab/shell-mcp" alt="Release"></a>
</p>

<p align="center"><a href="README.md">日本語版 README はこちら</a></p>

## Why it feels different

- **Fast.** A local round trip takes about 2 ms (measured 1.6–1.9 ms for an
  `echo` tools/call). The server does almost nothing, so you wait for almost
  nothing.
- **It does not eat your context.** One tool definition, two lines of
  description. Compare that with making the model read 30 tool schemas
  before it can start on the actual problem.
- **Exit code and stderr come back as they are.** Nothing is merged, nothing
  is swallowed. The model can tell for itself whether a command failed.
- **No 3-second cutoff.** `timeoutMs` is yours to set, with no hard maximum;
  `0` means unlimited. A long build finishes in a single call.
- **Parallel by default.** Stateless, with no lock around execution. Three
  concurrent `sleep 2` calls came back in about 2 seconds of wall time.
- **Private by construction.** Fully self-hosted, with no third-party relay
  in the path, so your commands and their output never flow through someone
  else's server. No telemetry either.
- **Small enough to read before you trust it.** One tool, one binary,
  minimal dependencies, roughly 1,400 lines of Rust in a single file.
- **Free, completely.** MIT licensed, no usage fees. It runs inside the
  Gemini or Claude plan you already have.
- **Starts anywhere in one command.** Linux, Windows and macOS, with
  prebuilt binaries bundled: `npx shell-mcp-rust`. On Windows the default
  shell is `cmd.exe`; pass `shell: "pwsh"` if you want PowerShell.

No games about security, either. The inside is full permissions from the
start, and the defense sits at the entrance: OAuth 2.1 + PKCE, a Bearer
token, and exposure through a tunnel. That is the whole of this tool's
"safety" story.

## Measured comparison with Desktop Commander

Tested side by side on the same machine (`s0u7a-optiplex3060`), running an
environment check, an error-output + exit-code check (exit code `42`), and a
4-second wait command against both servers at the same time:

| Aspect | shell-mcp | Desktop Commander |
|--------|-----------|-------------------|
| Output structure | stdout and stderr fully separated | stdout and stderr mixed together |
| Exit code | Returned explicitly (`42` came back exactly) | Not returned (success/failure is ambiguous) |
| Commands over ~3s | Completes in one call when `timeoutMs` is set (the 4s command took a single round trip) | Cut off at ~3s; the result has to be fetched again in extra round trips |
| Execution environment | `cwd` and `env` are direct parameters | Not specifiable (needs `cd` / variable definitions in every command) |
| Overhead / token cost | ~1–2 ms per call; one tiny tool definition, nothing to deliberate over | ~20 ms per call; many tools with long descriptions |
| Extras | Shell execution only, on purpose | Interactive sessions, image viewing, PDF/Office editing |


## Why one tool, and why bash

- **It rides the model's training distribution.** Instead of making the model
  interpret 30 bespoke tool schemas, shell-mcp leans on what the model has
  already been drilled on in pretraining and RL: bash and the standard CLI
  toolbox (`rg`, `jq`, `tmux`, `systemd-run --user`, …). Accuracy and speed
  both jump when the interface is the one the model already knows best.
- **Composability is on another level.** A dedicated toolset turns
  "search → read → transform → verify" into several round trips. A single
  shell compresses that into one turn of pipes and one-liners. Long-lived
  processes are likewise delegated to systemd or tmux instead of a bespoke
  session manager, which fits how the OS already operates them.
- **The tool refuses to act smart.** Thick abstractions that cut commands off
  at 3 seconds, mix stdout and stderr, or swallow the exit code become a
  handicap for a strong model. shell-mcp stays a thin primitive: stdout,
  stderr and the exit code pass through transparently (up to a 16 MiB
  retention floor), so control stays 100% with the model. Avoiding huge
  outputs is the caller's job — narrow with `head` or `rg` — and that
  separation of responsibilities is deliberate.

## ⚠️ Maximum permissions, by design

`run_shell` executes arbitrary shell commands with the **full OS permissions
of the server process**. There is **no allowlist, no sandbox, and no
confirmation step** — that is the point of this project. Treat access to this
endpoint as equivalent to shell access to the host:

- Never expose it to the open internet without TLS and the token/OAuth
  protection below (a reverse proxy or a tunnel such as Cloudflare Tunnel /
  Tailscale Funnel is recommended).
- Anyone who can call the tool can read, write and delete anything the
  server's user account can.

## The one tool: `run_shell`

| Input       | Required | Description                                                                 |
|-------------|----------|-----------------------------------------------------------------------------|
| `command`   | yes      | Command string to execute.                                                  |
| `shell`     | no       | Shell executable/path. Defaults to `$SHELL` or `/bin/bash` on Unix, `cmd.exe` on Windows. POSIX shells run as `<shell> -c <command>`; `pwsh`/`powershell` use `-Command`; `cmd.exe` uses `/C`. |
| `cwd`       | no       | Working directory. Defaults to the server process working directory.        |
| `env`       | no       | Object of string environment variables, merged over the inherited environment. |
| `timeoutMs` | no       | Timeout in milliseconds (default: `SHELL_MCP_DEFAULT_TIMEOUT_MS` or 120000). `0` means no timeout. There is no hard maximum. |

Behavior:

- The command runs in its own process group (`setsid`); on timeout the whole
  process tree is killed (`killpg` + `SIGKILL` on Unix, `taskkill /T /F` on
  Windows).
- stdout and stderr are captured separately. Up to 16 MiB per stream is
  retained; beyond that output is drained and discarded and the result is
  marked `truncated` (the command is *not* killed for producing output).
- The result is a text block containing stdout, stderr, the exit code (or
  signal), duration in ms, and the `timed_out` / `truncated` flags. A non-zero
  exit code is **not** an MCP error; a spawn failure is.

## Run

The fastest way is npx — prebuilt binaries for Linux / Windows / macOS are
bundled in the package:

```sh
SHELL_MCP_TOKEN=change-me npx shell-mcp-rust
# listening on http://127.0.0.1:3000/mcp, health check at /health
```

Or build from source:

```sh
cargo build --release
SHELL_MCP_TOKEN=change-me ./target/release/shell-mcp
```

### Built-in tunnel helpers (opt-in)

One environment flag makes the server bring up its own public tunnel by
shelling out to the vendor CLI. If the CLI is missing or not logged in, the
server logs a warning and keeps serving locally — startup never fails. The
tunnel URL is adopted as the public base URL (OAuth issuer) unless
`SHELL_MCP_PUBLIC_URL` is set.

```sh
# Tailscale Funnel: stable *.ts.net URL (requires tailscale, logged in)
SHELL_MCP_TOKEN=change-me SHELL_MCP_TAILSCALE_FUNNEL=1 npx shell-mcp-rust

# Cloudflare quick tunnel: no account needed (requires cloudflared)
SHELL_MCP_TOKEN=change-me SHELL_MCP_CLOUDFLARE_TUNNEL=1 npx shell-mcp-rust
```

- Tailscale Funnel runs `tailscale funnel --bg <port>` and reads your own
  `*.ts.net` name from `tailscale status --json`. The URL survives restarts,
  so web connectors stay registered. Turn it off with
  `tailscale funnel --https=443 off`.
- The Cloudflare quick tunnel spawns `cloudflared tunnel --url
  http://127.0.0.1:<port>` as a child process and picks the
  `*.trycloudflare.com` URL out of its output. **The quick-tunnel URL changes
  on every restart**, and the OAuth issuer changes with it, so web connectors
  must be re-registered each time. Fine for trying it out; for daily use,
  prefer Tailscale Funnel or a named tunnel (account-linked, out of scope
  here).

The transport is stateless Streamable HTTP. The logo is served at
`/icon.svg` and `/icon-512.png` and included as `serverInfo.icons` in the
MCP initialize response, so connector lists can show it.

## Configuration

| Environment variable          | Default     | Purpose                                                                 |
|-------------------------------|-------------|-------------------------------------------------------------------------|
| `HOST`                        | `127.0.0.1` | HTTP listen address.                                                    |
| `PORT`                        | `3000`      | HTTP listen port.                                                       |
| `SHELL_MCP_TOKEN`             | unset       | Static Bearer token accepted by `/mcp`. **CLI clients only** — the web (Gemini) route never depends on it. Also the fallback owner password. |
| `SHELL_MCP_OWNER_PASSWORD`    | falls back to `SHELL_MCP_TOKEN` | Password asked on the OAuth authorize page. |
| `SHELL_MCP_STATE_FILE`        | `~/.local/state/shell-mcp/state.json` (`%LOCALAPPDATA%\shell-mcp\state.json` on Windows) | Where dynamically registered OAuth clients, refresh tokens and access tokens are persisted (file mode `0600` on Unix). |
| `SHELL_MCP_TAILSCALE_FUNNEL`  | unset       | `1` runs `tailscale funnel --bg <port>` at startup and adopts the `*.ts.net` public URL. |
| `SHELL_MCP_CLOUDFLARE_TUNNEL` | unset       | `1` spawns a Cloudflare quick tunnel (`cloudflared`) at startup and adopts the `*.trycloudflare.com` URL. The URL changes every restart. |
| `SHELL_MCP_ACCESS_TOKEN_TTL_SECS` | `2592000` | Access token lifetime in seconds (default: 30 days). |
| `SHELL_MCP_PUBLIC_URL`        | derived from `X-Forwarded-Proto`/`X-Forwarded-Host`/`Host` headers | Public base URL (issuer) used in OAuth metadata and redirects. Set this when behind a proxy/tunnel. |
| `SHELL_MCP_DEFAULT_TIMEOUT_MS`| `120000`    | Default `timeoutMs` for `run_shell`.                                    |

## Auth

`POST /mcp` requires `Authorization: Bearer <token>`, where the token is
either the static `SHELL_MCP_TOKEN` or an OAuth access token issued by the
built-in authorization server:

- `GET /.well-known/oauth-protected-resource` — protected resource metadata.
- `GET /.well-known/oauth-authorization-server` — authorization server metadata.
- `POST /register` — Dynamic Client Registration (RFC 7591).
- `GET /authorize` — renders a form asking for the owner password;
  `POST /authorize` verifies it and redirects back with an authorization code
  (10 minutes, single use, PKCE-bound).
- `POST /token` — `authorization_code` (with PKCE S256/plain) and
  `refresh_token` (rotating) grants. Access tokens live 30 days by default
  (`SHELL_MCP_ACCESS_TOKEN_TTL_SECS`).

There are **no fixed credentials on the web route**: no pre-provisioned
`client_id` / `client_secret` exists or is needed. Web clients such as Gemini
register themselves at runtime through Dynamic Client Registration, then use
the `authorization_code` + PKCE flow, with rotating refresh tokens.

To keep those registrations alive across restarts, **dynamically registered
clients, refresh tokens and access tokens are persisted to disk** in the
state file (`SHELL_MCP_STATE_FILE`, default
`~/.local/state/shell-mcp/state.json`, written with mode `0600`). Restarting
the server therefore does **not** break a web connector: the registration
survives and the access token keeps working — which matters, because some
clients (Gemini's web connector) do not silently refresh on a `401` and
would otherwise demand a full re-authorization after every restart. Expired
access tokens are dropped when the state is loaded. Only authorization
codes are memory-only (they live 10 minutes anyway).

The static `SHELL_MCP_TOKEN` is an auxiliary shortcut for CLI clients only;
nothing on the web route assumes it. Unauthenticated `/mcp` requests get a
`401` with a `WWW-Authenticate: Bearer resource_metadata="…"` header, as MCP
OAuth requires.

## systemd (user service)

```ini
# ~/.config/systemd/user/shell-mcp.service
[Unit]
Description=shell-mcp (single-tool MCP server, full shell access)
After=network-online.target

[Service]
ExecStart=%h/.local/bin/shell-mcp
Environment=HOST=127.0.0.1
Environment=PORT=3000
Environment=SHELL_MCP_TOKEN=change-me
Environment=SHELL_MCP_PUBLIC_URL=https://your-tunnel-host.example
Restart=on-failure

[Install]
WantedBy=default.target
```

```sh
cp target/release/shell-mcp ~/.local/bin/
systemctl --user daemon-reload
systemctl --user enable --now shell-mcp
```

Expose `http://127.0.0.1:3000` through your tunnel/reverse proxy at
`SHELL_MCP_PUBLIC_URL` so Gemini on the web can reach it over HTTPS.

## Gemini (web) custom connector setup

1. Start shell-mcp and make it reachable over HTTPS (see above).
2. Open <https://gemini.google.com/customize/connectors> → **+ Custom**.
3. Set the MCP server URL to `https://your-tunnel-host.example/mcp`.
4. Leave **Client ID** and **Client Secret** empty. A fixed Client ID/Secret
   **cannot be used** with this server — there is nothing to fill in. Gemini
   registers itself dynamically (Dynamic Client Registration) on first
   connect, and that registration plus its refresh token are persisted in
   the state file, so the connector keeps working across server restarts.
5. On the authorize page that opens, paste the **owner password**
   (`SHELL_MCP_OWNER_PASSWORD`, or `SHELL_MCP_TOKEN` if the former is unset).
6. After it connects, ordinary chats and Gemini Tasks can call `run_shell`.

> **Long commands (measured):** however long you set the server-side
> `timeoutMs`, Gemini's own client-side HTTP timeout (roughly 2–3 minutes)
> can cut in first with `DEADLINE_EXCEEDED`. Keep one command within
> 60–90 seconds, or hand heavy work to `systemd-run --user` / `nohup ... &`
> and come back to read the log.

## Gemini CLI / Antigravity (agy) setup

Add to `~/.gemini/settings.json` (user scope):

```json
{
  "mcpServers": {
    "shell": {
      "url": "http://127.0.0.1:3000/mcp",
      "type": "http",
      "headers": {
        "Authorization": "Bearer change-me"
      }
    }
  }
}
```

## Smoke test with curl

```sh
export TOKEN=change-me
curl -s http://127.0.0.1:3000/health
curl -s http://127.0.0.1:3000/.well-known/oauth-authorization-server
curl -s -X POST http://127.0.0.1:3000/mcp \
  -H "Authorization: Bearer $TOKEN" -H 'Content-Type: application/json' \
  -d '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"curl","version":"0"}}}'
curl -s -X POST http://127.0.0.1:3000/mcp \
  -H "Authorization: Bearer $TOKEN" -H 'Content-Type: application/json' \
  -d '{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"run_shell","arguments":{"command":"echo hello"}}}'
```

## License

MIT. See [LICENSE](LICENSE).
