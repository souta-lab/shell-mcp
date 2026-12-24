<p align="center">
  <img src="assets/logo.svg" width="120" alt="shell-mcp">
</p>

<h1 align="center">shell-mcp</h1>

<p align="center"><strong>ツールは1個。権限は最大。</strong></p>

<p align="center">
  MCP サーバの皮をかぶった、ただのシェル。<br>
  ツールは <code>run_shell</code> だけ。あとは全部 bash に任せる。
</p>

<p align="center">
  <a href="https://github.com/souta-lab/shell-mcp/blob/main/LICENSE"><img src="https://img.shields.io/github/license/souta-lab/shell-mcp" alt="License: MIT"></a>
  <a href="https://github.com/souta-lab/shell-mcp/releases"><img src="https://img.shields.io/github/v/release/souta-lab/shell-mcp" alt="Release"></a>
</p>

## 何が嬉しいか

- **速い。** ローカルの往復は約2ms（実測 1.6〜1.9ms、`echo` の tools/call）。サーバがやることはほぼ何もないから、ほぼ何も待たない。
- **コンテキストを食わない。** ツール定義は1個、説明は2行。30個のツールのスキーマを毎回読まされるのと、どっちがモデルの頭を本題に使えるかは明らか。
- **終了コードと stderr が、そのまま返る。** 混ぜない、握りつぶさない。失敗したかどうかをモデルが自分で判断できる。
- **3秒で打ち切られない。** `timeoutMs` は自分で決める。上限なし、0 なら無制限。長いビルドも1回の呼び出しで完結する。
- **並列で投げられる。** stateless で、実行にロックがない。実測では `sleep 2` を3本同時に投げて壁時計約2秒で全部返ってきた。
- **プライバシーは自前で完結。** 完全セルフホスト。どこかのリレーサーバを経由しないから、打ったコマンドとその結果が他人のサーバに流れることがない。テレメトリもなし。
- **中身が全部読める。** 単一ツール・単一バイナリ・依存最小。ソースは約1,000行。信用する前に全部読めるサイズにしてある。
- **完全無料。** MIT ライセンス、使用料なし。今使ってる Gemini や Claude の契約の中で、そのまま使える。
- **どこでも一発で起動。** Linux / Windows / macOS 対応。`npx shell-mcp-rust` でそのまま立ち上がる（プリビルドバイナリ同梱）。Windows の既定シェルは `cmd.exe`、PowerShell がよければ `shell: "pwsh"` と指定するだけ。

守りについては変なことは言わない。中身は最初からフル権限で、守備は入口に寄せてある。OAuth 2.1 + PKCE、Bearer トークン、公開はトンネル越し。それがこのツールの「安全」の中身の全部。

## Desktop Commander と実測で比べた

同じマシン（`s0u7a-optiplex3060`）で、環境確認・エラー出力＋終了コード検証（終了コード `42`）・4秒待機コマンドを両方同時に実行した実測。

| 比較項目 | shell-mcp | Desktop Commander |
|----------|-----------|-------------------|
| 出力の構造 | 標準出力・標準エラーを完全分離 | 標準出力と標準エラーが混在 |
| 終了コード | 明示的に返る（`42` が正確に返却） | 返ってこない（成否判定が不確実） |
| 3秒超えの処理 | `timeoutMs` を指定すれば1回で完結（4秒のコマンドも1往復） | 約3秒で打ち切り。再取得の往復が必要 |
| 実行環境指定 | `cwd` と `env` を引数で直接指定できる | 指定不可（毎回 `cd` や変数定義が必要） |
| 軽快さ・トークン効率 | 1回約1〜2ms。ツール定義が極小で迷わない | 1回約20ms。ツール数・説明文が膨大 |
| 特殊機能 | シェル実行に特化（意図的に） | 対話セッション、画像閲覧、PDF/Office 編集 |

## なぜツール1個で、なぜ bash なのか

- **モデルの学習分布をそのまま使える。** 独自仕様のツールを30個並べてスキーマを解釈させるより、モデルが事前学習・強化学習で嫌というほど叩き込まれている bash と既存 CLI（`rg`、`jq`、`tmux`、`systemd-run --user` など）に寄せたほうが、精度も速度も圧倒的に上。
- **合成可能性が桁違い。** 専用ツール群だと「検索 → 読み込み → 加工 → 検証」で何往復もするところを、単一シェルならパイプとワンライナーで1ターンに圧縮できる。常駐プロセスも独自セッション管理を自前実装するより、systemd や tmux に委ねたほうが OS 側の運用と綺麗に噛み合う。
- **ツール側が「余計に賢く振る舞わない」価値。** 3秒で勝手に打ち切ったり、出力を混ぜて終了コードを握りつぶしたりする厚い抽象化は、強いモデルほど足枷になる。16MiB 素通しで標準出力・標準エラー・終了コードをそのまま透過的に返す薄いプリミティブに徹しているからこそ、制御権が100%モデル側に残る。巨大出力を避けるのもツール側の仕事ではなく、呼ぶ側が `head` や `rg` で絞るという責務分離で筋が通っている。

## ⚠️ 最初からフル権限

`run_shell` は、サーバプロセスの OS 権限そのままで任意のシェルコマンドを実行する。

**allowlist なし、sandbox なし、確認ステップなし。** それが売りであり、設計そのもの。

だから前提はこれだけ。

- このエンドポイントにアクセスできる = ホストのシェルを持ってるのと同じ。そう扱うこと。
- TLS とトークン／OAuth の保護なしにインターネットへ直で晒さない。リバースプロキシかトンネル（Cloudflare Tunnel / Tailscale Funnel）越しが前提。
- ツールを呼べる人は、サーバのユーザーアカウントができることを全部できる。読みも書きも削除も。

## `run_shell` の仕様

| 引数 | 必須 | 説明 |
|------|------|------|
| `command` | yes | 実行するコマンド文字列。 |
| `shell` | no | シェルの実行ファイル／パス。既定は Unix なら `$SHELL` か `/bin/bash`、Windows なら `cmd.exe`。POSIX シェルは `<shell> -c <command>` で実行、`pwsh`／`powershell` は `-Command`、`cmd.exe` は `/C`。 |
| `cwd` | no | 作業ディレクトリ。既定はサーバプロセスの作業ディレクトリ。 |
| `env` | no | 環境変数のオブジェクト（文字列→文字列）。継承した環境の上にマージされる。 |
| `timeoutMs` | no | タイムアウト（ミリ秒）。既定は `SHELL_MCP_DEFAULT_TIMEOUT_MS` か 120000。`0` は無制限。上限はない。 |

挙動はこう。

- コマンドは自前のプロセスグループ（`setsid`）で走る。タイムアウトしたらツリーごと kill する（Unix は `killpg` + `SIGKILL`、Windows は `taskkill /T /F`）。
- 標準出力と標準エラーは完全分離で取る。保持は各ストリーム 16MiB まで。それを超えた分は読み捨てて、結果に `truncated` を立てる（出力が多いからといってコマンドは殺さない）。
- 結果はテキスト1枚。標準出力、標準エラー、終了コード（またはシグナル）、実行時間（ms）、`timed_out` / `truncated` フラグが入る。終了コードが非ゼロでも MCP のエラーにはしない。エラーになるのは起動自体に失敗したときだけ。

## 起動

一番速いのは npx。Linux / Windows / macOS のプリビルドバイナリが同梱されてる。

```sh
SHELL_MCP_TOKEN=change-me npx shell-mcp-rust
# http://127.0.0.1:3000/mcp で待ち受け。ヘルスチェックは /health
```

ソースからビルドするならこう。

```sh
cargo build --release
SHELL_MCP_TOKEN=change-me ./target/release/shell-mcp
```

### トンネルも一緒に張る（opt-in）

公開用のトンネルは、環境変数を1個立てるだけでサーバが自分で張る。どちらもベンダの CLI を叩くだけで、CLI が無い／未ログインなら警告を出してローカル提供のまま続行する（起動は失敗しない）。取得できた公開 URL は、`SHELL_MCP_PUBLIC_URL` 未設定なら OAuth の issuer として自動採用される。

```sh
# Tailscale Funnel: 安定した *.ts.net の URL で公開する（要 tailscale ログイン済み）
SHELL_MCP_TOKEN=change-me SHELL_MCP_TAILSCALE_FUNNEL=1 npx shell-mcp-rust

# Cloudflare quick tunnel: アカウント不要（要 cloudflared）
SHELL_MCP_TOKEN=change-me SHELL_MCP_CLOUDFLARE_TUNNEL=1 npx shell-mcp-rust
```

- Tailscale Funnel は `tailscale funnel --bg <port>` を実行し、`tailscale status --json` から自分の `*.ts.net` 名を拾う。URL が再起動しても変わらないから、Web コネクタは登録しっぱなしでいい。止めるときは `tailscale funnel --https=443 off`。
- Cloudflare quick tunnel は `cloudflared tunnel --url http://127.0.0.1:<port>` を子プロセスで起動し、出力から `*.trycloudflare.com` の URL を拾う。**ただし quick tunnel は起動ごとに URL が変わる。** OAuth の issuer も一緒に変わるから、再起動のたびに Web コネクタの再登録が要る。試すだけならこれで十分、常用するなら Tailscale Funnel か named tunnel（アカウント連携、範囲外）を別途張ること。

transport は Streamable HTTP で stateless。アイコンは `/icon.svg` と `/icon-512.png` で配信していて、MCP の initialize 応答の `serverInfo.icons` にも入れてある（コネクタ一覧でロゴが出る）。

## 設定

全部環境変数。

| 環境変数 | 既定値 | 役割 |
|----------|--------|------|
| `HOST` | `127.0.0.1` | HTTP の待ち受けアドレス。 |
| `PORT` | `3000` | HTTP の待ち受けポート。 |
| `SHELL_MCP_TOKEN` | 未設定 | `/mcp` が受け付ける静的 Bearer トークン。**CLI クライアント専用**で、Web（Gemini）側の経路はこれに依存しない。オーナーパスワードのフォールバックにもなる。 |
| `SHELL_MCP_OWNER_PASSWORD` | `SHELL_MCP_TOKEN` にフォールバック | OAuth の認可ページで聞かれるパスワード。 |
| `SHELL_MCP_STATE_FILE` | `~/.local/state/shell-mcp/state.json`（Windows は `%LOCALAPPDATA%\shell-mcp\state.json`） | 動的登録された OAuth クライアントと refresh token と access token の保存先（Unix ではファイル権限 `0600`）。 |
| `SHELL_MCP_TAILSCALE_FUNNEL` | 未設定 | `1` で起動時に `tailscale funnel --bg <port>` を実行し、`*.ts.net` の公開 URL を自動採用する。 |
| `SHELL_MCP_CLOUDFLARE_TUNNEL` | 未設定 | `1` で起動時に Cloudflare quick tunnel（`cloudflared`）を子プロセスで起動し、`*.trycloudflare.com` の URL を自動採用する。URL は起動ごとに変わる。 |
| `SHELL_MCP_ACCESS_TOKEN_TTL_SECS` | `2592000` | アクセストークンの寿命（秒）。既定は30日。 |
| `SHELL_MCP_PUBLIC_URL` | `X-Forwarded-Proto`／`X-Forwarded-Host`／`Host` ヘッダから導出 | OAuth のメタデータとリダイレクトに使う公開ベース URL（issuer）。プロキシ／トンネル越しなら設定しておく。 |
| `SHELL_MCP_DEFAULT_TIMEOUT_MS` | `120000` | `run_shell` の `timeoutMs` の既定値。 |

## 認証

`POST /mcp` には `Authorization: Bearer <token>` が要る。トークンは静的 `SHELL_MCP_TOKEN` か、内蔵の認可サーバが発行した OAuth アクセストークンのどっちか。

- `GET /.well-known/oauth-protected-resource` — Protected Resource Metadata。
- `GET /.well-known/oauth-authorization-server` — Authorization Server Metadata。
- `POST /register` — 動的クライアント登録（DCR、RFC 7591）。
- `GET /authorize` — オーナーパスワードを聞くフォームを表示。`POST /authorize` で検証して、認可コードつきでリダイレクトする（コードは10分・単回・PKCE 紐づけ）。
- `POST /token` — `authorization_code`（PKCE S256／plain）と `refresh_token`（ローテーション）のグラント。アクセストークンの寿命は既定30日（`SHELL_MCP_ACCESS_TOKEN_TTL_SECS`）。

Web 側の経路に**固定クレデンシャルは存在しない**。事前に用意した `client_id` / `client_secret` は無いし、要らない。Gemini みたいな Web クライアントは接続時に DCR で自分を動的登録して、認可コード＋PKCE フローで入り、refresh token はローテーションする。

登録が再起動で飛ばないように、**動的登録されたクライアントと refresh token と access token は state ファイルに永続化**してある（`SHELL_MCP_STATE_FILE`、既定 `~/.local/state/shell-mcp/state.json`、権限 `0600` で書き込み）。だからサーバを再起動しても Web コネクタは切れない。登録もトークンもそのまま残る。access token の寿命は既定で30日（`SHELL_MCP_ACCESS_TOKEN_TTL_SECS` で変更可）で、期限切れは読み込み時に捨てる。Gemini の Web コネクタみたいに、401 を受けても黙って refresh せず再認可に倒れるクライアントがいるから、access token まで永続化しておくのが効く。メモリだけに置くのは認可コードだけ（10分で切れる使い捨て）。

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

> **長いコマンドの注意（実測）**: サーバ側の `timeoutMs` を長くしても、Gemini 側クライアントの HTTP タイムアウト（2〜3分程度）が先に切れて `DEADLINE_EXCEEDED` になることがある。1コマンドは60〜90秒以内に収めるか、重い処理は `systemd-run --user` や `nohup ... &` で逃がしてログを読みに戻る運用が安定する。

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

## 関連リンク

- [shell-mcp の紹介記事](https://s0u7a.net/blog/shell-mcp) — 開発の背景と使い方をまとめた記事
- [s0u7a.net ツール集](https://s0u7a.net/tools) — ブラウザ完結の無料 Web ツール集（作者の他プロジェクト）

## ライセンス

MIT。[LICENSE](LICENSE) を参照。

English version: [README.en.md](README.en.md)
