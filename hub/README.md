# kiri のハブ

kiri の外側で動くプログラムを 1 つにまとめる、Elixir / Phoenix のプログラムです（[#7](https://github.com/onzuka24/kiri/issues/7)）。kiri への接続を 1 本にまとめて、変更や霧の様子をブラウザやほかのツールに配り、lint や検査のようなプログラムを子プロセスとして持つ予定です。ハブがなくても、kiri は今のとおりに使えます。

今あるのは、kiri への接続とほかのツールへ配る口（[#148](https://github.com/onzuka24/kiri/issues/148)）、それにブラウザの窓（[#149](https://github.com/onzuka24/kiri/issues/149)）です。

## 動かす

Erlang と Elixir の版は、リポジトリ直下の `mise.toml` に書いてあります。mise を使っていれば、リポジトリの中で `mise install` を打つと同じ版が入ります。

```sh
cd hub
mix deps.get
mix phx.server          # http://127.0.0.1:4000（KIRI_HUB_PORT で変えられる）
```

ハブは、このディレクトリ（`KIRI_HUB_DIR` があればそこ）か、その上で動いている `kiri --listen`（または `:Listen`）のセッションにつなぎます。kiri の中から起動したとき（`KIRI_SOCKET` があるとき）は、その kiri につなぎます。その kiri が終わると、同じ所で次の kiri が動くまで 1 秒ごとに探します。

kiri には `viewer` として 1 本だけつなぐので、エージェントの数には入りません。名前は `kiri hub` です。

## ブラウザの窓

起動すると、窓の URL を 1 行出します（`kiri hub: the window is at http://127.0.0.1:4000/?t=…`）。`t=` は起動のたびに作る token で、これがない URL には答えません。ページの中身はファイルの中身そのものなので、ほかの人やほかのサイトから読めないようにしています（`127.0.0.1` と `localhost` の Host だけに答え、ページのスクリプトは nonce の付いたものと mermaid.js だけ、URL をほかのサイトに渡さない）。

窓に出るもの:

- 霧の地図: 開いているファイルごとに行の形を縦に並べ、変わった行を明るく塗って 30 秒で薄れさせます。誰が変えたかは出しません
- 最後に保存してからの差分（`:Gaslight` と同じもの）
- 深い霧（立っているか、変わったファイル）、つながっているエージェントと Claude Code の状態（人を待っているものは黄色）、ゴーストの報告
- Markdown の ```mermaid のブロックと `.mmd` のファイルの図。mermaid.js は図があるときだけ CDN の決まった版から読みます。ネットにつながらないときは `KIRI_HUB_MERMAID` に手元の `mermaid.min.js` を渡します

窓をいくつ開いても、kiri への接続は 1 本で、ファイルを読み直して差分を作るのも 1 回です。窓が 1 つもなくなって 30 秒たつと、ファイルを読み直すのをやめます。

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

ハブは `127.0.0.1` だけで待ちます。ほかのマシンから見せる方法は #154 で決めます。

## ライセンス

ハブは kiri と同じく MIT です。依存の Hex のパッケージは、MIT か Apache-2.0 です（リポジトリ直下の README の「ライセンス」）。
