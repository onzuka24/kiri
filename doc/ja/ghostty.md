# Ghostty の分割

対話するプログラム（シェル、REPL、`ssh`、`top`、Claude Code）を、kiri の上の Ghostty の分割で動かす。分割は表示だけに使う。フォーカスは kiri に残り、kiri の入力欄で書いたものを、kiri が Ghostty の AppleScript で送る。分割はマウスか、入力欄のスクロールのキーでスクロールする。Ghostty の中（`TERM_PROGRAM`）でだけ動き、ほかの端末ではメッセージが出るだけ。初回は、kiri の端末が Ghostty を操作してよいかを macOS が尋ねる（システム設定の「プライバシーとセキュリティ」の「オートメーション」）。

キーに割り当てるときは、kirirc に書く。

```vim
nmap <leader>t <Plug>(kiri-ghostty-open)
nmap <leader>r <Plug>(kiri-ghostty-run)
xmap <leader>r <Plug>(kiri-ghostty-run)
```

## `:Ghostty` `<Plug>(kiri-ghostty-open)`

kiri の端末の上に Ghostty の分割を開き（中ではシェルが動く）、kiri の一番上に入力欄を開く。開いていれば入力欄へ移る。入力欄の窓を閉じると（`:q`、`<C-w>c`、`:only` など）、分割も閉じる。中でプログラムが動いていても確かめずに閉じる。kiri を終えたときも閉じる。`:GhosttyRun` だけで開いた分割（入力欄なし）は、kiri を終えるまで残る。

## `:Agent` `:Claude`

`:Agent {コマンド}` は、新しい分割を開き、そのシェルで AI のエージェント `{コマンド}` を起動して（`:Agent agy`）、入力欄へ移る。コマンドを省くと `'gridagents'` の最初のもの。エージェントには、その種類（プログラムのファイル名。`agy`、`claude`）を `KIRI_AGENT` で渡す。Claude Code は `CLAUDE_CODE_DISABLE_ALTERNATE_SCREEN=1` で、全画面ではない前の描き方で起動する（会話が端末の履歴に残り、入力欄のスクロールと `:GhosttyLog` で読めるため）。コマンドが自分で環境変数を書いていれば（`:Agent CLAUDE_CODE_NO_FLICKER=1 claude`）、何も足さずにそのまま打つ。`:Claude` は `:Agent claude` と同じで、`:ClaudeCode` が動いている間は、Claude Code にそのポートも渡す（[ide.md](ide.md)）。kiri がまだ聞いていなければ先に聞き始め（`:Listen`）、分割にソケットを `KIRI_SOCKET` で渡すので、エージェントの kiri の道具はこのセッションを使う（[ai.md](ai.md)）。

`:Agent {マス} {コマンド}` は、代わりに並べたマスのうち、そのエージェントのマスにエージェントを置き（`:Agent 3 claude --model sonnet`）、並べたときと同じくマスの番号を渡して、そのマスの入力欄へ移る。先に、そこで動いているものを止める。マスのシェルで前に動いているプログラムに TERM を送り（3 秒で KILL）、同じシェルに新しい行を打つので、分割はそのまま。こうして止めた Claude Code の会話は裏に残し、`:Agents` で選ぶと、どのマスでも続きから始められる。Ghostty は動いている端末をほかの分割へ移せないので、動いたまま裏で待つことはない。会話を続けられないエージェント（`agy` など）は止めるだけ。

## `:Agents` `<Plug>(kiri-agents)`

起動する AI を、ハブの机の `+ AI` と同じく、ポップアップの一覧から選ぶ。並ぶのは、Claude Code（`claude`）、Antigravity（`agy`）、Codex CLI（`codex`）、`'gridagents'` のほかのコマンド、裏に残した会話（`back  claude of cell 3, 5 min ago`）。それぞれのサービスには、`:Agent` で前に付けた引数が付いている。文字を打つと `:Files` と同じく絞り込み、`<CR>` で選ぶ。マスを並べていれば、次のポップアップで置くマスを選ぶ。各マスで動いているものと、会話が裏に残るか（`(kept back)`）が出る。最後に、コマンド行に `:Agent {マス} {コマンド}`（並べていなければ `:Agent {コマンド}`）が入るので、引数などを直して `<CR>` で実行する。既定のキーはないので、kirirc で割り当てる（`nmap <Space>a <Plug>(kiri-agents)`）。

## `:GhosttyRun` `<Plug>(kiri-ghostty-run)`

カーソルの行（`:{範囲}GhosttyRun` はその行、ビジュアルモードでは選択範囲）を分割へ送って実行する。どのバッファからでも使える。分割がなければ開く。

## `:GhosttyLog`

分割のスクロールバックを Ghostty に書き出させ、ファイルのないバッファ（`[ghostty log]`）で開く。カーソルは一番新しい行。検索やヤンクに使う。クリップボードは後で元に戻す。

## 入力欄

### 送る

入力欄で `<CR>` を打つと、ノーマルモードでも挿入モードでも、入力欄の中身をすべて送り（複数行は 1 回の貼り付けで）、入力欄を空にする。挿入モードはそのまま続く。送る前に `Ctrl-U` でプログラム側の打ちかけの行を消し、送った後に Enter をキーとして送る（シェルは貼り付けの改行を実行しないため）。`u` で送った中身が戻る。シェルの Tab 補完の結果は kiri に返らないので、補完は素通しモードで行う。

### 履歴

入力欄の `<C-p>` `<C-n>` で、送ったものを前へ・後へたどる（100 件まで）。一番新しいものの後の `<C-n>` で、書きかけの中身に戻る。

## 素通しモード

### `<Plug>(kiri-ghostty-passthrough)`

打ったキーを 1 つずつそのままプログラムへ送る（Tab、`Ctrl-C`、矢印キー、`top`、`less`、パスワード）。文字は文字として、それ以外はキーとして送る。最後の行に `-- PASS-THROUGH --` と出る。Esc もプログラムへ送る。パスワードはこのモードで打つ（入力欄で打つと画面に見え、履歴にも残る）。

### 抜ける

`<C-\><C-n>` で素通しモードを抜ける。プログラムには送らない。

### `<Plug>(kiri-ghostty-interrupt)`

素通しモードに入らずに、分割へ `Ctrl-C` を送る。

## 分割をスクロールする

入力欄のノーマルモードでは、次のキーが入力欄ではなく真上の分割をスクロールする（フォーカスは kiri のまま。入力欄は数行しかなく、入力欄自体をスクロールしても使い道がないため）。カウント（`3<C-e>`）は量に掛かる。マスを並べたときの入力欄（`--input-for`）でも同じ。ほかのバッファでは、どのキーもふだんどおり。

これらのキーは、入力欄のバッファだけのマッピング（`:nnoremap <buffer>`。`:nmap <buffer>` で見える）なので、同じキーの全体のマッピングより先に効く。入力欄のファイルタイプは `kiriinput` で、作ったときに `FileType` が走るので、kirirc で入力欄のキーを変えられる。Neovim には `kiriinput` のバッファがないので、同じ kirirc を読んでも何も起きない。

```vim
" 入力欄でだけ、j / k で真上の分割をスクロールし、<C-e> は入力欄に戻す
autocmd FileType kiriinput nmap <buffer> j <Plug>(kiri-ghostty-scroll-line-down)
autocmd FileType kiriinput nmap <buffer> k <Plug>(kiri-ghostty-scroll-line-up)
autocmd FileType kiriinput nunmap <buffer> <C-e>
```

| キー | 真上の分割で |
|---|---|
| `<C-u>` `<C-d>` | 半ページ上へ・下へ |
| `<C-b>` `<C-f>` | 1 ページ上へ・下へ |
| `<C-y>` `<C-e>` | 3 行上へ・下へ（カウントがあればその行数） |
| `gg` `G` | いちばん上へ・いちばん下へ |

Ghostty は、出力が来てもスクロールした位置のままにし、キーが届くと一番下に戻る（Ghostty の既定の `scroll-to-bottom`）。入力欄から `<CR>` で送ったときも一番下に戻る。押し続けたときは、前の分を送っている間に来たものを 1 回にまとめて送る。プログラムが全画面の別の画面（alternate screen）に描いていると、Ghostty に画面の履歴がなく、さかのぼれない。

### `<Plug>(kiri-ghostty-scroll-half-up)` `<Plug>(kiri-ghostty-scroll-half-down)`

分割を半ページ上へ・下へスクロールする（入力欄の `<C-u>` `<C-d>`）。どのバッファからでも使える。カウントは量に掛かる。

### `<Plug>(kiri-ghostty-scroll-page-up)` `<Plug>(kiri-ghostty-scroll-page-down)`

分割を 1 ページ上へ・下へスクロールする（入力欄の `<C-b>` `<C-f>`）。

### `<Plug>(kiri-ghostty-scroll-line-up)` `<Plug>(kiri-ghostty-scroll-line-down)`

分割を 3 行（カウントがあればその行数）上へ・下へスクロールする（入力欄の `<C-y>` `<C-e>`）。

### `<Plug>(kiri-ghostty-scroll-top)` `<Plug>(kiri-ghostty-scroll-bottom)`

分割をいちばん上・いちばん下までスクロールする（入力欄の `gg` `G`）。

## タブページ

既定のビルドでは、Ghostty の分割と並べたマスは、どのタブページにいてもそのまま見える。`cargo build --release --features tabzoom` で入れたビルドでだけ、次のように動く。

Ghostty の分割と並べたマスは、それを開いたタブページのもの。ほかのタブページ（`:tabnew`、`gt`、`gT` など）にいる間は、kiri の端末を Ghostty の窓いっぱいに広げて分割を隠し（Ghostty の `toggle_split_zoom`）、戻ると元の並びに戻す。隠れている間も、分割の中のプログラムは動き続ける。そのため、新しいタブページは画面全体で編集に使え、`gt` / `gT` でエージェントと話す作業場と行き来できる。切り替えるのはキーや Ex コマンドが終わったときだけで、`:normal` の途中の行き来では切り替えない。

- 隠れている間、`<C-w>h` `<C-w>j` `<C-w>k` `<C-w>l` は窓の端でマスへ移らない
- ほかのタブページで `:Ghostty`、`:Agent`、`:Claude`、`<Plug>(kiri-grid-agents)` を使うと、分割はそのタブページのものになり、隠れていれば見せる
- 持ち主のタブページを閉じると、そのときのタブページが持ち主になる（入力欄の窓がなくなれば、分割は今までどおり閉じる）
- 分割を閉じるとき（入力欄の窓を閉じる、`:GhosttyGridClose`、kiri を終える）は、先に元の並びに戻す
- Ghostty のキーで自分で広げたり戻したりしていると、kiri の思う状態と逆になる。kiri は送った後に自分の端末の大きさを見て、逆に変わったらもう 1 回送る

## マスを並べる

キー 1 つで、Ghostty の窓をマスに分けて並べる（`'ghosttygrid'`）。上の段に AI のエージェント（`'gridagents'`。設定しなければ Claude Code）かシェルが並び、それぞれのすぐ下に専用の入力欄があり、下の段に kiri の編集領域、管理用のマス、見張りのマスがある。入力欄はそれぞれが小さな kiri で、フォーカスは kiri にだけ移り、プログラムの分割には移らない。kiri がまだ聞いていなければ、先に聞き始める（`:Listen`。マスの kiri がそこにつなぐ）。kirirc では次のように書く。

```vim
nmap <leader>fc <Plug>(kiri-grid-agents)
nmap <leader>ft <Plug>(kiri-grid-shell)
```

### `'ghosttygrid'`

文字列、全体、`cccc/kksl`。kiri だけのオプション。マスを段ごとに並べ、段は `/` で区切る。`c` はエージェント（`'gridagents'` かシェル）で、読む順に 1、2、… と番号が付く。`k` はこの kiri の端末（必ず要る）、`s` は管理用のマス（`kiri --status`）、`l` は見張り（読むだけの Claude Code。`kiri:kiri-lookout`。ゴーストから名前を変える前の `g` も使える）。`k`、`s`、`l` は、1 つの長方形になるなら何文字にわたってもよく、`s` と `l` はそれぞれ 1 つまで。Ghostty は分割を半分に分けてマスを作るので、どの切れ目も、ある部分をマスを横切らずに半分に分けるものでなければならない。`cccc/kksl` や `cc/kk` は作れるが、`ccc/kkk` は作れず、設定したときにエラーになる。既定は、上の段にエージェントが 4 つ、下の段の左半分が kiri、その右に管理用のマスと見張りのマス。

### `'gridagents'`

文字列、全体、`claude`。kiri だけのオプション。エージェントのマス（`c`）で起動するコマンドを `,` で区切って並べる。1 つ目をマス 1 で、2 つ目をマス 2 で、と順に使い、足りなければ最後のものを繰り返す。1 つのコマンドはシェルに打つ行で、引数も書ける（`,` は書けない）。`set gridagents=claude,agy` なら、マス 1 が Claude Code、ほかが Antigravity。見張りのマスはどれでも Claude Code。空のコマンドは、設定したときにエラーになる。1 つ目は、コマンドを省いた `:Agent` でも使う。

### `'gridresume'`

真偽値、全体、オン。kiri だけのオプション。マスを並べ直したときに、エージェントに前の会話を続けさせる。kiri を終えるとマスも閉じるので、次に `<Plug>(kiri-grid-agents)` で並べたとき、各マスの Claude Code は前と同じ会話で起動する（`claude --resume {セッション}`。見張りのマスも同じ）。どのマスがどの会話かは、Claude Code のフック（kiri のプラグイン）が知らせたもので、kiri の作業ディレクトリの `.kiri/grid.json` に書いておく。オフにすると前の会話を続けずに新しく始める（記録は新しい会話で書き直す）。

- 続けるのは Claude Code だけ。ほかのエージェント（`agy` など）は新しく始める
- マスで `/exit` したり、入力欄で `:q` してマスを閉じたりすると、そのマスの会話は記録から消える（`/clear` は新しい会話に置き換わる）
- マスのシェルは自分の番号（`KIRI_CELL`）を持つ。前の会話が Claude Code から消えていて続けられず、シェルに戻ったときは、そこで `claude` を手で起動すれば、その会話が記録に入り、次に並べたときはそれを続ける。見張りのマス（`L`）だけは、見張りとして起動したもの（`KIRI_ROLE=lookout claude --agent kiri:kiri-lookout`）の会話しか記録に入らない
- `:GhosttyGridClose` で閉じると記録をすべて（`:Agent {マス}` で裏に残した会話も）消すので、次は新しい会話で始まる。kiri を終えたときは消さない
- 裏に残した会話（`:Agent {マス}`）も同じファイルの `back` にあり、新しい 20 まで持つ。`:Agents` で選んで続けたものは外れる
- `<Plug>(kiri-grid-shell)` で並べたシェルのマスでは、記録を読みも書きもしない
- ハブの机のパネルは、マスと同じ番号でも別の会話で、ハブが `.kiri/desk.json` に記録する。ハブが起動した kiri（大元のハブで開いたプロジェクト）の机は、マスと同じ並びのエージェントと見張りのパネルで始まり、それらが前の会話を続ける（このオプションは見ない）。端末で起動した kiri を `:Hub` で開いた机は、エディタと管理用のパネルだけで始まるので、続ける会話はない。ページで足したパネルは、どちらでも新しく始める

### `<Plug>(kiri-grid-agents)` `<Plug>(kiri-grid-shell)` `<Plug>(kiri-grid-claude)`

kiri の Ghostty の窓に、すべてのマスを一度に作る。kiri の端末は `k` の位置になり、フォーカスは kiri に残る。エージェントのマスと見張りのマスは、プログラムの分割と、その下の入力欄の小さな分割（5 行ほど）の組。エージェントは `KIRI_CELL={番号} KIRI_AGENT={種類} {コマンド}`（`KIRI_CELL=1 KIRI_AGENT=claude CLAUDE_CODE_DISABLE_ALTERNATE_SCREEN=1 claude`。Claude Code の描き方は `:Agent` と同じ）で起動し、フックと kiri の道具がどのマスかを kiri に伝える。`<Plug>(kiri-grid-claude)` は `<Plug>(kiri-grid-agents)` の前の名前で、同じことをする。見張りのマスでは、Claude Code を kiri のプラグインの見張りとして起動する（`KIRI_CELL=L KIRI_ROLE=lookout CLAUDE_CODE_DISABLE_ALTERNATE_SCREEN=1 claude --agent kiri:kiri-lookout`。kiri は書き込みを断る）。プラグインがあればどのプロジェクトでも動く。見張りは何も頼まれていない間は何もしないので、入力欄から見てほしいことを頼む。見つけたものは管理用のマスに出る。`<Plug>(kiri-grid-shell)` では、エージェントと見張りのマスはシェルのまま。並んでいれば、最後にいた入力欄へ移る。既定のキーはない。

### `:GhosttyGridClose`

並べたマスをすべて閉じる（kiri の端末は残る）。エージェントの会話の記録（`'gridresume'`）も消すので、次に並べたときは新しい会話で始まる。kiri を終えたときもマスは閉じるが、記録は残り、次に並べたときに会話を続ける。1 つのマスだけを閉じると（入力欄で `:q` すると、上のプログラムも閉じる）、そのマスは空いたままになり、作り直さない。

### マスの間を動く

kiri の窓の端で `<C-w>h` `<C-w>j` `<C-w>k` `<C-w>l`（とそれに割り当てたキー）を打つと、隣のマスへ移る。編集領域から上へはカーソルのある列の上の入力欄へ、入力欄から下へは編集領域か次の入力欄へ、1 マスずつ動く。プログラムの分割は飛ばし（マスには入力欄で入る）、管理用のマスも飛ばす。その向きにもうマスがなければ何もしない。

### `--input-for`

`kiri --input-for {id} --socket {パス}` は、マスの入力欄の kiri。窓は入力欄 1 つだけで（キー、履歴、素通しモードは上の入力欄と同じで、kirirc も読む）、送ったものは Ghostty の分割 `{id}` へ行き、窓の端の `<C-w>` は `{パス}` の kiri に行き先を聞く。タブページのコマンド（`:tabnew`、`:tabnext` など `tab` で始まる Ex コマンドと、`gt` `gT`）は `{パス}` の kiri が実行し、フォーカスもそちらへ移る。入力欄の窓を分けること（`:split`、`<C-w>v` など）は断る。終えるとマスが閉じる。並べるときに kiri が起動するので、自分で起動することはない。

### `rpc-grid`

RPC の `grid` は並べたマスを返す: `{"open": true, "agents": ["claude", …], "cells": [{"cell": "1", "kind": "agent", "split": id, "input": id}, …]}`（`agents` はエージェントのマスのコマンドで、シェルなら `[]`。`kind` は `agent`、`kiri`、`status`、`lookout`。id は Ghostty のもの）。並べていなければ `{"open": false, "cells": []}`。`move`（`h` `j` `k` `l`）、`from`（マスの分割の id）、`x` `y`（カーソルの位置を端末の幅と高さに対する割合で）を付けると、Ghostty のフォーカスを隣のマスへ移し、`{"to": "2"}` を返す（端なら `{"to": null}`）。`ex`（Ex コマンド）と `from` を付けると、そのコマンドをこの kiri で実行し、Ghostty のフォーカスをこの kiri の端末へ移し、そのマスの入力欄を `<Plug>(kiri-grid-agents)` で戻る先にして、`{}` を返す（コマンドが失敗すればエラー）。

## 管理用のマス

### `--status`

`kiri --status` はエディタではなく、`--listen` で起動した kiri の中の様子を文字で見せ、変わったら描き直す。Ghostty の分割を並べたとき、管理用のマス（`s`）でこれが動く。ほかの端末で動かしてもよい。kirirc を読まず、バッファを持たず、読むだけで、`viewer` としてセッションにつなぐ（エージェントの数には入らない）。`q` か `Ctrl-C` で終わる。セッションが終わったときも終わる。

出すもの:

- エージェントごと（並べたマスの番号の順、次にそれ以外）に、名前、Claude Code のフックで知った今の状態（作業中、許可を待っている、返事を待っている）、最後に触ったファイル、黙っている秒数。人を待っているものはエラーの色で描き、1 行目にその数（`!2`）を出す
- 深い霧: `[fog]`（セッションが加わってからは `[fog 3]`）と、霧の中で変わったファイル（足した行と消した行の数）
- 見張りごとの、今見つかっている問題とその場所

マスに収まらない分は `… N more` にまとめる。

### `--socket`

`kiri --status --socket {パス}` は、`{パス}` で待ち受けているセッションを読む。付けなければ、`KIRI_SOCKET` のセッション（kiri が Ghostty の分割に渡す）、なければこのディレクトリか、一番近い上のディレクトリで動いているセッション（同じなら新しいもの）を使う。Claude Code の kiri のプラグインと同じ見つけ方。

