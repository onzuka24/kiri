# 構造と動作の仕組み

kiri がどう組み立てられていて、キーやエージェントの要求がどこを通るかを、図で説明します。図は Mermaid で描いてあり、GitHub ではそのまま図として表示されます。図に出てくるモジュール名と関数名は、どれも `src/` に実際にあります。まだ作っていないものは「予定」と書き、点線で描きます。

不変条件の細かい規則（どの操作がどの位置にカーソルを置くか、など）は [CLAUDE.md](../CLAUDE.md) の「守っている不変条件」と、分野ごとの開発メモ [dev/](dev/) にあります。この文書は、その前提になる全体の形を説明します。

## 全体の構成

kiri は 1 つのプロセスです。エディタの状態（`Editor`。バッファ、ウィンドウ、レジスタ、設定）は 1 つのスレッドだけが持ち、端末のキーも、エージェントの要求も、そのスレッドに順に届きます。ロックはありません。

```mermaid
flowchart LR
    person["人"] --> term["端末（Ghostty / ターミナル.app）"]
    term <-->|"キーと画面"| tui

    subgraph kiri["kiri のプロセス"]
        tui["画面のループ（main.rs の run_tui）"]
        core["エディタの本体（Editor）"]
        rpc["RPC のメソッド（rpc.rs）"]
        hub["Hub と接続ごとのスレッド（server.rs）"]
        ide["Claude Code の IDE 連携（builtin/claude.rs、feature claude）"]
        ws["WebSocket とロックファイル（builtin/claudews.rs）"]
        lsp["LSP のクライアント（builtin/lsp.rs、feature lsp）"]
        tui --> core
        hub --> rpc
        rpc --> core
        ws -->|"Event（mpsc）"| ide
        ide --> core
        lsp -->|"In（mpsc）"| core
    end

    tui -->|"要求を渡す"| hub
    agent["エージェント（自作のスクリプトなど）"] <-->|"Unix ソケット（--listen）"| hub
    caller["呼び出し元（テスト、差分テスト）"] <-->|"標準入出力（--embed）"| rpc
    mcp["MCP のブリッジ（plugin/kiri_mcp.py）"] <-->|"Unix ソケット（--listen）"| hub
    mcp <-->|"標準入出力（自分で起動した --embed）"| rpc
    claude["Claude Code（エージェント）"] <-->|"MCP（標準入出力）"| mcp
    hook["フック（plugin/kiri_hook.py）"] -->|"agent_state（--listen）"| hub
    claude -->|"イベントの JSON（標準入力）"| hook
    kirihub["ハブ（hub/、Elixir / Phoenix）"] <-->|"Unix ソケット（--listen）"| hub
    browser["ブラウザの窓"] <-->|"HTTP と WebSocket（LiveView）"| kirihub
    status["管理用のマス（kiri --status、builtin/status.rs）"] <-->|"Unix ソケット（--listen）"| hub
    claudeide["Claude Code（IDE として、/ide）"] <-->|"WebSocket（127.0.0.1、MCP）"| ws
    langsrv["言語サーバー（rust-analyzer など、子プロセス）"] <-->|"標準入出力（JSON-RPC、Content-Length）"| lsp
```

- **画面のループ**（`main.rs` の `run_tui`）: 端末のイベントを読むスレッドと、ソケットの接続ごとのスレッドが、1 本のチャネル（`mpsc`）にメッセージを送ります。ループはそれを受けて `Editor` に渡し、まとめて届いた分を処理してから 1 回描きます
- **`--embed`**（`run_embed`）: 画面を出さず、標準入力の 1 行を `rpc::handle_line` に渡し、答えを標準出力に書きます。差分テスト（`tools/vim_compat.py`）と、MCP のブリッジの `--embed` はこちらを使います
- **`--listen`**（`server.rs`）: `--listen` と `:Listen` は `Editor::listen` から `main` が渡した `Editor::listener` を呼び、`server::listen` が聞き始めて `KIRI_SOCKET` を入れます（#108）。`spawn_listener` が Unix ソケットで待ち、接続ごとのスレッドが要求を画面のループへ送ります。`Hub` が答え、`subscribe` した接続に変更を知らせます（`Hub::notify`。切り替えの表 #43 の状態が変わったときの `toggled` も、ここで `toggles::states` を比べて送ります）。接続ごとの今の様子（名前、最後に触ったファイル）と、Claude Code のフックが知らせる各セッションの今の状態（#104、`claude` の pid でブリッジの接続と結ぶ）も `Hub` が持ちます
- **エディタの外側のプログラム**: MCP のブリッジ（#50）とハブ（#7、`hub/`）は、kiri 本体には何も足さず、`--listen` か `--embed` につなぎます。ブリッジは Python の標準ライブラリだけで、ハブは Elixir / Phoenix で書いてあります。ブラウザの窓（#149）はハブが出します（前は `tools/kiri_view.py`。#71）
- **管理用のマス**（#103、`kiri --status`）: 同じ実行ファイルですが、`Editor` を作らず、ハブと同じく `viewer` として `--listen` につなぎ、エージェント、霧、見張りの報告を文字で描きます（`status::run`。描くのは `render::Frame` と `render::Terminal`）
- **Claude Code の IDE 連携**（#17、feature `claude`。既定のビルドには入らない）: `:ClaudeCode` で `claudews::Server` が 127.0.0.1 の WebSocket を自前で待ち受け（crate を足さない）、ロックファイルを書きます。受けたメッセージは `--listen` とは別のチャネルで届き、画面のループを `Editor::waker` で起こして、`take_background` の中の `claude::take` が MCP（JSON-RPC）として答えます。選択の知らせ（`selection_changed`）と、閉じた差分のタブページの断りは、メッセージを処理した後の `claude::after` です。MCP のブリッジとは向きが逆で、Claude Code が kiri を IDE として使います
- **言語サーバー**（#143、feature `lsp`。既定のビルドには入らない）: `'lsp'` がオンのとき、`lsp::after`（画面のループの各メッセージの後）が画面に出たバッファのサーバーを起動し、変わったテキストをロープの複製で書くスレッドへ渡します（書くスレッドが 150ms まとめて全文を送る）。読むスレッドが受けた答えと診断は `--listen` とは別のチャネルで届き、`Editor::waker` で起こされた画面のループが `take_background` の中の `lsp::take` で受けます。画面がないとき（`--embed`、テスト）は、キーがその場で答えを待ちます

## モジュールの依存

`main.rs` が kiri の実行ファイルで、ほかは `lib.rs` から使うライブラリです（もう 1 つの実行ファイル `bin/kiri-hub.rs` はハブを起動するのと、ハブの机の端末の疑似端末を作る（`kiri-hub pty`、#192）のと、kiri と Chrome の窓を行き来する（`kiri-hub pair`、#250）のと、前の窓の kiri で `:Draw` を走らせる（`kiri-hub draw`、#261）だけで、ライブラリを使いません。#182）。矢印は「使う」の向きです。主な依存だけを描いています。

```mermaid
flowchart TD
    main["main.rs"] --> server["server.rs"]
    main --> render["render.rs"]
    main --> editor["editor.rs（Editor）"]
    server --> rpc["rpc.rs"]
    rpc --> editor
    render --> editor
    render --> syntax["syntax.rs"]
    render --> window["window.rs"]
    render --> mist["mist.rs（霧の描き方）"]
    editor <-->|"impl Editor を分けて書く"| ex["ex.rs"]
    editor --> parser["parser.rs"]
    editor --> map["map.rs"]
    editor --> motion["motion.rs"]
    editor --> search["search.rs"]
    editor --> register["register.rs"]
    editor --> window
    editor --> buffer["buffer.rs（Buffer と Rope）"]
    ex --> search
    ex --> settings["settings.rs"]
    parser --> key["key.rs"]
    parser --> register
    map --> key
    motion --> buffer
    search --> buffer
    window --> buffer
    buffer --> settings
    buffer --> syntax
    buffer --> undo["undo.rs"]
```

- `parser.rs`、`motion.rs`、`search.rs` は `Editor` を知りません。キーの列やバッファを受け取って答えを返すだけなので、単体でテストできます
- `ex.rs`（Ex コマンド）、`vblock.rs`（矩形選択）、`fold.rs`（折りたたみ）、`tabpage.rs`（タブページ）、`jumps.rs`（ジャンプの記録）は、`editor.rs` が大きくなりすぎないように、`impl Editor` を別のファイルに分けたものです
- `undo.rs` は Undo の木、`wrap.rs` は折り返しの位置、`deepfog.rs` と `diff.rs` は深い霧と行の差分です

### 組み込み機能へのフック

`src/builtin/` の組み込み機能は、本体の決まった場所からだけ呼ばれます（#10）。機能を Cargo の feature で外すと、フックの呼び出しも `#[cfg(feature = "…")]` で消えます。

```mermaid
flowchart LR
    subgraph hooks["本体のフック"]
        hk["handle_key（マッピングより先）"]
        xk["exec_key（モードより先）"]
        nk["normal_key（パーサより先）"]
        fk["finish_key（キー 1 つの終わり）"]
        wr["written（書いた後）"]
        sb["show_buffer（バッファを出した）"]
        ee["exec_ex（コマンドの名前）"]
        rb["render::build（描くとき）"]
        loop["run_tui（フレームの前、フォーカス）"]
        wc["wincmd（窓の端の h j k l）"]
        rx["run_ex（Ex コマンド 1 つの終わり）"]
        rs["resize（端末の大きさ）"]
    end
    hk --> b8["inputline::typed（素通しモード）、claude::take（画面がないとき）"]
    xk --> b9["inputline::key（入力欄の #lt;CR#gt;）"]
    nk --> b1["explorer、brainfog、quickfix、git、preview、help、image、ghostty、toggles、claude::key と lsp::key（どちらも visual_key からも）"]
    fk --> b2["image::guard、help::guard、inputline::unmodified、tabzoom::follow_tab（タブページ。既定のビルドにない）、lint_echo（quickfix）、lsp::echo"]
    wr --> b3["lint_written、gaslight::written、diagram_written、lsp::written"]
    sb --> b4["gaslight::entered"]
    ee --> b5["hub::ex（:Hub）、draw::ex（:Draw）、git::ex、gaslight::ex、ghostty::ex、help::ex、toggles::ex、claude::ex、lsp::ex、grid::elsewhere（マスの入力欄のタブページのコマンド。gt gT からも）、builtin::missing（外した機能）"]
    rb --> b6["highlight（Palette）、fogofwar::shade、preview::doc、inputline::label"]
    loop --> b7["preview::refresh、picture::prepare、fogofwar::seen、gaslight::focus、ime、claude::after、claude::quit、lsp::after、lsp::quit"]
    wc --> b10["grid::edge（Ghostty の隣のマス）"]
    rx --> b11["image::guard、help::guard、tabzoom::follow_tab"]
    rs --> b12["tabzoom::resized（ズームが逆だったか。既定のビルドにない）"]
```

`builtin::missing` は、外した機能のコマンドが打たれたときに、`E319` か「この kiri には入っていない」というエラーを返す表（`GATED`）です。

## キー 1 打が処理される流れ

人がキーを 1 つ打ってから、画面に反映されるまでです。

```mermaid
sequenceDiagram
    participant T as 端末
    participant L as 画面のループ（main.rs）
    participant E as Editor（editor.rs）
    participant M as マッピング（map.rs）
    participant P as parser.rs
    participant B as Buffer（Rope）
    participant R as render.rs

    T->>L: キーのイベント（crossterm）
    L->>E: handle_key
    E->>E: 先行入力（typeahead）に積み、run_typeahead
    E->>M: lookup（今のバッファの表 Buffer::maps、次に全体の表）
    alt 長いマッピングの先頭になり得る
        M-->>E: Partial（timeoutlen の後に flush_keys）
    else 一致した
        M-->>E: 右辺に置き換え、先行入力の先頭に戻す
    end
    Note over E: 右辺の #lt;Plug#gt;(kiri-…) に利用者のマッピングがなければ、Builtin::from_name で Key::Builtin にする
    E->>E: exec_key（モードごとに normal_key、insert_key、visual_key、cmdline_key）
    E->>P: parse_normal（pending のキー）
    alt Incomplete
        P-->>E: 次のキーを待つ
    else Invalid
        P-->>E: pending を捨て、失敗（beeped）
    else Done
        P-->>E: Cmd（レジスタ、カウント、オペレータ、モーション）
        E->>E: run_normal: snapshot() を取り、変更なら dot_rec に記録
        E->>B: exec_normal、apply_op などで Rope を変える（version が上がる）
        E->>E: commit_undo（push_undo）、dot_rec を dot に確定
    end
    E->>E: finish_key（カーソル、縦移動の列、ほかのウィンドウ、スクロール）
    L->>R: render::build（ウィンドウごとのセルの格子）
    R->>T: Terminal::draw（前のフレームと違う行だけ。霧の画像も同じ同期の中で mist::Painter が送る）
    opt 霧の画像が流れている間（'fogdrift'）
        L->>T: 何も来ない 0.1 秒ごとに Terminal::drift（画像だけを送り直す）
    end
```

- **入口は 2 つ**あります。`handle_key` は打ったキーで、マッピングを通します。`exec_key` はマッピングの後のキーをそのまま実行します（`.` の再生はこちら）
- `parser.rs` は文字の並びではなく `Key::Builtin` でオペレータを知ります。`gc` が `<Plug>(kiri-comment)` になるのは、マッピングの段です
- コマンドが失敗すると（`beeped`）、先行入力のうちマッピングの右辺やマクロから来たキーを捨てます（`drop_mapped_if_beeped`）。打ったキーは捨てません
- 描くのは、まとめて届いたキーを全部処理した後の 1 回です。RPC の `keys` と `--keys` は `feed` を通り、最後に待たずに流します

## モードの状態遷移

`Mode` は `Normal`、`Insert`、`Replace`、`Visual`、`VisualLine`、`VisualBlock`、`Command` の 7 つです。コマンド行と検索の入力は、同じ `Command` で、`CmdKind`（`Ex`、`Search`）が違います。オペレータ待ちは `Mode` にはなく、ノーマルモードで `pending` にキーがたまっている状態です。

```mermaid
stateDiagram-v2
    state "ノーマル" as Normal
    state "オペレータ待ち（pending）" as OpPending
    state "挿入" as Insert
    state "置換" as Replace
    state "ビジュアル（文字）" as Vchar
    state "ビジュアル（行）" as Vline
    state "ビジュアル（矩形）" as Vblock
    state "コマンド行（Ex）" as Ex
    state "検索の入力（Search）" as Search

    [*] --> Normal
    Normal --> Insert : i a o I A O
    Normal --> Replace : R
    Insert --> Normal : Esc
    Replace --> Normal : Esc
    Normal --> OpPending : d c y など
    OpPending --> Normal : モーションで実行、Esc
    OpPending --> Insert : c とモーション
    OpPending --> Search : d/ など
    Normal --> Vchar : v
    Normal --> Vline : V
    Normal --> Vblock : Ctrl-V
    Vchar --> Vline : V
    Vline --> Vchar : v
    Vchar --> Vblock : Ctrl-V
    Vblock --> Vchar : v
    Vchar --> Normal : Esc、オペレータ
    Vline --> Normal : Esc、オペレータ
    Vblock --> Normal : Esc、オペレータ
    Vchar --> Insert : c
    Vblock --> Insert : I A c
    Normal --> Ex : コロン
    Vchar --> Ex : コロン（選んだ行の範囲が入る）
    Ex --> Normal : Enter、Esc
    Normal --> Search : / ?
    Vchar --> Search : / ?
    Search --> Normal : Enter、Esc
    Search --> Vchar : Enter、Esc（選択に戻る）
    Search --> Normal : オペレータの範囲が決まって実行
```

- 行と矩形のビジュアルモードからも、文字のときと同じくコマンド行と検索の入力に出入りします（図では文字のときだけを描いています）
- オペレータの後の検索（`d/foo<CR>`）は、入力を確定したときにオペレータを実行します。どの終わり方でも `search_pending` を片づけます
- ディレクトリの一覧の問い（`CmdKind::Prompt`）も `Command` のモードです

## Undo と `.` の仕組み

Undo の 1 手順は「キーのコマンド 1 つ」か「Ex コマンド 1 つ」です。Rope の複製は O(1) なので、コマンドの前に `snapshot()` で丸ごと取っておき、終わったときにテキストの `version` が変わっていれば、Undo の木に節を 1 つ積みます（`commit_undo` から `Buffer::push_undo`）。

```mermaid
flowchart TD
    done["パーサが Done を返す（run_normal）"] --> snap["snapshot() で変更前を取る"]
    snap --> chg{"変更のコマンドで、再生中（replaying）でない"}
    chg -->|"はい"| rec["dot_rec にキーを記録する"]
    chg -->|"いいえ"| exec
    rec --> exec["exec_normal で実行する"]
    exec --> own{"u、Ctrl-R、. など、Undo を自分で扱う（manages_undo）"}
    own -->|"はい"| fin["外側では何もしない"]
    own -->|"いいえ"| wait{"挿入モードか、オペレータの後の検索の入力待ち"}
    wait -->|"はい"| hold["undo_snap に預ける（dot_rec も伸ばし続ける）"]
    hold --> close["Esc（finish_insert）か検索の確定（finish_pending_change）"]
    close --> commit
    wait -->|"いいえ"| commit["commit_undo（version が変わっていれば push_undo）"]
    commit --> dot["dot_rec を dot に確定する"]
    sus["undo_suspend が 0 より大きい間"] -.->|"積まない"| commit
```

- **`undo_snap`**: 挿入モードに入るコマンド（`i`、`cw` など）は、変更前のスナップショットを預けておき、`Esc` で 1 つの手順として積みます。打った文字の数だけ手順が増えることはありません
- **`dot_rec` と `dot`**: 変更のコマンドのキーを `dot_rec` に記録し、挿入モードの間は打ったキーも足していきます。終わったところで `dot` に確定し、`.` は `dot` のキーを `exec_key` で再生します（`repeat`。再生中は `replaying` が立ち、記録しません）。再生したキーはそれぞれが自分の手順を積むので、`.` 自身は Undo を扱いません
- **外からの編集**（RPC）は `external_edit_in` を通り、人が挿入モードで打っている途中でも、人の手順を閉じてから別の 1 手順として積みます

`:normal` と `:g` は、中で多くのキーやコマンドを実行しますが、Undo は 1 手順にまとめます。

```mermaid
sequenceDiagram
    participant X as run_ex
    participant N as ex_normal（:normal）
    participant K as run_keys と exec_key
    participant B as Buffer

    X->>B: snapshot()（変更前）
    X->>N: exec_ex
    N->>N: undo_suspend += 1
    loop 範囲の行ごと
        N->>K: キーを先行入力として実行する
        K->>B: 変更する
        K->>K: commit_undo は undo_suspend があるので積まない
    end
    N->>N: undo_suspend -= 1
    X->>B: commit_undo で 1 つの手順として積む
```

`:g` の本体（`global`）も同じく `undo_suspend` を上げ下げします。`u` や `:undo` のように自分で Undo の木を動かす Ex コマンドは、`undo_managed` を立てて、`run_ex` に積ませません。

## 組み込み機能の分類

Neovim がプラグインに任せている機能を、kiri は本体に組み込みます（#10）。そのかわり、使わない機能に費用がかからないこと、切れることを条件にしています。機能は 3 種類に分け、種類ごとにオンオフの仕方を変えます。

```mermaid
flowchart TB
    subgraph t1["種類 1: 呼んだときだけ動く"]
        a1["gc、:Files、:Git、:Preview、:Diagram"]
        s1["実行時のスイッチは置かない"]
    end
    subgraph t2["種類 2: 自動で動く"]
        a2["全角空白の強調、外で変わったファイル、保存時の lint、入力ソースの切り替え"]
        s2[":set の真偽値（ideographicspace、gaslight、lint、imeauto）"]
    end
    subgraph t3["種類 3: 外部プロセス、ソケット、crate が要る"]
        a3["Claude Code の IDE 連携（claude）、言語サーバー（lsp）"]
        a4["端末（予定）"]
        s3["Cargo の feature（既定のビルドに入れない）"]
    end
    a1 --- s1
    a2 --- s2
    a3 --- s3
    a4 -.- s3
    all["src/builtin/ の機能は、モジュールごとに Cargo の feature。既定のビルドに全部入り、--no-default-features で外せる"]
    t1 --- all
    t2 --- all

    classDef planned stroke-dasharray: 5 5
    class a4 planned
```

- 種類 2 で既定でオンにするのは、軽いものだけです（`ideographicspace`、`gaslight`、`brainfog`）。`lint` と `imeauto` は既定でオフです
- 種類 3 は、入れてビルドした場合も既定ではオフで、コマンドを打ったときに初めて起動します
- どの種類も、スレッド、子プロセス、ソケットは、その機能を最初に使ったときに作ります。起動時には何も初期化しません

キーは、機能の名前（`<Plug>(kiri-…)`）への既定のマッピングです。ビルド時の設定ではなく、実行時のリマップで変えます。

```mermaid
flowchart LR
    typed["gc と打つ"] --> defaults["map.rs の DEFAULTS（gc から #lt;Plug#gt;(kiri-comment) への既定のマッピング）"]
    rc["kirirc の nmap や nunmap"] -.->|"足す、消す"| defaults
    defaults --> ta["run_typeahead（Builtin::from_name で Key::Builtin にする）"]
    ta --> parser["parser.rs（Key::Builtin をオペレータとして読む）"]
    parser --> comment["builtin/comment.rs（comment_lines）"]
```

利用者が同じ `<Plug>` の名前にマッピングを定義すれば、そちらが勝ちます。`:nunmap gc` で既定のキーを消し、`:nmap <leader>/ <Plug>(kiri-comment)` のように別のキーに付け直せます。

特定のバッファだけのキーは、そのバッファのマッピング（`:nnoremap <buffer>`、`Buffer::maps`）にします。Ghostty の入力欄のスクロールのキー（`ghostty::INPUT_KEYS`）は、入力欄を作るときに `inputline::made` が入れ、ファイルタイプ `kiriinput` の `FileType` を走らせるので、kirirc の自動コマンドが変えられます（#129）。

## 図をコードと合わせ続ける

図は今のコードに合わせて描いてあります。モジュールを足したり、依存の向きやフックの場所を変えたりしたときは、同じ変更でこの文書の図も直します。図に書いたモジュール名と関数名は、`grep -rn` で `src/` にあることを確かめます（[CLAUDE.md](../CLAUDE.md) の「検証の手順」）。
