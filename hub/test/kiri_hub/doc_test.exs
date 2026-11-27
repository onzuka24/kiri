defmodule KiriHub.DocTest do
  use KiriHub.KiriCase, async: false

  alias KiriHub.Doc
  alias KiriHub.Kiri.{Resident, Session}
  alias KiriHub.Test.Raw

  setup do
    dir = tmp_dir!()
    File.write!(Path.join(dir, "a.txt"), "alpha\nbeta\n")
    kiri = start_kiri(dir)
    session = start_supervised!({Session, socket: kiri.socket})
    path = Path.join(Session.snapshot(session).state["cwd"], "a.txt")
    alice = Raw.start!(kiri.socket)
    {:ok, _} = Raw.call(alice, "hello", %{name: "alice"})
    {:ok, bob} = Resident.start(kiri.socket, "bob")
    {:ok, kiri: kiri, path: path, alice: alice, bob: bob}
  end

  defp join(%{kiri: kiri, path: path}) do
    Phoenix.PubSub.subscribe(KiriHub.PubSub, Doc.topic(kiri.socket, path))
    Doc.join(kiri.socket, path)
  end

  defp push(%{kiri: kiri, path: path, bob: bob}, version, changes),
    do: Doc.push(kiri.socket, path, version, [%{"clientID" => "b1", "changes" => changes}], changes, bob)

  defp text(alice) do
    {:ok, got} = Raw.call(alice, "get_text", %{path: "a.txt"})
    got["text"]
  end

  defp edit(alice, line, from, to, text) do
    {:ok, _} =
      Raw.call(alice, "edit", %{path: "a.txt", start: %{line: line, col: from}, end: %{line: line, col: to}, text: text})
  end

  test "the browser's change goes to kiri, through the person's own connection", c do
    assert {:ok, %{text: "alpha\nbeta", version: 0, modified: false}} = join(c)
    assert push(c, 0, [5, [0, "!"], 5]) == :ok
    assert_receive {:doc, _, {:updates, 0, [%{"clientID" => "b1", "changes" => [5, [0, "!"], 5]}]}}
    assert_receive {:doc, _, {:meta, %{modified: true}}}
    assert text(c.alice) == "alpha!\nbeta"

    # The person is a resident: in the list, not counted as an agent.
    {:ok, %{"agents" => agents}} = Raw.call(c.alice, "agents")
    assert Enum.any?(agents, &(&1["name"] == "bob" and &1["role"] == "resident"))
  end

  test "kiri's change comes as one update of \"kiri\"", c do
    {:ok, _} = join(c)
    edit(c.alice, 1, 0, 4, "BETA")
    assert_receive {:doc, _, {:updates, 0, [%{"clientID" => "kiri", "changes" => [6, [4, "BETA"]]}]}}, 2_000
  end

  test "a change at an old version is refused; rebased, it goes in, and neither side is lost", c do
    {:ok, _} = join(c)
    edit(c.alice, 1, 0, 4, "BETA")
    # Right after the agent's edit (the hub hears of it 0.1 s later): kiri
    # refuses the browser's (409), and the agent's comes first.
    assert push(c, 0, [5, [0, "!"], 5]) == {:error, :stale}
    assert_receive {:doc, _, {:updates, 0, [%{"clientID" => "kiri"}]}}, 2_000
    assert push(c, 0, [5, [0, "!"], 5]) == {:error, :stale}
    assert push(c, 1, [5, [0, "!"], 5]) == :ok
    assert text(c.alice) == "alpha!\nBETA"
  end

  test "changes that do not fit the text are refused, and nothing goes to kiri", c do
    {:ok, _} = join(c)
    assert {:error, "the changes" <> _} = push(c, 0, [3])
    assert {:error, _} = Doc.push(c.kiri.socket, c.path, 0, [], [10], c.bob)
    assert text(c.alice) == "alpha\nbeta"
  end

  test "undo takes back the browser's step in kiri, and a save is told", c do
    {:ok, _} = join(c)
    assert push(c, 0, [5, [0, " one", " two"], 5]) == :ok
    assert text(c.alice) == "alpha one\n two\nbeta"
    assert {:ok, %{"moved" => true}} = Resident.undo(c.bob, c.path)
    assert_receive {:doc, _, {:updates, 1, [%{"clientID" => "kiri"}]}}, 2_000
    assert text(c.alice) == "alpha\nbeta"
    assert {:ok, _} = Resident.redo(c.bob, c.path)
    assert {:ok, _} = Resident.save(c.bob, c.path)
    assert File.read!(c.path) == "alpha one\n two\nbeta\n"
    assert_receive {:doc, _, {:meta, %{modified: false}}}, 3_000
  end

  test "the doc ends with its last page, the connection with its owner", c do
    me = self()

    page =
      spawn(fn ->
        send(me, {:joined, Doc.join(c.kiri.socket, c.path)})
        Process.sleep(:infinity)
      end)

    assert_receive {:joined, {:ok, _}}, 5_000
    doc = GenServer.whereis(Doc.via(c.kiri.socket, c.path))
    ref = Process.monitor(doc)
    {:ok, carol} = Resident.start(c.kiri.socket, "carol", page)
    Process.exit(page, :kill)
    assert_receive {:DOWN, ^ref, :process, ^doc, :normal}, 2_000
    wait_until(fn -> not Process.alive?(carol) end, 2_000)

    wait_until(
      fn ->
        {:ok, %{"agents" => agents}} = Raw.call(c.alice, "agents")
        not Enum.any?(agents, &(&1["name"] == "carol"))
      end,
      2_000
    )
  end
end
