# kiri — 開発メモ（引き継ぎ）

Vim / Neovim を置き換える Rust 製エディタ。2026-11-18 に初版を作った。利用者向けの説明は [README.md](README.md)。このファイルには、コードを読んでも分からない前提・判断・検証の手順をまとめる。

## 分野ごとの開発メモ（docs/dev/）

このファイルには、どこを直しても効くものだけを書く（#242）。分野ごとの細かい決まり、癖、確かめた手順は `docs/dev/` にあるので、その分野を直す前に読む。分野の決まりを足したり変えたりしたら、そのファイルを直す。

| ファイル | 分野 | 読むとき |
|---|---|---|
| [editor.md](docs/dev/editor.md) | エディタ本体（Vim との互換）: Undo の木と Undo ファイル、`.`、バッファごとのマッピング、マクロ、`:normal`、挿入、オプション、自動コマンド、ウィンドウの大きさ、`scrollbind`、マークとジャンプ、折り返し、整形、矩形選択、折りたたみ、色、検索 | 本体（`editor.rs` `ex.rs` `map.rs` `undo.rs` `window.rs` `fold.rs` など）を直すとき、差分テストのケースを足すとき |
| [builtin.md](docs/dev/builtin.md) | 組み込み機能（`src/builtin/`）: 機能ごとの feature、`gc`、Git、差分モード、ディレクトリの一覧、quickfix、IME、外で変わったファイル、変更の履歴、ポップアップ、切り替えの表、図、プレビュー、画像、ヘルプ | `src/builtin/` を直すとき、組み込み機能を足すとき |
| [fog.md](docs/dev/fog.md) | 霧: deep fog、対等なセッションの霧、`:Fog` と `:FogOfWar`、霧の描き方 | `deepfog.rs` `mist.rs` `fogofwar.rs` を直すとき |
| [agents.md](docs/dev/agents.md) | エージェント: MCP のブリッジ、プラグイン（Claude Code、Antigravity、Codex CLI）、フックと今の状態、`resident`、見張り、チャットルーム、人狼 | `plugin/`、`server.rs` の役割と `agents`、`tools/kiri_*.py` を直すとき |
| [commits.md](docs/dev/commits.md) | コミットと PR: エージェントの編集の速さ（測った記録）、`kiri_commit`、ブランチと下書き PR、`kiri_write`、kiri で kiri を直させた記録、霧の PR、`sync` | `kiri_commit`、`kiri_fog_pr.py`、`tools/agent_*.py` を直すとき |
| [lsp-claude.md](docs/dev/lsp-claude.md) | 言語サーバー（#143）と Claude Code の IDE 連携（#17） | `lsp.rs` `claude.rs` `claudews.rs` を直すとき |
| [ghostty.md](docs/dev/ghostty.md) | Ghostty の分割、マス、タブページのズーム、管理用のマス、ソケットと `KIRI_SOCKET` | `ghostty.rs` `inputline.rs` `grid.rs` `status.rs` `tabzoom.rs`、ソケットを聞く・探す所を直すとき |
| [hub.md](docs/dev/hub.md) | ハブ（`hub/`）: kiri への接続、ブラウザの窓と編集、文書、ほかのマシンから見ること、`kiri-hub`、大元のハブとプロジェクト、机 | `hub/`、`src/bin/kiri-hub.rs`、`builtin/hub.rs` を直すとき |
| [testing.md](docs/dev/testing.md) | 検証の細かい話: 差分テストの作り、ランダムな入力、軽さの基準と測った値、ライセンスの確かめ方、形式検証、CI の決まり、プロファイル | 検証の道具や CI を直すとき、予算を測り直すとき |

## 方針（ユーザーと決めたこと）

- 最初の動機は「開発言語の置き換えによる効果」。途中でユーザーから「複数の AI の協働を考えると Elixir がよいのでは」と聞かれ、**二層構成**に決めた。エディタ本体は Rust（起動の速さ、端末の扱い、テキスト処理）、協働の層（セッション管理、配信、監視）は Elixir / Phoenix で作る、という案だった。ユーザーから「Elixir の実装までは進まない可能性が高い」と言われていたので、**RPC はそれ単体で役に立つ形**にしてある（`--embed` と `--listen`）。
  - 2026-11-20 に、**Elixir の層は保留にした**（#7）。#51 の実験で、3 つのエージェントと人 1 人なら `--listen` のソケット 1 つで足り、ハブが要る場面は出なかった。誰が変えたかも追わないと決めた（#49）。再開するのは、マシンをまたいで共有する、多くの人に配る、数十のエージェントを束ねて落ちたら立て直す、のどれかが要るとき
  - 2026-11-26 に、**ハブの役目を変えて作り始めた**（#7。段階ごとに #147〜#155 に分けた。子のイシューがほぼ閉じたので、2026-12-11 に #7 を閉じた。残りは #150 の引数つきの `:Hub` と、#155 の差分の行から kiri へ飛ぶこと）。協働の層ではなく、**エディタの外側のプログラムの置き場と、配信の層**にする: kiri への接続を 1 本にまとめて変更や霧を配り（ブラウザの窓、`kiri --status`、外のツール）、lint や検査（見張り）を子プロセスとして持ち、落ちたら立て直す。置き場所はこのリポジトリの `hub/`（RPC の形を変えるとき、kiri とハブを同じ PR で直せるため。別に配りたくなったら切り出す）。ハブも下の「エディタの外側のプログラム」の 1 つで、kiri 本体には `:Hub`（引数なしは #182 の起動、引数つきは #150 の知らせ）のほかは足さない（ハブ専用でない一般の RPC は足すことがある。#256 の、接続が自分について 1 行を置く `note`）。2026-12-01 に、**ハブのプロセスは大元の 1 つ**（kiri の外で起動し、このマシンの kiri をすべて追う #153 のハブ）とし、プロジェクトは「大元のハブが持つ kiri と机」にするとユーザーと決めた（#195。[docs/dev/hub.md](docs/dev/hub.md) の「大元のハブとプロジェクト」）。`:Hub` の kiri ごとのハブは、大元のハブがないときだけ立てる。ハブがなくても kiri、ブリッジ、フック、`kiri --status` は今のとおり動く。ブラウザの窓（#149）はハブへ移し、ブリッジとフックと `kiri --status` は移さない（#7 の「今の機能をどうするか」）。2026-11-27 に、プラグインの置き場（#151）と見張りの検査をハブに移すこと（#152）は作らないと決めて閉じた（乗せるプログラムがまだない。見張りは人が頼んだときに見る `kiri:kiri-lookout` で足り、lint と言語サーバーは kiri の中にある）。外で常に動かしたいプログラムが 2 つ以上になったら、その形から約束を決める。要るのが `kiri_lookout.py check` 1 つなら、ハブが子プロセスとして持って立て直すだけにする。ハブは Elixir / Phoenix で書くので、下の「Python の標準ライブラリだけで書く」はハブには当てはめない
  - **kiri に付けるものは、エディタの外側のプログラムとして作る**。`--listen` / `--embed` につなぎ、kiri 本体には何も足さない。今あるのは MCP のブリッジ（#50、`plugin/kiri_mcp.py`）と Claude Code のプラグイン（#80。人ではなく Claude が kiri を道具として使うためのもの）で、どちらも Python の標準ライブラリだけで書く。ブラウザで霧を見る窓（#71）も最初は `tools/kiri_view.py`（標準ライブラリ、SSE）だったが、#149 でハブ（`hub/`）の LiveView に移して消した
  - **複数のエージェントで、どのモードでも守るのは 3 つだけ**（2026-11-20 にユーザーと決めた）: 編集が消えない（`expect` で 409）、ファイルが壊れない（1 回の呼び出しの編集をまとめて当てる）、人が戻せる（Undo）。作業の順序や途中の一貫性は、エージェントの間で混ざってもよいものとし、全員が終わったときにテストで確かめる。混ざってよいことをはっきりさせて動かすのが deep fog モード（#75、`:set deepfog`）で、既定は今の動き（エージェントごとのコミット `kiri_commit`）のまま。deep fog は人が見ていなくても同じに動き、AI が自分で霧を立てて晴らし、晴れたときの差分をデータで受け取れる（MCP の `kiri_fog`）。`kiri_commit` は、順序や依存を扱う機能をこれ以上足さない
  - **エージェントについて、今の様子は見せ、履歴は追わない**（2026-11-20 にユーザーと決めた。#81）。見せるのは、つながっているエージェントの一覧、名前、最後に動いた時刻、最後に触ったファイルで、接続が切れたら忘れる。誰がどの行を変えたかは記録しない（#49）。行ごとの印は編集のたびに付け直す必要があって重く、今の様子は接続ごとに数個の値で済むため。2026-11-25 に、Claude Code のフックで知る各セッションの今の状態（作業中、許可を待っている、返事を待っている）も見せることにした（#104。複数の Claude を並べたとき #103 に、人を待っているものを知るため）。これも状態 1 つを置き換えるだけで、履歴は持たない
- **プラグインは本体に組み込む**（#10）。Lua / Vim script は実行せず、Neovim のプラグインとの互換はねらわない。そのかわり、使わない機能は切れることと、軽さを保つことを条件にした。機能は次の 3 種類に分け、種類ごとにオンオフの仕方を変える。
  1. コマンドやキーで呼んだときだけ動く機能（`gc`、ファイル一覧、`:Git`）: 実行時のスイッチは置かない
  2. 自動で動く機能（ファイルタイプの判定、保存時の lint、全角空白の強調）: `:set` の真偽値のオプションで切る。既定でオンにするのは軽いものだけ
  3. 外部プロセスやソケットを持つ機能、または crate を足す必要がある機能（Claude Code 連携、LSP / Copilot、端末）: Cargo の feature にする。**既定のビルドには何も入れない**（ほかの組み込み機能も feature だが、既定のビルドに入れる。下の「組み込み機能の Cargo feature」）。入れてビルドした場合も既定はオフで、コマンドを打ったときに初めて起動する。Claude Code 連携の WebSocket は自前で書き、crate を増やさない
  - 起動時に機能の初期化をしない。スレッド・子プロセス・ソケットは、その機能を最初に使ったときに作る。1 つの機能は `src/builtin/` の 1 モジュールにまとめ、`editor.rs` からは少数のフックで呼ぶ
  - 既定のビルドの依存は crossterm, ropey, regex, unicode-width, serde_json の 5 つから増やさない
  - 全角空白の強調は、`:highlight` と `:match` を作らずに、組み込みの表示（`ideographicspace`、既定でオン）にした。日本語向けの調整を前提にするため（ユーザーの判断）。色は今の Neovim の設定と同じ DarkGreen の背景で、検索の一致や選択が重なったときはそちらを優先して描く
  - kiri にしかないオプションは、kirirc に `silent! set …` と書く決まりにする。Neovim は `silent!` があるとエラーを出さないので、同じ kirirc を Neovim でも読め、差分テストに使える（kiri 側に `silent!` の実装が要る）
  - **kirirc のサンプル**（#107、`doc/ja/kirirc.example` と `doc/en/kirirc.example`）: コメントの言葉だけが違う 2 つのファイルで、コマンドの行（コメントにした `" silent! set …` の例も含む）は同じにする（`set helplang=` だけは違ってよい）。キーは一般的な例で、ユーザーの kirirc ではない。kiri が書き出すコマンドは作らない（README の手順で `cp` する）。`tests/kirirc_example.rs` が、どのビルドでもエラーなく読めること、`silent! set` の行が `silent!` なしでも通ること（つづりの誤りを `silent!` が隠すため）、`<Plug>` の名前とマッピングの Ex コマンドが kiri のものであること、2 つの言葉がそろっていることを確かめ、CI が Neovim（`nvim --clean --headless -u`）で何も出ないことを確かめる。新しい `<Plug>` や kiri だけのオプションをサンプルに載せるかは任意。コメントはコマンドと同じ行に書かない（マッピングの右辺に入る）
  - **キーはリマップで変える**（#10）。ビルド時の設定では変えない。ビルド時は「機能を入れるか」、実行時は「どのキーで呼ぶか」と分けている。各機能は `<Plug>(kiri-…)` の名前を持ち（例: `<Plug>(kiri-comment)`）、`gc` のような既定のキーは、その名前への既定のマッピングとして静的な表に登録する（Neovim 0.10 以降の `gc` と同じく `:nunmap` で消せる）。`parser.rs` は文字の並びではなく `<Plug>` の名前でオペレータを知る。このため、#9 のマッピングを組み込み機能より先に作る
- Vim との互換性は**実物との差分テスト**で担保する。挙動に迷ったら Vim 9.1 / Neovim 0.12 の実際の動きに合わせる。Vim と Neovim で挙動が違う所は Neovim に合わせる（例: `nojoinspaces`）。
- **Neovim の思想に縛られない**。互換を守るのは、今ある操作（キー、Ex コマンド、オプション）の挙動に限る。新しく足す機能は Neovim の作法にこだわらず、見て操作できるもの（ポップアップ、プレビュー）も入れる。ただし、上の #10 の条件（使わないときは費用がかからない、切れる、crate を増やさない）は、見た目の機能にもそのまま当てはめる。
  - kiri は **Ghostty を前提にし、ターミナル.app でも使える**ようにする（2026-11-20 にユーザーと決めた。それまではターミナル.app が前提だった）。Ghostty でできることは使ってよいが、ターミナル.app で動かなくなる作りにはしない。端末が何に対応しているかを、起動時に問い合わせて待つことはしない（使うときに問い合わせるか、`COLORTERM` などの環境変数で決める）。VS Code は、開発中に画像を確かめるときに使う。よく見るのは Markdown、画像、図なので、プレビューはこの 3 つを優先する（#35 Markdown、#34 画像、#36 Mermaid の図）
  - 画像（#34）: Ghostty では端末の中に出す（Kitty の方式）。ターミナル.app は端末の中に画像を出せないので、外部のアプリで開く（開くコマンドは kirirc のオプションで選ぶ。`open`、`qlmanage -p`、`code` など）。どちらの端末でも使える外部のアプリで開く方を先に作る。図（#36）は、`mmdc` で画像にして同じように出すか、ブラウザの窓（ハブ、#149）で mermaid.js に描かせる
  - 色（#62）: Ghostty は True Color に対応している。ターミナル.app は 256 色までなので、そのときは 256 色の番号で描く
  - Markdown のプレビュー（#35）と、絞り込みの一覧やホバー（ウィンドウの上に重ねて描く層 #33 の上に作る）は文字だけで描くので、どちらの端末でもそのまま動く
- **Vim / Neovim との線引きと差別化**（#54）。ユーザーから「Neovim に寄せすぎると倫理的にどうか」と言われ、互換と独自の部分の境目を決めた。kiri は、Vim の操作で使える**独立したエディタ**として育てる。
  - **写さない**: Vim / Neovim のソースコード、ヘルプの文章、テストのファイルは写さない。挙動を比べるときは、実物を外から動かして結果だけを見る（差分テストはこの形）。Vim / Neovim の実装を読んで挙動を確かめるのはよいが、コードを訳して持ち込まない
  - **エラーの文**: Vim と同じ文（`E492: Not an editor command` など）にするのは、差分テストで比べるもの、つまり互換のために要るものに限る。kiri にしかない機能のメッセージは、kiri 独自の文にする
  - **互換を守るのは操作の入り口だけ**（キー、Ex コマンド、オプションの名前と挙動）。設定の書き方、拡張の仕組み、画面、ドキュメント、内部の作りは kiri 独自にする
  - **名前と見せ方**: kiri を Vim / Neovim の一部や派生として紹介しない。README には独立した実装であることを書く（#55）
  - **差別化の軸**: (1) AI との協働を最初から組み込む（#49〜#52、#39）、(2) プラグインに頼らず組み込みで軽い。軽さの予算を数字で決めて守る（#10、#52）、(3) 見て操作できる機能（#33〜#36）、(4) 霧にちなんだ機能と遊び心（#39〜#41）、(5) 日本語を使う人のための作り（#57 IME の自動切り替え、全角文字の扱い）
  - **新しい機能の Issue には「Neovim にない価値は何か」を 1 行書く**。足りない Vim の操作を足すだけなら「互換」と書けばよい
- **コミットのメッセージの件名の末尾に、関係するイシューを `(#N)` で付ける**（2026-12-08 にユーザーと決めた。いくつもあれば `(#216, #217)`）。GitHub がリンクにし、`git log --oneline` からイシューをたどれるため。イシューのない変更には付けない。件名の番号ではイシューは閉じないので、閉じるときは PR の説明に `Closes #N` を書く（`kiri_commit` の `body`）

## 構成

| ファイル | 役割 |
|---|---|
| `buffer.rs` | Rope、ファイルの読み書き、スナップショットによる Undo、表示幅の計算 |
| `settings.rs` | `:set` のオプション。全体の値（`Settings`）と、バッファごとに持つもの（`BufOpts`）。`Options` トレイトが `:set` の引数 1 つを当てはめる |
| `builtin/` | Neovim がプラグインや Lua のランタイムに任せている機能（#10）。1 機能 1 モジュール。今は `comment.rs`（`gc` / `gcc`）、`git.rs`（`:Git` `:Gread` `:Gwrite` `:Git blame` `:Gdiffsplit`）、`diffview.rs`（差分モード）、`explorer.rs`（ディレクトリの一覧）、`ime.rs`（入力ソースの切り替え）、`highlight.rs`（強調グループ、`:highlight`、`:colorscheme`）、`fogofwar.rs`（`:Fog`、`:FogOfWar`）、`gaslight.rs`（外で変わったファイル、`:checktime`、`:Gaslight`）、`brainfog.rs`（変更の履歴 `g;` `g,` `:changes`、`:BrainFog`、ファイルを離れた位置）、`diagram.rs`（Mermaid の図 `:Diagram`、文字の図）、`preview.rs`（Markdown のプレビュー `:Preview`）、`image.rs`（画像のバッファ、`gx`）、`picture.rs`（端末の中の画像）、`imagefile.rs`（画像の形式と大きさ。`image` と `preview` が使う）、`ghostty.rs`（Ghostty の分割 `:Ghostty` `:GhosttyRun` `:GhosttyLog` `:Claude`）、`inputline.rs`（#91 の入力欄と素通しモード）、`help.rs`（`:help`、`<C-]>`、RPC の `help`。テストは `help_tests.rs`）、`status.rs`（`kiri --status`。#103 の管理用のマス）、`grid.rs`（#103 の Ghostty に並べるマス、`kiri --input-for`、`:GhosttyGridClose`）、`toggles.rs`（#43 の切り替えの表、`:Toggles`、RPC の `toggles` / `toggle` と `toggled` の知らせ）、`claude.rs`（#17 の Claude Code の IDE 連携。MCP のツール、`:ClaudeCode` など、提案の差分）と `claudews.rs`（その WebSocket のサーバーとロックファイル）、`lsp.rs`（#143 の言語サーバーのクライアント。`:lsp`、診断、定義と参照）、`hub.rs`（#182 の `:Hub`。ハブを起動して窓を開く `'hubprg'` を走らせる）、`draw.rs`（#261 の `:Draw`。手で図を描く `'drawprg'` を走らせる）、`tabzoom.rs`（#119 の Ghostty の分割をほかのタブページで隠すこと。既定のビルドにない）。ほかのアプリで開く `open_external`（`openprg`）は画像と図が共有するので `builtin/mod.rs`（本体） |
| `autocmd.rs` | `:autocmd` / `:augroup` の定義と、イベント・パターンに合うコマンドの取り出し（実行は `Editor::fire`） |
| `undo.rs` | Undo ツリー（節は変更後のスナップショット）、番号・時間・保存の回数による移動、Undo ファイルの読み書き（`undofile`） |
| `popup.rs` | 重ねて描く層（ポップアップ）と、絞り込みの一覧の打鍵とあいまいな一致（#33） |
| `parser.rs` | ノーマル / ビジュアルモードのキー文法（`"x` カウント オペレータ カウント モーション）。キーを足しながら呼び、`Incomplete` / `Invalid` / `Done` を返す。`waits_for` は、次のキーにどのモードのマッピングが効くかを答える |
| `map.rs` | マッピングの表（`Table`、モードごと。全体の表と、バッファの表 `Buffer::maps`）、`{lhs} {rhs}` の解析（`<leader>` `<Cmd>` `<Plug>` `<Nop>` `<buffer>` `<nowait>`）、マッピングのコマンドの実行（`Maps::run`）、既定のマッピング（`DEFAULTS`）、コマンド名の省略形 |
| `editor.rs` | モードの状態遷移、オペレータ、挿入、ビジュアル、`.`、マクロ、Undo のまとめ方、スクロール |
| `motion.rs` | 単語の移動・括弧の対応・テキストオブジェクト（Rope の上の純粋な関数） |
| `format.rs` | `gq` / `gw`。行の列を受け取り整形後の行の列を返す純粋な関数と、言語ごとの 'comments'（Neovim の ftplugin の値） |
| `vblock.rs` | 矩形選択（`Ctrl-V`）。矩形は行の範囲と表示列の範囲で、1 行ごとに「どの文字がかかるか、端で切れる文字の外側と内側の幅」を求めてから各操作をする |
| `fold.rs` | 折りたたみ（#61）。インデントと印から作る折りたたみの木と、手で作って編集についていく折りたたみ（`zf`）、'foldcolumn' の文字、開いているかの印、`z` のコマンド、閉じた折りたたみを 1 行と数えるスクロール（`scroll_folded`） |
| `ex.rs` | 範囲指定と Ex コマンド（`impl Editor` を分けて書いている） |
| `search.rs` | Vim の magic 構文から Rust の regex への変換、ブロック単位の検索、置換 |
| `jumps.rs` | ジャンプの記録（`CTRL-O` / `CTRL-I`、`:jumps`）、ファイルをまたぐマーク（`A`〜`Z`）、代わりのファイル（`#`） |
| `tabpage.rs` | タブページ。今のタブページ以外のウィンドウの一式を預かり、切り替えで入れ替える。タブページの Ex コマンド、タブラインの名前 |
| `window.rs` | ウィンドウとレイアウトの木（Vim の frame にあたる）、分割・閉じる・大きさの調整、`Ctrl-W` |
| `wrap.rs` | 折り返し（`wrap`）のときに、1 行の各文字が何行目・何列目に来るか。描画、カーソルの位置、スクロール、`gj` などはすべてこれを通す |
| `render.rs` | セルの格子をウィンドウごとに作り、前のフレームと違う行だけを出力する |
| `mist.rs` | 霧の描き方（#171、'fogstyle'）。霧の厚さ、`cells` の斑点、`image` の画像の画素とノイズと Kitty の命令、送った画像を 2 枚で入れ替える `Painter` |
| `rpc.rs` | JSON-lines の RPC のメソッド。`--embed` では `main.rs` が標準入出力とつなぐ |
| `deepfog.rs` / `diff.rs` | deep fog（#75）: 霧を立てたときの全バッファの中身、変わったファイルの一覧、晴らしたときの差分、霧に加わっているセッション（#88）。`diff.rs` は行単位の差分（Myers）と unified 形式 |
| `server.rs` | `--listen`（`-l`）の Unix ソケット（パスにソケットでないものや、答えるソケットがあれば作らない。終わるときは、作ったときのデバイスと inode が同じときだけ消す。#110）。接続ごとのスレッドが要求を `Editor` を持つスレッドへ送り、`Hub` が答えて購読者に変更を知らせる。画面のループもテストも同じ `Hub` を使う。`Hub` は接続ごとの今の様子（名前、役割、最後の要求の時刻、最後のファイル）を持ち、`hello` と `agents` には自分で答える（#81） |
| `build.rs` | `kiri --version` に出すコミット（#66）。`git rev-parse --short HEAD` と、`src` `build.rs` `Cargo.toml` `Cargo.lock` に変更があれば `-dirty` を `KIRI_COMMIT` で渡す。git がないときや、パッケージがリポジトリの最上位でないとき（ほかのリポジトリの中で展開したアーカイブ）は空。走り直すのは、その 4 つか `HEAD`、今のブランチのファイル、`packed-refs`（どれも `--git-path` で求めるので worktree でも合う）が変わったときだけ。`.git/index` は見ない（`git status` でも書き換わり、そのたびに kiri をコンパイルし直すことになる）。ないファイルを `rerun-if-changed` に渡すと毎回走るので、あるものだけを渡す |
| `bin/kiri-hub.rs` | もう 1 つの実行ファイル `kiri-hub`（#182）。kiri の中からハブを起動して窓を開く。`kiri-hub pty` はハブの机の端末の疑似端末（#192、[docs/dev/hub.md](docs/dev/hub.md) の「パネルの机」）。kiri のライブラリは使わない（[docs/dev/hub.md](docs/dev/hub.md) の「kiri の中からハブを起動する」） |
| `draw/` | 手書きの図のアプリ `kiri-draw`（#261）。Swift 1 本を `draw/build.sh`（`swiftc`）でビルドする macOS のアプリで、Cargo のパッケージに入れない。描いた絵を AI に渡す流れは [docs/dev/builtin.md](docs/dev/builtin.md) の「手書きの図」 |
| `hub/` | ハブ（#7、#147）。Elixir / Phoenix の mix のプロジェクトで、kiri 本体とは別のプログラム（`Cargo.toml` の `exclude` で Cargo のパッケージに入れない）。kiri への接続、ブラウザの窓と編集、文書のページ、ほかのマシンから見ること、机は [docs/dev/hub.md](docs/dev/hub.md) |

## 組み込み機能の Cargo feature（#10）

組み込みの機能は、`src/builtin/` のモジュールごとに Cargo の feature にしてあり、**既定のビルドにはすべて入れる**（2026-11-20 にユーザーと決めた）。新しい組み込み機能を足すときは、feature を `Cargo.toml` に足して `default` に入れる。`--no-default-features` で全部を外した一番小さい kiri になる。

- 外した機能は、モジュールも、`Editor` / `Buffer` / `Window` のフィールドも、各所のフックも、そのテストもコンパイルしない（`#[cfg(feature = "…")]`）。`cfg` は少なく保つ: 1 か所に `cfg` 付きのフックの呼び出し 1 つ、散らばった判定より `cfg` 付きのフィールド
- 外した機能のコマンドは、Vim にもあるものは Vim と同じ `E319: Sorry, the command is not available in this version`、kiri だけのものは `… is not in this build of kiri (feature …)` で失敗する。どちらも `builtin::missing` の表（`GATED`）に機能ごとの 1 行で書く。キー（`g;`、`]c`）は知らないキーと同じく失敗する（パーサの腕も外す）。オプションは `:set` で受け付けて何もしない（1 つの kirirc をどのビルドでも使うため）
- 確かめるのは、既定、`--no-default-features`、機能 1 つだけ（`--no-default-features --features X`）での `cargo clippy --all-targets -- -D warnings` と `cargo test`。CI は既定と `--no-default-features` を回す。差分テスト（`vim_compat.py`）は既定のビルドだけ
- 既定のほかの組み合わせは `python3 tools/features.py`（`--no-default-features`、機能 1 つずつ、CI と同じ `claude` `lsp` `tabzoom`。名前を渡すとその機能の分だけ、`--clippy` で clippy だけ）で回す（#229）。ビルドは一時的なディレクトリ（`CARGO_TARGET_DIR`、incremental なし）にして、終わったら消す。cargo は古い成果物を消さないので、組み合わせを `target/` で回すと 1 つで約 300MB ずつ積もり、2026-12-14 に数十 GB になっていた。`target/` には普段のビルドだけを置く。同じ理由で、dev のプロファイルのデバッグ情報は行番号だけ（`Cargo.toml` の `debug = "line-tables-only"`。バックトレースの行番号は残り、デバッガで変数は見えない。既定のテストのビルドが 698MB から 560MB になった）
- `claude`（#17）、`lsp`（#143）、`tabzoom`（#119）は**既定のビルドに入れない**（`cargo build --features …` で入る。CI は 3 つを 1 つずつ clippy し、テストは `--features claude,lsp,tabzoom` で 1 回回す）。ほかの組み込み機能はすべて既定のビルドに入る
- 機能ごとに、外したビルドで何が消え、何が本体に残るかは、分野のファイルの「feature」の節にある（[builtin.md](docs/dev/builtin.md)、[fog.md](docs/dev/fog.md)、[lsp-claude.md](docs/dev/lsp-claude.md)、[ghostty.md](docs/dev/ghostty.md)、[hub.md](docs/dev/hub.md)）。機能を足したり、外し方を変えたりしたら、そこを直す

## 守っている不変条件（崩すとバグになる）

ここには、どこを直しても効くものだけを書く。分野ごとの不変条件は `docs/dev/` にある（上の「分野ごとの開発メモ」）。

- **Rope は最後の改行を持たない**。改行は `\n` だけにそろえる（CRLF は読み込み時に変換し、`crlf` フラグを見て書き出し時に戻す）。こうすると `len_lines()` が Vim の行数と一致する。ropey は `default-features = false`（`unicode_lines` なし）でビルドしている。`\r` や U+2028 を改行として数えないためで、`Buffer::line_len` はこれを前提に行頭の差で長さを求めている。
- **`Buffer::empty`** は Vim の「--No lines in buffer--」にあたり、空のファイル（0 バイトで保存）と「空行 1 行」（`\n` で保存）を区別する。全行を消す操作（`delete_range` の Lines、`:g/…/d` の高速経路、RPC の `set_lines` の全削除）で立て、挿入で下ろす。スナップショットにも含める。
- **Undo**: Rope の複製は O(1) なので、キー操作 1 つの前に `snapshot()` を取り、`version` が変わっていたら積む。挿入モードに入る操作と、オペレータに続く `/` の入力待ちのあいだは `undo_snap` に預けておき、`Esc` や検索の確定で積む。`undo_suspend > 0`（`:normal`、`:g` の本体）の間は積まず、外側の `run_ex` が 1 つにまとめて積む。`u` / `Ctrl-R` / `g-` / `g+` / `.` / `:undo` / `:earlier` / `:later` は自分で Undo を扱うので、外側で積まないようにしている（`manages_undo`、`undo_managed`）。
- **キーの入口は 2 つ**（`editor.rs`）。`handle_key` は打ったキーで、マッピングを通す。`exec_key` はマッピングの後のキーをそのまま実行する（`.` の再生はこちら）。打ったキーは先行入力（`typeahead`）に入り、`run_typeahead` が「マッピングに一致したら右辺に置き換える、しなければ先頭の 1 つを実行する」を繰り返す。残りのキーがもっと長いマッピングの先頭になり得る間は実行せずに待ち（`keys_waiting`）、画面のループが `timeoutlen` の後に `flush_keys` を呼ぶ。`feed`（RPC の `keys`、`--keys`、テスト）は最後に待たずに流す。Neovim で確かめた規則: 短いマッピングが一致していても、長いマッピングの先頭なら待つ。`:noremap` の右辺は再びマッピングしない（`<Plug>` だけは常にマッピングする）。`:map` の右辺が左辺で始まるとき、その部分はマッピングしない。引数を待つ状態（`f` の後の文字、`g` の後、`"` の後）のキーにはマッピングが効かない（`parser::waits_for`）。カウントの後のキーには効く（`3J` は `3` + `J` の右辺）
- **失敗（`beeped`、Vim のベル）で残りを捨てる**: コマンドが失敗したら、先行入力のうち打ったキーでないもの（マッピングの右辺、マクロ、`:normal` のキー）を捨てる。打ったキーは捨てない（差分テストは打ったキーとして送るので、失敗の後も続く）。失敗にするのは、エラーメッセージ、無効なキー、動けなかったモーション、範囲を作れなかったオペレータ、空行の `r` と `~`、数のない行の `Ctrl-A`、繰り返すもののない `.`、これ以上戻れない `u`、空のレジスタの `@x`、前の選択がない `gv`、ウィンドウが 1 つのときの `Ctrl-W w`。**失敗にしない**のは、空行の `x`・行頭の `X`（`dl` / `dh`）、空行の `diw` などの単語のテキストオブジェクト、空行の `Ctrl-A`、`%`（Neovim は matchit に割り当てていて失敗しない）、`:g` で一致なし（エラーではなくメッセージ）。どれも Neovim で確かめた。迷ったら失敗にしない（失敗にしすぎると、Vim では最後まで走るマクロが途中で止まる）
- **組み込み機能のキーは `<Plug>` の名前で呼ぶ**（#10）。`Key::Builtin(Builtin)` が 1 つの機能を表すキーで、パーサはこれを見てオペレータやテキストオブジェクトを知る（`gc` という文字の並びは知らない）。既定のキーは `map.rs` の `DEFAULTS` にあるマッピング（`gc` → `<Plug>(kiri-comment)` など）で、`:nunmap` で消せる。先行入力で `<Plug>(名前)` にマッピングがなければ、`run_typeahead` が名前を `Builtin` に変えて実行する（利用者が同じ名前のマッピングを定義すれば、そちらが勝つ）。`.` はマッピングの後のキーを記録するので、`Key::Builtin` がそのまま入る。機能を足すときは、`Builtin` に名前を足し、`DEFAULTS` に既定のキーを足し、本体を `src/builtin/` に置く
- **今のウィンドウの表示状態はバッファが持つ**。カーソル、`want_col`、`top`、`left` は、今のウィンドウの分だけ `Buffer` のフィールドにあり、ほかのウィンドウの分は `Window::view` にある。ウィンドウを切り替えるときに `save_view` / `load_view` で入れ替える。こうしたのは、編集のコードが `self.buf().cursor` を 200 か所近く使っていて、それを変えずに済ませるため。今のウィンドウの `Window::buf` と `Window::view` は `save_view` するまで古いままで、正しいのは `Editor::cur` とバッファの方。描画などで読むときは `win_state` を通す。
- **今のタブページのウィンドウはエディタが持つ**（`Editor::wins`、`win`、`prev_win`、`layout`）。ほかのタブページの分は `Editor::tabs` にあり、今のタブページの要素（`tabs[tab]`）は空にしておく。切り替えるときに `stash_tab` / `show_tab` で入れ替える。「今のウィンドウの表示状態はバッファが持つ」と同じ考え方で、ウィンドウを扱う既存のコードを変えずに済ませるため。**すべてのウィンドウを見る処理は、`tabs` の中も回す**: ほかのウィンドウの位置の補正（`sync_other_views`）、バッファを消したときの番号の詰め直し（`delete_buffer`）、ほかで表示中かの判定（`shown_elsewhere`、`other_wins`）。ウィンドウの id は全タブページで重ならない。タブラインは 2 つ目のタブページができたときに 1 行使うので、ウィンドウの領域の大きさは `layout_size` で求め、画面上の位置は `Editor::rects`（`layout.rects()` をタブラインの分だけ下げたもの）で取る。預けてあるタブページのレイアウトは、表示するときに今の画面の大きさに合わせ直す（`relayout`）
- **色はすべて強調グループから取る**（#62、`builtin/highlight.rs`）。`render.rs` に色を直に書かない。色を付けるものを足すときは、`groups!` の表にグループを足し（表の順が `Hl` の順で、`:highlight` の一覧の順）、描くときに `Palette` に聞く。`pal.get(g)` はグループだけの値で、今のセルの上に重ねる（`Style::over`。グループにある色だけが替わり、属性は足される）。`pal.full(g)` は `Normal` の上に置いた値で、新しく描くセルに使う。文字の色の重ね方は、`Normal` → `CursorLine` → 構文 → 差分の行（Vim と同じく構文の上）→ 霧 → 一覧 → 全角空白 → `DiffText` → 検索（置き換える）→ `Visual`。選択が改行まで及ぶかは `reverse` ではなく `sel_end` で見る（desert の `Visual` は反転しない）。起動時には何も作らない。配色は静的な表（`desert` は `default` との違いだけ）で、`:highlight` の変更はその上の一覧。`Palette` はウィンドウを描くたびに作る（50 ほどのグループのリンクをたどるだけ）
- **人の `u` は、エージェントの変更も時間の順に取り消す**（Vim と同じく、Undo はバッファに 1 本。2026-11-20 にユーザーと決めた）。エージェントの変更だけを飛ばす作りにはしない。取り消された変更は、`kiri_commit` がコミットから外す
- **外からの編集は、人が打っている最中でも別の Undo の手順にする**（`external_edit_in`）。人が挿入モードで打っている間は、Undo の手順が開いたまま（`undo_snap`）なので、そのまま外からの編集を入れると、人の `u` 1 回で両方が消えていた（#51 の試行で見つけた）。外からの編集の前に人の手順を閉じ、編集を 1 手順として積み、その後に人の手順を開き直す。人の挿入は 2 つの手順に分かれるが、`.` は挿入全体を繰り返す
- RPC は範囲外の位置を**黙って丸めない**（400 を返す）。古い情報で動いているエージェントに気づかせるため。
- **AI から使う経路の決まり**（#52）。RPC の `keys` は、利用者のマッピングを通さない（`feed_clean`。`kiri --clean` と同じ意味で実行し、組み込みの既定のマッピングだけが効く）。`--listen` は kirirc を読むので、通すと AI の送った `J` が利用者の割り当てで別の動きになる。通したいときだけ `remap: true` を付ける（差分テストは付けている）。人のための自動の機能（#10 の種類 2）は、`--embed` と `--headless` では動かさない。`deepfog`（#75）は人のためではなくエージェントの作業の仕方を決めるものなので、この例外として AI の経路でも動かす（霧を描く部分だけは画面がなければ何もしない）。RPC で返すメッセージは、いつも普通の言い回しにする
- **RPC の `edits`**: 複数の `edit` を、位置を適用前のものとして受け取り、後ろから順に適用する（前の編集で位置がずれないように）。範囲外・`expect` の不一致・重なりが 1 つでもあれば、何も変えずにエラーを返す（何番目かを `error.data.index` に入れる）。全体が Undo の 1 手順。並べ方は `rpc::text_order`（始まりの位置、同じ位置なら挿入を置き換えより前、挿入どうしは渡された順。LSP のテキストの編集と同じ）で、重なりの判定（`rpc::overlap`）も同じ並びで隣どうしを見る。挿入が重なるのは置き換えの中にあるときだけ。前は始まりの位置だけで並べていたので、同じ位置の挿入と置き換えが渡された順で当たり、挿入が先だと置き換えがその文字を消して、元の文字が残った（#156 の Kani のハーネスが反例を出した）。LSP の `WorkspaceEdit` も同じ 2 つを通る
- **RPC の `path`**（#49）: 読み書きのメソッドは `target` で対象のバッファを決める。開いていなければ `Editor::open_background` が裏で開く。ウィンドウには出さず、今のバッファもカーソルも変えない。ファイルの自動コマンド（`BufRead`、`FileType`）は「今のバッファ」に効くので、その間だけ `cur` を差し替えて走らせ、終わったら戻す。今のバッファ以外への編集は `external_edit_in` で、そのバッファの Undo の 1 手順になる（人の `u` は、今のバッファの手順しか戻さない）。そのバッファを映しているウィンドウのカーソルは、`Buffer::changes` の仕組みでずれる
- **RPC の `expect`**: 書き換える範囲の今の中身が、呼び出し側が前に読んだ中身と同じかだけを見る（ほかの場所の変更では断らない）。違えば 409 で、`error.data` に範囲の今の中身を入れる。位置のずれ（ほかのエージェントが上に行を足した場合）は追わない。そのときは中身が合わずに 409 になり、返った中身を見てやり直すことになる。誰が変えたかは記録しない（2026-11-19 にユーザーと決めた）
- **画面つきの kiri を外から動かすテストやデモでは、端末（pty）の出力を読み続ける**。読まないと出力がたまり、kiri が書き込み待ちで止まって、RPC の応答も返らなくなる（`tools/agents_demo.py` で起きた。本物の端末は常に読むので、実際の利用では起きない）

## 検証の手順（変更したら必ず回す）

かかる時間の目安（8 コア）: 1 が数秒、2 がビルド 15 秒 + 12 秒、ランダムな入力 10 万件が 45 秒、4 の性能が約 1 分。作業の途中は 1 と、2 を `-k` で絞ったものだけにし、全部を回すのは PR の前の 1 回にする。4 は、キーの処理やファイルの読み書きを変えたときだけでよい。各手順の細かい話（作り、癖、測った値、決めた理由）は [docs/dev/testing.md](docs/dev/testing.md)。

1. `cargo test`（ライブラリ 291 件、`main.rs` の引数の解析と起動処理 7 件、画面のスナップショット 50 件。`--no-default-features` ではライブラリ 176 件、画面 29 件、ランダムな入力 1 件）と `cargo clippy --all-targets`（警告 0 を保っている）。ほかの feature の組み合わせは `python3 tools/features.py`（上の「組み込み機能の Cargo feature」。`target/` に積もらせない）
2. `cargo build --release && python3 tools/vim_compat.py target/release/kiri` → 終了コード 0 が合格（今は 1566 件中 1561 件が一致し、`KNOWN` は 5 件）。基準は **Neovim**（`nvim --embed` に、打ったキーとして送る）で、書き出したファイル、カーソル、レジスタを比べる。`KNOWN` にない違いも、`KNOWN` のケースが一致するようになったことも失敗にする。Vim は参考で、合否には使わない。作業中は `-k {文字列}` で絞り、`--no-vim` で参考の Vim を省く。PR の前には絞り込まずに全部を回す。ケースは `CASES` に `(テキスト, キー)` を足す（拡張子と kirirc も渡せる）。Neovim の癖とキーの書き方は testing.md
3. 画面: `tests/screen.rs` のスナップショットテスト（`cargo test` に含まれる）が、`render::build` の結果を文字列で比べる。画面は小さく（24 桁 × 8 行ほど）、色や反転は必要な行だけを 1 文字ずつの記号（`styles`）で比べる。描画を変えて差が出たら、出力を目で確かめてから期待値を直す。実際の端末での見た目は `tools/screen.py`（PTY と pyte。pyte は作業用の venv に入れる）で確かめる。こちらは CI では回さない。Neovim の画面と比べたいだけなら、pyte は要らない。`tools/nvim_rpc.py` で `nvim --embed` に `nvim_ui_attach(幅, 高さ, {})` を送ると、`screenstring(行, 列)` と `screencol()` / `screenrow()` で画面の文字とカーソルの位置を取り出せる（`list` の表示はこれで確かめた）。
   - ランダムな入力（`tests/fuzz.rs`）: コマンドごとに不変条件と描画を確かめ、最後に Undo / Redo と Undo ファイルを確かめる。CI は種 1〜25 だけ。大きく変えたら手元で `KIRI_FUZZ_CASES=100000 cargo test --release --test fuzz`（約 45 秒）。失敗したら、報告された種を 1 つだけ `KIRI_FUZZ_SEED=… KIRI_FUZZ_VERBOSE=1` で流す（並列なので、ほかの種の失敗のことがある）
4. 性能: `python3 tools/bench.py target/release/kiri <作業ディレクトリ>`。TUI の起動時間は、Vim / Neovim が端末への問い合わせの応答を待つ時間を含むので、比較には使わない。
   - 軽さの基準（#10）: 既定のビルドの release バイナリは 5MB まで。`kiri --clean` の起動して終了するまでの時間と、メモリ（`bench.py` の出す footprint）は基準の値から 10% まで。AI の経路（`--ai`。`kiri --embed` の起動、RPC の往復、footprint）も同じく 10% まで。超えたら理由を書く。基準の値と、最大 RSS で見ない理由は testing.md
5. RPC: `python3 tools/agents_demo.py target/release/kiri <短いパス>`。MCP のブリッジ: `python3 tools/kiri_mcp_test.py target/release/kiri`（数秒。`initialize` / `tools/list` / `tools/call` の往復と、すべての道具を、画面なしの kiri と、画面つきの kiri に 2 つつないだ場合の両方で確かめる。git のリポジトリを作って、エージェントごとのコミットも確かめる）。見張り: `python3 tools/kiri_lookout_test.py target/release/kiri`（数秒。一時的な git のリポジトリを作る）。霧の PR: `python3 tools/kiri_fog_pr_test.py target/release/kiri`（数秒。`gh` は代わりのプログラムで、GitHub には触らない）。チャットルーム: `python3 tools/kiri_chat_test.py target/release/kiri`（3 秒ほど。`claude` は代わりのプログラム）。人狼: `python3 tools/kiri_wolf_test.py target/release/kiri`（1 秒ほど）。ハブの起動の入口: `python3 tools/kiri_hub_test.py target/release/kiri-hub`（1 秒ほど。偽の `mix`）
6. 依存のライセンス（crate を足したり上げたりしたとき）: `cargo metadata --format-version 1 --locked` の `packages[].license` で、すべての crate が MIT として使えることを確かめる（kiri は MIT。`--offline` は付けない）。README の「ライセンス」の表も直す。ハブの Hex のパッケージは MIT と Apache-2.0、編集の部品の npm のパッケージは MIT だけ。それぞれの確かめ方は testing.md
7. 構成図（#30、[docs/architecture.md](docs/architecture.md)）: モジュールや `src/builtin/` の機能を足したり消したり、依存の向きやフックの場所、キーの処理の流れ、Undo の積み方を変えたりしたときは、同じ PR で図を直す。図に書いたモジュール名と関数名が `src/` にあることを `grep -rn` で確かめる（名前を変えたら、`grep -rn 古い名前 docs` で図に残っていないかを見る）。まだないものは「予定」と書いて点線で描き、作ったら実線にする。図は GitHub が描ける Mermaid に限る（HTML を使わない。記号の入ったラベルは `"…"` で囲む。`<` `>` は `#lt;` `#gt;` と書く）。図を変えたら GitHub の画面で表示されることを見る
8. 形式検証（#156。何を確かめているかは [docs/verification.md](docs/verification.md)。ハーネスや設定、確かめる性質を変えたら表も直す）: `cargo kani --lib`（約 45 秒）と `python3 tools/tla/check.py`（約 2 分）。Kani は CI で回さないので、ハーネスの実装（`rpc::text_order` / `overlap`、`Change::shift` / `shift_mark`）を変えたら手元で回す。TLA+ の CI は `tools/tla/` が変わったときだけなので、モデルの動作に対応する実装を変えたら手元で回す。入れ方、ハーネスの書き方、モデルの中身は testing.md
9. ハブ（`hub/` か、ハブが話す RPC の形 `src/rpc.rs` `src/server.rs` を変えたとき）: `cd hub && mix deps.get && mix format --check-formatted && MIX_ENV=test mix compile --warnings-as-errors && mix test`（10 秒ほど。本物の kiri を起動するテストがあるので、先にリポジトリ直下で `cargo build --release` する。なければそのテストを飛ばす）。`mix format` はディスクに直に書くので、共有の kiri で編集しているときは `--check-formatted` だけを走らせ、直す所は kiri の道具で書く。編集の部品（`hub/assets/`）を変えたら `mix assets.setup && mix assets.build` も通し、ヘッドレスの Chrome かブラウザで打ってみる（`npm ci` はロックファイルどおりに入れる。`npm install` はロックファイルを書き換えるので、版を変えるときだけ。ハブの CI も、ロックファイルから作れることを確かめる。Node の版は `mise.toml`）。Erlang と Elixir は `mise.toml` に書いた版（今は 29.1.2 と 1.20.5-otp-29）。依存を取ってくるので、サンドボックスの中ではネットワークが要る

CI（`.github/workflows/ci.yml`）は 1 と 2（clippy は `--features claude`、`lsp`、`tabzoom` の 1 つずつでも、テストは 3 つをまとめて 1 回）と、MCP のブリッジ・見張り・霧の PR・チャットルーム・人狼・`kiri-hub` のテストを回す。ハブ（9）は `hub.yml`、TLA+ は `tla.yml` で、関係するファイルが変わったときだけ回す。**下書きの PR ではどのジョブも走らない**（ready にしたときと、その後の push で走る）ので、エージェントは手元で回す。マージに CI の合格は求めていない。Rust、Erlang、Elixir の版は `mise.toml` に書き、CI もそこから読む（版を上げるときは `mise.toml` だけを書き換える）。Vim と Neovim の版は `ci.yml` で固定している。リリース（#180）は `v` のタグで、全部が通ったときだけ下書きのリリースを作り、公開は人が見てからする。`concurrency`、`paths-ignore`、呼ばれたワークフローの決まりは testing.md

## 次にやるなら（優先順）

- ハブのブラウザの窓（#149）の続き: 霧のページ（#173 で作った `/fog`）から霧を立てる・晴らす、差分の行からエディタのその行へ飛ぶ（#155）
