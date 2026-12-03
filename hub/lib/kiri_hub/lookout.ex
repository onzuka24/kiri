defmodule KiriHub.Lookout do
  @moduledoc """
  What a person new to the lookout (#102, `kiri:kiri-lookout`) can ask it,
  from its panel on the desk (#192, `KiriHubWeb.DeskLive`): a lookout does
  nothing until it is asked, and an empty Claude Code says nothing of what
  to type. Each request is a button whose text is typed into the lookout's
  terminal; the project's focus (`.kiri/lookout.md`, #188) opens in an
  editor's panel, made from a template the first time.

  The requests and the template are in the language chosen when the hub is
  built: `KIRI_HUB_LANG` (`ja` by default, or `en`) as this module is
  compiled, and kept after (`KIRI_HUB_LANG=en mix compile --force` changes
  it). It is not the application's config: config/config.exs is read again
  at each start, and a value different from the build's stopped the hub.
  The buttons' names stay in English, as the rest of the hub's pages.
  """

  @lang System.get_env("KIRI_HUB_LANG", "ja")

  unless @lang in ["ja", "en"] do
    raise ArgumentError, "KIRI_HUB_LANG is ja or en, not #{inspect(@lang)}"
  end

  @file_name ".kiri/lookout.md"

  @asks %{
    "ja" => [
      {"now", "look at the changes now",
       "今の変更（保存していないものも）を見て、合わない所（古いままの呼び出し元・テスト・README・ドキュメント、片方だけ直した組）があれば kiri_report で知らせてください。"},
      {"keep", "keep watching", "これからも変更があるたびに見て、kiri_report の一覧をいつも今のものにしておいてください。"},
      {"explain", "explain what you found", "今の一覧のそれぞれについて、何が何と合わないのかと、どこを直せばよいかを短く説明してください。"}
    ],
    "en" => [
      {"now", "look at the changes now",
       "Look at the changes now (unsaved ones too) and tell with kiri_report what does not fit: callers, tests, the README or docs still saying the old thing, a pair changed on one side only."},
      {"keep", "keep watching",
       "From now on, look again whenever something changes, and keep your kiri_report list up to date."},
      {"explain", "explain what you found",
       "For each item of your list now, say briefly what does not fit with what, and where it would be fixed."}
    ]
  }

  @templates %{
    "ja" => """
    # 見張りへ（このプロジェクト）

    見張り（`kiri:kiri-lookout`）は、決まった観点（古いままの呼び出し元・テスト・README・ドキュメント、片方だけ直した組）に加えて、ここに書いたことを見ます。食い違うところは、ここを優先します。見るたびに読むので、短く保ちます。

    ## 一緒に直す組

    <!-- 例: src/api.rs の関数を変えたら、docs/api.md も直っているか -->

    ## このプロジェクトの決まり

    <!-- 例: エラーの文は src/errors.rs の表から出す -->

    ## 見なくてよいもの

    <!-- 例: vendor/ の下 -->
    """,
    "en" => """
    # To the lookout (this project)

    The lookout (`kiri:kiri-lookout`) looks at what is written here, besides what it always looks at (callers, tests, the README and docs still saying the old thing, a pair changed on one side only). Where the two differ, this comes first. It is read before every look: keep it short.

    ## Pairs to change together

    <!-- e.g. when a function of src/api.rs changes, whether docs/api.md says the same -->

    ## This project's rules

    <!-- e.g. error messages come from the table in src/errors.rs -->

    ## Leave alone

    <!-- e.g. what is under vendor/ -->
    """
  }

  @doc "The language of the requests: `ja` or `en`, as built."
  def lang, do: @lang

  @doc "The requests: `%{key, label, text}`, in the order of the buttons."
  def asks, do: for({key, label, text} <- @asks[@lang], do: %{key: key, label: label, text: text})

  @doc "The text of the request `key`, or nil."
  def ask(key), do: Enum.find_value(@asks[@lang], fn {k, _, text} -> k == key && text end)

  @doc "The project's focus file, relative to kiri's directory (#188)."
  def focus_file, do: @file_name

  @doc "The template of a new focus file."
  def template, do: @templates[@lang]

  @doc """
  The focus file under `cwd` ready to edit: its directory made (kiri does
  not make one when it writes), and the template written when there is no
  file. `:ok` or `{:error, reason}`.
  """
  def prepare(cwd) do
    path = Path.join(cwd, @file_name)

    with :ok <- File.mkdir_p(Path.dirname(path)) do
      if File.exists?(path), do: :ok, else: File.write(path, template(), [:exclusive])
    end
  end
end
