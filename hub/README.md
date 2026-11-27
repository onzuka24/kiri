# kiri のハブ

kiri の外側で動くプログラムを 1 つにまとめる、Elixir / Phoenix のプログラムです（[#7](https://github.com/onzuka24/kiri/issues/7)）。kiri への接続を 1 本にまとめて、変更や霧の様子をブラウザやほかのツールに配り、lint や検査のようなプログラムを子プロセスとして持つ予定です。ハブがなくても、kiri は今のとおりに使えます。

今あるのは、kiri への接続とほかのツールへ配る口（[#148](https://github.com/onzuka24/kiri/issues/148)）、ブラウザの窓（[#149](https://github.com/onzuka24/kiri/issues/149)）、それにブラウザからの編集（[#158](https://github.com/onzuka24/kiri/issues/158)、[#159](https://github.com/onzuka24/kiri/issues/159)）です。

## 動かす

Erlang と Elixir の版は、リポジトリ直下の `mise.toml` に書いてあります。mise を使っていれば、リポジトリの中で `mise install` を打つと同じ版が入ります。

```sh
cd hub
mix setup               # 依存を取ってきて、編集の部品（priv/static/editor.js）を作る
mix phx.server          # http://127.0.0.1:4000（KIRI_HUB_PORT で変えられる）
```

`mix setup` は `mix deps.get` の後に、`assets/` で `npm ci` と `npm run build` を走らせます（Node.js の版も `mise.toml` にあります）。編集を使わないなら `mix deps.get` だけでよく、窓はそのまま動きます。`assets/node_modules` があれば、`mix phx.server` の間は `assets/` を直すたびに作り直します。

ハブは、このディレクトリ（`KIRI_HUB_DIR` があればそこ）か、その上で動いている `kiri --listen`（または `:Listen`）のセッションにつなぎます。kiri の中から起動したとき（`KIRI_SOCKET` があるとき）は、その kiri につなぎます。その kiri が終わると、同じ所で次の kiri が動くまで 1 秒ごとに探します。

kiri には `viewer` として 1 本だけつなぐので、エージェントの数には入りません。名前は `kiri hub` です。

## ブラウザの窓

起動すると、窓の URL を 1 行出します（`kiri hub: the window is at http://127.0.0.1:4000/?t=…`）。`t=` は起動のたびに作る token で、これがない URL には答えません。ページの中身はファイルの中身そのものなので、ほかの人やほかのサイトから読めないようにしています（`127.0.0.1` と `localhost` の Host だけに答え、ページのスクリプトは nonce の付いたものと mermaid.js だけ、URL をほかのサイトに渡さない）。

窓に出るもの:

- 霧の地図: 開いているファイルごとに行の形を縦に並べ、変わった行を明るく塗って 30 秒で薄れさせます。誰が変えたかは出しません
- 最後に保存してからの差分（`:Gaslight` と同じもの）。差分の行を押すと、そのファイルのその行で編集のページが開きます（[#160](https://github.com/onzuka24/kiri/issues/160)。消した行は、それがあった所）。深い霧で変わったファイルと、エージェントがいるファイルも、押すと編集のページで開きます
- 深い霧（立っているか、変わったファイル）、つながっているエージェントと Claude Code の状態（人を待っているものは黄色）、ゴーストの報告
- Markdown の ```mermaid のブロックと `.mmd` のファイルの図。mermaid.js は図があるときだけ CDN の決まった版から読みます。ネットにつながらないときは `KIRI_HUB_MERMAID` に手元の `mermaid.min.js` を渡します

窓をいくつ開いても、kiri への接続は 1 本で、ファイルを読み直して差分を作るのも 1 回です。窓が 1 つもなくなって 30 秒たつと、ファイルを読み直すのをやめます。

## ブラウザから編集する

窓の上の `edit`、またはファイルの名前から、編集のページ（`/edit`）を開きます。ファイルを選ばずに開くと、kiri で開いているバッファと `git ls-files` の一覧が出て、絞り込めます。編集できるのは kiri の作業ディレクトリの下のファイルだけです。

- 編集の部品は CodeMirror 6 です。打った文字は、手を止めて 0.5 秒たつと 1 回の `edits` として kiri に送られ、kiri の Undo の 1 手順になります
- ハブは、編集しているファイルごとに正の写し（`KiriHub.Doc`）を持ち、kiri の変更（エージェント、端末の人）とブラウザの編集を 1 本の更新の列にまとめます（`@codemirror/collab` の約束）。ブラウザの編集は `if_version` を付けて送るので、その間に kiri が変わっていれば断られ、kiri の変更を先に取り込んでから、ブラウザが打った分をその上に積み直して送り直します。どちらの変更も消えません
- `Cmd-S` は kiri の `save`、`Cmd-Z` / `Shift-Cmd-Z`（`Cmd-Y`）は kiri の `undo` / `redo` です。端末の `u` と同じく、誰の変更でも新しいものから戻ります。まだ送っていない文字は、先に送ってから実行します
- ページごとに kiri への接続を 1 本開き、`resident`（住人。エージェントの数に入らない）として名乗ります。名前は右上の欄で変えられ（ブラウザに覚え、ページを読み直します）、なければ `browser` です。ページを閉じると接続も閉じます
- その接続から kiri に送るのは、`edits`（いつも `if_version` 付き）、`save`、`undo`、`redo` だけです。`keys` や `ex` を送る口はありません。書けるのは、書ける鍵で開いたページだけです（起動時に出すこのマシンの人の鍵と、`write` で渡した鍵。下の「ほかのマシンから見る」、[#161](https://github.com/onzuka24/kiri/issues/161)）
- ほかの人の変更（エージェント、端末の人、ほかのページ）が入った行は、窓の霧の地図と同じく明るく塗られ、30 秒で薄れます。上の `here:` に、このファイルを最後に触ったエージェントとほかの人が、状態（作業中、許可待ちなど）と一緒に出ます（#160）
- 深い霧の中では、ページの上にそう出ます。ブラウザの編集も RPC の編集なので、霧の印が付き、晴らした差分に入ります
- **霧のスイッチ**: ページの上の `kiri:` のボタンで、kiri の deep fog、`:Fog`、`:FogOfWar` をクリックで切り替えます（`:Toggles` と同じで、全員に効きます。`:Fog` と `:FogOfWar` は kiri の端末の画面の霧です）。書ける鍵のページだけが押せます。Claude Code のセッションが作業中に deep fog を晴らすときは、もう一度押して確かめます
- **ページの霧**: 編集の上の `this page:` のボタンは、このページだけの霧です（kiri には何も送らず、ブラウザに覚えます）。`fog` はカーソルから 5 行より遠い行、`fog of war` はこのページでまだ見ていない行（ほかの人が変えた行は、見ていないことに戻ります）を薄くします。`fog marks` は、deep fog の中で霧が立ってから変わった行に印を付けます（ハブが kiri の霧の差分から行を読みます）

## チャットの部屋

`tools/kiri_chat.py`（[#163](https://github.com/onzuka24/kiri/issues/163)）の AI どうしのチャットルームを、チャットのアプリのように見せるページです（`/chat`、[#165](https://github.com/onzuka24/kiri/issues/165)）。部屋は kiri のバッファのままで、ページは読み直して描くだけです。

- `/chat` は、kiri の作業ディレクトリの `.kiri/chat/*.md` を、最後に変わった順に並べます。部屋を選ぶと `/chat?room=<部屋>` で開きます
- 発言は吹き出しで、名前ごとに色が決まります（どのページでも同じ色）。お題は上に、`/close` は線で出ます。部屋が変わるたびに（kiri の版が動いたら）読み直します
- 上に部屋にいる参加者（最後に部屋を触ったエージェントと人）が並び、打っている参加者（名前が `アキ（入力中）` のもの）には `…` が付き、下に「アキ is typing…」と出ます
- 書ける鍵のページは、下の欄から部屋に話しかけられます。発言は鍵の名前（このマシンの人は、編集のページと同じ右上の名前）で `### 名前 時刻` として部屋に入り、保存されるので、参加者はほかの発言と同じように返事をします。`/close` だけを送ると部屋を閉じます。kiri で人が部屋の最後の段落を打っている途中なら、参加者の発言と同じくその上に入ります

## ほかのツールからつなぐ

ハブは `$TMPDIR/kiri/hub.sock`（`KIRI_HUB_SOCKET` で変えられる）で、kiri と同じ 1 行 1 つの JSON を受けます。Python の標準ライブラリだけで書けます。ツールが何個つないでも、kiri への接続は 1 本で、霧の差分を聞くのは 2 秒に 1 回までです。

- `subscribe`: 今の様子（`state` `agents` `fog`）を答え、その後に知らせを送ります。`changed`（kiri の状態）、`saved`（`path`。kiri は保存を知らせないので、ハブが見つけます）、`fog`、`agents_changed`、`toggled`、`gone`（kiri が終わった）。どの知らせにも `socket` が付きます
- `sessions`: ハブが追っているセッション
- 読むだけの要求（`state` `get_lines` `get_text` `search` `registers` `help` `agents` `toggles`、フラグのない `fog`、言語サーバーの `lsp_*`）は kiri に渡して答えを返します。それ以外（`ex` `keys` や編集）は 403 で断ります。kiri のソケットに届けば、`:!` で何でも走らせられるためです

```python
import json, os, socket
s = socket.socket(socket.AF_UNIX)
s.connect(os.path.join(os.environ.get("TMPDIR", "/tmp"), "kiri", "hub.sock"))
f = s.makefile("rw")
f.write(json.dumps({"id": 1, "method": "subscribe"}) + "\n"); f.flush()
for line in f:
    print(json.loads(line))
```

## テスト

```sh
cargo build --release   # リポジトリ直下で。テストが本物の kiri を起動する
cd hub
mix test
```

テストは `target/release/kiri`（`KIRI_BIN` で変えられる）を、Python の `pty.spawn` で作った端末の中で起動します。kiri がなければ、そのテストを飛ばします（CI では失敗にします）。窓のテストは LiveView のテストで、ページの HTML までを確かめます。キャンバスの絵と図は、ブラウザで見て確かめます。

## ほかのマシンから見る

ハブは `127.0.0.1` だけで待ちます（[#154](https://github.com/onzuka24/kiri/issues/154)）。ほかのマシンの人には、その人だけの鍵を渡し、`ssh -L` でこのマシンのハブにつないでもらいます（Tailscale の中なら、Tailscale の名前に ssh します）。ハブに TLS や外向きの口はありません。

鍵は、このマシンで開いた窓のページの上の「keys for other machines」で作れます。

- 名前と、書けるか（may write）を選んで「make a key」を押すと、その人に渡す URL が一度だけ出ます（copy で写せます）。
- 鍵を持っている人の一覧（鍵そのものは出しません）が出て、「take back」で取り消せます。
- この欄は、起動したときに出す URL（このマシンの人の鍵）で開いたページにだけ出ます。

ツールの口からも作れます。

```sh
# このマシンで: 鍵を作る（ツールの口は、このマシンのユーザーしか入れない）
printf '{"id":1,"method":"invite","params":{"name":"hana"}}\n' | nc -U "$TMPDIR/kiri/hub.sock"
# → {"id":1,"result":{"name":"hana","write":false,"token":"…","url":"http://127.0.0.1:4000/?t=…","port":4000}}

# 相手のマシンで: つないでから、ブラウザで受け取った url を開く
ssh -N -L 4000:127.0.0.1:4000 <このマシン>
```

- 鍵は人ごとに 1 つで、名前と「書ける」か（`write`。既定は見るだけ）を持ちます。書ける鍵の人は、編集のページでこのマシンの人と同じように直せ、kiri には鍵の名前の `resident` として名乗ります（[#161](https://github.com/onzuka24/kiri/issues/161)。書ける鍵は `invite` に `"write": true` を付けて作る）。`Cmd-Z` は、このマシンの人と同じく、エージェントやほかの人の変更も新しいものから戻します。同じ名前でもう一度 `invite` すると、前の鍵は使えなくなります
- `invites` で鍵を持っている人の一覧（鍵そのものは出しません）、`revoke`（`name`）で鍵を取り消します。取り消した鍵で開いていたページは、その場で書けなくなり、次につなぎ直したときに断られます
- 鍵は起動のたびに作り直し、ファイルには残しません。ハブを起動し直したら、渡し直します
- 起動したときに出す URL の鍵は、このマシンの人のもの（名前 `local`、書ける）です。人に渡さないでください
- `ssh -L` で来たページも、ハブから見ると `127.0.0.1` から来ます。誰かを見分けるのは鍵だけです

## ライセンス

ハブは kiri と同じく MIT です。依存の Hex のパッケージは、MIT か Apache-2.0 です（リポジトリ直下の README の「ライセンス」）。
