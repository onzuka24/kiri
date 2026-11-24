# Ghostty の分割

対話するプログラム（シェル、REPL、`ssh`、`top`、Claude Code）を、kiri の上の Ghostty の分割で動かす。分割は表示だけに使う。フォーカスは kiri に残り、kiri の入力欄で書いたものを、kiri が Ghostty の AppleScript で送る。分割のスクロールはマウスで行う。Ghostty の中（`TERM_PROGRAM`）でだけ動き、ほかの端末ではメッセージが出るだけ。初回は、kiri の端末が Ghostty を操作してよいかを macOS が尋ねる（システム設定の「プライバシーとセキュリティ」の「オートメーション」）。

キーに割り当てるときは、kirirc に書く。

```vim
nmap <leader>t <Plug>(kiri-ghostty-open)
nmap <leader>r <Plug>(kiri-ghostty-run)
xmap <leader>r <Plug>(kiri-ghostty-run)
```

## `:Ghostty` `<Plug>(kiri-ghostty-open)`

kiri の端末の上に Ghostty の分割を開き（中ではシェルが動く）、kiri の一番上に入力欄を開く。開いていれば入力欄へ移る。入力欄の窓を閉じると（`:q`、`<C-w>c`、`:only` など）、分割も閉じる。中でプログラムが動いていても確かめずに閉じる。kiri を終えたときも閉じる。`:GhosttyRun` だけで開いた分割（入力欄なし）は、kiri を終えるまで残る。

## `:Claude`

新しい分割を開き、そのシェルで `claude` を起動して、入力欄へ移る。kiri を `--listen` で起動していれば、Claude Code の kiri のプラグインがこのセッションを見つけて使う（[ai.md](ai.md)）。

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
