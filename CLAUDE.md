# kiri — 開発メモ（引き継ぎ）

Vim / Neovim を置き換える Rust 製エディタ。2026-11-18 に初版を作った。利用者向けの説明は [README.md](README.md)。このファイルには、コードを読んでも分からない前提・判断・検証の手順をまとめる。

## 方針（ユーザーと決めたこと）

- 最初の動機は「開発言語の置き換えによる効果」。途中でユーザーから「複数の AI の協働を考えると Elixir がよいのでは」と聞かれ、**二層構成**に決めた。エディタ本体は Rust（起動の速さ、端末の扱い、テキスト処理）、協働の層（セッション管理、配信、監視）は将来 Elixir / Phoenix で作る。ユーザーからは「Elixir の実装までは進まない可能性が高い」と言われているので、**RPC はそれ単体で役に立つ形**にしてある（`--embed` と `--listen`）。
- **プラグインは本体に組み込む**（#10）。Lua / Vim script は実行せず、Neovim のプラグインとの互換はねらわない。そのかわり、使わない機能は切れることと、軽さを保つことを条件にした。機能は次の 3 種類に分け、種類ごとにオンオフの仕方を変える。
  1. コマンドやキーで呼んだときだけ動く機能（`gc`、ファイル一覧、`:Git`）: 実行時のスイッチは置かない
  2. 自動で動く機能（ファイルタイプの判定、保存時の lint、全角空白の強調）: `:set` の真偽値のオプションで切る。既定でオンにするのは軽いものだけ
  3. 外部プロセスやソケットを持つ機能、または crate を足す必要がある機能（Claude Code 連携、LSP / Copilot、端末）: Cargo の feature にする。**既定のビルドには何も入れない**。入れてビルドした場合も既定はオフで、コマンドを打ったときに初めて起動する。Claude Code 連携の WebSocket は自前で書き、crate を増やさない
  - 起動時に機能の初期化をしない。スレッド・子プロセス・ソケットは、その機能を最初に使ったときに作る。1 つの機能は `src/builtin/` の 1 モジュールにまとめ、`editor.rs` からは少数のフックで呼ぶ
  - 既定のビルドの依存は crossterm, ropey, regex, unicode-width, serde_json の 5 つから増やさない
  - kiri にしかないオプションは、kirirc に `silent! set …` と書く決まりにする。Neovim は `silent!` があるとエラーを出さないので、同じ kirirc を Neovim でも読め、差分テストに使える（kiri 側に `silent!` の実装が要る）
  - **キーはリマップで変える**（#10）。ビルド時の設定では変えない。ビルド時は「機能を入れるか」、実行時は「どのキーで呼ぶか」と分けている。各機能は `<Plug>(kiri-…)` の名前を持ち（例: `<Plug>(kiri-comment)`）、`gc` のような既定のキーは、その名前への既定のマッピングとして静的な表に登録する（Neovim 0.10 以降の `gc` と同じく `:nunmap` で消せる）。`parser.rs` は文字の並びではなく `<Plug>` の名前でオペレータを知る。このため、#9 のマッピングを組み込み機能より先に作る
- Vim との互換性は**実物との差分テスト**で担保する。挙動に迷ったら Vim 9.1 / Neovim 0.12 の実際の動きに合わせる。Vim と Neovim で挙動が違う所は Neovim に合わせる（例: `nojoinspaces`）。

## 構成

| ファイル | 役割 |
|---|---|
| `buffer.rs` | Rope、ファイルの読み書き、スナップショットによる Undo、表示幅の計算 |
| `parser.rs` | ノーマル / ビジュアルモードのキー文法（`"x` カウント オペレータ カウント モーション）。キーを足しながら呼び、`Incomplete` / `Invalid` / `Done` を返す |
| `editor.rs` | モードの状態遷移、オペレータ、挿入、ビジュアル、`.`、マクロ、Undo のまとめ方、スクロール |
| `motion.rs` | 単語の移動・括弧の対応・テキストオブジェクト（Rope の上の純粋な関数） |
| `ex.rs` | 範囲指定と Ex コマンド（`impl Editor` を分けて書いている） |
| `search.rs` | Vim の magic 構文から Rust の regex への変換、ブロック単位の検索、置換 |
| `window.rs` | ウィンドウとレイアウトの木（Vim の frame にあたる）、分割・閉じる・大きさの調整、`Ctrl-W` |
| `render.rs` | セルの格子をウィンドウごとに作り、前のフレームと違う行だけを出力する |
| `rpc.rs` | JSON-lines の RPC。`main.rs` が標準入出力 / Unix ソケットとつなぐ |

## 守っている不変条件（崩すとバグになる）

- **Rope は最後の改行を持たない**。改行は `\n` だけにそろえる（CRLF は読み込み時に変換し、`crlf` フラグを見て書き出し時に戻す）。こうすると `len_lines()` が Vim の行数と一致する。ropey は `default-features = false`（`unicode_lines` なし）でビルドしている。`\r` や U+2028 を改行として数えないためで、`Buffer::line_len` はこれを前提に行頭の差で長さを求めている。
- **`Buffer::empty`** は Vim の「--No lines in buffer--」にあたり、空のファイル（0 バイトで保存）と「空行 1 行」（`\n` で保存）を区別する。全行を消す操作（`delete_range` の Lines、`:g/…/d` の高速経路、RPC の `set_lines` の全削除）で立て、挿入で下ろす。スナップショットにも含める。
- **Undo**: Rope の複製は O(1) なので、キー操作 1 つの前に `snapshot()` を取り、`version` が変わっていたら積む。挿入モードに入る操作と、オペレータに続く `/` の入力待ちのあいだは `undo_snap` に預けておき、`Esc` や検索の確定で積む。`undo_suspend > 0`（`:normal`、`:g` の本体）の間は積まず、外側の `run_ex` が 1 つにまとめて積む。`u` / `Ctrl-R` / `.` / `:undo` は自分で Undo を扱うので、外側で積まないようにしている（`manages_undo`、`undo_managed`）。
- **`.`**: 変更のコマンドのキーを `dot_rec` に記録する。挿入モードや検索の入力が続く間は記録を伸ばし、終わったところで `dot` に確定する。再生中（`replaying`）は記録しない。
- **縦移動で戻る列**（`want_col`）: 一括実行中は `want_dirty` を立てるだけにし、縦移動の**前**に `materialize_want` で確定させる。確定させずに縦移動すると、移動後の位置から列を計算してしまう（`3ljj` のテストで見つけた）。
- **今のウィンドウの表示状態はバッファが持つ**。カーソル、`want_col`、`top`、`left` は、今のウィンドウの分だけ `Buffer` のフィールドにあり、ほかのウィンドウの分は `Window::view` にある。ウィンドウを切り替えるときに `save_view` / `load_view` で入れ替える。こうしたのは、編集のコードが `self.buf().cursor` を 200 か所近く使っていて、それを変えずに済ませるため。今のウィンドウの `Window::buf` と `Window::view` は `save_view` するまで古いままで、正しいのは `Editor::cur` とバッファの方。描画などで読むときは `win_state` を通す。
- **ほかのウィンドウの位置の補正**: ほかのウィンドウが表示しているバッファだけ、`Buffer::changes` に変更（`Change`: どの範囲がどこまでの文字列に置き換わったか、どの行が丸ごと消えたか）を記録する。`sync_other_views` がそれをほかのウィンドウのカーソルと `top` に当てはめる（Vim の `mark_adjust` と同じ規則）。呼ぶのはキー処理の終わり、`save_view` の最初（一括実行の途中で窓を移る場合のため）、`external_edit` の後、`sync_layout`。テキスト全体の置き換え（Undo、`:s`、`:g` の高速経路、`:e!`）は対応づけられないので、範囲に丸めるだけにしている。マークはまだ補正していない。
- **検索の折り返しは警告**（`info`）であり、エラーではない。エラーにすると、マクロがそこで止まってしまう。
- RPC は範囲外の位置を**黙って丸めない**（400 を返す）。古い情報で動いているエージェントに気づかせるため。

## 検証の手順（変更したら必ず回す）

1. `cargo test`（60 件）と `cargo clippy --all-targets`（警告 0 を保っている）
2. `cargo build --release && python3 tools/vim_compat.py target/release/kiri` → 終了コード 0 が合格（今は 235/259 が一致し、24 件が `KNOWN`）。基準は **Neovim**。Neovim を `nvim --embed` で起動し、キーを `nvim_input` でまとめて送る（打ったキーとして扱われるので、`:normal` と違って Undo はコマンドごとに区切られ、失敗したモーションの後も続く）。比べるのは、書き出したファイル、カーソル（行と文字単位の列）、レジスタ（`"` `0`〜`9` `-` `a`〜`z` と、行単位かどうか）。kiri は `kiri --embed` の RPC（`state`、`registers`）で同じものを取り出す。Neovim と違い、かつ `KNOWN` にないケースがあると失敗する。`KNOWN` のケースが一致するようになった場合も失敗する（一覧を正確に保つため）。`KNOWN` のうち 15 件は `startofline` の差（kiri は Vim と同じく行の最初の非空白文字へ移り、Neovim の既定は `nostartofline`）。Vim は `:normal` で動かしてファイルだけを比べる参考で、合否には使わない（`:normal` による差の 3 件が `VIM!=NVIM` として出る。Vim の `-es` ではカーソルが**最終行**から始まるので、先に `-c 1` を入れている。最後に `-c wq -c qa!` を実行するのは、ウィンドウが複数あると `wq` は窓を閉じるだけになるため）。msgpack-RPC のクライアントは `tools/nvim_rpc.py`（標準ライブラリだけで書いてある）。Neovim は待ち状態（カウントや演算子の入力中）では RPC の要求を処理しないので、キーを 1 つずつ送って応答を待つと止まる。ケースは並列に実行する（`-j`、手元で約 5 秒）。ケースを足すときは `CASES` に `(テキスト, キー)` を加える。
3. 画面: pyte を入れた仮想環境で、PTY 上の画面を再現して確かめた（tmux は入っていない）。`pip install pyte` を作業用ディレクトリの venv に入れ、`pty.fork` で起動して `pyte.ByteStream` に流す。
4. 性能: `python3 tools/bench.py target/release/kiri <作業ディレクトリ>`。TUI の起動時間は、Vim / Neovim が端末への問い合わせの応答を待つ時間を含むので、比較には使わない。
   - 軽さの基準（#10）: 既定のビルドの release バイナリは 3MB まで（2026-11-18 の時点で 2.2MB）。`kiri --clean` の起動時間と最大 RSS は、README の表の値（起動して終了で 15ms / 2MB）から 10% まで。超えたら理由を書く
5. RPC: `python3 tools/agents_demo.py target/release/kiri <短いパス>`

CI（`.github/workflows/ci.yml`）は 1 と 2 を回す。Rust 1.99.1、Vim 9.1.1752（タグからビルドしてキャッシュ）、Neovim 0.12.6 に固定している。手元のバージョンを上げたら、ここも合わせる。

プロファイルは macOS の `sample` で取った。`CARGO_PROFILE_RELEASE_DEBUG=true CARGO_PROFILE_RELEASE_STRIP=false cargo build --release --target-dir <作業用>` でシンボル付きのバイナリを作り、`--headless` で重い処理を走らせて `sample <pid> 2` する。`:%norm` が遅かった原因は、`line_len` が毎回 `RopeSlice` を作っていたことと、キーごとに `want_col` を計算するために行全体を走査していたことだった。

## 次にやるなら（優先順）

- 長い行の折り返し表示（表示の計算は `Rect` の幅に合わせる）
- マークの補正（`Buffer::changes` の仕組みをマークにも使える）、`startofline` を Neovim に合わせるか
- 矩形選択（`Ctrl-V`）、`gq`
- Undo ツリーと永続化（スナップショットの列をそのまま書き出せる）
- Elixir の協働ハブ: `--listen` のソケットにつなぐ GenServer を 1 つのセッションとし、Phoenix Channels で配信する。競合は今の `if_version` による拒否から始め、必要になったら OT / CRDT に進める
