# kiri — 開発メモ（引き継ぎ）

Vim / Neovim を置き換える Rust 製エディタ。2026-11-18 に初版を作った。利用者向けの説明は [README.md](README.md)。このファイルには、コードを読んでも分からない前提・判断・検証の手順をまとめる。

## 方針（ユーザーと決めたこと）

- 最初の動機は「開発言語の置き換えによる効果」。途中でユーザーから「複数の AI の協働を考えると Elixir がよいのでは」と聞かれ、**二層構成**に決めた。エディタ本体は Rust（起動の速さ、端末の扱い、テキスト処理）、協働の層（セッション管理、配信、監視）は将来 Elixir / Phoenix で作る。ユーザーからは「Elixir の実装までは進まない可能性が高い」と言われているので、**RPC はそれ単体で役に立つ形**にしてある（`--embed` と `--listen`）。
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
| `render.rs` | セルの格子を作り、前のフレームと違う行だけを出力する |
| `rpc.rs` | JSON-lines の RPC。`main.rs` が標準入出力 / Unix ソケットとつなぐ |

## 守っている不変条件（崩すとバグになる）

- **Rope は最後の改行を持たない**。改行は `\n` だけにそろえる（CRLF は読み込み時に変換し、`crlf` フラグを見て書き出し時に戻す）。こうすると `len_lines()` が Vim の行数と一致する。ropey は `default-features = false`（`unicode_lines` なし）でビルドしている。`\r` や U+2028 を改行として数えないためで、`Buffer::line_len` はこれを前提に行頭の差で長さを求めている。
- **`Buffer::empty`** は Vim の「--No lines in buffer--」にあたり、空のファイル（0 バイトで保存）と「空行 1 行」（`\n` で保存）を区別する。全行を消す操作（`delete_range` の Lines、`:g/…/d` の高速経路、RPC の `set_lines` の全削除）で立て、挿入で下ろす。スナップショットにも含める。
- **Undo**: Rope の複製は O(1) なので、キー操作 1 つの前に `snapshot()` を取り、`version` が変わっていたら積む。挿入モードに入る操作と、オペレータに続く `/` の入力待ちのあいだは `undo_snap` に預けておき、`Esc` や検索の確定で積む。`undo_suspend > 0`（`:normal`、`:g` の本体）の間は積まず、外側の `run_ex` が 1 つにまとめて積む。`u` / `Ctrl-R` / `.` / `:undo` は自分で Undo を扱うので、外側で積まないようにしている（`manages_undo`、`undo_managed`）。
- **`.`**: 変更のコマンドのキーを `dot_rec` に記録する。挿入モードや検索の入力が続く間は記録を伸ばし、終わったところで `dot` に確定する。再生中（`replaying`）は記録しない。
- **縦移動で戻る列**（`want_col`）: 一括実行中は `want_dirty` を立てるだけにし、縦移動の**前**に `materialize_want` で確定させる。確定させずに縦移動すると、移動後の位置から列を計算してしまう（`3ljj` のテストで見つけた）。
- **検索の折り返しは警告**（`info`）であり、エラーではない。エラーにすると、マクロがそこで止まってしまう。
- RPC は範囲外の位置を**黙って丸めない**（400 を返す）。古い情報で動いているエージェントに気づかせるため。

## 検証の手順（変更したら必ず回す）

1. `cargo test`（42 件）と `cargo clippy --all-targets`（警告 0 を保っている）
2. `cargo build --release && python3 tools/vim_compat.py target/release/kiri` → 236/239 が基準。残りの 3 件は `:normal` による比較の差で、PTY を使って対話モードの Vim と一致することを確かめてある（Vim の `-es` ではカーソルが**最終行**から始まるので、スクリプトは先に `-c 1` を入れている）。ケースを足すときは `CASES` に `(テキスト, キー)` を加える。
3. 画面: pyte を入れた仮想環境で、PTY 上の画面を再現して確かめた（tmux は入っていない）。`pip install pyte` を作業用ディレクトリの venv に入れ、`pty.fork` で起動して `pyte.ByteStream` に流す。
4. 性能: `python3 tools/bench.py target/release/kiri <作業ディレクトリ>`。TUI の起動時間は、Vim / Neovim が端末への問い合わせの応答を待つ時間を含むので、比較には使わない。
5. RPC: `python3 tools/agents_demo.py target/release/kiri <短いパス>`

プロファイルは macOS の `sample` で取った。`CARGO_PROFILE_RELEASE_DEBUG=true CARGO_PROFILE_RELEASE_STRIP=false cargo build --release --target-dir <作業用>` でシンボル付きのバイナリを作り、`--headless` で重い処理を走らせて `sample <pid> 2` する。`:%norm` が遅かった原因は、`line_len` が毎回 `RopeSlice` を作っていたことと、キーごとに `want_col` を計算するために行全体を走査していたことだった。

## 次にやるなら（優先順）

- 画面の分割（`Editor` が 1 つのバッファの表示位置を `Buffer` に持っているので、ウィンドウ構造体に分ける必要がある）
- 長い行の折り返し表示
- 矩形選択（`Ctrl-V`）、`gq`
- Undo ツリーと永続化（スナップショットの列をそのまま書き出せる）
- Elixir の協働ハブ: `--listen` のソケットにつなぐ GenServer を 1 つのセッションとし、Phoenix Channels で配信する。競合は今の `if_version` による拒否から始め、必要になったら OT / CRDT に進める
