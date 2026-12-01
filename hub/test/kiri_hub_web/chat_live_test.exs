defmodule KiriHubWeb.ChatLiveTest do
  use KiriHub.KiriCase, async: false

  import Phoenix.ConnTest
  import Phoenix.LiveViewTest

  alias KiriHub.Kiri.Watcher
  alias KiriHub.Test.Raw

  @endpoint KiriHubWeb.Endpoint

  setup do
    dir = tmp_dir!()
    File.write!(Path.join(dir, "a.txt"), "a\n")
    room = Path.join(dir, ".kiri/chat/r.md")
    File.mkdir_p!(Path.dirname(room))
    File.write!(room, "# r\n\nお題です\n\n### アキ 10:00\nこんにちは\n")
    kiri = start_kiri(dir)
    start_supervised!({Watcher, cwd: dir, state_dir: Path.join(dir, "state/kiri"), every: 100})
    wait_until(fn -> Watcher.current() != nil end, 3_000)
    alice = Raw.start!(kiri.socket)
    {:ok, _} = Raw.call(alice, "hello", %{name: "ベン"})
    {:ok, dir: dir, room: room, alice: alice}
  end

  defp open(query, name \\ nil, key \\ KiriHub.token()) do
    {:ok, view, html} =
      build_conn()
      |> Map.put(:host, "127.0.0.1")
      |> put_connect_params(%{"t" => key, "name" => name})
      |> live("/chat?" <> URI.encode_query([t: key] ++ query))

    {view, html}
  end

  defp text(alice, room) do
    {:ok, got} = Raw.call(alice, "get_text", %{path: room})
    got["text"]
  end

  # Says `text` as `name` at the room's end, as a member does.
  defp post(alice, room, name, body) do
    {:ok, %{"text" => t, "version" => v}} = Raw.call(alice, "get_text", %{path: room})
    lines = String.split(t, "\n")
    {line, col, ins} = KiriHub.Chat.place(lines, nil, "### #{name} 10:01\n#{body}")
    at = %{line: line, col: col}
    {:ok, _} = Raw.call(alice, "edit", %{path: room, start: at, end: at, text: ins, if_version: v})
  end

  test "lists the rooms, and the page loads its script and style" do
    {view, html} = open([])
    assert html =~ "/assets/chat.js"
    assert html =~ "/assets/chat.css"
    assert render(view) =~ ~s(room=r)
    assert render(view) =~ ~s(<b class="here">chat</b>)
    {:ok, _, window} = build_conn() |> Map.put(:host, "127.0.0.1") |> live("/?t=#{KiriHub.token()}")
    refute window =~ "/assets/chat.js"
  end

  test "shows the room, and what a member says comes in", %{alice: alice, room: room} do
    {view, _} = open(room: "r")
    html = render(view)
    assert html =~ "お題です"
    assert html =~ "こんにちは"
    assert html =~ ~s(<b id="room">r</b>)
    # The chat rooms' link is hidden on the other pages, not here: back to the list.
    assert html =~ ~s(href="/chat?t=#{KiriHub.token()}")

    post(alice, room, "ベン", "やあ、みんな")
    wait_until(fn -> render(view) =~ "やあ、みんな" end, 3_000)
  end

  test "who is in the room, and who is typing", %{alice: alice, room: room} do
    {view, _} = open(room: "r")
    {:ok, _} = Raw.call(alice, "get_text", %{path: room})
    wait_until(fn -> render(view) =~ ~r/class="member c\d">ベン</ end, 3_000)
    {:ok, _} = Raw.call(alice, "hello", %{name: "ベン（入力中）"})
    wait_until(fn -> render(view) =~ "ベン is typing…" end, 3_000)
    assert render(view) =~ ~r/class="member c\d typing">ベン</
    {:ok, _} = Raw.call(alice, "hello", %{name: "ベン"})
    wait_until(fn -> not (render(view) =~ "is typing") end, 3_000)
  end

  test "the person says something: in the room under their name, and saved", %{alice: alice, room: room} do
    {view, _} = open([room: "r"], "carol")
    view |> form("#say", %{text: "  ねえ\n\n聞いて  "}) |> render_submit()
    assert_push_event(view, "sent", %{})
    assert text(alice, room) =~ ~r/\n\n### carol \d\d:\d\d\nねえ\n聞いて$/
    assert File.read!(room) =~ "ねえ\n聞いて"
    wait_until(fn -> render(view) =~ ~r/class="msg c\d mine"/ end, 3_000)

    # The person's connection is in kiri as a resident, not as a member here.
    {:ok, %{"agents" => agents}} = Raw.call(alice, "agents")
    assert Enum.any?(agents, &(&1["name"] == "carol" and &1["role"] == "resident"))
    refute render(view) =~ ~r/class="member[^"]*">carol</

    # /close alone closes the room.
    view |> form("#say", %{text: "/close"}) |> render_submit()
    assert String.ends_with?(text(alice, room), "\n\n/close")
    wait_until(fn -> render(view) =~ ~s(class="closed") end, 3_000)
  end

  test "goes above the paragraph a person is typing in kiri", %{alice: alice, room: room} do
    {:ok, _} = Raw.call(alice, "open", %{path: room})
    {:ok, st} = Raw.call(alice, "keys", %{keys: "Go<CR>書きかけ"})
    assert st["mode"] == "INSERT"
    {view, _} = open([room: "r"], "carol")
    view |> form("#say", %{text: "上に"}) |> render_submit()
    lines = String.split(text(alice, room), "\n")
    assert Enum.take(lines, -4) |> Enum.drop(1) == ["上に", "", "書きかけ"]
    assert Enum.at(lines, -4) =~ ~r/^### carol \d\d:\d\d$/
    {:ok, st} = Raw.call(alice, "state")
    assert st["mode"] == "INSERT"
    assert st["cursor"] == %{"line" => length(lines) - 1, "col" => 4}
  end

  test "a key that only sees cannot say anything", %{alice: alice, room: room} do
    on_exit(fn -> KiriHub.Invites.revoke("hana") end)
    {:ok, viewer} = KiriHub.Invites.create("hana", false)
    {view, _} = open([room: "r"], nil, viewer)
    assert render(view) =~ ~r/<input name="text"[^>]* disabled/
    before = text(alice, room)
    # Sent anyway, not through the box: refused.
    assert render_hook(view, "say", %{"text" => "x"}) =~ ~s(<span id="said" class="waiting">read only</span>)
    assert text(alice, room) == before
  end

  test "a name that is no room's" do
    {view, _} = open(room: "../a")
    assert render(view) =~ "a room&#39;s name is a plain name"
    {view, _} = open(room: "nothing")
    assert render(view) =~ "no such room"
  end
end
