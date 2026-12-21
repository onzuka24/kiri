# kiri（霧）— 人と AI のエージェントが一緒に書くエディタ

kiri は、人と AI のエージェントが同じ画面で同時に編集するための、Rust 製のモーダルエディタです。

- **AI のエージェントと一緒に書く**: 人が使っている kiri に、Claude Code などのエージェントが何人でもつながって読み書きします。エージェントの編集は人やほかのエージェントの編集を消さず、人は `u` でエージェントの変更も戻せます。作業を混ぜたまま進め、最後に 1 つの差分で受け取ることもできます（deep fog）
- **組み込みの機能で軽い**: ファイルの一覧、Git、quickfix、Markdown のプレビュー、ヘルプなどを、プラグインではなく本体に組み込んでいます。起動して終了するまで 15ms・メモリ 3MB ほど（Vim は 20ms・7MB、Neovim は 24ms・12MB）で、入れるのはバイナリ 1 つ（約 4MB）です
- **霧にちなんだ機能**: 外で変わったファイルを知らせる gaslight、休憩の後に戻る場所を見せる brain fog、まだ読んでいない行を霧に沈める fog of war
- **日本語を使う人のための作り**: 全角文字の幅、ひらがな・カタカナ・漢字の切れ目で止まる単語の移動、全角空白の強調、ノーマルモードに戻ったときの入力ソースの切り替え（macOS）

操作は Vim と同じです。キー、Ex コマンド、オプションは同じ名前で同じに動き、Neovim 0.12 の実物と結果を比べる 1566 のケースで確かめています。設定ファイルも Neovim と同じ Ex コマンドで書けます。

kiri は Vim / Neovim とは関係のない、独自に書いた実装です。Vim / Neovim のソースコード、ヘルプの文章、テストのファイルは使っていません。

## クイックスタート

macOS で確かめています。[Rust](https://rustup.rs/) と git が要ります。

**1. 入れる**

```sh
git clone https://github.com/onzuka24/kiri ~/src/kiri
cd ~/src/kiri
mise install                      # mise を使っていれば。使わないなら rustup toolchain install 1.99.1
cargo install --path . --locked   # ~/.cargo/bin に kiri と kiri-hub が入る
kiri --version
```

`kiri` が見つからないときは、`~/.cargo/bin` を PATH に足します（`echo 'export PATH="$HOME/.cargo/bin:$PATH"' >> ~/.zshrc`）。

**2. 開く**

```sh
kiri README.md
```

Vim と同じに動きます。`:help` で日本語のヘルプが開き（`:help gc` のように項目を引く）、`:q` で終わります。

**3. 設定を書く**（任意）

```sh
mkdir -p ~/.config/kiri
cp -n doc/ja/kirirc.example ~/.config/kiri/kirirc
```

サンプルは、基本のオプション、組み込みの機能のキー、kiri だけのオプションに、節ごとのコメントを付けたものです。要るものを残して書き換えます。

**4. Claude Code と一緒に書く**

Claude Code にプラグインを入れます（一度だけ）。

```sh
claude plugin marketplace add ~/src/kiri
claude plugin install kiri@kiri --scope user
```

作業するディレクトリで kiri を開き、`:Listen` を打ちます（ほかのプログラムからつなげるようになります）。別の端末で同じディレクトリに移って `claude` を起動し、何か直すように頼みます。Claude は kiri の道具で読み書きするので、直していく様子がそのまま kiri の画面に出ます。保存する前の変更も、Claude と人の両方から見えます。気に入らない変更は `u` で戻せます。

- Ghostty を使っているなら、kiri の中で `:Claude` と打てば、下の分割で Claude Code がつながった状態で起動します
- ステータス行の `霧 1` はつながっているエージェントの数、`!1` は人の返事を待っているセッションの数です
- 毎回 `:Listen` を打つ代わりに、kirirc に `silent! Listen` と書けます

**5. 次に**

- エージェントを何人も並べる、ブラウザで様子を見る、見張りを置く: [docs/agents.md](docs/agents.md)
- 何ができるか: 下の「[できること](#できること)」と `:help`
- Neovim から移る: 下の「[Neovim から移る](#neovim-から移る)」

## インストール

クイックスタートの手順のほかに、知っておくと良いことです。

- 確かめている Rust の版は [mise.toml](mise.toml) の 1.99.1 です。mise を使わないときは `cargo +1.99.1 install --path . --locked` と打ちます
- `--locked` を付けます。付けないと `Cargo.lock` を使わず、確かめた版と違う依存でビルドされることがあります
- `kiri --version` はビルドしたコミットも出し、ソースにコミットしていない変更があれば `-dirty` が付きます
- 入っているのは写しなので、`cargo build` や `cargo clean` をしても、使っている kiri は変わりません。同じ名前の `kiri` がほかにあれば、`type -a kiri` でどれが使われるかを確かめます

**更新と削除**

```sh
cd ~/src/kiri && git pull && cargo install --path . --locked   # 更新（毎回ビルドし直す）
cargo uninstall kiri                                            # 削除
```

手元のディレクトリから入れた Claude Code のプラグインは、`git pull` だけで新しくなります（次に起動したセッションから。動いているセッションでは `/reload-plugins`）。消すときは `claude plugin uninstall kiri@kiri` と `claude plugin marketplace remove kiri` です。kiri が作るファイルは次の 3 か所にあります（`XDG_CONFIG_HOME` などがあればその下）。

- `~/.config/kiri/kirirc`: 設定
- `~/.local/state/kiri/`: Undo ファイル、ファイルを離れた位置（`brainfog.json`）、`--listen` のセッションの記録
- `~/.cache/kiri/`: Mermaid の図の画像

**Cargo の feature**

組み込みの機能の多くは Cargo の feature で、既定のビルドにはすべて入っています（一覧は [Cargo.toml](Cargo.toml)）。`--no-default-features` で全部を外した一番小さい kiri になり、`--no-default-features --features git,quickfix` のように選べます。外した機能のコマンドは、どの feature がないかを言って失敗します。オプションは受け付けて何もしないので、同じ kirirc をどのビルドでも使えます。

次の 3 つは既定のビルドに入っていません。入れても、使い始めるまではスレッドも子プロセスも作りません。

| feature | 内容 |
|---|---|
| `lsp` | 言語サーバー（診断、定義・参照、ホバー、名前の変更、コードアクション）。`:help :lsp` |
| `claude` | Claude Code の IDE 連携（claudecode.nvim の代わり）。`:help :ClaudeCode` |
| `tabzoom` | Ghostty の分割をタブページに結びつける |

```sh
cargo install --path . --locked --features lsp,claude
```

### Neovim から移る

kiri はシェルや git の設定を何も変えません。要るものを自分で足します。

```sh
# ~/.zshrc
export EDITOR=kiri VISUAL=kiri    # crontab -e などが kiri を開く
alias vi=kiri
```

- 設定は `~/.config/kiri/kirirc` に、Neovim と同じ Ex コマンドで書きます。kiri にしかない設定は `silent! set …` と書くと、同じファイルを Neovim でも読めます
- git のエディタにもできます（`git config --global core.editor kiri`）。`:cq` はまだないので、コミットを取りやめるときはメッセージを全部消して `:wq` します
- Lua や Vim script のプラグインは動きません。よく使うプラグインの代わりは本体にあります（下の「できること」）

## 起動と設定

```sh
kiri file.rs                  # 通常の起動
kiri -O a.rs b.rs             # 左右に並べて開く
```

| オプション | 内容 |
|---|---|
| `+N` | N 行目から開く |
| `-o` / `-O` / `-p` | ファイルごとにウィンドウを開く（上下 / 左右）/ タブページを開く |
| `-c <cmd>` / `--keys <keys>` | 読み込んだ後に Ex コマンドを実行する / キーを送る |
| `--clean` / `-u <file>` | kirirc を読まない / 代わりにこのファイルを読む |
| `--headless` | 画面を出さずに `-c` / `--keys` を実行して終了する |
| `--embed` | 画面を出さずに、標準入出力で RPC を受け付ける |
| `-l`, `--listen <sock>` | 通常の画面に加えて、Unix ソケットで RPC を受け付ける（起動した後からは `:Listen`） |
| `--new` | 聞いている kiri の中（`KIRI_SOCKET` のある所）でも、新しい kiri を起動する。付けなければ、そのファイルを親の kiri で開いて閉じるまで待つ |
| `--status` | エディタではなく、聞いている kiri の様子（エージェント、霧、見張り）を端末に出す |

設定ファイル `~/.config/kiri/kirirc` には、1 行に 1 つ Ex コマンドを書きます。

```vim
set nonumber relativenumber
set ts=4 sw=2
let mapleader = " "
nmap <leader>e <Plug>(kiri-explore-here)
nmap <leader>ff <Plug>(kiri-find-files)
silent! set imeauto
```

長い例は [doc/ja/kirirc.example](doc/ja/kirirc.example)（英語のコメントは [doc/en/kirirc.example](doc/en/kirirc.example)）です。既定値は Neovim 寄りです（`number`、`expandtab`、`sw=4`、`ignorecase smartcase`、`scrolloff=3`、`nostartofline`）。

## できること

**Vim の操作**: ノーマル・挿入・置換・ビジュアル（矩形も）・コマンドラインのモード、モーション、オペレータ、テキストオブジェクト、`.`、マクロ、レジスタ（システムのクリップボードも）、マークとジャンプ、Undo ツリーと `undofile`、整形（`gq` `gw`）、折りたたみ（indent、marker、manual）、ウィンドウとタブページ、差分モード、マッピング（`<Plug>` `<buffer>` も）、`:autocmd`、Vim の正規表現、置換、`:g`、`:normal`、配色（`:colorscheme` `:highlight`）、シンタックスハイライト。動きは Neovim と同じにしてあり、細かいことは `:help` の各項目にあります。

**組み込みの機能**: プラグインで足すことの多い機能を本体に入れています。使わない機能は動かず、Cargo の feature で外せます。

| 機能 | 代わりになるもの | ヘルプ |
|---|---|---|
| コメントの切り替え `gc` `gcc` | Neovim の組み込み | `:help gc` |
| Git（`:Git` `:Gread` `:Gwrite` `:Git blame` `:Gdiffsplit`） | vim-fugitive | `:help :Git` |
| ディレクトリの一覧とツリー（`:Explore` `:Lexplore`） | netrw、nvim-tree | `:help :Lexplore` |
| ファイルとバッファの絞り込み（`:Files` `:Buffers`） | Telescope | `:help :Files` |
| quickfix、`:make`、保存時の lint、サインの列 | ALE | `:help 'lint'` |
| Markdown のプレビュー（`:Preview`） | | `:help :Preview` |
| Mermaid の図（`:Diagram`）、画像の表示（Ghostty / Kitty）、`gx`、Finder で見せる `gX` | | `:help :Diagram` |
| 入力ソースの自動切り替え（macOS） | im-select | `:help 'imeauto'` |
| 切り替えの一覧（`:Toggles`） | | `:help :Toggles` |
| 言語サーバー（feature `lsp`） | nvim-lspconfig | `:help :lsp` |
| Claude Code の IDE 連携（feature `claude`） | claudecode.nvim | `:help :ClaudeCode` |

**霧の機能**: kiri にしかない機能です。

| 機能 | 内容 | ヘルプ |
|---|---|---|
| `:Fog` | カーソルの周り（段落、インデントのかたまり）の外を霧に沈める | `:help :Fog` |
| `:FogOfWar` | まだ読んでいない行を霧に沈め、読んだ割合を出す | `:help :FogOfWar` |
| gaslight | 外で変わったファイルを知らせ、変更がなければ読み直す（`:Gaslight` で差分） | `:help :Gaslight` |
| brain fog | 最後に編集した場所、保存していないバッファ、足した TODO を `:BrainFog` で見せ、ファイルを開くと前にいた位置へ戻る | `:help :BrainFog` |
| deep fog | エージェントの作業を混ぜたまま進め、最後に 1 つの差分で受け取る | `:help 'deepfog'` |

**Ghostty と使う**: `:Ghostty` で下に分割を開いて入力欄からコマンドを送り、`:Claude` で Claude Code を起動し、`<Plug>(kiri-grid-agents)` で Ghostty の窓をエージェント 4 つ・編集・管理用・見張りのマスに一度に分けます（`:help :Ghostty`、`:help 'ghosttygrid'`）。

## AI のエージェントと使う

始め方はクイックスタートの 4 にあります。その先は [docs/agents.md](docs/agents.md) にまとめています。

- **つなぐ**: Claude Code と Antigravity にはプラグインがあり、Codex CLI は設定の例があります。Ollama の手元のモデルでも動きます。ほかのプログラムからは `--embed` / `--listen` の JSON-lines の RPC で使えます
- **編集が消えない・壊れない・戻せる**: 書き換える範囲が読んだときと違えば断られます（409）。1 回の呼び出しは全部当たるか 1 つも当たらないかで、Undo の 1 手順になります
- **コミット**: `kiri_commit` は、そのエージェントが行った変更だけをコミットし、リモートがあればブランチと下書きの PR まで作ります（ブランチの名前などはリポジトリの `.kiri/git.json` で合わせる。`/kiri:setup` で作れます）
- **deep fog**: 順序を決めずにエージェントを並べ、最後に 1 つの差分をテストで確かめてコミットします
- **様子を見る**: ステータス行、`kiri --status`、ブラウザのハブ（`:Hub`。エージェントの端末を並べる机、Vim を使わない人のための編集画面）
- **見張り**: 書かずに読むだけのエージェントが、ビルドの問題やファイルの間の食い違いを知らせます

エージェントの編集にかかる時間は、道具を呼ぶ回数でほぼ決まります。1 回で多くを済ませる道具があるので、1440 行のファイルの 20 か所を直す課題は、Claude Code の標準の道具で 35 秒、kiri の道具で 10 秒でした。効く場面と効かない場面は [docs/effects.md](docs/effects.md) にあります。

## Vim との互換性の検証

[tools/vim_compat.py](tools/vim_compat.py) は、同じテキストに同じキーを与えて、Neovim 0.12 と kiri の結果（書き出したファイル、カーソル、レジスタ）を比べます。Neovim は `nvim --embed` で起動して RPC でキーを送るので、打ったキーとして扱われます。GitHub Actions でも、版を固定した Neovim で毎回回しています。

```sh
python3 tools/vim_compat.py target/release/kiri
# kiri == Neovim (file, cursor, registers): 1561/1566  (5 known, 0 unexpected)
```

Vim と Neovim で動きが違う所は Neovim に合わせます。承知で残している差は、理由と一緒にスクリプトの `KNOWN` に並べています。

## 性能: 言語の置き換えで何が変わったか

kiri は、C（Vim）や C と Lua（Neovim）から Rust に置き換えると何が変わるのかを確かめるために作り始めました。[tools/bench.py](tools/bench.py) で、設定を読まない状態の 3 つを比べました（Apple M3、Vim 9.1、Neovim 0.12.6。時間は中央値、メモリは最大 RSS。ファイルは 79MB・100 万行で日本語を含む）。

| 操作 | kiri | Vim | Neovim |
|---|---|---|---|
| 起動して終了（ファイルなし） | **15ms** / 3MB | 20ms / 7MB | 24ms / 12MB |
| 100 万行を開いて終了 | **72ms** / 92MB | 142ms / 93MB | 100ms / 99MB |
| `:%s/foo/bar/g` して保存 | **531ms** / 183MB | 754ms / 255MB | 1761ms / 302MB |
| `:g/7 日/d` して保存 | **504ms** / 174MB | 512ms / **110MB** | 1655ms / 122MB |
| 末尾の行まで検索 | **94ms** | 332ms | 166ms |
| 20 万行に `:%norm A;` | **340ms** / 15MB | 385ms / 44MB | 18196ms / 61MB |
| 20 万行に `:%sort!` | **92ms** | 418ms | 1206ms |

そのプロセスだけが使うメモリ（`/usr/bin/time -l` の peak memory footprint）では、起動して終了するときに kiri 1.21MB、Vim 2.69MB、Neovim 3.98MB です（2026-11-25）。速さの差のほとんどが言語ではなくデータの持ち方から来ていることなど、分かったことは [docs/history.md](docs/history.md#性能の改善で分かったこと) にあります。

## まだできないこと

- 入力中の補完（LSP も）、LSP の整形、スワップファイル、マウス、Windows
- `linebreak` / `breakindent` / `smoothscroll`、ウィンドウの入れ替え（`Ctrl-W x` `r` `H` `J` `K` `L`）、ウィンドウごとの `number` `wrap` `list`（`:setlocal` でも全体に効く）
- Vim の正規表現の後方参照、`\zs` / `\ze`、複数行にまたがるパターン、置換の `~`、`:s` の確認フラグ `c`
- 折りたたみの `expr` と `syntax`、`foldopen` / `foldclose` のオプション
- quickfix のロケーションリスト、`:cfile` `:cwindow` `:colder` `:cdo`、`]q` `[q`
- `:autocmd` の `BufNewFile` `BufRead` `FileType` 以外のイベント、ftplugin（ファイルタイプごとの値は kirirc の `:autocmd` で書く）、`<expr>` のマッピング、`:abbreviate`、`:cq`
- タブページの `g<Tab>` `:tabdo`、`showtabline`、引数なしの `:Git` の状態の画面、`:undolist`、`undolevels`（Undo ツリーは 1 万状態を超えると古い方から捨てる）
- 配色のファイル（Vim script / Lua）と `ColorScheme` の自動コマンド

## ドキュメント

| どこ | 内容 |
|---|---|
| `:help`（[doc/ja](doc/ja/index.md)、[doc/en](doc/en/index.md)） | キー、Ex コマンド、オプション、組み込みの機能、RPC と MCP の道具。kiri の中で読める |
| [docs/agents.md](docs/agents.md) | AI のエージェントと使う: プラグインと各エージェントの設定、コミット、deep fog、ハブ、見張り、RPC |
| [docs/effects.md](docs/effects.md) | エージェントと使ったときの効果と限界（測った数字と、効かない場面） |
| [hub/README.md](hub/README.md) | ブラウザのハブ |
| [docs/](docs/README.md) | 構成図、形式検証、経緯 |
| [CLAUDE.md](CLAUDE.md) | 開発の引き継ぎ。方針、どこを直しても効く不変条件、変更したら回す検証の手順。分野ごとの細かい話は [docs/dev/](docs/dev/) |

## ライセンス

[MIT](LICENSE) です。

kiri は独自に書いた実装で、Vim / Neovim のソースコード、ヘルプの文章、テストのファイルは使っていません。Vim / Neovim との互換は、実物を外から動かして結果を比べる差分テストで確かめています。

動きを合わせるために、次のものは Vim / Neovim のソースを読み、同じ規則（判定の分け方や計算）で書き直しました。コードを訳したものではなく、どこも Rust で別に書いています。

- Vim（[Vim License](https://github.com/vim/vim/blob/master/LICENSE)）: 折りたたみ（`fold.c` の `foldCreate`、`deleteFold`、`foldMarkAdjust`、`foldlevelMarker` など）、挿入モードの `<Tab>` と `<BS>`（`edit.c` の `ins_tab`、`ins_bs`）、マークの補正（`mark_adjust`）、`scrollbind` と `cursorbind`、単語の移動など。ソースのコメントに、元にした関数の名前を書いています
- Neovim（[Apache-2.0](https://github.com/neovim/neovim/blob/master/LICENSE.txt)）: `gc` のコメントの付け外し（`runtime/lua/vim/_comment.lua`。関数の分け方もこれにならっています）、'foldcolumn' の描き方（`fill_foldcolumn`）

直接使っている crate は次のとおりです。間接的に使うものも含めて 52 の crate があり、どれも MIT として使えます（2026-11-19 に `cargo metadata` で確かめた）。

| crate | ライセンス |
|---|---|
| crossterm | MIT |
| ropey | MIT |
| regex | MIT OR Apache-2.0 |
| unicode-width | MIT OR Apache-2.0 |
| serde_json | MIT OR Apache-2.0 |

ハブ（[hub/](hub/README.md)。kiri のバイナリには入らない別のプログラム）が使う Hex のパッケージは、間接的なものも含めて 24 個で、MIT か Apache-2.0 です（2026-11-27 に確かめた）。直接使っているのは phoenix（MIT）、phoenix_live_view（MIT）、jason（Apache-2.0）、bandit（MIT）、mdex（MIT）、テストだけの lazy_html（Apache-2.0）です。ブラウザの編集の部品（`hub/assets/`）が使う npm のパッケージは 18 個で、どれも MIT です（2026-12-01 に確かめた）。
