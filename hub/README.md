# kiri のハブ

kiri の外側で動くプログラムを 1 つにまとめる、Elixir / Phoenix のプログラムです（[#7](https://github.com/onzuka24/kiri/issues/7)）。kiri への接続を 1 本にまとめて、変更や霧の様子をブラウザやほかのツールに配り、lint や検査のようなプログラムを子プロセスとして持つ予定です。ハブがなくても、kiri は今のとおりに使えます。

今あるのは土台だけです（[#147](https://github.com/onzuka24/kiri/issues/147)）。kiri への接続は #148、ブラウザの窓は #149 で作ります。

## 動かす

Erlang と Elixir の版は、リポジトリ直下の `mise.toml` に書いてあります。mise を使っていれば、リポジトリの中で `mise install` を打つと同じ版が入ります。

```sh
cd hub
mix deps.get
mix test
mix phx.server          # http://127.0.0.1:4000（KIRI_HUB_PORT で変えられる）
```

ハブは `127.0.0.1` だけで待ちます。ハブを通して kiri のソケットに届けば、`:!` で何でも走らせられるためです。ほかのマシンから見せる方法は #154 で決めます。

## ライセンス

ハブは kiri と同じく MIT です。依存の Hex のパッケージは、MIT か Apache-2.0 です（リポジトリ直下の README の「ライセンス」）。
