defmodule KiriHubWeb.FogLive do
  @moduledoc """
  The fog's page (#173, `/fog`): the whole session as one map. Each file
  open in kiri is a panel, as tall as its lines (within bounds), its
  lines drawn as their shapes; on it, as fog drawn by the page
  (window.js, `FogPanel`):

  - the person's screen: what kiri's windows show is clear, and the fog
    thickens away from it and drifts (as `tools/fog_demo.py`, #171)
  - in a deep fog (#75), the lines changed since it came, under a whiter
    fog; above, whether there is one, who joined it, since when, how many
    lines changed
  - the lines changed lately, lit and fading in 30 seconds (as the window)
  - the agents and people, on the file they touched last (#81: a file,
    never a line), and the lookouts' reports, as marks at their lines

  The session is the one the page names (`?s=`, #153, `KiriHubWeb.Pick`).
  It takes its materials from the session's `KiriHub.View` (`watch/1`):
  however many pages, they are made once. Nothing is kept of the past
  (#81).
  """

  use KiriHubWeb, :live_view

  alias KiriHub.View
  alias KiriHubWeb.Pick

  @impl true
  def mount(params, _session, socket) do
    {pick, sock} = Pick.session(params)

    socket =
      assign(socket,
        token: params["t"],
        pick: pick,
        state: :connecting,
        sock: nil,
        cwd: "",
        order: [],
        files: %{},
        agents: [],
        fog: %{"deepfog" => false, "files" => []},
        windows: [],
        fog_lines: %{},
        since: nil,
        now: now()
      )

    socket = KiriHubWeb.Title.put(socket, "fog", sock)

    cond do
      not connected?(socket) ->
        {:ok, socket}

      KiriHub.Invites.find(get_connect_params(socket)["t"]) == nil ->
        {:ok, assign(socket, state: :refused)}

      true ->
        socket = assign(socket, token: get_connect_params(socket)["t"])
        Phoenix.PubSub.subscribe(KiriHub.PubSub, "kiri:sessions")
        :timer.send_interval(1_000, :tick)
        {:ok, follow(socket, sock)}
    end
  end

  defp follow(socket, nil), do: assign(socket, state: :none, sock: nil) |> KiriHubWeb.Title.put("fog", nil)

  defp follow(socket, sock) do
    if old = socket.assigns.sock, do: Phoenix.PubSub.unsubscribe(KiriHub.PubSub, View.topic(old))
    Phoenix.PubSub.subscribe(KiriHub.PubSub, View.topic(sock))

    with snap when snap != nil <- View.join(sock),
         w when w != nil <- View.watch(sock) do
      socket
      |> assign(state: :live, sock: sock, cwd: snap.cwd, agents: snap.agents, fog: snap.fog)
      |> KiriHubWeb.Title.put("fog", sock)
      |> assign(windows: w.windows, fog_lines: w.fog_lines, since: w.fog_since)
      |> files(snap.order, snap.files)
    else
      _ -> assign(socket, state: :none, sock: nil)
    end
  end

  defp files(socket, order, records) do
    files = Enum.reduce(records, socket.assigns.files, &Map.put(&2, &1.path, &1))
    assign(socket, order: order, files: Map.take(files, order))
  end

  @impl true
  def handle_info({:view, sock, event}, %{assigns: %{sock: sock}} = socket) do
    {:noreply,
     case event do
       {:files, _now, order, records} -> files(socket, order, records)
       {:agents, list} -> assign(socket, agents: list)
       {:fog, fog} -> fog(socket, fog)
       {:windows, list} -> assign(socket, windows: list)
       {:fog_lines, lines, since} -> assign(socket, fog_lines: lines, since: since || socket.assigns.since)
       :gone -> assign(socket, state: :gone)
     end}
  end

  def handle_info({:view, _, _}, socket), do: {:noreply, socket}

  def handle_info({:session, :up, sock}, socket) do
    if socket.assigns.state != :live and Pick.mine?(socket.assigns.pick, sock),
      do: {:noreply, follow(socket, sock)},
      else: {:noreply, socket}
  end

  def handle_info({:session, :down, sock}, %{assigns: %{sock: sock}} = socket),
    do: {:noreply, assign(socket, state: :gone)}

  def handle_info({:session, _, _}, socket), do: {:noreply, socket}
  def handle_info(:tick, socket), do: {:noreply, assign(socket, now: now())}

  # The time the fog came, as this page saw it when the view did not.
  defp fog(socket, fog) do
    since =
      case {socket.assigns.fog["deepfog"] == true, fog["deepfog"] == true} do
        {false, true} -> now()
        {_, true} -> socket.assigns.since
        _ -> nil
      end

    assign(socket, fog: fog, since: since, fog_lines: if(fog["deepfog"], do: socket.assigns.fog_lines, else: %{}))
  end

  @impl true
  def render(assigns) do
    ~H"""
    <header>
      <.nav token={@token} pick={@pick} here={:fog} />
      <span id="cwd" class="idle">{@cwd}</span>
      <div id="fogstat">{fog_stat(@fog, @fog_lines, @since, @now)}</div>
      <div id="status">{status(@state)}</div>
    </header>
    <div id="fogpage">
      <div :for={path <- @order} :if={@files[path]} class="fogpanel" id={"fp-" <> key(path)}>
        <div class="fphead">
          <a href={Pick.url("/edit", @token, @pick, path: path)}>{path}</a>
          <span :for={who <- who_at(@agents, path, @cwd)} class="fpwho">{who}</span>
        </div>
        <canvas
          id={"fc-" <> key(path)}
          phx-hook="FogPanel"
          width="220"
          height={panel_height(@files[path].lines)}
          data-lines={@files[path].lines}
          data-shape={Jason.encode!(@files[path].shape)}
          data-heat={Jason.encode!(@files[path].heat)}
          data-now={@files[path].now}
          data-view={Jason.encode!(view_of(@windows, path))}
          data-deep={Jason.encode!(Map.get(@fog_lines, path, []))}
          data-marks={Jason.encode!(marks_at(@agents, path, @cwd))}
        >
        </canvas>
      </div>
      <div :if={@state == :live and @order == []} class="none">no files open in kiri</div>
    </div>
    """
  end

  @doc false
  # The panel's height: 3 pixels a line, within 48 and 640.
  def panel_height(lines), do: lines |> Kernel.*(3) |> max(48) |> min(640)

  @doc false
  # What kiri's windows show of `path`: [top, bottom (excluded), cursor, current].
  def view_of(windows, path) do
    for w <- windows, w.path == path, do: [w.top, w.top + max(w.height, 1), w.cursor, w.current]
  end

  @doc false
  # The lookouts' reports at `path`: [line from 0, severity].
  def marks_at(agents, path, cwd) do
    for g <- agents,
        KiriHub.lookout?(g),
        it <- g["report"] || [],
        is_binary(it["path"]) and is_integer(it["line"]),
        shown(cwd, it["path"]) == path,
        do: [it["line"] - 1, it["severity"] || "error"]
  end

  @doc false
  # The agents and people whose last file is `path`.
  def who_at(agents, path, cwd) do
    for a <- agents,
        a["role"] in ["agent", "resident"],
        is_binary(a["file"]) and at?(a["file"], path, cwd),
        do: a["name"] || a["agent"] || "##{a["connection"]}"
  end

  # Whether `file` (as an agent gave it) is the panel's `path`: by name, or
  # by the file itself (an agent's /var/... is kiri's /private/var/...).
  defp at?(file, path, cwd) do
    shown(cwd, file) == path or
      (Path.type(file) == :absolute and
         match?(
           {{:ok, %File.Stat{major_device: d, inode: i}}, {:ok, %File.Stat{major_device: d, inode: i}}},
           {File.stat(file), File.stat(Path.expand(path, cwd))}
         ))
  end

  @doc false
  def fog_stat(%{"deepfog" => true} = fog, lines, since, now) do
    files = length(fog["files"] || [])
    changed = lines |> Map.values() |> Enum.map(&length/1) |> Enum.sum()

    [
      "deep fog",
      if(fog["members"], do: "#{fog["members"]} joined"),
      if(since, do: "for " <> ago(now - since)),
      "#{changed} #{if changed == 1, do: "line", else: "lines"} changed in #{files} #{if files == 1, do: "file", else: "files"}"
    ]
    |> Enum.reject(&is_nil/1)
    |> Enum.join(" · ")
  end

  def fog_stat(_, _, _, _), do: "no deep fog: the fog is the person's screen (clear) and how far a line is from it"

  defp ago(ms) do
    s = div(max(ms, 0), 1000)
    if s < 60, do: "#{s}s", else: "#{div(s, 60)}m#{String.pad_leading(to_string(rem(s, 60)), 2, "0")}s"
  end

  defp shown(cwd, path) do
    rel = Path.relative_to(Path.expand(path, cwd), cwd)
    if Path.type(rel) == :absolute, do: path, else: rel
  end

  defp key(name), do: Base.url_encode64(:crypto.hash(:sha256, name), padding: false) |> binary_part(0, 16)

  defp status(:connecting), do: "connecting…"

  defp status(:refused),
    do: "the URL needs the token the hub printed when it started, or a key it gave you (a key taken back opens nothing)"

  defp status(:none), do: "no kiri session (kiri --listen, or :Listen in kiri)"
  defp status(:gone), do: "the kiri session has ended"
  defp status(:live), do: ""

  defp now, do: System.os_time(:millisecond)
end
