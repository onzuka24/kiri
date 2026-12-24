# AI のエージェントと使う

kiri を Claude Code などの AI のエージェントと一緒に使うための手引きです。始め方は [README のクイックスタート](../README.md#クイックスタート) にあり、ここにはその先の設定と仕組みを書きます。道具や RPC のメソッド 1 つずつの説明は、kiri の中の `:help`（[doc/ja/ai.md](../doc/ja/ai.md)）にあります。測った効果と限界は [effects.md](effects.md) にあります。

- [共有のセッション](#共有のセッション)
- [Claude Code のプラグイン](#claude-code-のプラグイン)（[手で登録する](#手で登録する)、[Antigravity](#antigravityagy)、[Codex CLI](#codex-cli)、[手元のモデル（Ollama）](#手元のモデルollama)）
- [MCP の道具](#mcp-の道具)
- [エージェントごとのコミット](#エージェントごとのコミット)
- [深い霧（deep fog）](#深い霧deep-fog)（[対等なセッション](#対等なセッション)、[霧の PR](#霧の-pr)）
- [様子を見る](#様子を見る)（[端末](#端末kiri---status)、[ブラウザ（ハブ）](#ブラウザハブ)）
- [見張り](#見張り)
- [RPC](#rpc)
- [AI どうしのチャットルームと人狼](#ai-どうしのチャットルームと人狼)

## 共有のセッション

人が使っている kiri にエージェントをつなぐには、その kiri が Unix ソケットで聞いている必要があります。起動するときに `kiri --listen <ソケット>` とするか、起動した後に `:Listen` を打ちます（パスを省くと、自分だけが入れるディレクトリに作ります）。kirirc に `silent! Listen` と書けば、いつも聞きます。

- 聞いている kiri は、ソケットの場所と作業ディレクトリを `~/.local/state/kiri/sessions/<pid>.json`（`$XDG_STATE_HOME` があればその下）に書き、終わるときに消します
- kiri が起動するもの（`:!`、Ghostty の分割）には、ソケットのフルパスを `KIRI_SOCKET` で渡します
- ブリッジは、`KIRI_SOCKET` があればそのセッションを使い、なければエージェントの作業ディレクトリと同じか、それを含むディレクトリのセッションを選びます（いちばん近いもの、次に新しいもの）。なければ自分専用の `kiri --embed` を起動し、最初の道具の結果に「共有の kiri がなく、人にはこの編集が見えない」と 1 行添えます
- macOS では Unix ソケットのパスは 104 バイトまでです

何人のエージェントがつながっても、守るのは次の 3 つです。

- **編集が消えない**: 書き換える範囲が読んだときと違えば断られ（409）、今の中身が返ります
- **ファイルが壊れない**: 1 回の呼び出しの編集は、全部当たるか 1 つも当たらないかのどちらかです
- **人が戻せる**: エージェントの編集は 1 回の呼び出しが Undo の 1 手順で、人の `u` は誰の変更でも新しいものから戻します。人が挿入モードで打っている途中に届いた編集も、人の分とは別の手順になります

## Claude Code のプラグイン

[plugin/](../plugin/) に、ブリッジ（[plugin/kiri_mcp.py](../plugin/kiri_mcp.py)。MCP の呼び出しを kiri の RPC に変える、Python の標準ライブラリだけのプログラム）、フック、スキル、作業用のエージェントをまとめています。このリポジトリ自体が配布元です。前提は、`kiri` が PATH にあることと `python3` です。

```sh
# いつも読み込む（どのディレクトリで claude を起動しても使える）
claude plugin marketplace add ~/src/kiri      # このリポジトリ（手元のディレクトリ）
claude plugin install kiri@kiri --scope user

# 開発中: 入れずに、ディレクトリをそのまま読む（入れたものより優先される）
claude --plugin-dir ~/src/kiri/plugin
```

手元のディレクトリを配布元にした場合、プラグインはその場所から直に読まれるので、更新は `git pull` だけです（`claude plugin update` は要りません）。新しいものが効くのは次に起動したセッションからで、動いているセッションでは `/reload-plugins` を打ちます。消すときは `claude plugin uninstall kiri@kiri` と `claude plugin marketplace remove kiri` です。道具の名前は `mcp__plugin_kiri_kiri__kiri_read` のようになります。

- **使わないセッションでは何も起こさない**: ブリッジは Claude Code と一緒に起動しますが、kiri につなぐのは最初に道具が呼ばれたときです
- **今の状態を kiri に知らせる（フック）**: 作業中、許可を待っている、返事を待っている、を [plugin/kiri_hook.py](../plugin/kiri_hook.py) が作業ディレクトリの kiri に送ります。kiri は今の状態だけを持ち、人を待っているセッションの数をステータス行に黄色で `!2` のように出します。kiri がなければ何もしません
- **kiri の道具で編集するよう伝える**: 共有の kiri が見つかったときだけ、フックが会話の始めに「Read / Edit / Write ではなく kiri の道具で読み書きする」と短く伝えます。標準の道具は禁じないので、必ず kiri の道具を使わせたいときは、そのプロジェクトの `.claude/settings.json` で禁じます

  ```json
  { "permissions": { "deny": ["Edit", "Write", "NotebookEdit"] } }
  ```

- **スキル**: `kiri`（往復を減らす使い方、断られたときの直し方）、`deep-fog`（霧を立てる → 子のエージェントに分ける → テスト → 晴らして差分を見る → まとめてコミット）、`lookout`（`/kiri:lookout`。見張りのセッションで打てば今の変更を 1 回見て `kiri_report` で知らせ、`keep` で見続ける。ほかのセッションで打てば見張りのサブエージェントが見て、そのセッションに答える）、`lookout-check`（`/kiri:lookout-check`。見張りが見つけたものを今の中身と見比べ、自分の作業のものを直して、直したもの・問題でなかったもの・残したものを答える）、`lookout-notes`（見張りの観点 `.kiri/lookout.md` に足す）、`setup`（`/kiri:setup`。リポジトリごとの `.kiri/git.json`、`.kiri/lookout.md`、`.gitignore` の行を、リポジトリの今のやり方から案にして、人が「よい」と言ってから書く）
- **エージェント**: `kiri:kiri-worker` は kiri の編集の道具（と Grep、Glob）だけを持ち、`kiri_fog`、`kiri_commit`、`kiri_agents` は持ちません。`kiri:kiri-lookout` は読むだけの見張り（下の「[見張り](#見張り)」）です
- 同じ Claude Code の中のサブエージェントは、ブリッジを 1 つ共有します。そのため、エージェントごとのコミットが分かれるのは、エージェントを別の `claude -p` として起動したときだけです。サブエージェントで分けるときは deep fog を使います
- 会話を `.kiri/claude/` に Markdown で書き出せます（kirirc に `silent! set claudelog`。`:help 'claudelog'`）

### 手で登録する

```sh
# 人が見ている kiri に、エージェントをつなぐ（何人でもつなげる）
kiri --listen /tmp/k.sock main.py
claude mcp add kiri -- python3 ~/src/kiri/plugin/kiri_mcp.py --socket /tmp/k.sock

# 画面なしで、エージェント 1 つが自分用の kiri を使う
claude mcp add kiri -- python3 ~/src/kiri/plugin/kiri_mcp.py --embed ~/src/kiri
```

ブリッジに `--tools kiri_read,kiri_replace,…` を付けると、名前を挙げた道具だけを見せます（小さなモデルに絞って渡すときや、deep fog の中で働くエージェントに `kiri_fog` と `kiri_commit` を渡さないとき）。

### Antigravity（`agy`）

同じ [plugin/](../plugin/) が Antigravity CLI のプラグインでもあります（`plugin/.antigravity-plugin/plugin.json`。ブリッジ、フック、スキルは同じものです）。2026-11-27 に `agy` 1.5.18 で確かめました。

```sh
agy plugin install ~/src/kiri/plugin     # 消すときは agy plugin uninstall kiri
```

- 入るのは、ブリッジ（MCP のサーバー `kiri_kiri`）、フック、ルール（`plugin/rules/kiri.md`。kiri の道具で読み書きすることをいつも伝える）、スキルです。エージェント（`kiri-worker`、`kiri-lookout`）は Claude Code の形なので読み飛ばされます
- `~/.gemini/config/plugins/kiri/` に写して入るので、kiri を新しくしたら入れ直します
- Antigravity には「許可を待っている」と「セッションが終わった」のイベントがないので、許可待ちは出ず、`agy` を終えたら kiri が忘れます
- ブリッジは MCP の roots（Antigravity が答えるワークスペース）を作業ディレクトリにします
- MCP の道具は、既定では呼ぶたびに許可を聞かれます（Antigravity の設定で変えられます）

### Codex CLI

Codex CLI にはプラグインの形で入れず、ブリッジとフックを自分の設定に書きます。下の形は 2026-12-03 の Codex の文書に合わせたもので、**Codex CLI の実物ではまだ確かめていません**（#168）。

ブリッジは `~/.codex/config.toml`（信頼したプロジェクトなら `.codex/config.toml`）に書きます。Codex は MCP のサーバーに環境を名前で選んで渡すので、`env_vars` で渡します。

```toml
[mcp_servers.kiri]
command = "python3"
args = ["/path/to/kiri/plugin/kiri_mcp.py"]
env_vars = ["KIRI_SOCKET", "KIRI_CELL", "KIRI_ROLE", "XDG_STATE_HOME"]
```

フックは `~/.codex/hooks.json`（か `.codex/hooks.json`）に書きます。どのイベントも同じコマンドです。

```json
{
  "hooks": {
    "SessionStart": [{"hooks": [{"type": "command", "command": "python3 /path/to/kiri/plugin/kiri_hook.py --agent codex"}]}],
    "UserPromptSubmit": [{"hooks": [{"type": "command", "command": "python3 /path/to/kiri/plugin/kiri_hook.py --agent codex"}]}],
    "PermissionRequest": [{"hooks": [{"type": "command", "command": "python3 /path/to/kiri/plugin/kiri_hook.py --agent codex"}]}],
    "PostToolUse": [{"hooks": [{"type": "command", "command": "python3 /path/to/kiri/plugin/kiri_hook.py --agent codex"}]}],
    "Stop": [{"hooks": [{"type": "command", "command": "python3 /path/to/kiri/plugin/kiri_hook.py --agent codex"}]}],
    "SessionEnd": [{"hooks": [{"type": "command", "command": "python3 /path/to/kiri/plugin/kiri_hook.py --agent codex"}]}]
  }
}
```

- Codex は、書いたフックを人が確かめて信頼するまで走らせません。最初に Codex の中で `/hooks` を開いて信頼します（書き換えたら、もう一度）
- Codex の会話の記録は決まった形ではないとされているので、`'claudelog'` では書き出しません

### 手元のモデル（Ollama）

Ollama は Claude Code の話す形（Anthropic の Messages API）にそのまま答えるので、Claude Code を手元のモデルで動かせます（#74）。kiri の側は何も変わりません。2026-11-27 に Ollama 0.40.18 と `gemma4:12b`（Apple M3 24GB）で確かめました。

```sh
# ~/.zshrc。引数はモデルの名前（省くと gemma4:12b）で、残りは claude に渡す
claude-local() {
  local m=${1:-gemma4:12b}; shift
  ANTHROPIC_BASE_URL=http://localhost:11434 ANTHROPIC_AUTH_TOKEN=ollama ANTHROPIC_API_KEY= \
  ANTHROPIC_MODEL=$m ANTHROPIC_DEFAULT_HAIKU_MODEL=$m ANTHROPIC_DEFAULT_SONNET_MODEL=$m ANTHROPIC_DEFAULT_OPUS_MODEL=$m \
  ENABLE_TOOL_SEARCH=false claude "$@"
}
```

kiri の中からは `:Agent claude-local`、Ghostty に並べるときは `set gridagents=claude,claude-local` です。

- **Ollama の文脈を長くします**。既定の 4096 では Claude Code の指示の頭が切られます。`OLLAMA_CONTEXT_LENGTH=32768 ollama serve` で起動します（`gemma4:12b` で約 12GB 使います）
- **道具の検索を切ります**（`ENABLE_TOOL_SEARCH=false`）。小さいモデルは、道具の検索の後ろに置かれた kiri の道具を見つけられませんでした
- 小さな修正（1 か所の書き間違い、名前の変更）は直せました。同じ行がいくつもある編集では断られた呼び出しをくり返して止まらないことがあり、長い作業は 1 往復に数分かかります。人が見ているときに使い、詰まったら止めます。`qwen3:8b` は道具の呼び方が合わず、小さな修正もできませんでした

## MCP の道具

| 道具 | 内容 |
|---|---|
| `kiri_list_buffers` | 開いているファイルと、それぞれの版 |
| `kiri_read` | ファイルを行番号付きで読む（保存していない変更も見える） |
| `kiri_replace` | ファイルの中に 1 か所だけある文字列を置き換える。`edits` で複数をまとめて送れる |
| `kiri_substitute` | 正規表現に一致した所をすべて置き換える。期待する件数（`count`）と違えば、何も変えずに一致した行を返す |
| `kiri_edit` / `kiri_insert` | 行の範囲を、前に読んだ中身（`expect`）を添えて置き換える / 指定した行の前に行を入れる |
| `kiri_write` | ファイル全体を書く（新しいファイルか、自分しか触っていないファイル）。読んだときの版を渡し、その後に誰も変えていないときだけ通る |
| `kiri_search` | 正規表現で探す |
| `kiri_save` | ディスクに書く。編集の道具に `save: true` を付けると、同じ呼び出しで保存できる |
| `kiri_commit` | **自分が行った変更だけ**を git にコミットする（下の「[エージェントごとのコミット](#エージェントごとのコミット)」） |
| `kiri_agents` / `kiri_wait_changes` | 今つながっているエージェントと最後に触ったファイル / 誰かが変えるまで待つ |
| `kiri_fog` | deep fog を立てる・様子を見る・晴らす（晴らすと差分が返る）。対等なセッションは `join` / `leave` |
| `kiri_help` | kiri のヘルプを引く。既定は英語で、`lang: "ja"` で日本語 |
| `kiri_sketch` | 人が手で描いた図（`:Draw`、`.kiri/sketch/`）の最新を画像で返す |
| `kiri_lookouts` | 見張りが今見つけている問題。エージェントは終わる前やコミットの前に見る |
| `kiri_diagnostics` / `kiri_lsp` | 言語サーバーの問題 / 定義・参照・型など（`--features lsp` で入れた kiri で `'lsp'` がオンのとき） |
| `kiri_report` | 見張りだけ。今見つけている問題の一覧を置き換える |

行番号は、エディタの表示と同じく 1 から数えます。正規表現は Python の書き方です。

エージェントの編集にかかる時間は、エディタの速さではなく、道具を呼ぶ回数でほぼ決まります。そのため、1 回で多くを済ませる道具（`kiri_substitute`、`kiri_replace` の `edits`、`save: true`）を用意しています。実際の Claude Code（Sonnet）で、1440 行のファイルの 20 か所を直す課題は、標準の道具（Read / Edit）で 35 秒・22 往復、kiri の道具で 10 秒・3 往復でした。修正が 1 か所だけの課題では差がありません。測り方と、ほかの比べ方は [effects.md](effects.md) にあります。

## エージェントごとのコミット

複数のエージェントが同じファイルを同時に編集しても、コミットはエージェントごとに分けられます。ブリッジは自分が通した編集を覚えていて、`kiri_commit` は `HEAD` のファイルに自分の編集だけを当てたものをコミットします（kiri 本体は、誰が変えたかを記録しません）。ほかのエージェントがまだコミットしていない変更の上に重ねた編集は単独ではコミットできないので断り、相手がコミットした後なら通ります（`wait_seconds` で待てます）。

共有の kiri で、リポジトリにリモート `origin` があるときは、コミットはチェックアウトしているブランチに積まれて push され、そのブランチの下書きの PR が 1 つ開きます（#141、#145）。

- 既定のブランチにいるときは、先に同じコミットから `kiri/<日時>` を切ってそこへ移ります（ファイルは変わりません）。ほかのブランチにいれば、そのブランチに積みます
- 各エージェントは PR の説明に自分の節を足します（`body`）。`HEAD` とインデックスはコミットと一緒に進むので、`git status` に残るのはまだコミットしていない変更だけです
- PR がマージされたら、`sync`（#133）が既定のブランチに戻ってブランチを消します
- 自分だけの kiri（`--embed`）、リモートのないリポジトリ、ブリッジの `--commit-head` では、今のブランチの `HEAD` にコミットするだけです
- ブランチの名前、push と PR を任せるか、PR の題と下書きにするかは、リポジトリの `.kiri/git.json` で、そのリポジトリの決まりに合わせられます（#201。書き方は `:help kiri_commit`、今の設定は `python3 plugin/kiri_fog_pr.py rules`、まとめて作るのは `/kiri:setup`）。PR の説明は、リポジトリに `.github/pull_request_template.md` があればそれで始めます

## 深い霧（deep fog）

エージェントごとにコミットを分ける代わりに、**作業の順序や途中の状態がエージェントの間で混ざってよい**と決めて動かす方式です。`:set deepfog`（RPC の `fog` の `enter`、MCP の `kiri_fog`）で霧が立ち、その時点の全バッファの中身を覚えます。エージェントは互いの作業途中を気にせずに編集し、全員が終わったら `:set nodeepfog`（`fog` の `clear`）で晴らします。晴れると、霧が立ってから何が変わったかが差分で返り、画面があれば新しいタブページ（`[deep fog]`）に開きます。その後、テストで確かめて 1 つのコミットにします。

- 霧の中でも、上の 3 つ（消えない、壊れない、戻せる）は変わりません。変わるのは見せ方とコミットの単位だけです
- 画面では、エージェントが変えた所を深い霧（`KiriDeepFog`）で描き、ステータス行に `[fog]` を出します。人が打った変更は霧にならず、差分には入ります
- 霧の中では、ブリッジは `kiri_commit` を出さず、呼ばれても断ります
- 画面のない kiri（`--embed`）でも同じに動きます

エージェントごとにコミットする方式と比べて、速さも費用もほとんど変わりませんでした（テストを走らせながら 12 個の不具合を 3 つのエージェントで直す課題、Sonnet で各 3 回）。deep fog の得は速さではなく、エージェントに順序や依存を考えさせずに済むことと、結果を 1 つの差分として見られることです。

### 対等なセッション

別々に起動した Claude Code のセッションが、親なしで 1 つの kiri を編集するときは、各セッションが霧に加わり（`kiri_fog` の `join`）、終わったら抜けます（`leave`）。最初に加わったセッションが霧を立て、最後に抜けたセッションが霧を晴らして差分を受け取り、テストで確かめて 1 つのコミットにします（手順はプラグインの `deep-fog` スキル）。ブリッジに `--fog peer` を付けると、`kiri_fog` は `join` `leave` `status` だけになります。

- ステータス行には加わっている数を出します（`[fog 3]`）
- 自分で晴れるのは `join` で立った霧だけです。`:set deepfog` や `enter` で立てた霧は、最後のセッションが抜けても残ります
- `leave` せずに切れたセッションは霧から外れますが、それが最後でも霧は晴れません（差分を引き受ける人がいないため）。ステータス行は `[fog 0]` になり、人が晴らすか、次に加わったセッションが続きを引き受けます

### 霧の PR

コミットは最後に 1 つにまとまるので、霧が立ったときにブランチと下書きの PR を作っておき、参加者が各自で説明に自分の分を書けます（#123）。[plugin/kiri_fog_pr.py](../plugin/kiri_fog_pr.py)（Python の標準ライブラリと `gh`）が受け持ちます。

```sh
python3 plugin/kiri_fog_pr.py start                    # 今のブランチ（main なら fog/<日時> を切る）の下書きの PR と、説明の下書きのファイルを作る
python3 plugin/kiri_fog_pr.py note                     # 下書きを PR の説明に上げる
python3 plugin/kiri_fog_pr.py finish --diff <差分> -m "…" --title "…"  # 霧の差分を 1 つのコミットにして push し、題を付ける
python3 plugin/kiri_fog_pr.py sync                     # マージの後、作業ツリーの変更を残したまま既定のブランチに戻る
```

- 説明の下書きは作業ツリーの外のファイル（`.git/kiri/pr/`）で、参加者は kiri の道具で自分の節を足します。409 で守られるので誰の分も消えません
- PR は 1 つのタスクのものではなく霧のものです。霧の間にこの kiri で変えたものは、ほかのタスクの変更も入ります
- コミットは晴れたときの差分から作るので、霧の前から作業ツリーにあった変更は入らず、作業ツリーに残ります
- PR は下書きのまま残し、人が見てから ready にします
- `sync` は、マージされたら既定のブランチに戻り、誰も触っていないファイルを新しい中身にし、その後に直したファイルは残して名前を言います。手元に push していないコミットがあるときや、インデックスに何か入っているときは何もしません。プラグインのフックが Claude Code のセッションの始まりに裏で走らせます

## 様子を見る

画面つきの kiri につながっているエージェントの数は、ステータス行に `霧 3` のように出ます（`showagents`、既定でオン）。許可か次の指示を待っているセッションがあれば、その数が `!2` のように横に出ます。誰が何をしたかの履歴は持たず、今の様子だけです。

### 端末（`kiri --status`）

`kiri --status` は、聞いている kiri に読むだけでつなぎ、エージェントごとの名前・今の状態・最後に触ったファイル・黙っている秒数、深い霧とその中で変わったファイル、見張りごとの今の問題を端末に出します（#103）。`q` で終わります。Ghostty にマスを並べたときの管理用のマスはこれです。

```sh
kiri --status                       # このディレクトリで動いているセッション
kiri --status --socket /tmp/k.sock
```

### ブラウザ（ハブ）

ハブ（[hub/](../hub/README.md)。Elixir / Phoenix の別のプログラム）が、聞いている kiri につないで、作業の様子をブラウザに出します。Erlang と Elixir（版は `mise.toml`）が要り、初めて使う前に `cd hub && mix setup`（Node.js も要ります）を打ちます。

- kiri の中からは `:Hub` で起動します。ハブを裏で起動してブラウザで開き、kiri が終わるとハブも終わります
- ターミナルで kiri を立てずに始めるときは `kiri-hub ~/work/proj`（そのディレクトリの kiri と机を開く）か、引数なしの `kiri-hub`（このマシンの kiri の一覧 `/all`）です。止めるのは Ctrl-C か `kiri-hub --stop` です
- プロジェクトごとの kiri（Ghostty）と Chrome の窓は、`kiri-hub pair` に macOS の「ショートカット」でキーを付けると、1 つのキーで行き来できます。`kiri-hub pair --all` は、すべての kiri のページ（`/all`）を前に出します。`/all` が前のときの `kiri-hub pair` は、タスクマネージャーの今のステップのプロジェクトの kiri へ飛びます（[hub/README.md](../hub/README.md) の「kiri と Chrome の窓を 1 つのキーで行き来する」）
- **今の様子**（`/`）: 人を待っているもの、深い霧、つながっているエージェント、見張りの報告、保存してから変わったファイルとその差分
- **パネルの机**（`/desk`）: Ghostty のマスと同じ 7 枚（AI 4 つ、編集、管理用のマス、見張り）を、動かせるパネルとして 1 つのページに並べます。AI のパネルは本物の端末で、ページを閉じても動き続けます
- **編集**（`/edit`）: Vim を使わない人も、CodeMirror の編集画面で同じバッファに手を入れられます。`Cmd-S` は保存、`Cmd-Z` は kiri の取り消しです。エージェントの編集と同時に打っても、どちらの変更も消えません
- **文書**（`/doc`）と **霧の地図**（`/fog`）: Markdown と Mermaid の図を描き、セッション全体を霧の地図にします
- ページは `127.0.0.1` だけで待ち、起動のたびに作る鍵が URL に入っていないと答えません。ほかのマシンの人には、その人だけの鍵を渡して `ssh -L` で見てもらいます

詳しくは [hub/README.md](../hub/README.md) にあります。

## 見張り

見張りは、聞いている kiri に住みつき、**自分では書かずに**、見つけた問題を `report` で知らせるプログラムです（#102、#188）。kiri は `lookout` の役割の書き込みを断ります。知らせた問題は `kiri --status` とブラウザに出て、エージェントは `kiri_lookouts` で読みます（作業の途中には割り込みません）。

- **話しかけられる見張り**: `KIRI_ROLE=lookout claude --agent kiri:kiri-lookout` で、Claude Code を読むだけの見張りとして起動します。プラグインがあればどのプロジェクトでも動き、頼まれるまでは何もしません。Ghostty のマスとハブの机の見張りは、これを起動します
- **スクリプトの見張り**（[tools/kiri_lookout.py](../tools/kiri_lookout.py)）:

  ```sh
  python3 tools/kiri_lookout.py check     # 静かになったら、保存していない中身まで含めてビルドする（--cmd で変えられる）
  python3 tools/kiri_lookout.py review    # check が通ったら、ビルドで分からない食い違いを Claude Code に探させる
  python3 tools/kiri_lookout.py watch     # 止まったエージェント、残された霧、同じファイルのエージェント
  ```

  `check` は見張り専用の git worktree に作業ツリーと保存していないバッファを重ねてビルドするので、作業ツリーにも人の `target/` にも触りません。`review` は 1 回 1 ドル、合わせて 5 ドルまで（`--max-usd`、`--budget`）です。詳しくは `:help` の「見張り」
- **プロジェクトごとの観点**: `.kiri/lookout.md` に、ほかに見てほしいものや見なくてよいものを書くと、見張りはそれを先に読みます。kiri のリポジトリでは [.kiri/lookout.md](../.kiri/lookout.md)、サンプルは [plugin/skills/lookout-notes/example.ja.md](../plugin/skills/lookout-notes/example.ja.md) です。エージェントに「見張りに〜も見てもらって」と頼めば、`lookout-notes` スキルが足します。`.kiri/` を git で無視しているなら、`/.kiri/*` と `!/.kiri/lookout.md` にすると共有できます

## RPC

エディタ本体は端末に依存しない作りで、`kiri --embed`（標準入出力）と `kiri --listen`（Unix ソケット）で JSON-lines の RPC を受け付けます。1 行に 1 つの JSON を送ると、1 行の JSON が返ります。位置は 0 始まりの `{line, col}` で、`col` は Unicode のスカラー値の数です。

```sh
$ printf '%s\n' '{"id":1,"method":"get_lines","params":{"start":0,"end":2}}' | kiri --embed file.py
{"id":1,"result":{"lines":["def add(a, b):","    return a + b"],"start":0,"version":2}}
```

| メソッド | 内容 |
|---|---|
| `state` | モード、ファイル、カーソル、`version`、変更の有無、Undo の状態、バッファとウィンドウの一覧 |
| `get_lines` / `get_text` | 行の配列 / 全文（どちらも `version` 付き） |
| `set_lines` / `edit` / `insert` / `edits` | 行や文字の範囲を置き換える。`edits` は複数をまとめて、全部か 0 で当てる |
| `undo` / `redo` | そのバッファの Undo を 1 手順戻す / やり直す（誰の変更でも新しいものから） |
| `keys` / `ex` | Vim の表記でキーを送る（kirirc のマッピングは通さない）/ Ex コマンドを実行する |
| `search` / `open` / `save` / `set_cursor` / `quit` / `registers` | 名前のとおり |
| `fog` | deep fog を立てる・晴らす・加わる・抜ける |
| `hello` / `agents` / `report` | 名乗る（役割は `agent` `viewer` `lookout` `resident`）/ 接続の一覧 / 見張りの報告 |
| `help` / `toggles` / `toggle` | ヘルプ / `:Toggles` の一覧と切り替え |
| `subscribe` | 以後、変更のたびに `changed`、接続が変わると `agents_changed`、切り替えが変わると `toggled` が届く（`--listen` のときだけ） |

- 読み書きのメソッドは `path` でファイルを指定できます。まだ開いていないファイルは、人が見ている画面を切り替えずに裏で開きます
- `expect` に前に読んだ中身を渡すと、書き換える範囲がそれと違うときだけ 409 になり、`error.data` に今の中身が入ります。`if_version` はバッファ全体で確かめます
- 範囲外の位置は 400 です。黙って丸めることはしません

引数と答えの形は `:help rpc-state` などの各項目にあります。[tools/agents_demo.py](../tools/agents_demo.py) は、人が打っている同じバッファに 2 つのエージェントがソケットから書き込み、409 とやり直しが起きる流れを再現します。

## AI どうしのチャットルームと人狼

遊びとデモです。kiri 本体には何も足していません。

[tools/kiri_chat.py](../tools/kiri_chat.py) は、kiri のバッファ 1 つ（`.kiri/chat/<部屋>.md`）を部屋にして、AI の参加者と人が話します（#163）。参加者は別々のプロセスで、司会はいません。ほかの人が話すたびに `claude -p`（道具なし、既定は haiku）に話すか見送るかを聞き、人が打つのにかかる時間だけ待ってから書きます。人は同じバッファに段落を打てば話に加わり、打っている途中の段落の上に AI の発言が入ります。

```sh
python3 tools/kiri_chat.py room 雑談 --cast tools/chat/cast.md --topic "タブか空白か"   # 配役の 3 人が入る
python3 tools/kiri_chat.py join 雑談 --name ミオ --persona "聞き上手"                   # 1 人ずつ入れる
```

止まるのは、`--budget`（1 人あたりのドル、既定は 0.5）、`--max-messages`、`/close` だけの段落、kiri が終わったときです。配役の例は [tools/chat/](../tools/chat/) にあります。

[tools/kiri_wolf.py](../tools/kiri_wolf.py) は、同じ仕組みの上で AI どうしが人狼をするゲームです（#164）。ゲームマスターはこのプログラムで、LLM ではありません。各プレイヤーの `claude -p` に渡すのは、本人の役職、昼の部屋、本人が知ってよいことだけです。人も 1 人のプレイヤーとして加われ、投票は昼の部屋に `/vote 名前`、夜の行動は自分の部屋に `/kill 名前` や `/see 名前` と書きます。ゲーム全体で `--budget`（ドル、既定は 3）を使い切ると止まります。

```sh
python3 tools/kiri_wolf.py 村 --cast tools/chat/wolf.md                 # AI の 5 人で
python3 tools/kiri_wolf.py 村 --cast tools/chat/wolf.md --human ヒト    # 人も 1 人のプレイヤーとして
```

ブラウザでは、ハブの `/chat` と `/game?name=<ゲーム>` で、吹き出しと「入力中」の表示で見られます。
