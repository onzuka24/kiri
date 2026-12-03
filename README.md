# kiri（霧）— 人と AI のエージェントが一緒に書くエディタ

kiri は、人と AI のエージェントが同じ画面で同時に編集するための、Rust 製のモーダルエディタです。

- **AI のエージェントと一緒に書く**: 人が使っている kiri に、Claude Code などのエージェントが何人でもつながって読み書きします（MCP のブリッジと Claude Code のプラグインが付いています）。エージェントの編集は人やほかのエージェントの編集を消さず、人は `u` でエージェントの変更も戻せます。エージェントの作業を混ぜたまま進め、最後に 1 つの差分で受け取ることもできます（deep fog）
- **組み込みの機能で軽い**: ファイルの一覧、Git、quickfix、Markdown のプレビュー、ヘルプなどを、プラグインではなく本体に組み込んでいます。使わない機能は動かず、Cargo の feature で外せます。起動して終了するまで 15ms・メモリ 3MB ほど（Vim は 20ms・7MB、Neovim は 26ms・12MB）で、入れるのはバイナリ 1 つ（約 4MB）です
- **霧にちなんだ機能**: 外で変わったファイルを知らせる gaslight、休憩の後に戻る場所を見せる brain fog、まだ読んでいない行を霧に沈める fog of war
- **日本語を使う人のための作り**: 全角文字の幅、ひらがな・カタカナ・漢字の切れ目で止まる単語の移動、全角空白の強調、ノーマルモードに戻ったときの入力ソースの切り替え（macOS、`imeauto`）

操作は Vim と同じです。キー、Ex コマンド、オプションは Vim と同じ名前で同じに動き、Neovim 0.12 の実物と同じキーを送って結果（ファイル、カーソル、レジスタ）を比べる 1566 のケースで確かめています（「[Vim との互換性の検証](#vim-との互換性の検証)」）。設定ファイルも Neovim と同じ Ex コマンドで書けます。言語サーバー（LSP、#143）は、診断、定義・参照への移動、ホバー、シンボルの名前の変更、コードアクションがあり（`--features lsp` でビルドした kiri だけ）、入力中の補完はまだです。ほかにまだできないことは「[まだできないこと](#まだできないこと)」にあります。AI のエージェントと使ったときの効果と限界（測った数字と、効かない場面）は [docs/effects.md](docs/effects.md) にまとめています。

kiri は Vim / Neovim とは関係のない、独自に書いた実装です。Vim / Neovim のソースコード、ヘルプの文章、テストのファイルは使っていません。互換は、実物を外から動かして結果を比べることで確かめています。

## インストール

kiri はソースから `cargo install` でビルドして入れます。kiri はバイナリ 1 つで、実行に要るファイルはそれだけです（一緒に、ハブを起動する小さな `kiri-hub` も入ります。下の「ブラウザの窓」）。手順は macOS で確かめています。

### Rust を入れる

開発と検証には Rust 1.99.1 を使っています。版は [mise.toml](mise.toml) に書いてあり、[mise](https://mise.jdx.dev/) を使っている場合は、リポジトリの中で `mise install` を打つと同じ版が入り、リポジトリの中ではその版が使われます。mise を使わないなら、[rustup](https://rustup.rs/) で `rustup toolchain install 1.99.1` を入れ、下のコマンドを `cargo +1.99.1 install …` と打ちます（新しい安定版でもビルドできるはずですが、確かめているのは mise.toml の版です）。

### ビルドして入れる

```sh
git clone <このリポジトリの URL> ~/src/kiri    # 置き場所はどこでもよい
cd ~/src/kiri
cargo install --path . --locked                # ~/.cargo/bin/kiri（約 4MB）と kiri-hub
```

- `--locked` を付けます。付けないと `cargo install` は `Cargo.lock` を使わず、依存をその時点の新しい版で選び直すので、確かめた版と違うものでビルドされることがあります
- リポジトリの中で打ちます。mise の Rust の版は、リポジトリの中でだけ効くためです
- ビルドはリポジトリの `target/` で行い（`Cargo.toml` の `[profile.release]`）、できたバイナリを `~/.cargo/bin/kiri` に写します（`CARGO_HOME` があれば `$CARGO_HOME/bin`）

`~/.cargo/bin` は、rustup で Rust を入れたときにふつう PATH に入ります。入っていないときは、シェルの設定ファイルに 1 行足して、新しい端末を開きます。

```sh
# zsh（macOS の既定のシェル）
echo 'export PATH="$HOME/.cargo/bin:$PATH"' >> ~/.zshrc
# bash（macOS でログインシェルとして使うなら ~/.bash_profile）
echo 'export PATH="$HOME/.cargo/bin:$PATH"' >> ~/.bashrc
```

確かめます。

```sh
which kiri        # /Users/<名前>/.cargo/bin/kiri
kiri --version    # kiri 0.2.0 (8b563ed)
kiri file.rs
```

設定を書くなら、リポジトリのサンプルを写して、要るものを残すのが手早いです（下の「起動と設定」）。

```sh
mkdir -p ~/.config/kiri
cp -n doc/ja/kirirc.example ~/.config/kiri/kirirc   # コメントが英語のものは doc/en/kirirc.example。-n はすでにある kirirc を上書きしない
```

`kiri --version` は、ビルドしたコミットの短いハッシュも出します。ビルドしたときにソース（`src/`、`build.rs`、`Cargo.toml`、`Cargo.lock`）にコミットしていない変更があれば、`8b563ed-dirty` のように印が付きます。git のない場所（アーカイブを展開したものなど）でビルドすると、版だけを出します。

入っているのは写しなので、`cargo build` や `cargo clean` をしても、使っている kiri は変わりません。新しくするには入れ直します（下の「更新と削除」）。同じ名前の `kiri` をほかの場所（`~/.local/bin` など）にも置いていると、PATH で先にある方が起動します。`type -a kiri` で、どれが使われるかを確かめられます。

### 更新と削除

```sh
cd ~/src/kiri
git pull
cargo install --path . --locked    # パスから入れたものは、毎回ビルドして入れ直す
```

Claude Code のプラグイン（下の「Claude Code のプラグインを入れる」）を手元のディレクトリから入れているなら、`git pull` だけで新しくなります。プラグインはそのディレクトリから直に読まれるので、`claude plugin update` は要りません（打っても「更新するものはない」と答えます）。新しいものが効くのは、次に起動した Claude Code のセッションからです。動いているセッションでは、`/reload-plugins` を打つか、起動し直します。`claude plugin list` の版の欄は入れたときのコミットのままですが、動きには関わりません。このディレクトリでほかのブランチをチェックアウトすると、その後に起動したセッションは、そのブランチのプラグインを使います。

消すときは、`cargo uninstall kiri` を打ち、リポジトリのディレクトリを消します。プラグインを入れていれば、先に `claude plugin uninstall kiri@kiri` と `claude plugin marketplace remove kiri` で外します。kiri が作るファイルは次の 3 か所にあり（`XDG_CONFIG_HOME`、`XDG_STATE_HOME`、`XDG_CACHE_HOME` があればその下）、要らなければ消します。

- `~/.config/kiri/kirirc`: 設定（自分で書いたもの）
- `~/.local/state/kiri/`: Undo ファイル（`undofile`）、ファイルを離れた位置（`brainfog.json`）、`--listen` のセッションの記録
- `~/.cache/kiri/`: Mermaid の図の画像

### Cargo の feature

組み込みの機能の多くは Cargo の feature で、既定のビルドにはすべて入っています（`explorer` `git` `diff` `quickfix` `gaslight` `brainfog` `fogofwar` `ime` `diagram` `preview` `image` `ghostty` `help` `toggles` `hub`。中身は [Cargo.toml](Cargo.toml)）。`cargo install --path . --locked --no-default-features` で全部を外した一番小さい kiri になり、`--no-default-features --features git,quickfix` のように要るものだけを入れられます。外した機能のコマンドは、Vim にもあるもの（`:make` など）は Vim と同じ `E319` で、kiri だけのもの（`:Git` など）はどの feature がないかを言って失敗します。オプションは `:set` で受け付けて何もしないので、同じ kirirc をどのビルドでも使えます。

Claude Code の IDE 連携（`claude`。下の「できること」）は、既定のビルドに入っていません。使うときは `cargo install --path . --locked --features claude` で入れます。入れても、`:ClaudeCode` を打つまではスレッドもソケットも作りません。

言語サーバー（`lsp`。下の「できること」）も、既定のビルドに入っていません。`cargo install --path . --locked --features lsp`（両方なら `--features claude,lsp`）で入れます。入れても、`'lsp'` をオンにするまではスレッドも子プロセスも作りません。

Ghostty の分割をタブページに結びつける機能（`tabzoom`。下の「できること」）も、既定のビルドに入っていません。入れるときは `--features tabzoom` を付けます。入れなければ、分割とマスはどのタブページでもそのまま見えます。

### Claude Code のプラグインを入れる

Claude が kiri を道具として使うためのプラグイン（MCP のブリッジが入っています）は、Claude Code の `/plugin` で入れます。このリポジトリ（手元のディレクトリ）を配布元（marketplace）として足し、`kiri` のプラグインを範囲「ユーザー」で入れると、どのディレクトリで `claude` を起動しても読み込まれた状態で始まります。プラグインは道具が呼ばれたときに `kiri` を起動するので、上の手順で `kiri` が PATH にあることが前提です。コマンドで入れる方法と、プラグインの中身は「[Claude Code のプラグイン](#claude-code-のプラグイン)」にあります。

手元のディレクトリを配布元にした場合、プラグインはその場所から読まれるので、更新は `git pull` だけです（「[更新と削除](#更新と削除)」。kiri 本体も合わせて入れ直します）。MCP のブリッジは PATH には置きません。プラグインを使わずに `claude mcp add` で登録するときは、リポジトリの中のパスを渡します（「[手で登録する](#手で登録する)」）。

### Neovim から移る

kiri からはシェルや git の設定を何も変えません。必要なものを自分で足します。

```sh
# ~/.zshrc（bash なら ~/.bashrc）
export EDITOR=kiri VISUAL=kiri    # crontab -e などが kiri を開く
alias vi=kiri                     # 打ち慣れた名前で呼ぶ
```

- 設定は `~/.config/kiri/kirirc` に、Neovim と同じ Ex コマンドで書きます（下の「起動と設定」）。kiri にしかない設定は `silent! set …` と書くと、同じファイルを Neovim でも読めます
- git のエディタ（`git config --global core.editor kiri`）にもできますが、コミットを取りやめる `:cq` はまだありません（#98）。それまでは、メッセージを全部消して `:wq` すると、git はコミットを取りやめます（`git rebase -i` も、行を全部消せば取りやめになります）

## 起動と設定

```sh
kiri file.rs                  # 通常の起動
kiri -O a.rs b.rs             # 左右に並べて開く
```

| オプション | 内容 |
|---|---|
| `+N` | N 行目から開く |
| `-o` / `-O` | ファイルごとにウィンドウを開く（上下に並べる / 左右に並べる） |
| `-p` | ファイルごとにタブページを開く |
| `-c <cmd>` | ファイルを読み込んだ後に Ex コマンドを実行する（複数指定可） |
| `--keys <keys>` | 読み込んだ後にキーを送る（Vim の表記。例: `'ggdG<Esc>'`） |
| `--clean` | 設定ファイル `~/.config/kiri/kirirc` を読まない |
| `-u <file>` | kirirc の代わりにこのファイルを読む（`--headless` や `--embed` でも読む。`-u NONE` は何も読まない） |
| `--headless` | 画面を出さずに `-c` / `--keys` を実行して終了する（メッセージは標準エラー出力へ） |
| `--embed` | 画面を出さずに、標準入出力で JSON-lines の RPC を受け付ける |
| `-l`, `--listen <sock>` | 通常の画面に加えて、Unix ソケットで RPC を受け付ける。ソケットはそのパスに作る（そこにふつうのファイルや、ほかの kiri が使っているソケットがあれば起動しない。ファイルを消すことはない）。kiri が起動するもの（`:!`、Ghostty の分割）には、ソケットのフルパスを `KIRI_SOCKET` で渡す。起動した後からは `:Listen`（パスを省くと、自分だけが入れるディレクトリに作る） |
| `--new` | `KIRI_SOCKET` のある所（聞いている kiri の Ghostty の分割の中など）でも、新しい kiri を起動する。付けなければ、`kiri {ファイル}` は親の kiri で開き、そのファイルが親の窓から消えるまで待つ（`git commit` のエディタにも使える） |
| `--status` | エディタではなく、`--listen` のセッションの様子（エージェント、霧、見張り）を端末に出す（下の「端末で様子を見る」） |
| `--socket <sock>` | `--status` と `--input-for` で読むセッション（付けなければ `KIRI_SOCKET` のもの、なければこのディレクトリで動いているもの） |
| `--input-for <id>` | Ghostty に並べたマスの入力欄の kiri になる（Ghostty の分割 `<id>` へ送る。並べるときに kiri が起動する） |

設定ファイル `~/.config/kiri/kirirc` には、1 行に 1 つ Ex コマンドを書きます（`"` で始まる行はコメント、`\` で始まる行は前の行の続き）。エラーのある行があっても残りの行は実行し、最初のエラーを表示します。Neovim でも読める書き方（Vim script の Ex コマンド）なので、同じファイルを `nvim -u` に渡せます。kiri にしかない設定は `silent! set …` と書くと、Neovim ではエラーになりません。

```vim
set nonumber relativenumber
set ts=4 sw=2
let mapleader = " "
nmap <leader>e <Plug>(kiri-explore-here)
nmap <leader>ff <Plug>(kiri-find-files)
nmap <leader>fb <Plug>(kiri-find-buffers)
nmap <leader>fc <Plug>(kiri-grid-agents)
nmap <leader>ft <Plug>(kiri-grid-shell)
```

もっと長い例は [doc/ja/kirirc.example](doc/ja/kirirc.example)（英語のコメントは [doc/en/kirirc.example](doc/en/kirirc.example)）にあります。基本のオプション、窓とタブページのマッピング、組み込みの機能のキー（ツリー、絞り込み、プレビュー、霧、Ghostty の分割、`:Claude`）、kiri だけのオプション、ファイルタイプごとの設定を、節ごとにコメントを付けて並べています。Neovim でもそのまま読めます（CI で確かめています）。キーは例なので、好きなものに変えてください。`:help kirirc` にも同じ案内があります。

## できること

- **ヘルプ**: `:help {項目}`（`:h`）で、キー、Ex コマンド、オプション、kiri にしかない機能を、日本語と英語で引ける（`'helplang'`、`:help gc@en`）。上に分けた窓に開き、`Ctrl-]` で項目へ移り、`Ctrl-O` で戻る。中身は [doc/ja](doc/ja/index.md) と [doc/en](doc/en/index.md) の Markdown で、バイナリに入っている。エージェントは RPC の `help`、MCP の `kiri_help` で同じヘルプを読める
- **モード**: ノーマル、挿入、置換（`R`）、ビジュアル（`v` / `V` / `Ctrl-V`）、コマンドライン（`:` `/` `?`）
- **整形（`gq` / `gw`）**: `textwidth`（0 なら幅 − 1、最大 79）で段落を詰め直す。字下げ、空行や空白だけの行での区切り、コメントの印（`//` `#` `>` など、言語ごとに Neovim と同じ）、箇条書き（`- `）、行末のコメントの続きを Neovim と同じに扱う。空白のない日本語の文は折り返さない。`gw` はカーソルを同じ文字の上に残す
- **折りたたみ（インデント）**: `foldmethod=indent`（`foldlevel` `foldenable` `foldignore` `foldminlines` `foldnestmax`。ウィンドウごと）で、`zo` `zO` `zc` `zC` `za` `zA` `zv` `zR` `zM` `zr` `zm` `zi`、`zj` `zk` `[z` `]z`。閉じた折りたたみは 1 行として動き（`j` `k` `gj` `gk`、スクロール、`H` `M` `L`）、`dd` `yy` `>>` やオペレータ、`V` はまとめて取る。検索や `l` `w` `%` などの移動、挿入モードは開く。表示と動きは Neovim と同じ
- **折りたたみ（印）**: `foldmethod=marker`（`foldmarker`、`{{{1` `}}}1` のような数つきも）。`zf` `zd` `zD` `zE` は印を `commentstring` で足し消しする。`foldcolumn`（`0`〜`9`、`auto`、`auto:N`）で左に `-` `+` `│` を描く。`zn` `zN` `zx` `zX`、ビジュアルモードの `zo` `zO` `zc` `zC`（選んだ行に効く）も Neovim と同じ
- **折りたたみ（手動）**: 既定の `foldmethod=manual` で、`zf{motion}`、ビジュアルモードの `zf`、`{count}zF`、`:{範囲}fold` で閉じた折りたたみを作り（入れ子にもなる）、`zd` `zD` `zE` で消し、`:{範囲}foldopen[!]` `:{範囲}foldclose[!]` で開け閉めする。折りたたみはウィンドウごとで、行を足したり消したりすると Neovim と同じくついて動く（Undo でも、ほかのウィンドウでの編集でも）
- **矩形選択（`Ctrl-V`）**: `d x c y > < ~ u U r J p P D C`、`I` / `A`（`Esc` で各行に反映）、`$` で行末まで、`o` / `O` で角を移す、`gv`、`.` で同じ大きさの矩形に繰り返す。矩形の端で切れるタブや全角文字、矩形に届かない短い行の扱いは Neovim と同じ。矩形でヤンクしたレジスタは `p` / `P` で矩形のまま貼る
- **ウィンドウ**: `:sp` `:vs` `:new` `:vnew` `:close` `:only` `:resize` `:vertical {cmd}` `:wincmd`、`Ctrl-W` の `s v n c q o w W p t b h j k l = + - < > _ |`（カウント付き）。同じバッファを複数のウィンドウで開くと、カーソルと表示位置はウィンドウごとに持ち、ほかのウィンドウで行を足したり消したりしても同じ文の上に留まる（Vim の `mark_adjust` と同じ規則）。分割したときと閉じたときは、全ウィンドウの大きさをそろえる（Vim の `equalalways`）
- **タブページ**: ウィンドウの配置を 1 組として複数持ち、切り替える。`gt`（次へ。`{数}gt` はその番号へ）、`gT`（前へ）、`:tabnew` / `:tabedit [ファイル]`、`:tabclose`、`:tabonly`、`:tabnext` `:tabprevious` `:tabfirst` `:tablast`、`:tabmove`、`:tabs`、`:tab {コマンド}`（`:tab split` など）、`Ctrl-W T`（今のウィンドウを新しいタブページへ）。作る位置は Vim と同じく数で決める（`:-tabnew` は今の左、`:0tabnew` は先頭、`:$tabnew` は末尾）。タブページが 2 つ以上あると、画面の一番上にタブラインを出す（ウィンドウの数、変更ありの `+`、ディレクトリを 1 文字に縮めた名前）。タブページの最後のウィンドウを `:q` や `:close` で閉じると、タブページが閉じる。あるタブページでの編集は、同じバッファを映すほかのタブページのウィンドウのカーソルも動かす
- **モーション**: `h j k l w b e W B E ge 0 ^ $ gg G f t F T ; , % { } H M L n N * # 'x` `` `x `` `+ - _`、表示行の単位の `gj gk g0 g$`、カウント付き
- **コメントの切り替え（`gc` / `gcc`）**: Neovim の組み込みと同じ動き。`gc{モーション}`、`gcc`（カウント付き）、ビジュアルモードの `gc`、オペレータの後の `gc`（カーソルのまわりのコメント行。`dgc`、`gcgc`）。範囲の行がすべてコメントならはずし、そうでなければ付ける。印は範囲の中で一番浅いインデントの位置に入れ、空行には印だけを入れる。印は `commentstring`（ファイルタイプごとの既定値は Neovim と同じ）から取る。キーは `<Plug>(kiri-comment)` `<Plug>(kiri-comment-line)` `<Plug>(kiri-comment-object)` への既定のマッピングなので、`:nmap <leader>/ gc` のように別のキーを足せて、`:nunmap gcc` で消せる
- **Git（`:Git` / `:G`）**: vim-fugitive の代わり。`:Git {引数}` は、今のファイルのリポジトリの最上位で `git {引数}` を実行する（ファイルがなければ作業ディレクトリのリポジトリ）。出力が 1 行ならメッセージに出し、2 行以上なら上に分割したウィンドウの一時的なバッファ（ファイルではなく、変更なし扱い）に開く。差分は `diff`、ほかは `git` のファイルタイプで色が付く。git が失敗したら、git のメッセージをエラーとして出す。引数の `%` は今のファイル。`:Gread` はバッファを索引（index）にある中身に置き換え（Undo の 1 手順。バッファは変更ありになる）、`:Gwrite` はバッファを保存して `git add` する。git がエディタを開いたりパスワードを聞いたりはしないので、`:Git commit` には `-m` を付ける。`:Git blame`（`:G blame`。後ろに `git blame` のオプションを書ける）は、ファイルのウィンドウの左に細いウィンドウを開き、各行を最後に変えたコミット（短い形）、作者、日付を並べる。保存していないバッファの中身で調べるので、まだコミットしていない行は `0000000 Not Committed Yet` となり、行がずれない。2 つのウィンドウは `scrollbind` で一緒にスクロールする。blame の行で `<CR>` を押すと、そのコミットを `git show` してファイルのウィンドウの上に開く。blame のウィンドウは `:q` で閉じ、ファイルのウィンドウを閉じると一緒に閉じる（最後のウィンドウになるときは残す）。`:Gdiffsplit [rev]`（`:Gvdiffsplit` は左右に並べる）は、索引にある（`rev` を書けば `HEAD` や `HEAD~1` にある）ファイルの中身を上（左）の一時的なバッファに開き、今のバッファと 2 つを差分モードにする
- **差分モード**: `:diffthis`、`:diffoff[!]`、`:diffupdate`、`]c` / `[c`（次 / 前の変更へ。カウントを取り、ジャンプになる）、`do` / `dp`（`:diffget` / `:diffput`。Ex のコマンドは範囲も取れる）。同じタブページの `diff` のウィンドウ 2 つのバッファを行ごとに比べ、変えた行（中の変わった文字は別の色）と足した行に色を付け、相手にしかない行の所に `-` の行を入れて、2 つのウィンドウの行をそろえる。`:diffthis` は `scrollbind` と `cursorbind` も立てるので、2 つは行をそろえたまま一緒にスクロールし、カーソルも向かいの行へ動く。動きは Neovim と同じ（n 行と m 行の変更は、Neovim の linematch と同じく、少ない方の行数だけを並べて比べ、残りを足した行にする）。差分モードの折りたたみと、3 つ以上のバッファの比較はない
- **ファイルとバッファの絞り込み（`:Files` / `:Buffers`）**: Telescope などの代わり。画面の中央に重ねて開く一覧（ポップアップ）で、名前の一部を打つと絞り込まれる。続けて一致する文字が多いものほど上に来る（あいまいな一致。大文字を打たなければ大文字と小文字を区別しない）。`Ctrl-N` / `Ctrl-P`（矢印、`<Tab>`）で選び、`<CR>` で開き、`<Esc>` で閉じる。`<BS>` で 1 文字、`Ctrl-U` で全部消す。`:Files`（`<Plug>(kiri-find-files)`）は今のディレクトリの下のファイルで、`.gitignore`（よく使う書き方）を読み、`.git/` は除く。一覧は開いたときに別のスレッドで作るので、大きなディレクトリでも打つのは止まらない（1 万ファイルで、1 文字の絞り込みは 20ms ほど）。`:Buffers`（`<Plug>(kiri-find-buffers)`）は開いているバッファで、今のバッファは最後に並ぶ。既定のキーはない（[サンプル](doc/ja/kirirc.example)では `<leader>ff` と `<leader>fb`）
- **切り替えの一覧（`:Toggles`）**: オンとオフを切り替えられるもの（霧の `:Fog` `:FogOfWar` `deepfog`、今の窓の Markdown のプレビュー、`number` `list` `wrap` `hlsearch` `lint` `humor` などの真偽値のオプション）を、オンのものに `✓` を付けてポップアップに並べる。`:Files` と同じく打って絞り込み、`<CR>` で選んだものを切り替える（そのコマンドを打ったときと同じ動き）。一覧は開いたままなので、続けていくつも切り替えられる。`<Esc>` で閉じる。`<Plug>(kiri-toggles)`。既定のキーはない（[サンプル](doc/ja/kirirc.example)では `<leader>o`）。同じ表を RPC の `toggles` / `toggle` で読み書きでき、購読していれば状態が変わるたびに `toggled` が届く（端末の外の道具がチェックをずらさずに見せられる）。待っているもの（保存していないバッファ、外で変わって読み直していないファイル）があれば、一覧の先頭に `!` と数で出て、`<CR>` で `:BrainFog` を開く（RPC では `notices`）
- **ディレクトリの一覧（`:e {ディレクトリ}` / `:Explore` / `:Lexplore`）**: netrw や nvim-tree の代わり。`kiri {ディレクトリ}`、`:e {ディレクトリ}`、`:Explore`（`:Ex`。今のファイルのディレクトリを、カーソルをそのファイルに置いて開く）で、ディレクトリを先、ファイルを後にそれぞれ名前の順で並べたバッファを開く（ディレクトリは末尾に `/` を付けて青で描く）。`:Lexplore`（`:Lex`）は左端の細いウィンドウにツリーを開き、もう一度打つと閉じる。ツリーは 1 行目が根のディレクトリで、フォルダーはその場で開いて閉じる（閉じたフォルダーは `+ `、開いたフォルダーは `- `、1 段ごとに空白 2 つで字下げする）。そこで開いたファイルは隣のウィンドウに出る。開いたフォルダーは、窓を閉じて開き直しても、`R` で読み直しても開いたまま。`<Plug>(kiri-explore-here)` は、そのツリーを今のファイルまでのフォルダーを開いて、カーソルをそのファイルに置いて開く（根は作業ディレクトリ。ファイルがその下になければファイルのディレクトリ。既定のキーはない。[サンプル](doc/ja/kirirc.example)では `<leader>e`）。一覧ではカーソルの行全体に `CursorLine` の色が付く（`cursorline` によらず。ツリーはほかの窓に移っても残る）。一覧の中だけで効くキー: `<CR>` / `o` 開く・入る（ツリーではフォルダーを開く・閉じる。1 行目では `-`）、`<BS>`（ツリーだけ）カーソルの項目が入っているフォルダーを閉じてそこへ戻る、`O` 上に分割して開く、`-` 親へ（ツリーでは根を 1 つ上にし、開いたフォルダーはそのまま）、`gh` ドットファイルを見せる / 隠す（kirirc に `silent! set explorerdotfiles` と書くと、最初から見せる。kiri だけのオプション）、`R` 読み直す、`a` 新しいファイル（名前が `/` で終わればディレクトリ）、`A` 新しいディレクトリ、`r` 名前を変える（開いているバッファもついていく）、`d` 消す（いつも数を示して確かめる。`y` だけが消す）、`y` コピーし `p` で貼る（カーソルの下のディレクトリ、または一覧のディレクトリへ。同じ名前があれば「 copy」を付ける）、`c` 印を付ける / はずす、`x` 印をすべてはずす、`J` / `K` 印を下 / 上へ広げる。印があれば `y` と `d` は印の付いたものに効く。ツリーでは `a` `A` `p` は、カーソルの項目がフォルダーならその中、ファイルならそれが入っているフォルダーで行う。名前はコマンド行で聞く。ファイルシステムの変化は見張らない（`R` で読み直す）
- **quickfix と `:make`、保存時の lint**: ALE などの代わり。`:make [引数]` は `makeprg`（既定は `make`。`%` は今のファイル名、`$*` は引数）をシェルで実行し、出力を `errorformat`（既定値は Neovim と同じ。`%f %l %c %m %t %n`、`%*[...]`、`%E` `%C` `%Z` の複数行、`%D` `%X` のディレクトリ、`%-G` など）で読んで quickfix の一覧を作り、最初のエラーへ移る（`:make!` は移らない）。`:cnext` `:cprev`（`:cNext`）`:cc [N]` `:cfirst` `:clast` `:clist[!]` で一覧をたどり、別のファイルなら開く（ジャンプとして記録する）。`:copen [高さ]` は下端に全幅のウィンドウで一覧を出し、`<CR>` でその項目へ、`:cclose` で閉じる。動きとエラー（`E42` `E553`）は Neovim と同じ。`makeprg` と `errorformat` は Neovim と同じくバッファごとにも持てる（`:setlocal`）。`lint`（kiri だけのオプション、既定はオフ）を入れると、ファイルを書いたあと、そのバッファの `makeprg` を別のスレッドで実行し、終わったら一覧を置き換えて件数をメッセージに出す（書き込みも打鍵も待たない。スレッドは最初に使ったときに作る）。例: `autocmd FileType rust setlocal makeprg=cargo\ clippy\ -q\ --message-format=short`。一覧の項目がある行には、行番号の左の 2 桁（サインの列）に `E>`（エラー、赤）`W>`（警告、黄）`I>`（そのほか、青）を出す。`signcolumn` は Neovim と同じく `auto`（サインのあるバッファだけ、既定）`yes` `no`。`showmarks` のマークと同じ 2 桁を使い、同じ行ではサインを出す。`lint` を入れていると、項目のある行にカーソルを置いたとき、その項目の文をメッセージの行に出す（ほかのメッセージが出ているときは出さない）
- **マークとジャンプ**: `m{a-z}` はバッファごと、`m{A-Z}` はファイルをまたぐマークで、別のファイルにあるマークへ `'A` で飛ぶと、そのファイルを開く（バッファを消していても、ファイルから開き直す）。ジャンプの履歴はウィンドウごとに 100 件まで持ち、`Ctrl-O` で戻り、`Ctrl-I`（`<Tab>`）で進む。ファイルもまたぐ。同じ行の古い記録を消すなど、記録の仕方は Neovim の既定（`jumpoptions=clean`）と同じ。`:jumps`、`:clearjumps`、`:marks`、`:delmarks`、代わりのファイル（`Ctrl-^`、`:e #`、`:b#`）。マークとジャンプの記録は、行を足したり消したりすると同じ文についていき、行ごと消えたマークは消える（Vim の `mark_adjust` と同じ）。`u` で戻すと、その変更で消えたマークも戻る。オペレータは別のファイルにあるマークまでは届かない（Vim と同じく `E20`。Neovim はそのファイルに移って実行する）。`showmarks`（kiri だけのオプション、既定はオフ）で、マークの名前を行番号の左に出す
- **オペレータ**: `d c y > < gu gU g~ gq gw gc`。モーション、テキストオブジェクト（`iw aw iW aW i" a" i' a' i( a( i{ a{ i[ i< ip ap`）、検索（`d/foo<CR>`）を範囲にできる
- **その他のコマンド**: `x X s S D C Y p P J gJ r ~ u Ctrl-R g- g+ . Ctrl-A Ctrl-X m{a-z} m{A-Z} q{r} @{r} @@ gv zz zt zb Ctrl-D Ctrl-U Ctrl-F Ctrl-B Ctrl-E Ctrl-Y ZZ ZQ`
- **Undo ツリー**: `u` の後に別の変更をしても、前の枝は消えない。`g-` / `g+` は変更した順（状態の番号）にたどり、`:undo N` は状態 N へ移る。`:earlier` / `:later` は回数（`3`）、時間（`10s` `5m` `2h` `1d`）、保存の回数（`1f`）で戻る・進む。`undofile` を入れると、保存のたびに Undo の履歴を `undodir`（既定は `~/.local/state/kiri/undo`）へ書き、次に開いたときに読む。ファイルの中身が変わっていたら読まない。Neovim の Undo ファイルとは形式が違うので、`undodir` は Neovim と分ける（Neovim のファイルは上書きせず、`E828` を出す）
- **マッピング**: `:map` `:noremap` `:unmap` `:mapclear` と、モード別の `n` `v` `x` `o` `i` `c`（`:nnoremap`、`:vmap`、`:iunmap` など）、`:map!`。`<leader>`（`:let mapleader = " "`）、`<Cmd>…<CR>`、`<Plug>(名前)`、`<Nop>`、`<silent>`、`<nowait>`、`<buffer>`（今のバッファだけのマッピング。`:autocmd FileType … nmap <buffer> …` でファイルタイプごとのキーにする）に対応。キーの途中まで打った状態では `timeoutlen`（既定 1000 ミリ秒）だけ続きを待つ。再帰する `:map` と再帰しない `:noremap` の区別、カウントの扱い（`3J` は `J` の中身の前に `3` が付く）、失敗したコマンドでマッピングやマクロの残りを打ち切る動きは Neovim と同じ。Neovim の既定のマッピング（`Y` → `y$`、`&` → `:&&<CR>`、`Ctrl-L` → `:nohlsearch`）も最初から入っていて、`:nunmap Y` で消せる。引数なしの `:nmap` は一覧を表示する（バッファのものが先で、`@` が付く）。`<expr>` と `<buffer=N>` は未対応
- **バッファごとのオプションと自動コマンド**: `tabstop` `softtabstop` `shiftwidth` `expandtab` `autoindent` `smartindent` `textwidth` `filetype` `commentstring` `fileformat` はバッファごとに持つ。`:set` は今のバッファと全体の値の両方を変え、`:setlocal` は今のバッファだけ、`:setglobal` は全体の値（新しいバッファの初期値）だけを変える。`filetype` はファイル名から決まり（名前は Neovim と同じ。`typescript`、`cpp` など）、`:set filetype=…` で変えると構文色と `commentstring` も変わる。`:autocmd` は `BufNewFile` `BufRead`（`BufReadPost`）`FileType` に対応し、ファイルのパターン（`*.yaml,*.yml`、`*.{c,h}`）やファイルタイプごとにコマンドを実行する。`:augroup` と `:autocmd!`、`++once` も使える。実行の順序は Neovim と同じ（ファイルを読んだときの自動コマンドが先、ファイルタイプの自動コマンドが後）
- **レジスタ**: 無名、`0`、`1`〜`9`、`-`、`a`〜`z`（大文字は追記）、`_`、`+` / `*`（`pbcopy` / `wl-copy` / `xclip` 経由でシステムのクリップボード）。`q` で記録したマクロは、Vim と同じく制御文字のまま入る（`<CR>` は `\r`）。バッファに貼ると `\r` は改行になる（Vim は `^M` という文字のまま貼る）。`:set clipboard=unnamedplus`（または `unnamed`）で、レジスタを指定しないヤンク・削除・貼り付けがシステムのクリップボードを使う
- **挿入モード**: `<Tab>` と `<BS>` は `softtabstop` `smarttab` `expandtab` `shiftwidth` に従う（インデントの中では `shiftwidth` の単位、それ以外は `softtabstop` の単位。`noexpandtab` なら空白をタブにまとめる。打ったばかりの空白は 1 つずつ消す）。自動インデント、`{` の後のインデント追加と `}` での戻し、`Ctrl-W` `Ctrl-U` `Ctrl-R {r}` `Ctrl-T` `Ctrl-D`、カウント付き挿入（`3ifoo<Esc>`）
- **Ex コマンド**: `:w :q :wq :x :wa :qa :e :e! :enew :bn :bp :b N :b 名前 :bd :ls :s :& :g :v :d :y :j :> :< :t :m :sort :norm :r :r !cmd :!cmd :{範囲}!filter :set :noh :reg :marks :delmarks :jumps :clearjumps :changes :cd :pwd :sav :up :f :undo :redo :earlier :later :map 系 :let mapleader :silent :source :setlocal :setglobal :autocmd :augroup :tabnew :tabclose などのタブページのコマンド`。`:filetype`、`:syntax on` / `off` は、Neovim と共有する kirirc のために受け付ける（ファイルタイプは常にファイル名から決める）。`:normal!` はマッピングを使わない。外部の整形ツールのためのコマンドは持たず、フィルタで通す（Terraform なら `:%!terraform fmt -`）。範囲は `% . $ N 'x '<,'> /pat/ ±N`
- **正規表現**: Vim の magic 構文（`\(\)` `\|` `\+` `\?` `\{n,m}` `\{-}` `\<\>` `\s\d\w\a\l\u\x` `\%(\)` `\c\C`）を Rust の regex に変換して実行する。`\v` を付けると、以降を Rust の構文として扱う。`&` / `\1` / `\r` による置換に対応。`ignorecase` / `smartcase`
- **日本語**: 全角文字の表示幅、ひらがな・カタカナ・漢字の切れ目で止まる単語移動（`w` `b` `e` `iw`）、全角空白（U+3000）の強調（背景を緑にする。`ideographicspace` オプションで、既定でオン。`:set noideographicspace` で消せる）
- **入力ソースの自動切り替え**（macOS）: im-select やプラグインの代わり。`imeauto`（kiri だけのオプション、既定はオフ）を入れると、挿入モードやコマンド行（`:` `/`）からノーマル・ビジュアルモードに戻ったとき、挿入モードに入ったとき（挿入モードはいつも英数で始まる）、起動したとき、端末にフォーカスが戻ったときに、入力ソースを英数（`imeabc`、既定は `com.apple.keylayout.ABC`。「U.S.」を使っているなら `com.apple.keylayout.US`）に切り替える。macOS の入力ソースの API を直接呼ぶ（最初に使ったときに読み込むので、オフなら起動に何も足さない）。`imecmd` に外部のコマンドを書くと、API の代わりにそれをシェルで実行する（別のスレッドで動くので、打鍵を待たせない。`%s` は切り替える先の入力ソースの名前）。例: `silent! set imeauto imecmd=macism\ %s`。macOS 以外では `imecmd` があるときだけ動く。ノーマルモードで打った全角の英字（`ｊ` など）は、Neovim と同じく半角のキーとしては扱わない（使いたいときは `nnoremap ｊ j` のように書く）
- **ファイル**: 改行コード（LF / CRLF）を保持、末尾の改行の扱いは Vim と同じ（空のファイルと「空行 1 行」を区別する）、`:set fileformat=unix` / `dos` で変えられる、一時ファイルに書いてから rename する保存（シンボリックリンクの先と権限を保つ）、不正な UTF-8 は置換文字に変えて読み込む
- **外で変わったファイル（gaslight）**: エージェントや `git checkout`、別のエディタが開いているファイルを変えたら知らせる。読んだとき・書いたときのファイルの時刻と大きさを覚えておき、バッファに切り替えたとき、端末にフォーカスが戻ったとき、`:checktime` のときに 1 回だけ調べる。変わっていて、バッファに変更がなければ読み直し（`autoread`、既定でオン。読み直しは `u` で戻せる）、そうでなければ Vim と同じ W11 / W12 / W13 の警告を出す。中身が同じなら（`touch` だけなら）黙っている。外で変わったファイルに `:w` で上書きするときは、Vim と同じく `(y/n)` で聞く（画面がないときはエラーにし、`:w!` で書ける）。`:Gaslight` は、読んだときの中身と今のファイルの差分と、ファイルと保存していない変更の差分を、それぞれ新しいタブページの差分モードで見せる。自動で調べるのは `gaslight`（kiri だけのオプション、既定でオン）で切れる。kiri のメッセージは `humor`（kiri だけ、既定でオン）で遊び心のある言い回しになり、切ると素っ気ない言い回しになる（Vim の警告の文はどちらでも変わらない）
- **配色（`:colorscheme` / `:highlight`）**: 画面の色はすべて、Vim と同じ名前の強調グループ（`Normal` `Comment` `String` `Statement` `Type` `LineNr` `CursorLine` `StatusLine` `Search` `Visual` `NonText` `Whitespace` `DiffAdd` など）と、kiri だけのグループ（`KiriFog` `:Fog`、`KiriFogOfWar` `:FogOfWar`、`KiriDeepFog` 深い霧、`KiriIdeographicSpace` 全角空白、`KiriMark` マーク、`KiriSignError` `KiriSignWarning` `KiriSignInfo` サイン、`KiriMarked` 一覧の印、`KiriModeNormal` などステータス行のモード、`KiriAgentsWaiting` 人を待っている Claude Code の数）から取る。`:highlight {グループ} ctermfg= ctermbg= cterm= guifg= guibg= gui=`（`bold` `italic` `underline` `undercurl` `reverse` `standout` `strikethrough` `NONE`）、`:highlight {グループ}` で今の値を見る、`:highlight` で一覧、`:highlight clear [グループ]`、`:highlight[!] [default] link {グループ} {先}`。動きとエラーは Neovim と同じ。配色は組み込みの `default`（kiri のいつもの色）と `desert`（Neovim の desert と同じ色）で、`:colorscheme desert` で切り替え、`:colorscheme` で今の名前を見る。配色のファイル（Vim script / Lua）は読まない。`termguicolors` を入れると `gui` の色を 24 ビットの色で、切ると `cterm` の色（256 色の番号）で描く。既定は環境変数で決め、`COLORTERM` が `truecolor` / `24bit` ならオン、ターミナル.app ならオフ（端末には問い合わせない）。片方の色しかないグループはそちらで描き、`gui` の色しかないときは 256 色のうち最も近い色にする
- **表示**: 長い行の折り返し（`wrap`、既定。全角文字が入らないセルは `>`、収まらない最後の行は `@@@`、画面より長い行の途中からの表示は `<<<` で、Neovim と同じ。`nowrap` なら横スクロール）、`list` と `listchars`（`eol` `tab` `trail` `lead` `space` `nbsp`。タブの上のカーソルは先頭のセルに置く）、行番号、相対行番号、シンタックスハイライト（Rust、C/C++、Go、JS/TS、Python、Elixir、sh、Lua、TOML、YAML、JSON、SQL、Terraform / HCL、Markdown、Mermaid、diff）、検索結果の強調、インクリメンタルサーチ、カーソル行の強調、前のフレームとの差分だけを描画（synchronized update でちらつかない）、モードごとのカーソル形状、ブラケットペースト
- **霧（`:Fog` / `:FogOfWar`）**: `:Fog` は、カーソルの行と上下 5 行ずつの外を霧に沈め、カーソルについて動く（ファイルの端では晴れる行が減る。数えるのはバッファの行）。`:Fog 3` は上下 3 行ずつを残す。`:Fog paragraph` はカーソルのある段落（空行で区切られた行）を、`:Fog indent` はカーソルの行と同じインデントのかたまりと、それを開く行・閉じる行（関数の本体と、その頭と終わり）を残す。引数なしの `:Fog` が何を残すかは `fogfocus`（kiri だけ。数、`paragraph`、`indent`。既定は `5`）で選ぶ。ビジュアルモードで打つ（`:'<,'>Fog`）と、選んだ行の外を霧にする。もう一度 `:Fog` と打つと晴れる。`:FogOfWar` は、それから先、まだ見ていない行を霧とし、カーソルが近づいた行（`'fogfocus'` の範囲。既定は上下 5 行ずつ）を晴らす（ゲームの戦場の霧と同じく、スクロールで窓に入ってきただけの行は霧のまま）。読んだ割合はステータス行に `[read 62%]` と出る。読んだ後で変わった行は霧に戻る（エージェントが変えた行は、画面の中でも、人が次のキーを打つまで霧に沈んで見える）。記録は行の範囲で持ち、行の追加や削除についていく。もう一度打つと止まり、霧は晴れる。メッセージは `humor` に従う。霧の描き方は `fogstyle`（kiri だけ）で選ぶ: `image` は文字をそのままの色で描き、その上に半透明の霧の画像を重ねる（Ghostty などの Kitty の画像の方式の端末）。`cells` は霧の中の文字を淡くし、背景に斑点を置く。`flat` は霧の中の文字を淡い色にするだけ。既定の `auto` は、画像を出せる端末なら `image`、ほかでは `cells`。`image` の霧は `fogdrift`（kiri だけ、既定でオン）でゆっくり流れる。色は霧ごとに分かれていて、`:Fog` は `KiriFog`、`:FogOfWar` は `KiriFogOfWar`、深い霧は `KiriDeepFog`（同じ行では深い霧、`:FogOfWar`、`:Fog` の順に勝つ）
- **休憩の後に戻る（brain fog）**: 変更の履歴（`g;` で古い方へ、`g,` で新しい方へ、`:changes` で一覧）は Neovim と同じ規則で記録する（バッファごとに 100 件。近い場所の変更は 1 件にまとめ、行の追加や削除についていく）。`:BrainFog` は、今の状況を上の分割に出す: 最後に編集した場所（新しい順に、ファイル・行・その行の文）、保存していないバッファ、このセッションで足した TODO / FIXME の行、最後の検索と Ex コマンド、記録中のマクロ、最後の編集からの時間。項目の上で `<CR>` を押すと、そこへ移る。ファイルを閉じたとき（バッファを消したとき、kiri を終えたとき）にカーソルの位置と最後の編集の時刻を `~/.local/state/kiri/brainfog.json` に書き、次に開いたときにそこへ戻って「you were here 3 days ago」と知らせる。`brainfog`（kiri だけのオプション、既定でオン）で切れる。Neovim の ShaDa と同じく、`--clean`、`--embed`、`--headless` では読みも書きもしない
- **Mermaid の図（`:Diagram`）**: `.mmd` / `.mermaid` のファイル（ファイルタイプ `mermaid`）なら全体を、Markdown ならカーソルのある ```` ```mermaid ```` のブロックを、`diagramprg`（kiri だけのオプション、既定は `mmdc -i %i -o %o`。`%i` は図の元のファイル、`%o` は画像）で PNG の画像にして開く。端末が画像を出せるなら（Ghostty。`imageprotocol`）kiri の右の窓に出し（カーソルは元の窓のまま）、そうでなければ `openprg` のアプリで開く（ターミナル.app は端末の中に画像を出せないため）。描くのは別のスレッドで、その間は「drawing…」と出る。画像は `$XDG_CACHE_HOME/kiri/diagrams`（なければ `~/.cache/kiri/diagrams`）に、元とプログラムから作った名前で置くので、前に描いた図はすぐに開く。一度描いた `.mmd` のファイルは、書くたびに同じ画像へ描き直す（読み直すビューアと kiri の窓ならついてくる）。`mmdc` がなければ、エラーにせず、図の元をポップアップに出して入れ方（`npm i -g @mermaid-js/mermaid-cli`）を知らせる。`diagramtext`（kiri だけ、既定は空）に図を文字で描くプログラム（`mermaid-ascii` など。図の元を標準入力で受け取る）を書くと、Markdown のプレビューは図をその文字で見せる

- **Markdown のプレビュー（`:Preview`）**: 今のウィンドウの右に、そのバッファを整えて見せる読むだけのウィンドウを開く（`<Plug>(kiri-preview)`。既定のキーはない）。もう一度打つと（どちらのウィンドウでも）閉じる。HTML・画像・PDF のバッファでは、窓を作らずにそのファイルを `openprg` で開く（ブラウザやビューア。開くのはディスクに書いたもので、書いていない変更があればそう言う）。見出し（段の数だけ `#` を残し、段ごとの色の太字）、強調・打ち消し・コード、リンク（文字の後に URL を淡く）、入れ子と番号のリスト、引用、横線、言語の色で塗ったコードのブロック、表示の幅で列をそろえた表（全角の文字も）を、端末で描ける形で見せる。画像 `![説明](path)` は「image: path (幅×高さ)」の 1 行になり（PNG / JPEG / GIF のヘッダーから読む）、その行で `<CR>` を打つと `openprg`（kiri だけのオプション。既定は macOS で `open`、ほかで `xdg-open`。`qlmanage -p` や `code` も使える）のアプリで開く。```` ```mermaid ```` のブロックは、端末が画像を出せて前に描いた図ならその画像を、でなければ `diagramtext` があれば図を文字で描き、なければ元をコードとして見せる（`<CR>` で `:Diagram` と同じく画像を開く）。端末が画像を出せるときは、プレビューのある Markdown のファイルを書くと、まだ描いていないブロックを `diagramprg` で描く（打つたびには描かない）。打つたびに作り直し（1 万行の Markdown で 1 回 3ms ほど）、元のウィンドウの先頭の行についてスクロールする。色は `KiriPreviewHeading1`〜`6` `KiriPreviewCode` `KiriPreviewLink` などのグループ
- **画像**: 画像のファイル（PNG / JPEG / GIF / WebP / BMP と PDF。拡張子ではなく先頭のバイトで見分ける。SVG はテキストのまま）を開くと、中身をテキストとして読まず、ファイルの名前、形式、縦横の画素数、大きさを出すバッファになる。このバッファは変えられず、`:w` しても画像のファイルには何も書かない（ほかのファイルへの `:w` はエラー）。`<CR>` で `openprg` のアプリで開く。`gx` は Neovim と同じく、カーソルの下のパスや URL を開く（Markdown ではリンクや `![](path)` の行き先、ディレクトリの一覧では項目、ビジュアルモードでは選んだ文字。キーは `<Plug>(kiri-open-external)` への既定のマッピング）。Ghostty と Kitty では、PNG を端末の中に描く（画像のバッファでは情報の下、Markdown のプレビューでは画像の行の下）。`imageprotocol`（kiri だけのオプション、既定は `auto`）が `auto` なら環境変数で Ghostty / Kitty と分かったときだけ描き、ターミナル.app や VS Code では描かない。`kitty` で必ず描き、`none` で描かない。描くのは Kitty の画像の方式で、ファイルのパスを端末に渡し、画像を文字のマス（Unicode のプレースホルダ）に結びつけるので、スクロールや分割にそのまま乗る。端末に問い合わせて待つことはしない
- **Ghostty の分割で対話するプログラムを動かす（`:Ghostty`）**: kiri の端末の上に Ghostty の分割を開き（中はシェル）、kiri の一番上に入力欄の窓を開く。入力欄の窓を閉じると分割も閉じる（kiri を終えたときも）。分割は表示だけでフォーカスせず、入力欄で書いたものを `<CR>`（ノーマルモードでも挿入モードでも）で分割へ送って実行する（Ghostty の AppleScript を `osascript` で走らせる。打ちかけの行を `Ctrl-U` で消し、文字を貼り付け、Enter をキーで送る）。入力欄は Vim の操作で編集でき、`<C-p>` / `<C-n>` で送ったものをたどれる。`:GhosttyRun`（`<Plug>(kiri-ghostty-run)`）はどのバッファからでも今の行や選択範囲を送り、`:Claude` は新しい分割で Claude Code を起動し（kiri がまだ聞いていなければ先に聞き始め、プラグインがこのセッションを使う）、`:Agent {コマンド}` はほかの AI のエージェント（`:Agent agy` など）を同じように起動し、`:GhosttyLog` は分割のスクロールバックをファイルのないバッファで開く。Tab 補完、`Ctrl-C`、`top`、パスワードは素通しモード（`<Plug>(kiri-ghostty-passthrough)`。打ったキーをそのまま送る。`<C-\><C-n>` で戻る）で打つ。`Ctrl-C` だけなら `<Plug>(kiri-ghostty-interrupt)`。入力欄のノーマルモードの `<C-u>` `<C-d>` `<C-b>` `<C-f>` `<C-y>` `<C-e>` `gg` `G` は、入力欄ではなく真上の分割をスクロールする（フォーカスは kiri のまま。Claude Code の流れた出力をさかのぼる）。これらは入力欄のバッファのマッピングで、入力欄のファイルタイプ `kiriinput` の自動コマンドで変えられる（例: `autocmd FileType kiriinput nmap <buffer> j <Plug>(kiri-ghostty-scroll-line-down)`）。既定のキーはない（例: `nmap <leader>t <Plug>(kiri-ghostty-open)`、`nmap <leader>r <Plug>(kiri-ghostty-run)`、`xmap <leader>r <Plug>(kiri-ghostty-run)`）。Ghostty でない端末ではメッセージが出るだけ。初回は macOS が Ghostty の操作の許可を尋ねる
- **Ghostty にマスを並べる（`<Plug>(kiri-grid-agents)`）**: キー 1 つで、Ghostty の窓を `ghosttygrid`（kiri だけのオプション。既定は `cccc/kksl`: 上の段にエージェントが 4 つ、下の段に kiri の編集領域、管理用のマス、見張りのマス）の形に一度に分ける。エージェントのマスで起動するものは `gridagents`（kiri だけのオプション。既定は `claude`。`set gridagents=claude,agy` で Claude Code と Antigravity を混ぜて並べる）。エージェントのマスと見張りのマスは、すぐ下に専用の入力欄を持ち、入力欄はそれぞれが小さな kiri（`kiri --input-for`）なので、Vim の操作と自分のマッピングで指示を書いて、そのマスへ送れる。`Ctrl-W h/j/k/l` で窓の端から隣のマスへ 1 マスずつ移り、フォーカスはいつも kiri（入力欄か編集領域）にあって、プログラムの分割には移らない。`<Plug>(kiri-grid-shell)` はエージェントの代わりにシェルを並べる（前の名前の `<Plug>(kiri-grid-claude)` も `<Plug>(kiri-grid-agents)` と同じに使える）。`:GhosttyGridClose` と kiri を終えたときに、全部を閉じる。kiri がまだ聞いていなければ、先に聞き始める（`:Listen`。マスの kiri がそのソケットにつなぐ）
- **分割をタブページに結びつける（feature `tabzoom`）**: `--features tabzoom` でビルドした kiri だけ（既定のビルドでは、分割とマスはどのタブページでもそのまま見える）。Ghostty の分割と並べたマスは、それを開いたタブページのもの。ほかのタブページ（`:tabnew`、`gt`）にいる間は、kiri の端末を Ghostty の窓いっぱいに広げて分割を隠し（中のプログラムは動き続ける）、戻ると元の並びに戻す。エージェントと話す作業場と、画面全体を使う編集の作業場を `gt` / `gT` で行き来できる（`:help :Ghostty` のページの「タブページ」）
- **Claude の会話をプロジェクトに残す（`claudelog`）**: kirirc に `silent! set claudelog` と書くと（kiri だけのオプション、既定はオフ）、kiri のプラグインのフックが、Claude Code の会話を応答が終わるたびに `.kiri/claude/` へ Markdown で書き出す。並べたマスごとに `<並べた日時>/cell-<マス>.md`、並べていないセッションは `<日付>/session-<id>.md`。元は画面ではなく Claude Code 自身の記録で、人の指示と Claude の文章はそのまま、道具の呼び出しは 1 行。書いたファイルを kiri で開いていれば読み直し、最後の行にいれば `tail -f` のようについていく。Antigravity（`agy`）の会話も、その記録から同じ形で書き出す。git に入れるかは人が決める
- **Claude Code の IDE 連携（`:ClaudeCode`、feature `claude`）**: claudecode.nvim の代わり。`--features claude` でビルドした kiri だけ。`:ClaudeCode` で `127.0.0.1` の空いているポートに WebSocket のサーバーを立て（WebSocket は自前で書いていて、crate は増えない）、自分だけが読めるロックファイル `~/.claude/ide/{ポート}.lock`（接続のときに確かめる鍵が入る）を書く。別の端末で動かした Claude Code から `/ide` でつなぐ（`:Claude` で起動したものは最初からつながる）。もう一度打つか kiri を終えると止まり、ロックファイルを消す。`:ClaudeCodeAdd {ファイル} [始め [終わり]]`、`:[範囲]ClaudeCodeSend`、`<Plug>(kiri-claude-send)`（ノーマルモードはカーソルの行、ビジュアルモードは選んだ行。既定のキーはない。[サンプル](doc/ja/kirirc.example)では `<leader>e`）で、ファイルや行を Claude に渡す。渡すのは本文ではなく `@src/editor.rs#L512-540` のような参照で、ファイルのないバッファからは渡さず、空行だけなら何も渡さない。Claude は kiri でファイルを開き、今の選択と開いているファイルを読み、保存でき、kiri は選択やカーソルが動くたびに Claude に知らせる。Claude が変更を提案すると、新しいタブページにファイルと提案を左右に並べた差分モードで開く。提案の側を書き換えてもよく、`:ClaudeCodeDiffAccept` で受け入れると Claude がファイルに書き、`:ClaudeCodeDiffDeny` かタブページを閉じると断る。Claude が kiri を道具として使う MCP のブリッジ（下の「[AI のエージェントから使う（MCP）](#ai-のエージェントから使うmcp)」）とは向きが逆で、両方を一緒に使える。詳しくは `:help :ClaudeCode`
- **言語サーバー（`'lsp'`、feature `lsp`）**: `--features lsp` でビルドした kiri だけ。kirirc に `silent! set lsp` と書くと（kiri だけのオプション、既定はオフ）、`'lspservers'`（既定は `rust:rust-analyzer`）にサーバーのあるファイルタイプのファイルを開いたときに、そのサーバーをプロジェクト（`.git` のあるディレクトリ）ごとに起動する。サーバーは保存していない変更も含めた今の中身を見る。問題はサインの列に `E` `W` `I` `H` で出て、カーソルの行のものはメッセージの行に出る。キーは Neovim 0.12 と同じで、`<C-]>`（ヘルプの外）で定義、`grt` で型の定義、`gri` で実装へ移り（いくつもあれば quickfix）、`grr` で参照を quickfix に入れ、`]d` `[d` `]D` `[D` で診断へ移る。`K` は型と説明をポップアップに出し、`grn` はシンボル（変数、関数、型など）の名前を使っている所すべてで変え（シンボルの名前の変更。開いていないファイルも裏で開いて、ファイルごとに Undo の 1 手順）、`gra` はコードアクションをポップアップから選ばせ、`gO` はファイルのシンボルを絞り込めるポップアップに並べる。画面では答えを待たずに打ち続けられる。`:lsp` で動いているサーバーを見て、`:lsp enable|disable|stop|restart` で切り替える。まだないのは、入力中の補完と整形。詳しくは `:help :lsp`

`:set` で変えられる項目: `number relativenumber tabstop shiftwidth expandtab autoindent smartindent ignorecase smartcase hlsearch incsearch wrapscan scrolloff syntax cursorline splitbelow splitright startofline wrap textwidth undofile undodir timeout timeoutlen softtabstop smarttab list listchars fileformat clipboard filetype commentstring ideographicspace deepfog showmarks showagents makeprg errorformat lint signcolumn termguicolors imeauto imeabc imecmd autoread humor fogfocus fogstyle fogdrift gaslight brainfog claudelog explorerdotfiles diagramprg diagramtext openprg imageprotocol lsp lspservers scrollbind cursorbind diff foldmethod foldenable foldlevel foldignore foldminlines foldnestmax foldmarker foldcolumn`（`belloff` と `mouse` は受け付けるだけ。`ideographicspace` `deepfog` `showmarks` `showagents` `lint` `imeauto` `imeabc` `imecmd` `humor` `fogfocus` `fogstyle` `fogdrift` `gaslight` `brainfog` `claudelog` `diagramprg` `diagramtext` `openprg` `imageprotocol` `lsp` `lspservers` は kiri だけのオプションなので、Neovim と共有する kirirc では `silent! set noideographicspace` のように書く）。値の中の空白は `\ ` と書く（`commentstring=--\ %s`）。既定値は Neovim 寄りです（`number`、`expandtab`、`sw=4`、`ignorecase smartcase`、`scrolloff=3`、`J` で空白を 1 つだけ入れる、`nostartofline` で `G` や `dd` の後も列を保つ）。

## Vim との互換性の検証

[tools/vim_compat.py](tools/vim_compat.py) は、同じテキストに同じキー入力を与えて、Neovim 0.12 と kiri の結果を比べます。比べるのは、書き出したファイル（バイト単位）、カーソルの位置、レジスタの中身です。1566 ケースを用意しています（削除・変更・ヤンク・ペースト・Undo・`.`・ビジュアル・テキストオブジェクト・検索・Ex コマンド・正規表現・日本語・CRLF・マッピング（Neovim と kiri に同じ kirirc を読ませる）・マクロ・空のファイル・ウィンドウの分割など）。

```sh
python3 tools/vim_compat.py target/release/kiri
# kiri == Neovim (file, cursor, registers): 1561/1566  (5 known, 0 unexpected)
# Vim (:normal, file only) != Neovim: 442/1566
```

Vim と Neovim で挙動が違う所は Neovim に合わせる方針なので、合否は Neovim との比較で決めます。Neovim は `nvim --embed` で起動し、キーを RPC（`nvim_input`）で送ります。打ったキーとして扱われるので、Undo のまとまり方などが対話的に使ったときと同じになります。既知の差（`KNOWN`）以外に一致しないケースがあると、終了コードが 1 になります。GitHub Actions でも、バージョンを固定した Vim と Neovim で毎回回しています。

Neovim と違うことを承知で残す差は、理由を付けてスクリプトの `KNOWN` に載せます。今は次の 3 件です。

- インデントの途中（列 0 以外）から `gc}` のように「次の行の先頭で終わるモーション」でコメントを切り替えると、Neovim は何もしませんが（組み込みの `gc` の不具合と見ています）、kiri はその行をコメントにします
- ほかのファイルにあるファイルのマークへのオペレータ（`d'A`）は、Vim と同じく失敗します（`E20`）。Neovim はそのファイルに移って、そこで同じ行からオペレータを当てます
- 3 行の手動の折りたたみの真ん中の行を `dd` して `u` すると、Neovim は 1 行の折りたたみを残しますが、kiri は Vim と同じく 3 行の折りたたみに戻します（Neovim も 5 行の折りたたみならそうします）

Vim は参考として、キーを `:normal` で流し、書き出したファイルだけを比べます。`:normal` の中の変更は 1 つの Undo ブロックになり、モーションが失敗するとそれ以降が中断されるので、433 件で Neovim と結果が分かれます（多くは Undo やマクロを使うケースと、Vim にない `gc` のケース）。

## 外部からの操作（RPC）

エディタ本体（バッファ、モーション、キーのパーサ、Ex コマンド、検索）は端末に依存しない作りです。そのため、テスト・ヘッドレス実行・RPC から同じコードを動かせます。

1 行に 1 つの JSON を送ると、1 行の JSON が返ります。位置は 0 始まりの `{line, col}` で、`col` は Unicode のスカラー値の数です。

```sh
$ printf '%s\n' '{"id":1,"method":"get_lines","params":{"start":0,"end":2}}' | kiri --embed file.py
{"id":1,"result":{"lines":["def add(a, b):","    return a + b"],"start":0,"version":2}}
```

| メソッド | 引数 | 内容 |
|---|---|---|
| `state` | | モード、ファイル、カーソル、`version`、変更の有無、ファイルタイプ（`filetype`）、Undo ツリーの状態の番号（`undo.seq` が今、`undo.last` が最新。`:undo N` の N）、行数、メッセージ、バッファの一覧、タブページ（`tab` は今の番号、`tabs` は数）、今のタブページのウィンドウの一覧（`window` は今のウィンドウの id、`windows` は各ウィンドウのバッファ・カーソル・表示位置・画面上の位置と大きさ） |
| `get_lines` / `get_text` | `start`, `end`, `path`? | 行の配列 / 全文（どちらも `version` 付き） |
| `set_lines` | `start`, `end`, `lines`, `path`?, `expect`?, `if_version`? | 行 `[start, end)` を置き換える（`start == end` で挿入、`lines: []` で削除、`start == line_count` で末尾に追加） |
| `edit` / `insert` | `start`+`end` / `at`, `text`, `path`?, `expect`?（`edit` だけ）, `if_version`? | 文字の範囲を置き換える / 挿入する |
| `edits` | `edits`（`{start, end, text, expect?}` の配列）, `path`?, `if_version`? | 複数の `edit` をまとめて行う。位置はどれも適用前のもの。全部が通るか、1 つも通らないかのどちらかで、Undo は 1 手順になる |
| `undo` / `redo` | `path`?, `if_version`? | そのバッファの Undo を 1 手順戻す / やり直す（`u` / `Ctrl-R` と同じく、誰の変更でも新しいものから）。動いたかを `moved` で返す（戻すものがなくてもエラーにしない） |
| `keys` | `keys`, `remap`? | Vim の表記でキーを送る（`"ggdd"`, `"ihello<Esc>"`）。kirirc のマッピングは通さず、`kiri --clean` と同じ意味で実行する（組み込みの `Y` や `gc` は効く）。`remap: true` を付けると、利用者のマッピングを通す |
| `ex` | `cmd` | Ex コマンドを実行する（エラーは RPC のエラーとして返る） |
| `search` | `pattern`, `limit`?, `path`? | 一致した箇所の一覧 |
| `open` | `path`, `background`? | ファイルを開く。`background: true` なら、画面を切り替えずにバッファの一覧に加えるだけ |
| `save` | `path`?, `as`? | 保存する。`path` はそのファイルのバッファを保存し、`as` は今のバッファを別の名前で書く |
| `set_cursor` / `quit` | | カーソルを動かす / 終了（`force`） |
| `registers` | | 中身のあるレジスタ（`"` `0`〜`9` `-` `a`〜`z`）の `{text, linewise, blockwise}` |
| `fog` | `enter`?, `clear`?, `path`?, `join`?, `leave`? | deep fog（下の「深い霧」）。`enter: true` で霧を立て、`clear: true` で晴らす。どちらの場合も、霧が立ってから変わったファイルと、追加・削除した行の数（`files`）を返す。`path` を付けるとそのファイルの差分（unified 形式）、`clear` のときは全ファイルの差分（`diff`）も返す。`join: true` は霧に加わり（霧がなければ立てる）、加わっている数（`members`）を返す。`leave: true` は霧から抜け、まだ残りがいれば `last: false`、最後なら `last: true` と `clear` と同じ答えを返す（下の「対等なセッション」） |
| `hello` | `name`?, `role`? | `--listen` のセッションに名乗る。`role` は `agent`（既定）か `viewer`（見るだけの窓。数に入れない）か `lookout`（下の「見張り」。数に入れず、変える要求はすべて 403 で断る）か `resident`（kiri の画面の外で編集する人。ハブのブラウザの編集画面など。書けるが、エージェントの数に入れない） |
| `agents` | | 今つながっている接続の一覧（名前、役割、つないだ時刻、何秒動いていないか `idle_s`、最後に `path` で触ったファイル。見張りの行には今の報告 `report`）。切れた接続は忘れる |
| `report` | `items` | 見張りが今見つけている問題の一覧を置き換える。項目は `{path, line, col, severity, text}`（`line` `col` は 1 から、`severity` は `error` `warning` `info`）。接続が切れたら消える |
| `help` | `topic`?, `lang`? | ヘルプの項目を Markdown で返す（`text`）。いくつも一致すれば名前の一覧（`matches`）、`topic` がなければ目次。`lang` の既定は `en`（`helplang` は見ない） |
| `toggles` / `toggle` | — / `name`, `on`? | 切り替えられるもの（`:Toggles` の一覧）と今の状態 / 1 つをオン（`on: true`）、オフ（`false`）、反転（`on` なし）にする。コマンドを打ったときと同じに動き、後の状態を返す。`toggles` は待っているものの数（`notices`）も返す |
| `subscribe` | | 今の状態を返し、以後、変更のたびに `{"method":"changed","params":<state>}` が届く（通知は `--listen` のときだけ）。接続の一覧が変わると `{"method":"agents_changed","params":{"agents":[…]}}` も、切り替えが変わると（キーでも、ほかの接続からでも）`{"method":"toggled","params":{"changed":[名前…],"toggles":[…]}}` も届く |

**複数のエージェントが、画面の前の人と並んで 1 つのセッションで編集する前提の作り**です。

- **`path` でファイルを指定します。** 読むメソッドにも書くメソッドにも付けられます。まだ開いていないファイルは、**人が見ている画面を切り替えずに**裏で開きます（バッファの一覧には加わります）。`path` を省くと、画面に出ているバッファが対象です。`path` を付けた書き込みの応答は、そのバッファの `path` `version` `modified` `line_count` だけです（画面の状態は返しません）。
- **`expect` で、書き換える範囲だけの競合を確かめます。** `set_lines` と `edit` に、その範囲について前に読んだ中身を渡します（行の配列か文字列）。範囲の今の中身が違うときだけエラー 409 になり、ほかの場所が変わっていても通ります。409 の応答の `error.data` に、範囲の今の中身（`lines`）と `version` が入るので、読み直さずにやり直せます。
- 書き込みのメソッドに `if_version` を付けると、バッファのどこかがその version から変わっていた場合にエラー 409 で拒否します（バッファ全体で確かめたいとき用）。
- 変更の通知（`subscribe`）は、画面に出ていないバッファが変わったときにも届きます。どれが変わったかは、`buffers` の各 `version` で分かります。
- 範囲外の位置を指定するとエラー 400 になります。黙って丸めることはしません。
- RPC による編集は、1 回の呼び出しで 1 つの Undo ステップになります。人が挿入モードで打っている途中に届いた編集も、人の打った分とは別のステップになります。画面で編集している人のカーソル位置は、その編集に合わせてずらします。同じバッファを表示しているほかのウィンドウも、同じ文の上に留まります。

[tools/agents_demo.py](tools/agents_demo.py) では、画面で人が入力している同じバッファに 2 つのエージェントがソケットから書き込み、version の衝突・再試行・変更通知、画面に出ていないファイルの編集（`path`）、同じ行を取り合ったときの `expect` の 409 とやり直しが起きる流れを再現しています。macOS では Unix ソケットのパスは 104 バイトまでなので、短いパスを指定してください。

### AI のエージェントから使う（MCP）

Claude Code などのエージェントは、外部の道具を MCP（Model Context Protocol）で呼びます。[plugin/kiri_mcp.py](plugin/kiri_mcp.py) は、その呼び出しを kiri の RPC に変えるブリッジです（Python の標準ライブラリだけで動きます）。

#### Claude Code のプラグイン

Claude Code には、ブリッジ・使い方（スキル）・作業用のエージェントをまとめたプラグイン（[plugin/](plugin/)）で入れます。このリポジトリ自体がプラグインの配布元です。前提は、`kiri` が PATH にあることと `python3` です。

```sh
# いつも読み込む（どのディレクトリで claude を起動しても使える）
claude plugin marketplace add /path/to/kiri      # このリポジトリ（手元のディレクトリ）
claude plugin install kiri@kiri --scope user

# 開発中: 入れずに、ディレクトリをそのまま読む（入れたものより優先される）
claude --plugin-dir /path/to/kiri/plugin
```

手元のディレクトリを配布元にした場合、プラグインはその場所から読まれるので、直したものが次のセッションから効きます（動いているセッションでは `/reload-plugins`）。道具の名前は `mcp__plugin_kiri_kiri__kiri_read` のようになります。

- **使わないセッションでは何も起こさない**: ブリッジは Claude Code と一緒に起動しますが、kiri につなぐのは最初に道具が呼ばれたときです。
- **共有のセッションを自分で見つける**: `kiri --listen` は、ソケットの場所と作業ディレクトリを `~/.local/state/kiri/sessions/<pid>.json`（`$XDG_STATE_HOME` があればその下）に書き、終わるときに消します。ブリッジは、環境変数 `KIRI_SOCKET` があればそのセッションを使い、なければ Claude Code の作業ディレクトリと同じか、それを含むディレクトリのセッションを選びます（いちばん近いもの、次に新しいもの）。なければ、自分専用の `kiri --embed` を起動し、最初の道具の結果に「共有の kiri がなく、人にはこの編集が見えない」と 1 行添えます（`kiri_list_buffers` にも、共有か専用かが出ます）。
- **今の状態を kiri に知らせる（フック）**: 指示を送った・道具が走った（作業中）、許可を求めた（許可を待っている）、応答が終わった（返事を待っている）、セッションが終わった、を Claude Code のフック（`plugin/kiri_hook.py`）が作業ディレクトリの kiri に送ります。kiri は今の状態だけを持ち、人を待っているセッションの数をステータス行のエージェントの数の横に黄色で `!2` のように出します。kiri がなければ何もせずに終わります。
- **kiri の道具で編集するよう伝える**: 共有の kiri が見つかったときだけ、フックが会話の始め（`SessionStart`。Claude Code を先に起動していれば、kiri が見つかった後の最初の指示）に「人と kiri を共有しているので、Read / Edit / Write ではなく kiri の道具で読み書きする」と短く伝えます。kiri がなければ会話に何も足しません。標準の道具は禁じないので、必ず kiri の道具を使わせたいときは、そのプロジェクトの `.claude/settings.json` で Edit と Write を禁じます:

  ```json
  { "permissions": { "deny": ["Edit", "Write", "NotebookEdit"] } }
  ```
- **スキル**: `kiri`（往復を減らす使い方、断られたときの直し方）と `deep-fog`（霧を立てる → 子のエージェントに分ける → テスト → 晴らして差分を見る → まとめてコミット）と `lookout`（見張りの観点 `.kiri/lookout.md` に足す・直す。下の「見張り」）と `setup`（`/kiri:setup`。リポジトリごとの kiri の設定、`.kiri/git.json` と `.kiri/lookout.md` と `.gitignore` の行を、リポジトリの今のやり方から案にして、人が「よい」と言ってから書く。#202）。
- **エージェント**: `kiri:kiri-worker`。使える道具は kiri の編集の道具（と Grep、Glob）だけで、`kiri_fog`、`kiri_commit`、`kiri_agents` は持たない。`kiri:kiri-lookout` は読むだけの見張り（下の「見張り」）で、`KIRI_ROLE=lookout claude --agent kiri:kiri-lookout` で起動する。
- 同じ Claude Code の中のサブエージェントは、ブリッジを 1 つ共有します。そのため、エージェントごとのコミット（`kiri_commit`）が分かれるのは、エージェントを別の `claude -p` として起動したときだけです。サブエージェントで分けるときは deep fog を使います。

#### 手で登録する

```sh
# 人が見ている kiri に、エージェントをつなぐ（何人でもつなげる）
kiri --listen /tmp/k.sock main.py
claude mcp add kiri -- python3 /path/to/kiri/plugin/kiri_mcp.py --socket /tmp/k.sock

# 画面なしで、エージェント 1 つが自分用の kiri を使う
claude mcp add kiri -- python3 /path/to/kiri/plugin/kiri_mcp.py --embed /path/to/kiri
```

#### Antigravity（`agy`）から使う

同じ [plugin/](plugin/) が Antigravity CLI のプラグインでもあります（`plugin/.antigravity-plugin/plugin.json`。Claude Code の `.claude-plugin/` と並べて置いてあり、ブリッジ、フック、スキルは同じものを使います）。2026-11-27 に `agy` 1.5.18 で確かめました。

```sh
agy plugin install /path/to/kiri/plugin     # 消すときは agy plugin uninstall kiri
```

- 入るのは、ブリッジ（MCP のサーバー `kiri_kiri`、`plugin/mcp_config.json`）、フック（`plugin/hooks.json`）、ルール（`plugin/rules/kiri.md`。kiri の道具で読み書きすることをいつも伝える）、スキルです。エージェント（`kiri-worker`、`kiri-lookout`）は Claude Code の形なので、Antigravity は読み飛ばします
- フックが今の状態を kiri に知らせます。モデルを呼ぶ前と道具の後は作業中、始まったときと応答が終わったときは返事待ちです。Antigravity には「許可を待っている」と「セッションが終わった」のイベントがないので、許可待ちは出ず、`agy` を終えたら kiri が忘れます。共有の kiri が見つかったときは、始まったときに kiri の道具を使うように伝えます
- `~/.gemini/config/plugins/kiri/` に写して入るので、kiri を新しくしたら入れ直します
- Antigravity はプラグインの MCP サーバーをプラグインのディレクトリで起動するので、ブリッジは MCP の roots（Antigravity が答えるワークスペース）を作業ディレクトリにします。相対のパスと、共有の kiri を探す場所は、そこが基準です（`KIRI_SOCKET` があればそちらが先）
- ブリッジの使い方の案内（MCP の `instructions`）は、会話には入らず `~/.gemini/antigravity-cli/mcp/kiri_kiri/instructions.md` に置かれます。その代わりに、ルールが同じことを伝えます
- MCP の道具は、既定では呼ぶたびに許可を聞かれます（Antigravity の設定で変えられます）
- ブリッジは `agy` のプロセスをたどって名乗るので、`kiri --status` などには名前の後に `agy` と出ます（Ghostty に並べるときは `set gridagents=claude,agy`）

#### Codex CLI から使う

Codex CLI にはプラグインの形で入れず、ブリッジとフックを自分の設定に書きます（kiri は利用者の設定ファイルを書き換えません）。下の形は 2026-12-03 の Codex の文書に合わせたもので、**Codex CLI の実物ではまだ確かめていません**（#168）。

ブリッジは `~/.codex/config.toml`（信頼したプロジェクトなら `.codex/config.toml`）に MCP のサーバーとして書きます。Codex は MCP のサーバーに環境を名前で選んで渡すので、`KIRI_SOCKET` などは `env_vars` で渡します（`KIRI_SOCKET` は共有の kiri を先に探す場所、`KIRI_CELL` はマスの番号）。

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

- Codex は、書いたフックを人が確かめて信頼するまで走らせません。最初に Codex の中で `/hooks` を開いて信頼します（フックを書き換えたら、もう一度）
- フックが今の状態を kiri に知らせます。指示を送ったときと道具の後は作業中、許可を聞いているときは許可待ち、始まったときと応答が終わったときは返事待ちで、セッションが終われば kiri が忘れます。サブエージェントのイベントは見ません。共有の kiri が見つかったときは、始まったときに kiri の道具を使うように伝えます
- ブリッジとフックは `codex` のプロセスをたどって名乗るので、`kiri --status` などには名前の後に `codex` と出ます（Ghostty に並べるときは `set gridagents=claude,codex`、ハブの机では `+ AI` で Codex CLI を選びます）
- Codex の会話の記録は、Codex の文書で決まった形ではないとされているので、'claudelog' では書き出しません

#### 手元のモデル（Ollama）で使う

Ollama は Claude Code の話す形（Anthropic の Messages API）にそのまま答えるので、Claude Code を手元のモデルで動かせます（#74）。kiri の側は何も変わらず、プラグイン（道具、フック、スキル）、Ghostty のマス、`kiri --status`、`kiri_commit` がそのまま使えます。2026-11-27 に Ollama 0.40.18 と `gemma4:12b`（Apple M3 24GB）で確かめました。

`~/.zshrc` に関数を置きます。引数はモデルの名前（省くと `gemma4:12b`）で、残りは `claude` に渡します。

```sh
claude-local() {
  local m=${1:-gemma4:12b}; shift
  ANTHROPIC_BASE_URL=http://localhost:11434 ANTHROPIC_AUTH_TOKEN=ollama ANTHROPIC_API_KEY= \
  ANTHROPIC_MODEL=$m ANTHROPIC_DEFAULT_HAIKU_MODEL=$m ANTHROPIC_DEFAULT_SONNET_MODEL=$m ANTHROPIC_DEFAULT_OPUS_MODEL=$m \
  ENABLE_TOOL_SEARCH=false claude "$@"
}
```

```sh
claude-local                     # gemma4:12b で起動する
claude-local <モデル>            # ollama list にあるほかのモデルで
```

kiri の中からは `:Agent claude-local`、Ghostty に並べるときは `set gridagents=claude,claude-local`（マス 1 はいつもの Claude Code、ほかが手元のモデル）です。マスは、そのシェルに関数の名前を打ちます。

- **Ollama の文脈を長くします**。Ollama が読み込むモデルの文脈は既定で 4096 で、Claude Code の指示より短く、頭が切られます。サーバーを `OLLAMA_CONTEXT_LENGTH=32768` で起動します（確かめたのは `OLLAMA_CONTEXT_LENGTH=32768 ollama serve`。Ollama.app を使っているなら、その設定で文脈の長さを変えます）。長くするほどメモリを使い、遅くなります（`gemma4:12b` を 32768 で約 12GB）
- **道具の検索を切ります**（関数の `ENABLE_TOOL_SEARCH=false`）。Claude Code は MCP の道具を道具の検索の後ろに置くので、小さいモデルは kiri の道具を見つけられませんでした
- 小さな修正（1 か所の書き間違い、名前の変更）は直せました。同じ行がいくつもある編集では、断られた呼び出しを同じ形でくり返して止まらないことがあり、長い作業（テストを回しながら直す）は 1 往復に数分かかります。人が見ているときに使い、詰まったら止めます
- 道具の呼び方が Claude Code と合わないモデルもあります（`qwen3:8b` は小さな修正もできませんでした）
- 知らないモデルの名前だと Claude Code は警告を出しますが、動きます。表示される費用は Claude Code の見積もりで、何も払いません。ほかの認証を渡すので、claude.ai のコネクタは切れます
- `kiri --status` などには Claude Code として出ます（クラウドのものと区別しません）

| 道具 | 内容 |
|---|---|
| `kiri_list_buffers` | 開いているファイルと、それぞれの版 |
| `kiri_read` | ファイルを行番号付きで読む（保存していない変更も見える） |
| `kiri_replace` | ファイルの中に 1 か所だけある文字列を置き換える。`edits` で複数をまとめて送れる（全部通るか、1 つも通らないか） |
| `kiri_substitute` | 正規表現に一致した所をすべて置き換える。期待する件数（`count`）と違えば、何も変えずに一致した行を返す |
| `kiri_edit` | 行の範囲を、前に読んだ中身（`expect`）を添えて置き換える |
| `kiri_insert` | 指定した行の前に行を入れる |
| `kiri_write` | ファイル全体を書き込む（新しいファイルか、自分しか触っていないファイル）。前もって全体を読み、そのときの版（`version`）を渡す。その後にほかの誰も変えていないときだけ通る |
| `kiri_search` | 正規表現で探す |
| `kiri_save` | ディスクに書く（それまで編集は kiri の中だけにある）。編集の道具に `save: true` を付けると、同じ呼び出しで保存できる |
| `kiri_commit` | **自分が行った変更だけ**を git にコミットする。ほかのエージェントや人の変更は、コミットされずに作業ツリーに残る |
| `kiri_agents` | 今つながっているエージェントと、それぞれが最後に触ったファイル。エージェントを動かす側が使う |
| `kiri_fog` | deep fog を立てる・様子を見る・晴らす（晴らすと差分が返る）。エージェントを動かす側が使う。対等なセッションは加わる（`join`）・抜ける（`leave`）を使う |
| `kiri_wait_changes` | 誰かが変えるまで待つ（`--socket` のときだけ） |
| `kiri_help` | kiri のヘルプを引く（キー、Ex コマンド、オプション、deep fog、道具）。既定は英語で、`lang: "ja"` で日本語 |
| `kiri_lookouts` | セッションの見張りが今見つけている問題（`path` で 1 つのファイルのものだけ）。エージェントは終わる前やコミットの前に見る |
| `kiri_diagnostics` | 言語サーバーが今見つけている問題（保存していない変更も含めた中身について）。サーバーが最新の中身を見終えるまで待つ。`--features lsp` で入れた kiri で、`'lsp'` がオンのとき（ブリッジが自分で起動した kiri ではブリッジがオンにする） |
| `kiri_lsp` | 行と名前で示した場所の定義、型の定義、実装、参照（答えは `ファイル:行:列: その行`）、型と説明（`hover`）を言語サーバーに聞く |
| `kiri_report` | 見張りだけ（`--role lookout` か `KIRI_ROLE=lookout`）。今見つけている問題の一覧を置き換える。見張りのブリッジは、読む道具とこれだけを見せる |

`kiri_replace` と `kiri_edit` は、置き換える文字列が読んだときのままのときだけ通ります。ほかのエージェントが先に変えていたら断られ、今の中身が返るので、エージェントはそれを見て考え直します。行番号は、エディタの表示と同じく 1 から数えます。正規表現は Python の書き方です。

複数のエージェントが同じファイルを同時に編集しても、コミットはエージェントごとに分けられます。ブリッジはエージェントごとに 1 つ動いていて、自分が通した編集を覚えています。`kiri_commit` は、`HEAD` のファイルに自分の編集だけを当てたものをコミットします（kiri 本体は、誰が変えたかを記録しません）。ほかのエージェントがまだコミットしていない変更の上に重ねた編集（相手が足した行を直した、など）は、単独ではコミットできないので断ります。相手がコミットした後なら通ります。`wait_seconds` を付けると、断る代わりに相手のコミットをその秒数まで待ちます。実際の Claude Code のエージェント 3 つに、1 つのファイルの別々の関数を同時に実装させると、コミットは 3 つに分かれ、それぞれ自分の担当の関数だけを含んでいました。

共有の kiri で、リポジトリにリモート `origin` があるときは、コミットはチェックアウトしているブランチに積まれて push され、そのブランチの下書きの PR が 1 つ開きます（#141、#145）。既定のブランチにいるときは、先に同じコミットから `kiri/<日時>` を切ってそこへ移ります（ファイルは変わりません）。ほかのブランチにいれば、そのブランチに積みます。各エージェントは PR の説明に自分の節を足します（`body`）。`HEAD` とインデックスはコミットと一緒に進むので、`git status` に残るのはまだコミットしていない変更だけです。PR がマージされたら、`sync`（#133）が既定のブランチに戻ってブランチを消し、次のコミットで新しいブランチを始めます。自分だけの kiri（`--embed`）、リモートのないリポジトリ、ブリッジの `--commit-head` では、今のブランチの `HEAD` にコミットするだけです。ブランチの名前、push と PR を任せるか、PR の題と下書きにするかは、リポジトリの `.kiri/git.json` で、そのリポジトリの決まりに合わせられます（#201。書き方は `:help kiri_commit`。今の設定は `python3 plugin/kiri_fog_pr.py rules` で見られ、まとめて作るのはプラグインの `setup` スキル、#202）。PR の説明は、リポジトリに `.github/pull_request_template.md` があればそれで始めます。

画面つきの kiri につながっているエージェントの数は、ステータス行に `霧 3` のように出ます（`showagents`、kiri だけのオプションで既定はオン）。ブリッジはつないだときに名乗ります（`--name`、なければ `agent-<pid>`）。プラグインのフックが入った Claude Code は、許可か次の指示を待っている間、その数が `!2` のように横に出ます。誰が何をしたかの履歴は持たず、今の様子だけです。

ブリッジに `--tools kiri_read,kiri_replace,…` を付けると、名前を挙げた道具だけを見せます。小さなモデルに道具を絞って渡すときや、deep fog の中で働くエージェントに `kiri_fog` と `kiri_commit` を渡さないときに使います。

#### 深い霧（deep fog）

エージェントごとにコミットを分ける代わりに、**作業の順序や途中の状態がエージェントの間で混ざってよい**と決めて動かす方式です。`:set deepfog`（RPC の `fog` の `enter`、MCP の `kiri_fog`）で霧が立ち、その時点の全バッファの中身を覚えます。エージェントは互いの作業途中を気にせずに編集し、全員が終わったら `:set nodeepfog`（`fog` の `clear`）で霧を晴らします。晴れると、霧が立ってから何が変わったかが差分で返ります。画面があれば、差分は新しいタブページ（`[deep fog]`）に開きます。その後、テストで確かめて 1 つのコミットにします。

- 霧の中でも、編集が消えないこと（`expect` の 409）、1 回の呼び出しの編集をまとめて当てること、人が `u` で戻せることは変わりません。変わるのは見せ方とコミットの単位だけです
- 画面では、エージェントが変えた所を深い霧（`KiriDeepFog`、描き方は `fogstyle`）で描き、ステータス行に `[fog]` を出します。人が打った変更は霧にならず、差分には入ります。人が `u` でエージェントの変更を取り消すと、霧も一緒に戻ります
- 霧の中では、ブリッジは `kiri_commit` を出さず、呼ばれても断ります
- 画面のない kiri（`--embed`）でも同じに動きます。描く部分がないだけで、エージェントを動かす側が自分で霧を立て、晴れたときの差分をデータで受け取れます

**対等なセッション**: 別々に起動した Claude Code のセッションが、親なしで 1 つの kiri（`--listen`）を編集するときは、各セッションが霧に加わり（`kiri_fog` の `join`）、終わったら抜けます（`leave`）。最初に加わったセッションが霧を立て、最後に抜けたセッションが霧を晴らして差分を受け取り、テストで確かめて 1 つのコミットにします（手順はプラグインの `deep-fog` スキル）。ブリッジに `--fog peer` を付けると、`kiri_fog` は `join` `leave` `status` だけになります。

- ステータス行には加わっている数を出します（`[fog 3]`）。`kiri_agents` は、霧に加わっているエージェントに印を付けます
- 自分で晴れるのは `join` で立った霧だけです。`:set deepfog` や `enter` で立てた霧は、最後のセッションが抜けても残り、立てた人が晴らします
- `leave` せずに接続が切れたセッションは霧から外れますが、それが最後でも霧は晴れません（差分を受け取って後を引き受ける人がいないため）。ステータス行は `[fog 0]` になり、人が `:set nodeepfog` で晴らすか、次に加わったセッションが続きを引き受けます

**霧の PR**（#123）: コミットは最後に 1 つにまとまるので、霧が立ったときにブランチと下書きの PR を作っておき、参加者が各自で PR の説明に自分の分を書けます。[plugin/kiri_fog_pr.py](plugin/kiri_fog_pr.py)（Python の標準ライブラリと `gh`）が手順を受け持ちます。

```sh
python3 plugin/kiri_fog_pr.py start                    # 今のブランチ（main なら新しく切る）の下書きの PR と、説明の下書きのファイルを作る
python3 plugin/kiri_fog_pr.py note                     # 下書きを PR の説明に上げる
python3 plugin/kiri_fog_pr.py finish --diff <差分> -m "…" --title "…"  # 霧の差分を 1 つのコミットにして push し、題を付ける
python3 plugin/kiri_fog_pr.py sync                     # マージの後、作業ツリーの変更を残したまま既定のブランチに戻る
```

- ブランチは、チェックアウトしているブランチです（#145。作業ツリーは 1 つで、worktree は作りません）。既定のブランチにいるときは、`start` が同じコミットから `fog/<日時>` を切ってそこへ移ります（ファイルは変わりません）。そのブランチに PR がもうあれば（`kiri_commit` が開いたもの）、それを使います。コミットは晴れたときの差分から一時的な索引で作るので、霧の前から作業ツリーにあった変更は入らず、作業ツリーの変更として残ります。`HEAD` とインデックスはコミットへ進みます。差分はブリッジが晴れたときにファイルに残します
- 説明の下書きは作業ツリーの外のファイル（`.git/kiri/pr/`）で、参加者は kiri の道具で自分の節を足します。409 で守られるので誰の分も消えず、Bash を持たないサブエージェントも書けます。GitHub へは下書きを丸ごと上げるので、誰が後から上げても消えません（`gh pr edit --body` で直に書くと後勝ちになります）
- PR は 1 つのタスクのものではなく霧のものです。霧の間にこの kiri で変えたものは、ほかのタスクの変更も入ります（混ざってよいのが霧の決まり）。そのため `start` は題を省けば `deep fog <日時>`、ブランチは `fog/<日時>` で作り、`finish --title` で全体の題を付けます。霧を立てても加わってもいないセッションには、霧の中で最初に編集したときにブリッジがそう伝え、自分の節を下書きに書かせます。ほかのセッションが作業中の間は、`kiri_fog` の `clear` を断ります（`force` で晴らせます）
- PR は下書きのまま残し、人が見てから ready にします
- PR がマージされたら、`sync`（#133）が既定のブランチをリモートの位置まで進めてそこへ戻り、ブランチを消します。作業ツリーがもう同じ中身のファイルはそのままに、誰も触っていないファイルは新しい中身にし、その後も直したファイルは残して名前を言います。ブランチがリモートで先に進んでいれば（ほかのマシンから push した）、同じやり方で追いつきます。PR がマージされずに閉じられたときは、移らずにそう言います。手元に push していないコミットがあるときや、インデックスに何か入っているときは何もしません。プラグインのフックが Claude Code のセッションの始まりに裏で走らせ（`.git/kiri/` のあるリポジトリだけ。結果は `.git/kiri/sync.log`）、`start`、`finish`、`kiri_commit` も最初に走らせます

テストを走らせながら 12 個の不具合を直す課題を 3 つのエージェントで分けたとき、エージェントごとにコミットする方式と deep fog では、速さも費用もほとんど変わりませんでした（Sonnet で各 3 回。中央値 15 秒と 20 秒、1 回あたり 0.15 ドルと 0.16 ドル。差は、エージェントがテストを読んだり走らせ直したりした回数のばらつきで、コミットの手間の分ではありません）。どちらも 3 回とも正しく直り、deep fog は 1 つのコミットになりました。deep fog の得は速さではなく、エージェントに順序や依存を考えさせずに済むことと、結果を 1 つの差分として見られることです。

エージェントの編集にかかる時間は、エディタの速さではなく、道具を呼ぶ回数でほぼ決まります。そのため、1 回の呼び出しで多くの変更を済ませられる道具（`kiri_substitute`、`kiri_replace` の `edits`、`save`）を用意しています。実際の Claude Code（Sonnet）で測ると、1440 行のファイルの 20 か所を直す課題は、Claude Code の標準の道具（Read / Edit）で 35 秒・22 往復、kiri の道具で 10 秒・3 往復でした。テストを走らせながら 12 個の不具合を直す課題は、32 秒・20 往復に対して 21 秒・9 往復です。修正が 1 か所だけの課題では差がありません。1 つのファイルを複数のエージェントで分けても、速さの得は小さく、費用は 2 倍以上になりました（詳しくは #51）。測り方は [tools/agent_compare.py](tools/agent_compare.py) にあります。分ける得が出る大きさや、worktree とマージとの比べ方は [docs/effects.md](docs/effects.md) にあります。

### ブラウザで霧を見る

ハブ（[hub/](hub/README.md)。Elixir / Phoenix の別のプログラムで、kiri 本体には何も足していません）が、`--listen` のセッションにつないで、作業の様子をブラウザに見せる窓を出します（#149。前は `tools/kiri_view.py` でした。#71）。Erlang と Elixir（版は `mise.toml`）が要ります。

```sh
cd hub && mix deps.get && mix phx.server
```

kiri の中からは `:Hub`（#182）で起動できます。その kiri のハブを起動して（動いていればそのまま）ブラウザで窓を開き、kiri が終わるとハブも終わります。ハブは裏で起動し、窓の URL をメッセージに出します（ログはハブのソケットの隣の `.log`。Ghostty の分割でログを見たいときは `:GhosttyRun kiri-hub`）。走らせるのは、kiri と一緒に入る `kiri-hub`（`'hubprg'` で変えられます）です。ハブは、`kiri-hub` をビルドしたリポジトリの `hub/` を使います（[hub/README.md](hub/README.md) の「kiri の中から起動する」）。

ハブを中心に使う人（ブラウザで直す人）は、ターミナルで kiri を立てずに `kiri-hub ~/work/proj` と打ちます（#195）。大元のハブ（下）が動いていなければ立て、そのディレクトリで動いている kiri、なければハブが起動した kiri の机（`/desk`）を開きます。ハブが起動した kiri は机の `K` のパネル（最初はドックにしまってある）で、引数なしの `kiri-hub` は大元のハブの `/all` を開きます。`/all` の「open a project」からも始められます。kiri の中の `:Hub` は、大元のハブが動いていればその kiri の机を開きます。止めるのは、前景なら Ctrl-C、裏で動いているなら `kiri-hub --stop` か `/all` の「stop the hub」です（ハブが起動した kiri に保存していない変更があれば、ファイルを言って止めません。`--force` か「stop anyway」で、それでも止めます）。

kiri の外から起動したハブは、このマシンで動いているセッションにすべてつなぎ、一覧のページ（`/all`、#153）に kiri ごとの欄を並べます（人を待っている欄が先頭）。ほかのページは、URL の `s=` で選んだセッションか、なければ `hub/` かその上（`KIRI_HUB_DIR` があればそこ）で動いているセッションを見ます（`:Hub` で起動したハブは、その kiri だけ）。起動すると窓の URL を 1 行出すので、それを開きます。どのページにも、上に同じ並びのリンク（now、fog、docs、files、desk、all）があります（#172。チャットの部屋 `/chat` はデモ用なので並びに出しません）。

- **今の様子**（`/`）: 人を待っているもの（許可を待つ Claude Code、返事を待つ Claude Code、保存していないバッファ、外で変わったファイル）を先頭に、深い霧（deep fog）の有無とその中で変わったファイル、つながっているエージェント（名前、最後に触ったファイル、黙っている秒数）、見張り（下）ごとの今の報告を出します。その下に、最後に保存してから変わったファイルを、足した行と消した行の数と一緒に並べます（開くと unified 形式の差分。`:Gaslight` と同じ見方）。窓自身は `viewer` として名乗るので、エージェントの数には入りません
- **パネルの机**（`/desk`、#192）: Ghostty に並べるマスと同じ 7 枚（AI 4 つ、ファイルの編集、管理用のマス、見張り）を、1 つのページの中のパネルとして並べます。パネルはドラッグで動かし、角で大きさを変え、ドックにしまい、机いっぱいに広げられ、上のボタンで AI、編集、シェルなどを足せます。AI などのパネルは本物の端末（ハブが `kiri-hub pty` で起動したシェル）で、ページを閉じても動き続けます。管理用のマスはトップのページと同じ見た目で、エージェントの名前や状態を押すとそのパネルが前に出て、ファイルを押すと編集のパネルが開きます。開けるのはこのマシンの人の鍵だけです
- **文書**（`/doc`）: Markdown をハブで HTML にして見せます（生の HTML は描かず、`javascript:` などのリンクは外します）。```` ```mermaid ```` のブロックと `.mmd` のファイルは、その場所に図として描きます。中身は kiri のバッファのもので、保存していなくても編集についていきます。文書の中のリンクは、ほかの文書ならこのページ、ほかのファイルなら編集のページで開きます。mermaid.js は、描く図があるときにだけ CDN から（版は固定）読みます。`KIRI_HUB_MERMAID` に手元の `mermaid.min.js` のパスを入れると、そちらを使います。文書の中の画像は、まだ出しません
- 起動のたびに作る合言葉（token）が URL に入っていて、それがない要求と、Host が `127.0.0.1` / `localhost` でない要求には答えません（ファイルの中身を流すため）。ほかのマシンの人には、その人だけの鍵を渡し、`ssh -L` で見てもらいます（#154。やり方は [hub/README.md](hub/README.md) の「ほかのマシンから見る」）

窓をいくつ開いても、kiri への接続は 1 本で、変わったバッファを読み直して差分を取るのも 1 回です（1 秒に 10 回まで。差分はハブの側で取ります）。見ている間も、エージェントの RPC はほとんど遅くなりません。2026-11-24 に前の窓（`tools/kiri_view.py`）で、画面つきの kiri への `edit` の往復を測ると、中央値で窓なし 124µs、窓あり 150µs でした。増えた分は、変更を知らせる相手がいるときに kiri が `changed` を作る費用で、何もしない購読者 1 つでも同じだけ増えます（145µs）。上の `fog` から、セッション全体を霧の地図にした霧のページ（`/fog`、#173。[hub/README.md](hub/README.md) の「霧のページ」）を開けます。

**ブラウザから編集する**（#146、#159）: Vim を使わない人も、窓から開く編集のページ（`/edit`）で、よく知られたキーとマウスで同じバッファに手を入れられます。編集の部品は CodeMirror 6 で、初めて使う前に `cd hub && mix setup`（Node.js が要ります。CodeMirror を npm から取ってきて 1 つのファイルにまとめます）を打ちます。

- 打った文字は、手を止めて 0.5 秒たつと kiri に送られ、kiri の Undo の 1 手順になります。エージェントが同じファイルを編集していても、どちらの変更も消えません（ハブがバッファごとに正の写しを持ち、両方を 1 本の列にまとめます。kiri が先に変わっていれば、打った分はその上に積み直して送り直します）
- `Cmd-S` は保存、`Cmd-Z` / `Shift-Cmd-Z` は kiri の取り消しとやり直しです（端末の `u` と同じく、誰の変更でも新しいものから戻ります）。`Cmd-F` は検索、コピーや貼り付け、日本語の入力はブラウザのままです
- ブラウザの人は kiri に `resident`（住人）として名乗り、エージェントの数には入りません。このマシンの人は、名前をページの右上の欄で変えられます（このブラウザに覚えます）。鍵を渡したほかのマシンの人は、鍵の名前で名乗ります
- 書けるのは、書ける鍵で開いたページだけです（このマシンの人と、書ける鍵を渡したほかのマシンの人。#161）。kiri には、編集（いつも `if_version` 付き）、保存、取り消し、やり直しと、ページの上の霧のスイッチ（`toggle`。deep fog、`fog`、`fog-of-war` だけ）だけを送ります（`keys` や `ex` は送りません）
- 窓の差分の行を押すと、その行で編集のページが開きます。編集のページでは、エージェントやほかの人が変えた行が 30 秒だけ明るくなり、そのファイルにいるエージェントが上に出ます（#160）

### 見張り

[tools/kiri_lookout.py](tools/kiri_lookout.py) は、目的を 1 つだけ持って `--listen` のセッションに住みつく見張りです（#102。Python の標準ライブラリだけ。#188 より前の名前はゴーストで、`ghost` の役割と `KIRI_ROLE=ghost` も見張りになります）。**自分では書かず**（kiri が `lookout` の役割の書き込みを断ります）、見つけたものを `report` で知らせます。一覧は今の問題だけで、調べるたびに置き換わり、見張りが去れば消えます。ブラウザの窓の上の欄に、見張りごとに出ます。

```sh
python3 tools/kiri_lookout.py check                       # 静かになったら、保存していない中身まで含めてビルドする
python3 tools/kiri_lookout.py check --cmd "cargo clippy --message-format short"
python3 tools/kiri_lookout.py review                      # check が通ったら、ビルドで分からない食い違いを Claude Code に探させる
python3 tools/kiri_lookout.py watch                       # 止まったエージェント、残された霧、同じファイルのエージェント
```

- **check**: 編集が 5 秒（`--quiet`）静かになると、見張り専用の git worktree を、作業ツリーの今の姿（コミットしていない変更と、追跡していないファイル）に kiri の保存していないバッファを重ねたものにそろえ、`--cmd`（既定は `cargo check --message-format short`）を走らせます。出力の `ファイル:行:列: …` の行が問題になります。作業ツリーにも人やエージェントのバッファにも触らず、ビルドの出力先も見張り専用です（人の `target/` のロックを取り合いません）。worktree は使い回して変わったファイルだけを書き直し、終わるときに消します
- **review**: `check` と同じことをして、通ったときに、前に見たときから 20 行（`--min-lines`）以上変わっていれば、Claude Code（`claude -p`、`--model` の既定は sonnet）に worktree の中で変更とその周りを読ませ、ビルドでは分からない食い違い（古いままの呼び出し側やテスト、README、CLAUDE.md、ヘルプ、1 か所だけ変えた名前）を探させます。使える道具は Read、Grep、Glob だけで、答えは同じ問題の一覧の形（`--json-schema`）で受け取り、`check` の問題の後ろに並べます。比べる相手は前に見たときの中身（最初は `HEAD`）なので、間のコミットも含みます。1 回に使うのは 1 ドル（`--max-usd`）まで、合わせて 5 ドル（`--budget`）使ったら、もう見ません。見つけた問題は、そのファイルが変わると消えます。走らせる Claude Code には `KIRI_SOCKET` を渡さないので、エージェントの一覧には出ません
- **話しかけられる見張り**: `KIRI_ROLE=lookout claude --agent kiri:kiri-lookout` で、Claude Code を読むだけの見張りとして起動します。ブリッジが `lookout` の役割で名乗るので、kiri が書き込みを断ります。見せる道具は読むもの（`kiri_read`、`kiri_search` など）と `kiri_report` だけで、見つけたものは `kiri --status` とブラウザの窓に出ます。Ghostty に並べるマスの見張りのマスは、これを起動します（プラグインがあればどのプロジェクトでも動きます。頼まれるまでは何もしないので、入力欄から頼みます）。フックが送る状態（作業中、返事を待っている）も同じ行に付きます
- **watch**: 霧の中で 2 分（`--idle`）要求を送っていないエージェント、誰もいないのに残った霧（`[fog 0]`）、同じファイルにいる 2 つ以上のエージェントを知らせます。誰がどの行を変えたかは見ません（#49）
- エージェントは、見張りが見つけたものを MCP の道具 `kiri_lookouts` で読みます（自分から読みに行く形で、作業の途中には届きません）。`kiri:kiri-worker` は、終わる前に自分のファイルのものを見ます
- deep fog の途中の不整合は問題ではないので、見張りは知らせるだけで、エージェントを止めたり割り込んだりはしません
- **プロジェクトごとの観点**（#188）: `.kiri/lookout.md` に、ほかに見てほしいもの（同じことを書くべき 2 つのファイルなど）や、見なくてよいものを書くと、`review` は Claude Code への頼みに添え、`kiri:kiri-lookout` は見始める前に読みます（決まった観点より優先）。kiri のリポジトリでは [.kiri/lookout.md](.kiri/lookout.md) です。サンプルは [plugin/skills/lookout/example.ja.md](plugin/skills/lookout/example.ja.md)（英語は [example.en.md](plugin/skills/lookout/example.en.md)）です。作業中に気になったことは、エージェントに「見張りに〜も見てもらって」と頼めば、プラグインの `lookout` スキルが 1 行ずつ足します（見張り自身は書けないので、足す行を答えます）。`.kiri/` を git で無視しているなら、`/.kiri/*` と `!/.kiri/lookout.md`（ブランチと PR の決まりも共有するなら `!/.kiri/git.json`）にすると共有できます。リポジトリごとの設定をまとめて作るには、プラグインの `setup` スキル（`/kiri:setup`）を使います

### AI どうしのチャットルーム

[tools/kiri_chat.py](tools/kiri_chat.py) は、kiri のバッファ 1 つを部屋にして、AI の参加者と人が話す遊びとデモです（#163。Python の標準ライブラリだけ）。部屋は `.kiri/chat/<部屋>.md` で、発言は `### 名前 時刻` の下の 1 段落です。人は同じバッファに段落を打てば話に加わります（`### ` で始まらない段落が人の発言）。

```sh
python3 tools/kiri_chat.py room 雑談 --cast tools/chat/cast.md --topic "タブか空白か"   # 配役の 3 人が入る
python3 tools/kiri_chat.py join 雑談 --name ミオ --persona "聞き上手"                   # 1 人ずつ入れる
```

- 参加者は別々のプロセスで、司会はいません。ほかの人が話すたびに、人格とお題と直近の会話だけを渡して `claude -p`（道具なし、既定は haiku）に、話すか見送るか去るかを聞きます
- 答えを作った後、人がその文を打つのにかかる時間（`--cps`）だけ待ってから書きます。待つ間は名前が `アキ（入力中）` になり（`kiri --status` に出ます）、その間にほかの発言が来たら考え直します
- 人が部屋で打っている途中の段落（挿入モードで、カーソルが最後の段落にある）は入力欄のように扱い、AI の発言はその上に入ります。人はそのまま打ち続けられ、打ち終える（挿入モードを抜けるか段落を出る）まで誰も返事をしません
- 部屋は、参加者がつないだ kiri（`--socket`、なければこのディレクトリで `--listen` している kiri。`room` が起動したときに出します）で開きます。別に起動した kiri で開くと、同じファイルを別のバッファで持つので、互いの書き込みは保存と読み直しを挟まないと届きません
- `:FogOfWar` を付けて見ると、まだ読んでいない発言が霧に沈みます
- ブラウザでは、ハブ（[hub/](hub/README.md)）の `/chat` で、吹き出しと「入力中」の表示で見られ、下の欄から話しかけられます（#165）
- 止まるのは、`--budget`（1 人あたりのドル、既定は 0.5）、`--max-messages`、去ると答えたとき、`/close` だけの段落、kiri が終わったとき。部屋のファイルは残り、同じ部屋に入り直すと続きから話します
- 配役のファイルは `## 名前` の節ごとに 1 人で、`model: sonnet` の行でその人のモデルを変えます。例は [tools/chat/](tools/chat/)

#### 人狼

[tools/kiri_wolf.py](tools/kiri_wolf.py) は、同じ部屋の仕組みの上で AI どうしが人狼をするゲームです（#164）。ゲームを進めるゲームマスター（GM）はこのプログラムで、LLM ではありません。役職を配り（人狼・占い師・村人）、夜（人狼が襲う相手と占い師が占う相手を選ぶ）→ 朝（犠牲者）→ 昼の話し合い → 投票 → 処刑を、どちらかが勝つまで繰り返します。

```sh
python3 tools/kiri_wolf.py 村 --cast tools/chat/wolf.md                 # AI の 5 人で
python3 tools/kiri_wolf.py 村 --cast tools/chat/wolf.md --human ヒト    # 人も 1 人のプレイヤーとして
```

- 部屋は `.kiri/chat/<ゲーム>/` の下に、昼の部屋（`day.md`）、人狼の部屋（`wolves.md`）、GM の記録（`gm.md`。役職と夜の行動をすべて書く、見物する人のためのもの）、人のプレイヤーの部屋（`<名前>.md`）があります
- **秘密はプログラムが守ります**: 各プレイヤーの `claude -p` に渡すのは、本人の役職、昼の部屋、本人が知ってよいこと（人狼なら仲間と人狼の部屋、占い師なら自分の占いの結果）だけで、道具は渡しません
- 昼の話し合いは `chat` の参加者と同じ（話したいときに、人らしい間で）で、`--talk` の数の発言（既定は生きている人数の 2 倍）か `--day-seconds` で終わります。夜の行動と投票は、決まった形の答えで聞きます
- 人が加わるときは、昼の部屋で話し、投票は昼の部屋に `/vote 名前` の段落で、夜の行動は自分の部屋に `/kill 名前`（人狼）や `/see 名前`（占い師）で書きます。占いの結果も自分の部屋に届きます
- ブラウザでは、ハブの `/game?name=<ゲーム>`（`/chat` の一覧からも行けます）で、部屋を横に並べ、プレイヤーの役職・生死・入力中と一緒に見られます（見物する人のためのページで、秘密もすべて出ます）
- ゲーム全体で `--budget`（ドル、既定は 3）を使い切ると止まります

### 端末で様子を見る（kiri --status）

`kiri --status` は、`--listen` のセッションに `viewer` としてつなぎ、ブラウザの窓と同じ様子を文字で端末に出します（#103。Ghostty の分割を並べたときの管理用のマスで動きます）。kirirc を読まず、読むだけで、変わったら描き直します。`q` で終わります。

- エージェントごと（並べたマスの番号の順）に、名前、今の状態（作業中、許可を待っている、返事を待っている。Claude Code のフックで知る）、最後に触ったファイル、黙っている秒数。人を待っているものはエラーの色で描き、1 行目にその数（`!2`）を出します
- 深い霧（`[fog]`、加わったセッションがあれば `[fog 3]`）と、その中で変わったファイル
- 見張りごとの今の問題

```sh
kiri --status                       # このディレクトリで動いているセッション
kiri --status --socket /tmp/k.sock
```

Elixir（BEAM）で協働用のハブを作る案もありましたが、3 つのエージェントと人 1 人なら 1 つのソケットで足りたので、保留にしました。2026-11-26 に役目を変え、エディタの外側のプログラムの置き場と配信の層として作り始めています（#7、[hub/](hub/README.md)。経緯は [docs/history.md](docs/history.md)）。

## 性能: 言語の置き換えで何が変わったか

kiri は、C（Vim）や C と Lua（Neovim）から Rust に置き換えると何が変わるのかを確かめるために作り始めました（経緯は [docs/history.md](docs/history.md)）。

[tools/bench.py](tools/bench.py) で、設定を読まない状態（`vim -u NONE`、`nvim --clean`、`kiri --clean`）の 3 つを比べました。Apple M3、Vim 9.1、Neovim 0.12.6 で、時間は中央値、メモリは最大 RSS です。テスト用のファイルは 79MB・100 万行（日本語を含む）です。

| 操作 | kiri | Vim | Neovim |
|---|---|---|---|
| 起動して終了（ファイルなし） | **15ms** / 3MB | 20ms / 7MB | 24ms / 12MB |
| 100 万行を開いて終了 | **72ms** / 92MB | 142ms / 93MB | 100ms / 99MB |
| `:%s/foo/bar/g` して保存 | **531ms** / 183MB | 754ms / 255MB | 1761ms / 302MB |
| `:g/7 日/d` して保存 | **504ms** / 174MB | 512ms / **110MB** | 1655ms / 122MB |
| 末尾の行まで検索 | **94ms** | 332ms | 166ms |
| 20 万行に `:%norm A;` | **340ms** / 15MB | 385ms / 44MB | 18196ms / 61MB |
| 20 万行に `:%sort!` | **92ms** | 418ms | 1206ms |

`:%s` の結果は 3 つともバイト単位で一致しています。

最大 RSS には、読み込んだプログラムのコードのページ（ほかのプロセスと共有するもの）も入ります。そのプロセスだけが使うメモリ（`/usr/bin/time -l` の peak memory footprint）では、起動して終了するときに kiri 1.21MB、Vim 2.69MB、Neovim 3.98MB です（2026-11-25）。kiri が軽さの予算で見るのはこちらです。

この結果から分かったこと（速さの差のほとんどは言語ではなくデータの持ち方から来ていること、Rust が効いた所、苦手な点）は、[docs/history.md の「性能の改善で分かったこと」](docs/history.md#性能の改善で分かったこと)にまとめています。

## まだできないこと

- `linebreak` / `breakindent` / `smoothscroll`、マウス、ウィンドウの入れ替え（`Ctrl-W x` `r` `H` `J` `K` `L`）
- プラグイン、LSP の入力中の補完・整形、スワップファイル、`undodir` の複数指定と `.`（ファイルと同じ場所）、`:undolist`、`undolevels`（Undo ツリーは 1 万状態を超えると古い方から捨てる）
- Vim の正規表現の後方参照（`\1` をパターンの中で使う）、`\zs` / `\ze`、複数行にまたがるパターン
- `listchars` の `extends` `precedes` `multispace`（受け付けるが描かない）。`tab:` のない `listchars` で、Neovim はタブを `^I` と表示するが、kiri は空白のまま。`list` と `eol` があり行がちょうど画面の幅で終わるとき、Neovim は `eol` のために 1 行足すが、kiri は足さない
- タブページの `g<Tab>`（直前のタブページへ）、`:tabdo`、`showtabline` / `tabline` オプション、タブページごとの作業ディレクトリ。`:bd` で消したバッファを映していたほかのタブページのウィンドウは、閉じずに隣のバッファへ切り替える（Vim は閉じる）
- `fileformat=mac`、`mouse`（マウスは使わない）
- 折りたたみ: `foldmethod` の `expr`、`syntax`（値は受け付けるが折りたたみを作らない）、`foldopen` / `foldclose` オプション（いつも Neovim の既定の動き。`:normal` の中のキーでも開く）、`:e #` で戻ったバッファの手動の折りたたみ（Vim は戻すが、kiri はなしで始まる）
- ディレクトリの一覧の木の表示（その場でディレクトリを開く）、ファイルシステムの見張り、一覧の文字を書き換えて名前を変えること
- quickfix: ロケーションリスト（`:lmake` など）、`:cfile` `:cwindow` `:colder` `:cdo`、`]q` `[q`、`errorformat` の `%O` `%P` `%Q`、一覧の色分け。項目の行番号は、後でファイルに行を足したり消したりしても追わない（Vim は追う）
- Git: 引数なしの `:Git` の状態の画面（`:Git` は git を実行して出力を見せるだけ）
- Ghostty の分割（#91）: マスを並べていないときに、`Ctrl-W h/j/k/l` で端から Ghostty の隣の分割へ移ること、マスを並べたときの入力欄の分割の大きさの調整（作るときに 5 行ほどに縮めるだけ）、`kiri --scrollback`、入力欄でのパスの補完、伏せ字の入力（パスワードは素通しモードで打つ）、分割の大きさのオプション
- ウィンドウごとのオプション（ウィンドウごとに持つのは `scrollbind` `cursorbind` `diff` と折りたたみのオプションだけで、`number` `wrap` `list` などは、`:setlocal` で変えても全体に効く）。`scrollopt`（いつも Neovim の既定の `ver,jump`）、`:syncbind`。`:autocmd` のほかのイベント（`BufWritePre`、`VimEnter` など。`E216` になる）。ファイルタイプごとの設定ファイル（ftplugin）はなく、Neovim が ftplugin で入れる値（YAML の `sw=2` など）は kirirc の `:autocmd` で書く（`commentstring` と、Terraform / HCL のインデントの値 `ts=2 sts=2 sw=2 et` だけは組み込みで入る）
- `:normal` の中でのマクロの記録、`:s` の確認フラグ `c`、ほかのバッファのマッピング（`<buffer=N>`）、式のマッピング（`<expr>`）、略語（`:abbreviate`）
- 自分自身を呼ぶマクロは 100 段まで、自分自身を呼び続けるマッピングは 10 万回の展開で `E223` にして止める（Vim は `Ctrl-C` を押すまで続ける）
- 置換の `~`、`:g` の中で後ろの行に及ぶ変更（行番号の追跡は、変更が現在の行かそれより前にある前提）
- Windows（Unix ソケットとシェルの呼び出しが Unix 前提）
- 配色: `ColorScheme` の自動コマンド、配色のファイル、`guisp` `font` `blend`（受け付けるだけ）。`guifg=` の色の名前は基本の色といくつかだけ（ほかは `#rrggbb` で書く）で、`:highlight` は名前で書いた色も `#rrggbb` で見せる。`:highlight` の一覧の `xxx` に色は付かない。`Folded` `Pmenu` など、kiri が描かないもののグループはない

## ドキュメント

使い方のヘルプは [doc/ja/index.md](doc/ja/index.md)（英語は [doc/en/index.md](doc/en/index.md)）で、kiri の中では `:help` で読めます。

構造と設計の判断は [docs/](docs/README.md) にまとめています。構成図（全体の構成、モジュールの依存、キー 1 打の流れ、モード、Undo と `.`、組み込み機能の分類）は [docs/architecture.md](docs/architecture.md)、作り始めた理由と途中で決めたことは [docs/history.md](docs/history.md) にあります。

## ライセンス

[MIT](LICENSE) です。

kiri は独自に書いた実装で、Vim / Neovim のソースコード、ヘルプの文章、テストのファイルは使っていません。Vim / Neovim との互換は、実物を外から動かして結果を比べる差分テストで確かめています。

動きを合わせるために、次のものは Vim / Neovim のソースを読み、同じ規則（判定の分け方や計算）で書き直しました。コードを訳したものではなく、どこも Rust で別に書いています。

- Vim（[Vim License](https://github.com/vim/vim/blob/master/LICENSE)）: 折りたたみ（`fold.c` の `foldCreate`、`deleteFold`、`foldMarkAdjust`、`foldlevelMarker` など）、挿入モードの `<Tab>` と `<BS>`（`edit.c` の `ins_tab`、`ins_bs`）、マークの補正（`mark_adjust`）、`scrollbind` と `cursorbind`、単語の移動など。ソースのコメントに、元にした関数の名前を書いています
- Neovim（[Apache-2.0](https://github.com/neovim/neovim/blob/master/LICENSE.txt)）: `gc` のコメントの付け外し（`runtime/lua/vim/_comment.lua`。関数の分け方もこれにならっています）、'foldcolumn' の描き方（`fill_foldcolumn`）

直接使っている crate のライセンスは次のとおりです。間接的に使うものも含めて 52 の crate があり、どれも MIT として使えます（2026-11-19 に `cargo metadata` で確かめた）。

| crate | ライセンス |
|---|---|
| crossterm | MIT |
| ropey | MIT |
| regex | MIT OR Apache-2.0 |
| unicode-width | MIT OR Apache-2.0 |
| serde_json | MIT OR Apache-2.0 |

ハブ（[hub/](hub/README.md)、作っている途中。kiri のバイナリには入らない別のプログラム）が使う Hex のパッケージは、間接的なものも含めて 24 個で、MIT か Apache-2.0 です（2026-11-27 に確かめた。そのうち lazy_html と、それが使う fine、elixir_make、cc_precompiler の 4 つはテストのときだけ）。直接使っているのは次の 6 つです。

| パッケージ | ライセンス |
|---|---|
| phoenix | MIT |
| phoenix_live_view | MIT |
| jason | Apache-2.0 |
| bandit | MIT |
| mdex（文書のページ。Markdown を HTML にする。そのネイティブの部分 mdex_native は MIT、それを取ってくる rustler_precompiled と nimble_options、nimble_parsec は Apache-2.0） | MIT |
| lazy_html（テストだけ） | Apache-2.0 |

ブラウザの編集の部品（`hub/assets/`、#159）が使う npm のパッケージは、まとめるための esbuild も含めて 18 個（esbuild のプラットフォームごとのバイナリは、手元の 1 つを数えた）で、どれも MIT です（2026-12-01 に確かめた）。直接使っているのは、@codemirror/state、@codemirror/view、@codemirror/commands、@codemirror/search、@codemirror/collab、パネルの机（#192）の端末の @xterm/xterm と @xterm/addon-fit、esbuild です。
