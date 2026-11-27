defmodule KiriHub.InvitesTest do
  # The keys of the people who may open the pages (#154).
  use KiriHubWeb.ConnCase, async: false

  import Phoenix.LiveViewTest

  alias KiriHub.Invites
  alias KiriHub.Test.Raw

  setup do
    on_exit(fn -> for %{name: n} <- Invites.list(), n != "local", do: Invites.revoke(n) end)
  end

  defp local(conn), do: %{conn | host: "127.0.0.1"}

  test "the person at this machine has the key the hub printed, and may write" do
    assert Invites.find(KiriHub.token()) == %{name: "local", write: true}
    assert Invites.find("wrong") == nil
    assert Invites.find(nil) == nil
    assert {:error, _} = Invites.create("local", false)
    assert {:error, _} = Invites.revoke("local")
  end

  test "a key per person: a name, whether they may write; a new key takes the old one back" do
    {:ok, k1} = Invites.create("hana", false)
    assert Invites.find(k1) == %{name: "hana", write: false}
    {:ok, k2} = Invites.create("hana", true)
    assert Invites.find(k1) == nil
    assert Invites.find(k2) == %{name: "hana", write: true}
    assert Invites.list() == [%{name: "local", write: true}, %{name: "hana", write: true}]
    assert :ok = Invites.revoke("hana")
    assert Invites.find(k2) == nil
    assert {:error, _} = Invites.revoke("hana")

    for bad <- ["", "a b", "../x", String.duplicate("x", 33), nil, 1],
        do: assert({:error, _} = Invites.create(bad, false))
  end

  test "a page opens with a key the hub gave, and not once it is taken back", %{conn: conn} do
    {:ok, key} = Invites.create("hana", false)
    assert conn |> local() |> get("/?t=#{key}") |> response(200)
    {:ok, _view, html} = conn |> local() |> put_connect_params(%{"t" => key}) |> live("/?t=#{key}")
    refute html =~ "the URL needs the token"
    :ok = Invites.revoke("hana")
    assert build_conn() |> local() |> get("/?t=#{key}") |> response(403) =~ "token"
  end

  test "keys are given on the tools' socket only" do
    dir = Path.join(System.tmp_dir!(), "kiri-invites-#{System.unique_integer([:positive])}")
    File.mkdir_p!(dir)
    on_exit(fn -> File.rm_rf(dir) end)
    path = Path.join(dir, "hub.sock")
    start_supervised!({KiriHub.ToolSocket, name: :invites_tools, path: path, watcher: :no_watcher})
    t = Raw.start!(path)

    assert {:ok, %{"name" => "hana", "write" => false, "token" => key, "url" => url, "port" => port}} =
             Raw.call(t, "invite", %{name: "hana"})

    assert url == "http://127.0.0.1:#{port}/?t=#{key}"
    assert Invites.find(key) == %{name: "hana", write: false}
    assert {:ok, %{"invites" => [%{"name" => "local"}, %{"name" => "hana", "write" => false}]}} = Raw.call(t, "invites")
    refute inspect(Raw.call(t, "invites")) =~ key
    assert {:error, %{"code" => 400}} = Raw.call(t, "invite", %{name: "local"})
    assert {:ok, _} = Raw.call(t, "revoke", %{name: "hana"})
    assert Invites.find(key) == nil

    # The window of this machine's person, for hub/bin/kiri-hub (#182).
    assert {:ok, %{"url" => url, "port" => ^port, "socket" => nil}} = Raw.call(t, "url")
    assert url == KiriHub.url()
  end
end
