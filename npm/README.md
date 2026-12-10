# shell-mcp-rust

**One tool. Maximum permissions.**

An MCP server with exactly one tool, `run_shell`, running with the full OS
permissions of the server process. No allowlist, no sandbox, no confirmation
step. Everything else is delegated to the shell you already have — bash,
`rg`, `jq`, `tmux`, `systemd-run`.

- ~2 ms local round trip (measured 1.6–1.9 ms)
- Tool definition is one tool, two lines of description — it does not eat
  your context
- stdout and stderr separated, exit code returned as-is, no 3-second cutoff
  (`timeoutMs` is yours to set; 0 = unlimited)
- Fully self-hosted: no third-party relay ever sees your commands or their
  output. No telemetry.
- OAuth 2.1 + PKCE + Dynamic Client Registration built in, so web clients
  like Gemini can connect as a custom connector
- Linux / Windows / macOS (prebuilt binaries bundled; on Windows the default
  shell is `cmd.exe`, pass `shell: "pwsh"` for PowerShell)
- MIT, free forever

## Run

```sh
SHELL_MCP_TOKEN=change-me npx shell-mcp-rust
# listening on http://127.0.0.1:3000/mcp, health check at /health
```

Expose it over HTTPS with a tunnel (Cloudflare Tunnel / Tailscale Funnel)
and add it as a custom connector in Gemini web — leave Client ID/Secret
empty; the client registers itself via DCR and you approve with the owner
password.

Built-in tunnel helpers (opt-in, shell out to the vendor CLI):

```sh
# Tailscale Funnel (stable *.ts.net URL, adopted as the OAuth issuer)
SHELL_MCP_TOKEN=change-me SHELL_MCP_TAILSCALE_FUNNEL=1 npx shell-mcp-rust

# Cloudflare quick tunnel (no account; URL changes every restart,
# so web connectors must be re-registered each time)
SHELL_MCP_TOKEN=change-me SHELL_MCP_CLOUDFLARE_TUNNEL=1 npx shell-mcp-rust
```

## Configuration

All environment variables:

| Variable | Default | Purpose |
|----------|---------|---------|
| `HOST` / `PORT` | `127.0.0.1` / `3000` | HTTP listen address/port |
| `SHELL_MCP_TOKEN` | unset | Static Bearer token for CLI clients; fallback owner password |
| `SHELL_MCP_OWNER_PASSWORD` | falls back to `SHELL_MCP_TOKEN` | Password asked on the OAuth authorize page |
| `SHELL_MCP_PUBLIC_URL` | derived from forwarded headers / tunnel URL | Public base URL (OAuth issuer) |
| `SHELL_MCP_TAILSCALE_FUNNEL` | unset | `1` = run `tailscale funnel --bg <port>` at startup |
| `SHELL_MCP_CLOUDFLARE_TUNNEL` | unset | `1` = run a Cloudflare quick tunnel at startup |
| `SHELL_MCP_STATE_FILE` | `~/.local/state/shell-mcp/state.json` (`%LOCALAPPDATA%\shell-mcp\state.json` on Windows) | Persisted OAuth clients/tokens |
| `SHELL_MCP_ACCESS_TOKEN_TTL_SECS` | `2592000` (30 days) | Access token lifetime |
| `SHELL_MCP_DEFAULT_TIMEOUT_MS` | `120000` | Default `timeoutMs` for `run_shell` |

## ⚠️ Maximum permissions, by design

Access to this endpoint is equivalent to shell access to the host. Never
expose it to the internet without TLS plus token/OAuth protection (a tunnel
or reverse proxy). Anyone who can call the tool can do everything the
server's user account can do.

Source, design rationale and measured comparisons:
<https://github.com/souta-lab/shell-mcp>

MIT.
