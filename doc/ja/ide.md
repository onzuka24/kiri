# Claude Code の IDE 連携

kiri を Claude Code（CLI）の IDE にする。別の端末で動かした Claude Code が kiri につながり、kiri で選んだ行やファイルを受け取り、kiri で開いているファイルを知り、変更の提案を kiri の差分で見せる。提案がファイルに入るのは、人が受け入れたときだけ。

`claude` という Cargo の feature で、既定のビルドには入っていない。`cargo install --path . --locked --features claude` のように入れてビルドする。入れても、`:ClaudeCode` を打つまでは何も動かない（スレッドもソケットも作らない）。入れていないビルドでは、この節のコマンドは `… is not in this build of kiri (feature claude)` で失敗し、`<Plug>(kiri-claude-send)` は知らない名前として失敗する。

似たものが 2 つある。Claude Code の kiri のプラグイン（MCP のブリッジ。[ai.md](ai.md)）は向きが逆で、Claude が kiri を道具として使い、人と同じバッファを `--listen` のソケット越しに読み書きする。`:Claude`（[ghostty.md](ghostty.md)）は Ghostty の分割で Claude Code を起動するだけで、サーバーが動いていれば、その Claude Code は起動したときからこの連携でつながる。3 つは同時に使ってよい。

キーに割り当てるときは、kirirc に書く（既定のキーはない）。

```vim
nmap <leader>e <Plug>(kiri-claude-send)
xmap <leader>e <Plug>(kiri-claude-send)
```

## つなぐ

### `:ClaudeCode`

サーバーを立てる。`127.0.0.1` の空いているポートで WebSocket を待ち受け、Claude Code がそれを見つけるためのロックファイル `~/.claude/ide/{ポート}.lock`（`CLAUDE_CONFIG_DIR` があれば `$CLAUDE_CONFIG_DIR/ide/{ポート}.lock`）を書く。動いていれば止めて、ロックファイルを消す（答えていない提案は断ったことになる）。kiri を終えたときも止まる。

`:ClaudeCode on` は立てるだけ、`:ClaudeCode off` は止めるだけ（動いているか、止まっているかによらず同じになる）。`:Toggles` の `claudecode` の行でも切り替えられる。サーバーが止まっている間の `:Claude` は、Ghostty の分割で Claude Code を起動するだけで、この連携ではつながらない。

Claude Code は別の端末で起動し、`/ide` で kiri を選ぶ。`CLAUDE_CODE_SSE_PORT` にポートを入れ、`ENABLE_IDE_INTEGRATION=true` を付けて起動すると、自分でつなぐ。ghostty の feature があれば、サーバーが動いている間の `:Claude` は、この 2 つを分割に渡す。Claude Code がつながる前に渡そうとすると、次にすること（`:ClaudeCode` か `/ide`）を言って失敗する。

## Claude に渡す

渡すのは本文ではなく、ファイルと行の範囲を指す参照（`@src/editor.rs#L512-540` のような形）で、Claude Code の入力欄に入る。Claude は要るときにファイルを読むので、渡した後に編集しても食い違わない。ただし Claude が読むのはディスクのファイルなので、保存していない変更は見えない。ファイルのないバッファからは渡さず、そう伝える。空行だけなら何も渡さない。

### `:ClaudeCodeAdd`

`:ClaudeCodeAdd {ファイル} [{始め} [{終わり}]]` は、ファイル（`%` は今のファイル）か、その行（1 から。`{終わり}` がなければ 1 行）を Claude に渡す。ディレクトリも渡せる。

### `:ClaudeCodeSend`

`:[範囲]ClaudeCodeSend` は、今のファイルの行（範囲がなければカーソルの行）を Claude に渡す。ビジュアルモードで `:` を打つと、`:'<,'>ClaudeCodeSend` で選んだ行を渡す。

### `<Plug>(kiri-claude-send)`

ノーマルモードではカーソルの行を、ビジュアルモードでは選んだ行を Claude に渡す。`:ClaudeCodeSend` と同じ。

## Claude が kiri に頼めること

- ファイルを開く（`openFile`）。今の窓に出し、Claude が文字で示した所をビジュアルモードで選ぶ。窓に出さずに裏で開くこともある
- 今の選択（ビジュアルモードでなければカーソルの位置）、最後に選んでいた範囲、開いているファイルの一覧とそれぞれに保存していない変更があるか、kiri の作業ディレクトリを読む
- quickfix の一覧（`:make` や `'lint'` の結果）と、言語サーバーの診断（[lsp.md](lsp.md)。feature `lsp` も入れたビルドだけ）を、ファイルごとの問題として読む
- 開いているファイルを保存する
- 変更を提案する（`openDiff`）。下の「提案を見る」

kiri は、選択やカーソルの位置が変わるたびに Claude に知らせる（`selection_changed`）。人がどこを見ているかを、Claude が聞かずに知るため。

## 提案を見る

Claude が変更を提案すると、kiri は新しいタブページを開き、ファイルと提案を左右に並べて差分モードで見せる（`]c` `[c` で変更をたどれる）。提案の側は書き換えてよく、受け入れたときは書き換えた後の中身が Claude に返る。新しいファイルの提案では、左は空のバッファ（`[new] {パス}`）になる。diff の feature を外したビルドでは、差分モードにせず並べるだけ。Claude が同じ名前でもう一度提案するか、自分で提案を閉じると、前の提案は断ったことになる。

### `:ClaudeCodeDiffAccept` `:ClaudeCodeDiffDeny`

`:ClaudeCodeDiffAccept` は、今のタブページの提案を（書き換えていれば、その中身で）受け入れ、Claude がファイルに書く。`:ClaudeCodeDiffDeny` は断る。どちらもタブページを閉じる。どちらも打たずにタブページを閉じると、断ったことになる。提案のないタブページでは失敗する。

受け入れた後、そのファイルのバッファに保存していない変更がなければ、Claude が書いた中身を読み直す（10 秒まで待つ。Undo の 1 手順になるので `u` で戻せる）。Claude Code の側で答えたときは、Claude Code がタブページを閉じ、受け入れていれば同じく読み直す。

## 安全のために

- サーバーは `127.0.0.1` にだけ結びつけ、ほかのマシンからはつながらない
- ロックファイルには、kiri の pid、作業ディレクトリ、サーバーを立てるたびに作る鍵が入る。つなぐときにこの鍵を確かめ、違えば断る
- ロックファイルは自分だけが読める権限（`0600`）で作り、サーバーを止めたときに消す
