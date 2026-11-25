# オプション

`:set` で変える値の一覧です（書き方は [ex.md](ex.md) の `:set`）。見出しには長い名前と短い名前を並べます。各項目の最初の行に、種類（真偽値・数・文字列）、持ち方（全体・バッファごと・ウィンドウごと）、既定値を書きます。

- **全体**: 1 つの値をすべてのバッファとウィンドウで使います。Vim や Neovim がウィンドウごとに持つもの（`number`、`wrap` など）も、kiri では今は全体です
- **バッファごと**: 各バッファが自分の値を持ちます。`:set` は今のバッファと全体の値（新しいバッファの初めの値）を、`:setlocal` は今のバッファだけを、`:setglobal` は全体の値だけを変えます
- **ウィンドウごと**: 同じ形で、ウィンドウが持ちます。同じバッファを分割したウィンドウは元の値を写し、ほかのバッファのウィンドウは全体の値で始まります
- **kiri だけ**のオプションは、Neovim と共有する kirirc では `silent! set …` と書きます（Neovim がエラーを出しません）

## 表示

### `'number'` `'nu'`

真偽値、全体、既定はオン（Neovim はオフ）。行番号を左に出します。

### `'relativenumber'` `'rnu'`

真偽値、全体、既定はオフ。行番号をカーソルの行からの距離で出します。カーソルの行は本当の番号です（Neovim は `nonumber` なら 0 を出します）。

### `'wrap'`

真偽値、全体、既定はオン。長い行を画面の幅で折り返します。オフなら横にスクロールします。

### `'scrolloff'` `'so'`

数、全体、既定は 3（Neovim は 0）。カーソルの上と下に、少なくともこの行数を見せます。

### `'cursorline'` `'cul'`

真偽値、全体、既定はオフ。カーソルの行に色を付けます（`CursorLine`）。

### `'list'`

真偽値、全体、既定はオフ。タブ、行末の空白、行の終わりなどを `listchars` の文字で見せます。

### `'listchars'` `'lcs'`

文字列、全体、既定は `tab:> ,trail:-,nbsp:+`（Neovim と同じ）。`list` のときに描く文字です。kiri が描くのは `eol` `tab` `space` `lead` `trail` `nbsp` で、`extends` `precedes` `conceal` `multispace` `leadmultispace` は受け付けるだけです。

### `'syntax'` `'syn'`

真偽値、全体、既定はオン。構文の色を付けます。Vim や Neovim では構文の名前を入れる文字列ですが、kiri はオンとオフだけで、言語は `filetype` から決めます。

### `'hlsearch'` `'hls'`

真偽値、全体、既定はオン。最後の検索に一致したところをすべて強調します。`:noh` で次の検索まで消せます。

### `'termguicolors'` `'tgc'`

真偽値、全体。オンなら強調グループの `gui` の色を 24 ビットの色で、オフなら `cterm` の色（256 色）で描きます。既定は環境変数で決め、`COLORTERM` が `truecolor` か `24bit` ならオン、ターミナル.app ならオフです。端末には問い合わせません。

### `'signcolumn'` `'scl'`

文字列、全体、既定は `auto`。行番号の左の 2 桁に、quickfix の項目のサイン（`E>` `W>` `I>`）を出します。`auto` はサインのあるバッファだけ、`yes` はいつも、`no` は出しません。Neovim の `number` や `auto:N` などの値はありません。

### `'ideographicspace'` `'ids'`

真偽値、全体、既定はオン。kiri だけ。全角空白（U+3000）の背景に色を付けて見せます（`KiriIdeographicSpace`）。

### `'showmarks'`

真偽値、全体、既定はオフ。kiri だけ。マーク（`a`〜`z`、`A`〜`Z`）の名前を、行番号の左の 2 桁に出します。サインと同じ桁を使い、同じ行ならサインを出します。

### `'showagents'`

真偽値、全体、既定はオン。kiri だけ。`--listen` につながっているエージェントの数をステータス行に出します（`霧 3`）。その横に、許可か次の指示を待っている Claude Code のセッションの数を黄色で出します（`!2`。プラグインのフックで知ります）。[ai.md](ai.md)

## 検索

### `'ignorecase'` `'ic'`

真偽値、全体、既定はオン（Neovim はオフ）。検索で大文字と小文字を区別しません。

### `'smartcase'` `'scs'`

真偽値、全体、既定はオン（Neovim はオフ）。`ignorecase` のとき、パターンに大文字があれば区別します。

### `'incsearch'` `'is'`

真偽値、全体、既定はオン。`/` や `?` で打っている間に、一致するところを見せます。

### `'wrapscan'` `'ws'`

真偽値、全体、既定はオン。検索がファイルの端で反対側の端へ回ります。

## 字下げと整形

### `'tabstop'` `'ts'`

数、バッファごと、既定は 8。タブ 1 つの見た目の幅です。

### `'shiftwidth'` `'sw'`

数、バッファごと、既定は 4（Neovim は 8）。`>>` や自動の字下げで 1 段に使う幅です。

### `'softtabstop'` `'sts'`

数、バッファごと、既定は 0。0 でなければ、挿入モードの `<Tab>` と `<BS>` はこの幅を 1 つとして動きます。

### `'expandtab'` `'et'`

真偽値、バッファごと、既定はオン（Neovim はオフ）。挿入モードの `<Tab>` や字下げで、タブの代わりに空白を入れます。

### `'smarttab'` `'sta'`

真偽値、全体、既定はオン。行頭の字下げの中では、`<Tab>` と `<BS>` が `shiftwidth` で動きます。

### `'autoindent'` `'ai'`

真偽値、バッファごと、既定はオン。新しい行を前の行と同じ字下げで始めます。

### `'smartindent'` `'si'`

真偽値、バッファごと、既定はオン（Neovim はオフ）。`{` の後の行を 1 段深くし、`}` を打つと 1 段戻します。

### `'textwidth'` `'tw'`

数、バッファごと、既定は 0。`gq` と `gw` で詰めるときの幅です。0 なら画面の幅 − 1（最大 79）です。

### `'commentstring'` `'cms'`

文字列、バッファごと。`gc` が付けるコメントの形で、`%s` が行の中身です（`// %s`。`:set` では `cms=//\ %s`）。既定はファイルタイプから決まり、Neovim と同じです。

## ファイル

### `'filetype'` `'ft'`

文字列、バッファごと。ファイルを開いたときに名前から決まります（名前は Neovim と同じ。`rust`、`typescript` など）。変えると構文の色と `commentstring` が変わり、`FileType` の自動コマンドが走ります。

### 改行 `'fileformat'` `'ff'`

文字列、バッファごと。`unix`（LF）か `dos`（CRLF）。読んだファイルの改行のまま書き、変えると変更ありになります。

### `'autoread'` `'ar'`

真偽値、全体、既定はオン。外でファイルが変わり、バッファに変更がなければ読み直します（Undo で戻せます）。Neovim と違い、全体で 1 つです。[fog.md](fog.md) の gaslight

### `'undofile'` `'udf'`

真偽値、全体、既定はオフ。保存のたびに Undo の履歴を `undodir` に書き、次に開いたときに読みます。形式は kiri 独自で、Neovim の Undo ファイルは上書きしません（`E828`）。

### `'undodir'` `'udir'`

文字列、全体、既定は `~/.local/state/kiri/undo`。Undo ファイルを置くディレクトリです。Neovim と違い、ディレクトリは 1 つで、並べられません。Neovim と同じ場所にはしないでください。

### `'clipboard'` `'cb'`

文字列、全体、既定は空。`unnamed` か `unnamedplus` で、レジスタを書かないヤンク・削除・貼り付けがシステムのクリップボードを使います（kiri では 2 つは同じです）。

## 動き

### `'startofline'` `'sol'`

真偽値、全体、既定はオフ。オンなら、`G` `gg` `dd` `>>` などの後に、カーソルを行の最初の非空白文字へ置きます。オフなら列を保ちます。

### `'splitbelow'` `'sb'`

真偽値、全体、既定はオフ。`:sp` や `:new` の新しいウィンドウを下に作ります。

### `'splitright'` `'spr'`

真偽値、全体、既定はオフ。`:vs` や `:vnew` の新しいウィンドウを右に作ります。

### `'timeout'` `'to'`

真偽値、全体、既定はオン。マッピングの途中まで打ったとき、`timeoutlen` だけ続きを待ちます。オフなら、続きを打つまで待ちます。

### `'timeoutlen'` `'tm'`

数、全体、既定は 1000。マッピングの続きを待つミリ秒です。

### `'scrollbind'` `'scb'`

真偽値、ウィンドウごと、既定はオフ。同じタブページの `scrollbind` のウィンドウと一緒にスクロールします。

### `'cursorbind'` `'crb'`

真偽値、ウィンドウごと、既定はオフ。同じタブページの `cursorbind` のウィンドウで、カーソルを同じ行へ動かします。

### `'diff'`

真偽値、ウィンドウごと、既定はオフ。差分モードです。`:diffthis` が立てます。[builtins.md](builtins.md)

### `'belloff'` `'bo'`

文字列、全体、既定は `all`。受け付けるだけです。kiri はベルを鳴らしません。

### `'mouse'`

文字列、全体、既定は空（Neovim は `nvi`）。受け付けるだけです。kiri はマウスを使いません。

## ヘルプ

### `'helplang'` `'hlg'`

文字列、全体。`:help` が項目を探す言語の順で、`ja` と `en` をコンマで並べます。既定は、`LC_ALL` `LC_MESSAGES` `LANG` のうち最初に値のあるものが `ja` で始まれば `ja,en`、そうでなければ `en,ja` です。並べなかった言語は最後に探します。

## 折りたたみ

すべてウィンドウごとです。

### `'foldmethod'` `'fdm'`

文字列、既定は `manual`。折りたたみの作り方です。`manual`（`zf` で作る）、`indent`（字下げから）、`marker`（`{{{` `}}}` の印から）で作ります。`expr` `syntax` `diff` は受け付けますが、まだ折りたたみを作りません。

### `'foldenable'` `'fen'`

真偽値、既定はオン。オフならすべての折りたたみを開いて見せます（`zi` で切り替え）。

### `'foldlevel'` `'fdl'`

数、既定は 0。これより深い折りたたみを閉じます。`zr` `zm` `zR` `zM` が変えます。

### `'foldignore'` `'fdi'`

文字列、既定は `#`。`indent` のとき、この文字で始まる行は上下の行の深さに従います。

### `'foldminlines'` `'fml'`

数、既定は 1。この行数以下の折りたたみは閉じても 1 行にしません。

### `'foldnestmax'` `'fdn'`

数、既定は 20。`indent` で作る折りたたみの深さの上限です。

### `'foldmarker'` `'fmr'`

文字列、既定は `{{{,}}}`。`marker` で使う始まりと終わりの印です。

### `'foldcolumn'` `'fdc'`

文字列、既定は `0`。左に折りたたみの列を何桁出すか。`0`〜`9`、`auto`、`auto:N`（一番深い折りたたみの数まで、最大 N）。

## quickfix と lint

### `'makeprg'` `'mp'`

文字列、全体とバッファごと、既定は `make`。`:make` が実行するコマンドです。`%` は今のファイル、`$*` は `:make` の引数です。バッファの値は `:setlocal` で付き、`:set` は全体の値を変えてバッファの値を消します（Neovim と同じ）。

### `'errorformat'` `'efm'`

文字列、全体とバッファごと、既定は Neovim と同じ。`:make` の出力から、ファイル、行、列、文を読む形です（`%f` `%l` `%c` `%m` など）。持ち方は `makeprg` と同じです。

### `'lint'`

真偽値、全体、既定はオフ。kiri だけ。ファイルを書いた後に `makeprg` を裏で走らせ、quickfix の一覧を置き換えます。[builtins.md](builtins.md)

## kiri の機能

### `'deepfog'`

真偽値、全体、既定はオフ。kiri だけ。深い霧: エージェントの変更を途中では気にせず、晴らしたときに 1 つの差分で見ます。[fog.md](fog.md)

### `'humor'`

真偽値、全体、既定はオン。kiri だけ。霧の機能のメッセージを遊び心のある言い回しにします。オフなら素っ気ない言い回しです。Vim と同じ文のメッセージは変わりません。[fog.md](fog.md)

### `'gaslight'`

真偽値、全体、既定はオン。kiri だけ。バッファを出したときと、端末にフォーカスが戻ったときに、外で変わったファイルを調べます。`:checktime` はオフでも動きます。[fog.md](fog.md)

### `'brainfog'`

真偽値、全体、既定はオン。kiri だけ。ファイルを開いたとき、前に閉じたときのカーソルの位置へ戻ります。[fog.md](fog.md)

### `'imeauto'`

真偽値、全体、既定はオフ。kiri だけ。挿入モードやコマンド行を抜けたときなどに、入力ソースを英数（`imeabc`）にします。[builtins.md](builtins.md)

### `'imerestore'`

真偽値、全体、既定はオフ。kiri だけ。挿入モードに入ったとき、前に挿入モードで使っていた入力ソースに戻します。[builtins.md](builtins.md)

### `'imeabc'`

文字列、全体、既定は `com.apple.keylayout.ABC`。kiri だけ。`imeauto` が選ぶ英数の入力ソースです（「U.S.」なら `com.apple.keylayout.US`）。[builtins.md](builtins.md)

### `'imecmd'`

文字列、全体、既定は空。kiri だけ。入力ソースを切り替えるとき、macOS の API の代わりに走らせるシェルのコマンドです（`%s` は切り替える先）。[builtins.md](builtins.md)

### `'openprg'`

文字列、全体、既定は macOS で `open`、ほかで `xdg-open`。kiri だけ。画像や図をほかのアプリで開くコマンドで、後ろにパスを足して走らせます（`qlmanage -p`、`code`）。[builtins.md](builtins.md)

### `'diagramprg'`

文字列、全体、既定は `mmdc -i %i -o %o`。kiri だけ。`:Diagram` が Mermaid の図を画像にするコマンドです（`%i` は図の元、`%o` は画像）。[builtins.md](builtins.md)

### `'diagramtext'`

文字列、全体、既定は空。kiri だけ。Mermaid の図を文字で描くコマンド（`mermaid-ascii` など）で、Markdown のプレビューが使います。[builtins.md](builtins.md)

### `'imageprotocol'`

文字列、全体、既定は `auto`。kiri だけ。画像を端末の中に描くか。`kitty`（Kitty の方式で描く）、`none`（描かない）、`auto`（環境変数で Ghostty か Kitty と分かったときだけ描く）。[ghostty.md](ghostty.md)
