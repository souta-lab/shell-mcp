# shell-mcp

> English version: [README.en.md](README.en.md)

Rust で書いた、わざと最小にした MCP（Model Context Protocol）サーバ。

ツールは **`run_shell` 1個だけ**。transport は Streamable HTTP。
[Web 版 Gemini](https://gemini.google.com) のカスタムコネクタからも使えるし（OAuth 2.1 + 動的クライアント登録つき）、Gemini CLI や Antigravity（`agy`）、Claude みたいな CLI クライアントからも静的 Bearer トークンで叩ける。

Desktop Commander の代替として作ったやつ。

## ⚠️ 最初からフル権限

`run_shell` は、サーバプロセスの OS 権限そのままで任意のシェルコマンドを実行する。

**allowlist なし、sandbox なし、確認ステップなし。** それがこのプロジェクトの設計そのもの。

だから前提はこれだけ。

- このエンドポイントにアクセスできる = ホストのシェルを持ってるのと同じ。そう扱うこと。
- TLS とトークン／OAuth の保護なしにインターネットへ直で晒さない。リバースプロキシかトンネル（Cloudflare Tunnel / Tailscale Funnel）越しがおすすめ。
- ツールを呼べる人は、サーバのユーザーアカウントができることを全部できる。読みも書きも削除も。

## ツールは `run_shell` 1個だけ

| 引数 | 必須 | 説明 |
|------|------|------|
| `command` | yes | 実行するコマンド文字列。 |
| `shell` | no | シェルの実行ファイル／パス。既定は `$SHELL` か `/bin/bash`。POSIX シェルは `<shell> -c <command>` で実行、`pwsh`／`powershell` は `-Command`、`cmd.exe` は `/C`。 |
| `cwd` | no | 作業ディレクトリ。既定はサーバプロセスの作業ディレクトリ。 |
| `env` | no | 環境変数のオブジェクト（文字列→文字列）。継承した環境の上にマージされる。 |
| `timeoutMs` | no | タイムアウト（ミリ秒）。既定は `SHELL_MCP_DEFAULT_TIMEOUT_MS` か 120000。`0` は無制限。上限はない。 |

挙動はこう。

- コマンドは自前のプロセスグループ（`setsid`）で走る。タイムアウトしたらツリーごと kill する（`killpg` + `SIGKILL`）。
- 標準出力と標準エラーは完全分離で取る。保持は各ストリーム 16MiB まで。それを超えた分は読み捨てて、結果に `truncated` を立てる（出力が多いからといってコマンドは殺さない）。
- 結果はテキスト1枚。標準出力、標準エラー、終了コード（またはシグナル）、実行時間（ms）、`timed_out` / `truncated` フラグが入る。終了コードが非ゼロでも MCP のエラーにはしない。エラーになるのは起動自体に失敗したときだけ。

## なぜツール1個で、なぜ bash なのか

- **モデルの学習分布をそのまま使える。** 独自仕様のツールを30個並べてスキーマを解釈させるより、モデルが事前学習・強化学習で嫌というほど叩き込まれている bash と既存 CLI（`rg`、`jq`、`tmux`、`systemd-run --user` など）に寄せたほうが、精度も速度も圧倒的に上。
- **合成可能性が桁違い。** 専用ツール群だと「検索 → 読み込み → 加工 → 検証」で何往復もするところを、単一シェルならパイプとワンライナーで1ターンに圧縮できる。常駐プロセスも独自セッション管理を自前実装するより、systemd や tmux に委ねたほうが OS 側の運用と綺麗に噛み合う。
- **ツール側が余計に賢く振る舞わない。** 3秒で勝手に打ち切ったり、出力を混ぜて終了コードを握りつぶしたりする厚い抽象化は、強いモデルほど足枷になる。16MiB 素通しで標準出力・標準エラー・終了コードをそのまま透過的に返す薄いプリミティブに徹しているからこそ、制御権が100%モデル側に残る。巨大出力を避けるのもツール側の仕事ではなく、呼ぶ側が `head` や `rg` で絞るという責務分離で筋が通っている。

## Desktop Commander との実測比較

同じマシン（`s0u7a-optiplex3060`）上で、環境確認・エラー出力＋終了コード検証（終了コード `42`）・4秒待機コマンドを両方同時に実行して比べた実測。

| 比較項目 | shell-mcp | Desktop Commander |
|----------|-----------|-------------------|
| 出力の構造 | 標準出力・標準エラーを完全分離 | 標準出力と標準エラーが混在 |
| 終了コード | 明示的に返る（`42` が正確に返却） | 返ってこない（成否判定が不確実） |
| 3秒超えの処理 | `timeoutMs` を指定すれば1回で完結（4秒のコマンドも1往復） | 約3秒で打ち切り。再取得の往復が必要 |
| 実行環境指定 | `cwd` と `env` を引数で直接指定できる | 指定不可（毎回 `cd` や変数定義が必要） |
| 軽快さ・トークン効率 | 1回約1〜2ms。ツール定義が極小で迷わない | 1回約20ms。ツール数・説明文が膨大 |
| 特殊機能 | シェル実行に特化（意図的に） | 対話セッション、画像閲覧、PDF/Office 編集 |

## 起動

```sh
cargo build --release
SHELL_MCP_TOKEN=change-me ./target/release/shell-mcp
# http://127.0.0.1:3000/mcp で待ち受け。ヘルスチェックは /health
```

## 設定

全部環境変数。

| 環境変数 | 既定値 | 役割 |
|----------|--------|------|
| `HOST` | `127.0.0.1` | HTTP の待ち受けアドレス。 |
| `PORT` | `3000` | HTTP の待ち受けポート。 |
| `SHELL_MCP_TOKEN` | 未設定 | `/mcp` が受け付ける静的 Bearer トークン。**CLI クライアント専用**で、Web（Gemini）側の経路はこれに依存しない。オーナーパスワードのフォールバックにもなる。 |
| `SHELL_MCP_OWNER_PASSWORD` | `SHELL_MCP_TOKEN` にフォールバック | OAuth の認可ページで聞かれるパスワード。 |
| `SHELL_MCP_STATE_FILE` | `~/.local/state/shell-mcp/state.json` | 動的登録された OAuth クライアントと refresh token の保存先（ファイル権限 `0600`）。 |
| `SHELL_MCP_PUBLIC_URL` | `X-Forwarded-Proto`／`X-Forwarded-Host`／`Host` ヘッダから導出 | OAuth のメタデータとリダイレクトに使う公開ベース URL（issuer）。プロキシ／トンネル越しなら設定しておく。 |
| `SHELL_MCP_DEFAULT_TIMEOUT_MS` | `120000` | `run_shell` の `timeoutMs` の既定値。 |

## 認証

`POST /mcp` には `Authorization: Bearer <token>` が要る。トークンは静的 `SHELL_MCP_TOKEN` か、内蔵の認可サーバが発行した OAuth アクセストークンのどっちか。

- `GET /.well-known/oauth-protected-resource` — Protected Resource Metadata。
- `GET /.well-known/oauth-authorization-server` — Authorization Server Metadata。
- `POST /register` — 動的クライアント登録（DCR、RFC 7591）。
- `GET /authorize` — オーナーパスワードを聞くフォームを表示。`POST /authorize` で検証して、認可コードつきでリダイレクトする（コードは10分・単回・PKCE 紐づけ）。
- `POST /token` — `authorization_code`（PKCE S256／plain）と `refresh_token`（ローテーション）のグラント。アクセストークンの寿命は1時間。

Web 側の経路に**固定クレデンシャルは存在しない**。事前に用意した `client_id` / `client_secret` は無いし、要らない。Gemini みたいな Web クライアントは接続時に DCR で自分を動的登録して、認可コード＋PKCE フローで入り、refresh token はローテーションする。

登録が再起動で飛ばないように、**動的登録されたクライアントと refresh token は state ファイルに永続化**してある（`SHELL_MCP_STATE_FILE`、既定 `~/.local/state/shell-mcp/state.json`、権限 `0600` で書き込み）。だからサーバを再起動しても Web コネクタは切れない。登録は残るし、クライアントは refresh token で新しいアクセストークンを黙って取り直す。メモリだけに置くのは認可コードとアクセストークンだけ（コードは10分、アクセストークンは1時間で切れて、切れたら refresh 側で新しいペアが出る）。

静的 `SHELL_MCP_TOKEN` は CLI クライアント専用の補助。Web 側はこれを前提にしていない。未認証の `/mcp` は、MCP の OAuth 仕様どおり `401` + `WWW-Authenticate: Bearer resource_metadata="…"` ヘッダで返す。

## systemd（ユーザーサービス）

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

`http://127.0.0.1:3000` を、トンネル／リバースプロキシ越しに `SHELL_MCP_PUBLIC_URL` で公開すれば、Web 版 Gemini から HTTPS で届くようになる。

## Web 版 Gemini のカスタムコネクタ登録

1. shell-mcp を起動して、HTTPS で届くところに置く（上の systemd + トンネル）。
2. <https://gemini.google.com/customize/connectors> を開いて **+ Custom**。
3. MCP サーバの URL に `https://your-tunnel-host.example/mcp` を入れる。
4. **Client ID と Client Secret は空のまま。** このサーバでは固定の Client ID／Secret は**使えない**し、入れるもの自体がない。Gemini は初回接続時に DCR で自分を動的登録する。その登録と refresh token は state ファイルに永続化されるから、サーバを再起動してもコネクタは動き続ける。
5. 開いた認可ページで、**オーナーパスワード**（`SHELL_MCP_OWNER_PASSWORD`。未設定なら `SHELL_MCP_TOKEN`）を貼る。
6. 繋がったら、通常のチャットと Gemini Tasks から `run_shell` が呼べる。

## Gemini CLI / Antigravity（agy）の設定

`~/.gemini/settings.json`（user スコープ）に足す。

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

## curl でスモークテスト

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

## ライセンス

MIT。[LICENSE](LICENSE) を参照。
