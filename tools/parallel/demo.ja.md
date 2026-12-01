# 手で見せるデモの台本（比較 5）

3 つの AI のエージェントが同じ ToDo の CLI に機能を足していくのを、人が同じ kiri の
中で見て、口を出し、最後に 1 つの変更にまとめるまでを 5 分ほどで見せる。題材は比較 5 の
[`fixture/`](fixture)（6 つの機能の仕様とテスト）。数字は [README.md](README.md) の比較で
見せ、このデモでは測れない部分（人が途中を見て、同じバッファに触れること）を見せる。

## 見せること

1. 3 つのエージェントが、同じ作業ツリーの同じファイルを同時に直しても壊れない
   （worktree もマージもない）
2. 人には、保存前の変更がそのまま見える（kiri の画面の霧、ブラウザのハブ）
3. 人が同じ所を打っても、誰の変更も消えない（ぶつかった方が断られて、読み直す）
4. 見張りが、書きかけの段階で食い違いを見つける
5. 霧を晴らすと、全員の変更が 1 つの差分になり、テストを回して 1 つのコミットにできる

## 事前の準備（前日まで）

### kiri とハブ

```sh
cd ~/github/tools/kiri
cargo install --path .          # kiri と kiri-hub
(cd hub && mix setup)           # ハブ（:Hub）を使うなら
```

Claude Code に kiri のプラグインを入れておく（README の「Claude Code から使う」）。
Ghostty の中で kiri を使う。

### デモ用のリポジトリ

```sh
rm -rf ~/demo-todo && cp -R ~/github/tools/kiri/tools/parallel/fixture ~/demo-todo
cd ~/demo-todo
mkdir -p .kiri .claude
cat > .kiri/lookout.md <<'EOF'
- specs/*.md の決まり（list の 1 行の形、JSON のキー、エラーの文）と、todo/ のコードが合っているか
- README.md のコマンドの表と CHANGELOG.md の Unreleased が、足した機能と合っているか
EOF
cat > .claude/settings.json <<'EOF'
{"permissions": {"allow": ["Bash(python3 -m unittest:*)", "mcp__plugin_kiri_kiri"]}}
EOF
git init -q && git add -A && git commit -qm "todo 0.3.0"
```

`.claude/settings.json` は、テストと kiri の道具を許可を聞かずに使わせるため。許可を
待つ様子（管理用のマスの `!1`）を見せたいなら、テストの行を外しておく。

### kirirc

```vim
nmap <leader>fc <Plug>(kiri-grid-agents)
silent! set ghosttygrid=cccc/kksl gridagents=claude
```

上の段に Claude Code が 4 つ並ぶ。1〜3 番が機能の担当、4 番は最後にテストを回して
コミットする係（それまでは何も頼まない）。下の段は kiri、管理用のマス（`kiri --status`）、
見張り。

### リハーサル

1 回通しておく。見ること:

- エージェントが kiri の道具（`mcp__plugin_kiri_kiri__…`）で編集しているか（Read/Edit を
  使い出したら、頼みの文に「kiri の道具で」と足す）
- 1 つの担当が何分で終わるか。sonnet だと 1〜2 分で終わり、話す時間が足りないことが
  ある。そのときは下の「速すぎるとき」を見る
- ハブのページがブラウザで開くか

## 当日の直前

```sh
cd ~/demo-todo && git status        # 何も変わっていないこと
kiri todo/cli.py
```

kiri の中で:

1. `<leader>fc` でマスを並べる（Claude Code が 5 つ起動する。最初の案内が出るまで待つ）
2. `:Hub` でハブを起動し、ブラウザで now（`/`）と fog（`/fog`）のページを開いておく
3. `:set deepfog` で霧を立てる（ステータス行に `[fog]`）

## 台本

時間は目安。【見せる】は画面、「」は話すこと。

### 0:00 はじめに（30 秒）

【見せる】Ghostty のマス全体。kiri で `specs/` を `:Files` で見せる。

「小さな ToDo のプログラムに、期限・繰り返し・タグ・メモ・優先度・検索の 6 つの機能を
足します。3 人の AI に 2 つずつ渡します。普通は 3 つの作業場所（git worktree）に分けて
最後にマージしますが、今日は全員が同じファイルを同時に直します。私も同じエディタの中に
います。」

### 0:30 頼む（30 秒）

マス 1〜3 の入力欄に、それぞれ次を打って `<CR>`:

1. `specs/due.md と specs/recurring.md の機能を足してください。テストは python3 -m unittest tests.test_due tests.test_recurring tests.test_core です。ほかの 2 人が同じファイルで specs/tags.md・specs/notes.md と specs/priority.md・specs/search.md を作っています。コミットはせず、終わったら一言で教えてください。`
2. `specs/tags.md と specs/notes.md の機能を足してください。テストは python3 -m unittest tests.test_tags tests.test_notes tests.test_core です。ほかの 2 人が同じファイルで specs/due.md・specs/recurring.md と specs/priority.md・specs/search.md を作っています。コミットはせず、終わったら一言で教えてください。`
3. `specs/priority.md と specs/search.md の機能を足してください。テストは python3 -m unittest tests.test_priority tests.test_search tests.test_core です。ほかの 2 人が同じファイルで specs/due.md・specs/recurring.md と specs/tags.md・specs/notes.md を作っています。コミットはせず、終わったら一言で教えてください。`

「3 人とも、同じ `todo/cli.py`、`model.py`、README、CHANGELOG を直すことになります。」

### 1:00 見る（1 分）

【見せる】kiri の `todo/cli.py`。エージェントの変えた行が霧の中に現れていく。
`:e todo/model.py` で、dataclass に 3 人のフィールドが並んでいくところ。

「まだ誰も保存していない変更も、ここでそのまま見えています。霧がかかっている所が、
エージェントが今触った所です。」

【見せる】管理用のマス（誰がどのファイルにいて、作業中か返事待ちか）。
ブラウザの now のページ（保存してからの差分）と fog のページ（ファイルごとの霧の地図）。

「離れた席の人にも、ブラウザで同じものが見えます。」

### 2:00 人が割り込む（1 分）

kiri で `:e CHANGELOG.md`、`## Unreleased` の下に自分で 1 行打つ
（例: `- Thanks to everyone who tried the beta.`）。そのまま `:w`。

「エージェントも同じ所に 1 行ずつ足しにきます。私が先に打っても、誰の行も消えません。」

【見せる】少しして、Unreleased の下に人の行とエージェントの行が並んでいること。
エージェントのマスで、書こうとした所が変わっていたので読み直した跡が見えれば指す（道具の
答えが `old_text is not in the file (it may have been changed since you read it)` か
`the text changed while this edit was on its way (someone else edited it)`）。

任意: エージェントが足したばかりの行の上で `u` を押し、人の Undo はエージェントの変更も
時間の順に戻せることを見せる（戻した変更は、そのエージェントが気づいて入れ直すか、最後の
テストで分かる）。

### 3:00 見張りに頼む（1 分）

見張りのマスの入力欄に:

`いま書きかけの変更を見て、specs/*.md と todo/、README.md、CHANGELOG.md の食い違いを知らせてください。`

「見張りは何も書き換えません。保存前の中身を読んで、合わないところを知らせるだけです。」

【見せる】見つけたものが管理用のマスと now のページに出る。出なければ「今は食い違いが
ない」と言って次へ（下の「仕込み」を使えば、必ず 1 つ出る）。

### 4:00 晴らしてまとめる（1 分）

3 人が「終わりました」と言ったら（管理用のマスで返事待ちになる）、kiri で:

```vim
:set nodeepfog
```

【見せる】新しいタブページの `[deep fog]` に、霧の間の全員の変更が 1 つの差分で出る。

マス 4 の入力欄に:

`python3 -m unittest を回して、全部通ったら git add -A して "Add due dates, repeating tasks, tags, notes, priorities and search" でコミットしてください。落ちたら直してから。`

「3 人の仕事は、マージなしでそのまま 1 つの変更になりました。」

### 4:30 数字（30 秒）

[README.md](README.md) の比較の表を見せる。「同じ課題を自動で回すと、worktree はマージに
時間の 3 分の 2 を使いました。共有の作業ツリーにはその段階がありません。」

## 仕込み（任意）

見張りに必ず何か見つけさせたいときは、マス 2 への頼みの最後に
`タグは大文字小文字をそのまま保存してください。` と足す（specs/tags.md の「小文字で保存」
と食い違う）。見張りがこれを指したら、マス 2 の入力欄で
`仕様どおり小文字にしてください。` と直させる。仕込んだことは、見せた後に言う。

## うまくいかないとき

- **速すぎる**: sonnet では 1 つの担当が 1〜2 分で終わる。台本の 1:00〜3:00 を、霧と
  ハブのページを見せながら短く話す。もっと時間が要るなら、マスの頼みの前に
  `/model opus` を打つ（考える時間が延びる）。題材を大きくしたいときは、比較 5 の
  Commit0 の題材（marshmallow など。1 人で数分〜十数分）を使う。用意の仕方は
  `tools/commit0_compare.py` の説明にある
- **エージェントが Read/Edit で直す**: 頼みに「kiri の道具で読み書きしてください」と足す。
  霧の中に変更が出ないのは、この場合
- **許可を聞いてくる**: `.claude/settings.json` を見直す。聞かれたら、管理用のマスの
  `!1` を見せてから許可する
- **ハブが開かない**: `:Hub` の後のメッセージを見る。`mix` がない、`hub/deps` がない、と
  言われたら事前の準備の `mix setup`。ハブなしでも kiri とマスだけでデモはできる
- **霧が晴れない**: エージェントが作業中なら `:set nodeepfog` はそのまま晴らす（人の
  操作は止めない）。差分のタブが出なければ `:Toggles` の deep fog の行を見る

## 後片付け

```vim
:GhosttyGridClose
:qa!
```

```sh
rm -rf ~/demo-todo
```
