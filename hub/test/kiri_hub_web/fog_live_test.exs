defmodule KiriHubWeb.FogLiveTest do
  # The fog's page (#173).
  use KiriHub.KiriCase, async: false

  import Phoenix.ConnTest
  import Phoenix.LiveViewTest

  alias KiriHub.Kiri.Watcher
  alias KiriHub.Test.Raw
  alias KiriHubWeb.FogLive

  @endpoint KiriHubWeb.Endpoint

  setup do
    dir = tmp_dir!()
    File.write!(Path.join(dir, "a.txt"), Enum.map_join(1..30, "", &"line #{&1}\n"))
    File.write!(Path.join(dir, "b.txt"), "b\n")
    kiri = start_kiri(dir)
    start_supervised!({Watcher, cwd: dir, state_dir: Path.join(dir, "state/kiri"), every: 100})
    wait_until(fn -> Watcher.current() != nil end, 3_000)
    alice = Raw.start!(kiri.socket)
    {:ok, _} = Raw.call(alice, "hello", %{name: "alice"})
    {:ok, dir: dir, kiri: kiri, alice: alice}
  end

  defp open do
    {:ok, view, _} =
      build_conn()
      |> Map.put(:host, "127.0.0.1")
      |> put_connect_params(%{"t" => KiriHub.token()})
      |> live("/fog?t=#{KiriHub.token()}")

    view
  end

  # The panel of `path` on the page now, or "".
  defp panel(view, path) do
    re = ~r/<div class="fogpanel"[^>]*>\s*<div class="fphead">\s*<a[^>]*>#{Regex.escape(path)}<\/a>.*?<\/canvas>/s

    case Regex.run(re, render(view)) do
      [chunk] -> chunk
      _ -> ""
    end
  end

  # A data attribute of the panel of `path`, decoded.
  defp data(view, path, name) do
    case Regex.run(~r/#{name}="([^"]*)"/, panel(view, path)) do
      [_, v] -> v |> String.replace("&quot;", "\"") |> Jason.decode!()
      _ -> nil
    end
  end

  test "the person's screen, the deep fog's lines, who is where, the lookouts' marks", %{kiri: k, alice: alice} do
    view = open()
    wait_until(fn -> render(view) =~ "a.txt" end, 5_000)
    assert render(view) =~ "no deep fog"

    # kiri's window shows a.txt from its top, the cursor on the first line.
    wait_until(fn -> match?([[0, _, 0, true]], data(view, "a.txt", "data-view")) end, 3_000)

    # A deep fog: the changed line goes under it; the page says so.
    {:ok, _} = Raw.call(alice, "fog", %{enter: true})

    {:ok, _} =
      Raw.call(alice, "edit", %{path: "a.txt", start: %{line: 4, col: 0}, end: %{line: 4, col: 4}, text: "LINE"})

    wait_until(fn -> render(view) =~ "1 line changed in 1 file" end, 6_000)
    assert data(view, "a.txt", "data-deep") == [4]
    assert render(view) =~ ~r/deep fog · (\d+ joined · )?for \d+s/

    # alice is at a.txt; a lookout's report is a mark at its line.
    assert panel(view, "a.txt") =~ ~s(class="fpwho">alice)
    lookout = Raw.start!(k.socket)
    {:ok, _} = Raw.call(lookout, "hello", %{name: "g", role: "lookout"})

    {:ok, _} =
      Raw.call(lookout, "report", %{items: [%{path: "a.txt", line: 7, col: 1, severity: "warning", text: "x"}]})

    wait_until(fn -> data(view, "a.txt", "data-marks") == [[6, "warning"]] end, 3_000)

    # Cleared: no deep fog, no lines under it.
    {:ok, _} = Raw.call(alice, "fog", %{clear: true})
    wait_until(fn -> render(view) =~ "no deep fog" end, 6_000)
    assert data(view, "a.txt", "data-deep") == []
  end

  test "the page needs a key" do
    {:ok, _, html} =
      build_conn()
      |> Map.put(:host, "127.0.0.1")
      |> put_connect_params(%{"t" => "wrong"})
      |> live("/fog?t=#{KiriHub.token()}")

    assert html =~ "the URL needs the token"
  end

  test "the panel's materials" do
    assert FogLive.panel_height(1) == 48
    assert FogLive.panel_height(100) == 300
    assert FogLive.panel_height(10_000) == 640

    w = [
      %{path: "a", top: 3, height: 10, cursor: 5, current: true},
      %{path: "b", top: 0, height: 4, cursor: 0, current: false}
    ]

    assert FogLive.view_of(w, "a") == [[3, 13, 5, true]]
    assert FogLive.view_of(w, "c") == []

    lookouts = [
      %{"role" => "lookout", "report" => [%{"path" => "/w/a", "line" => 2, "severity" => "info"}, %{"path" => nil}]},
      # A kiri of before #188 calls a lookout a ghost.
      %{"role" => "ghost", "report" => [%{"path" => "/w/a", "line" => 4}]}
    ]

    assert FogLive.marks_at(lookouts, "a", "/w") == [[1, "info"], [3, "error"]]

    st = %{
      "window" => 2,
      "buffers" => [%{"path" => "/w/a"}, %{"path" => nil}],
      "windows" => [
        %{"id" => 1, "buffer" => 1, "top" => 0, "height" => 5},
        %{"id" => 2, "buffer" => 0, "top" => 7, "height" => 20, "cursor" => %{"line" => 9}}
      ]
    }

    assert KiriHub.View.window_list("/w", st) == [%{path: "a", top: 7, height: 20, cursor: 9, current: true}]
  end
end
