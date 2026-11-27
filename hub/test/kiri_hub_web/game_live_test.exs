defmodule KiriHubWeb.GameLiveTest do
  use KiriHub.KiriCase, async: false

  import Phoenix.ConnTest
  import Phoenix.LiveViewTest

  alias KiriHub.Kiri.Watcher
  alias KiriHub.Test.Raw

  @endpoint KiriHubWeb.Endpoint

  @players [
    %{name: "アキ", role: "wolf", role_name: "人狼", alive: true, how: nil, human: false},
    %{name: "ケン", role: "villager", role_name: "村人", alive: true, how: nil, human: false},
    %{name: "ヒト", role: "seer", role_name: "占い師", alive: true, how: nil, human: true}
  ]

  setup do
    dir = tmp_dir!()
    File.write!(Path.join(dir, "a.txt"), "a\n")
    game = Path.join(dir, ".kiri/chat/g")
    File.mkdir_p!(game)
    File.write!(Path.join(game, "day.md"), "# g（昼の部屋）\n\n人狼のゲームです。\n\n### GM 10:00\n2 日目の朝です。\n")
    File.write!(Path.join(game, "wolves.md"), "# g（人狼の部屋）\n\n### アキ 10:00\nヒミツの作戦\n")
    File.write!(Path.join(game, "gm.md"), "# g（GM の記録）\n\n### GM 10:00\n役職: アキ=人狼\n")
    File.write!(Path.join(game, "ヒト.md"), "# ヒト さんの部屋\n\nあなたは占い師です。\n")
    write_game(game, "day", 1, nil, @players)
    kiri = start_kiri(dir)
    start_supervised!({Watcher, cwd: dir, state_dir: Path.join(dir, "state/kiri"), every: 100})
    wait_until(fn -> Watcher.current() != nil end, 3_000)
    alice = Raw.start!(kiri.socket)
    {:ok, _} = Raw.call(alice, "hello", %{name: "アキ"})
    {:ok, game: game, alice: alice}
  end

  defp write_game(game, phase, day, winner, players) do
    rooms = %{day: "day.md", wolves: "wolves.md", gm: "gm.md", you: "ヒト.md"}
    json = Jason.encode!(%{game: "g", phase: phase, day: day, winner: winner, rooms: rooms, players: players})
    File.write!(Path.join(game, "game.json"), json)
  end

  defp open(query) do
    {:ok, view, html} =
      build_conn()
      |> Map.put(:host, "127.0.0.1")
      |> put_connect_params(%{"t" => KiriHub.token()})
      |> live("/game?" <> URI.encode_query([t: KiriHub.token()] ++ query))

    {view, html}
  end

  test "the rooms page lists the game" do
    {:ok, view, _} =
      build_conn()
      |> Map.put(:host, "127.0.0.1")
      |> put_connect_params(%{"t" => KiriHub.token()})
      |> live("/chat?t=#{KiriHub.token()}")

    assert render(view) =~ ~s(name=g)
  end

  test "the rooms side by side, the players with their roles", %{game: game, alice: alice} do
    {view, html} = open(name: "g")
    assert html =~ "/assets/chat.css"
    html = render(view)
    assert html =~ "day 2: talking"
    assert html =~ ~r/id="room-day".*2 日目の朝です/s
    assert html =~ ~r/id="room-wolves".*ヒミツの作戦/s
    assert html =~ ~r/id="room-gm".*役職: アキ=人狼/s
    assert html =~ ~r/id="room-you".*あなたは占い師です/s
    assert html =~ ~r/class="msg c\d gm"/
    assert html =~ "占い師 · person"

    # A message comes in; a player is typing; the game moves on.
    day = Path.join(game, "day.md")
    {:ok, %{"text" => t, "version" => v}} = Raw.call(alice, "get_text", %{path: day})
    {line, col, ins} = KiriHub.Chat.place(String.split(t, "\n"), nil, "### ケン 10:01\nアキが怪しい")

    {:ok, _} =
      Raw.call(alice, "edit", %{
        path: day,
        start: %{line: line, col: col},
        end: %{line: line, col: col},
        text: ins,
        if_version: v
      })

    wait_until(fn -> render(view) =~ "アキが怪しい" end, 3_000)
    {:ok, _} = Raw.call(alice, "hello", %{name: "アキ（入力中）"})
    wait_until(fn -> render(view) =~ ~r/class="player c\d typing"/ end, 3_000)

    players = Enum.map(@players, &if(&1.name == "アキ", do: %{&1 | alive: false, how: "2 日目に処刑された"}, else: &1))
    write_game(game, "end", 1, "village", players)
    wait_until(fn -> render(view) =~ "over: the village wins" end, 3_000)
    assert render(view) =~ ~r/class="player c\d dead[^"]*" title="2 日目に処刑された"/
  end

  test "a name that is no game's" do
    {view, _} = open(name: "../x")
    assert render(view) =~ "a game&#39;s name is a plain name"
    {view, _} = open(name: "nothing")
    assert render(view) =~ "no such game"
  end
end
