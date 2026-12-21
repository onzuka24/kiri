# kiri の見張りへ（#188）

決まった観点（ビルドでは見つからない食い違い）に加えて、このリポジトリでは次の組がそろっているかを見てください。どれも CLAUDE.md か `docs/dev/` の開発メモに「両方を直す」と書いてある組です。

- `doc/en/` と `doc/ja/`: 同じファイルに同じ見出しがあり、同じことを言っているか（片方の言葉だけ直していないか）
- `doc/en/kirirc.example` と `doc/ja/kirirc.example`: コメント以外の行が同じか（`set helplang=` だけは違ってよい）
- kiri の RPC の形（`src/rpc.rs`、`src/server.rs`）と、それを話すハブ（`hub/lib/kiri_hub/`）、ブリッジ（`plugin/kiri_mcp.py`）、`kiri --status`（`src/builtin/status.rs`）
- 見張りが読めるメソッド: `src/server.rs` の `lookout_may` と、ハブの `KiriHub.ToolSocket` の `@relayed`
- 見張りの観点のサンプル: `plugin/skills/lookout-notes/example.ja.md` と `example.en.md`、ハブの雛形（`hub/lib/kiri_hub/lookout.ex` の `@templates` の `ja` と `en`）の見出しがそろっているか
- チャットの部屋: `tools/kiri_chat.py`（`Room`、`drafting`、`place`）と `hub/lib/kiri_hub/chat.ex`
- エージェントの状態の名前: `plugin/kiri_hook.py` の読み替えと、`src/server.rs`、`src/builtin/status.rs` の `waits`、ハブの今の様子のページ
- キー、Ex コマンド、オプション、`<Plug>` の名前を足したり変えたりしたとき: 両方の言葉のヘルプ、README の表、`src/builtin/toggles.rs` の `ROWS` とヘルプの `:Toggles`
- モジュールや関数の名前を変えたとき: `docs/architecture.md` の図、`docs/verification.md` の表、CLAUDE.md の「構成」の表、`docs/dev/` の分野のメモ
- `docs/dev/` のファイルを足したり、消したり、分け直したりしたとき: CLAUDE.md の「分野ごとの開発メモ」の表

見なくてよいもの:

- CLAUDE.md と `docs/dev/` の日付つきの経緯や、`tools/agent_dogfood.py` の過去の課題の文（そのときの名前のままでよい）
- `hub/` の整形（`mix format` が見る）と、Rust の整形や lint（`cargo clippy` が見る）
