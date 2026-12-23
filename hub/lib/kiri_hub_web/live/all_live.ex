defmodule KiriHubWeb.AllLive do
  @moduledoc """
  Every kiri the hub follows, side by side (#153, `/all`): a panel a
  session, with its directory, what waits for the person there (a Claude
  Code session asking to allow something or waiting for a reply, #104,
  and kiri's notices, #43), the agents and their states, the deep fog, and
  what the lookouts report (#102). The sessions waiting for the person come
  first, marked. A panel's links open the hub's pages on that session
  (`?s=`, `KiriHubWeb.Pick`).

  Panels come and go as kiri sessions do (`"kiri:sessions"`), and each
  follows its session's events (`KiriHub.Kiri.Session`): the page asks
  kiri nothing more than the first `toggles` of a session. `kiri --status`
  stays the view of one kiri (#103).

  The person at this machine (the `local` key) also opens a project here
  (#195, `KiriHub.Projects`): a directory, typed or one of the recent ones,
  whose kiri (the one working there, else one the hub starts) opens in its
  desk (`/desk?s=…`); a kiri the hub started has `close` (refused while a
  buffer of it is unsaved). They also stop the hub here (`KiriHub.quit`):
  refused while a kiri the hub started has unsaved buffers, which are
  named, with a button that stops it anyway.

  They also find the task manager here (#251, `KiriHubWeb.TasksPanel`):
  the hub of every kiri has it (`KiriHub.Tasks`), and its changes come to
  every such page (`{:tasks, view}`).
  """

  use KiriHubWeb, :live_view

  alias KiriHub.Kiri.{Session, Watcher}
  alias KiriHub.Projects
  alias KiriHubWeb.Pick

  @impl true
  def mount(params, _session, socket) do
    socket = assign(socket, token: params["t"], state: :connecting, panels: %{}, local: false, recent: [])
    socket = assign(socket, said: nil, opening: nil, stopping: false, unsaved: nil, tasks: nil)

    cond do
      not connected?(socket) ->
        {:ok, socket}

      KiriHub.Invites.find(get_connect_params(socket)["t"]) == nil ->
        {:ok, assign(socket, state: :refused)}

      true ->
        Phoenix.PubSub.subscribe(KiriHub.PubSub, "kiri:sessions")
        t = get_connect_params(socket)["t"]
        local = local?(t)
        recent = if local, do: Projects.recent(), else: []
        socket = assign(socket, token: t, state: :live, local: local, recent: recent, tasks: tasks(local))
        {:ok, Enum.reduce(Watcher.sessions(Pick.watcher()), socket, &add(&2, &1.socket, &1))}
    end
  end

  # A session's panel, from what its session holds now.
  defp add(socket, sock, info) do
    with [{session, _}] <- Registry.lookup(KiriHub.Kiri.Registry, sock),
         {:ok, snap} <- snapshot(session) do
      Phoenix.PubSub.subscribe(KiriHub.PubSub, Session.topic(sock))

      panel = %{
        socket: sock,
        key: Watcher.key(sock),
        cwd: info.cwd || snap.state["cwd"] || "",
        started: info.started || 0,
        agents: snap.agents || [],
        fog: snap.fog,
        notices: notices(session),
        # Started by the hub (#195): it may be closed here.
        owned: Projects.owned?(sock)
      }

      update(socket, :panels, &Map.put(&1, sock, panel))
    else
      _ -> socket
    end
  end

  defp snapshot(session) do
    {:ok, Session.snapshot(session)}
  catch
    :exit, _ -> :error
  end

  defp notices(session) do
    case Session.call(session, "toggles") do
      {:ok, %{"notices" => list}} -> list
      _ -> []
    end
  catch
    :exit, _ -> []
  end

  defp drop(socket, sock) do
    Phoenix.PubSub.unsubscribe(KiriHub.PubSub, Session.topic(sock))
    update(socket, :panels, &Map.delete(&1, sock))
  end

  defp put(socket, sock, field, value) do
    if Map.has_key?(socket.assigns.panels, sock),
      do: update(socket, :panels, &Map.update!(&1, sock, fn p -> Map.put(p, field, value) end)),
      else: socket
  end

  # The task manager, for the person at this machine and in the hub of every kiri (#251).
  defp tasks(true) do
    if KiriHub.Tasks.running?() do
      Phoenix.PubSub.subscribe(KiriHub.PubSub, KiriHub.Tasks.topic())
      KiriHub.Tasks.view()
    end
  catch
    :exit, _ -> nil
  end

  defp tasks(false), do: nil

  # The person at this machine's key (asked again at each event).
  defp local?(t), do: match?(%{name: "local"}, KiriHub.Invites.find(t))

  # A project (#195): its kiri found or started (a few seconds), then its desk.
  @impl true
  def handle_event("open", %{"dir" => dir}, socket) do
    dir = String.trim(dir)

    cond do
      not local?(socket.assigns.token) ->
        {:noreply, assign(socket, said: "only the person at this machine opens projects")}

      dir == "" or socket.assigns.opening ->
        {:noreply, socket}

      true ->
        {:noreply, socket |> assign(opening: dir, said: nil) |> start_async(:open, fn -> Projects.open(dir) end)}
    end
  end

  # Stopping the hub: its pages lose it, this one too.
  def handle_event("quit", params, socket) do
    if local?(socket.assigns.token) do
      case KiriHub.quit(params["force"] == "true") do
        :ok -> {:noreply, assign(socket, stopping: true, unsaved: nil, said: nil)}
        {:unsaved, paths} -> {:noreply, assign(socket, unsaved: paths)}
      end
    else
      {:noreply, assign(socket, said: "only the person at this machine stops the hub")}
    end
  end

  def handle_event("close", %{"socket" => sock}, socket) do
    said =
      if local?(socket.assigns.token) do
        case Projects.close(sock) do
          :ok -> nil
          {:error, m} -> m
        end
      else
        "only the person at this machine closes projects"
      end

    {:noreply, assign(socket, said: said)}
  end

  @impl true
  def handle_async(:open, {:ok, {:ok, sock, _}}, socket) do
    {:noreply, push_navigate(socket, to: Pick.url("/desk", socket.assigns.token, Watcher.key(sock)))}
  end

  def handle_async(:open, {:ok, {:error, m}}, socket), do: {:noreply, assign(socket, opening: nil, said: m)}
  def handle_async(:open, {:exit, why}, socket), do: {:noreply, assign(socket, opening: nil, said: inspect(why))}

  @impl true
  def handle_info({:session, :up, sock}, socket) do
    info = Enum.find(Watcher.sessions(Pick.watcher()), &(&1.socket == sock)) || %{cwd: nil, started: 0}
    {:noreply, socket |> drop(sock) |> add(sock, info)}
  end

  def handle_info({:session, :down, sock}, socket), do: {:noreply, drop(socket, sock)}
  def handle_info({:tasks, view}, socket), do: {:noreply, assign(socket, tasks: view)}

  def handle_info({:kiri, sock, {:agents, list}}, socket), do: {:noreply, put(socket, sock, :agents, list)}
  def handle_info({:kiri, sock, {:fog, fog}}, socket), do: {:noreply, put(socket, sock, :fog, fog)}

  def handle_info({:kiri, sock, {:toggled, %{"notices" => list}}}, socket) when is_list(list),
    do: {:noreply, put(socket, sock, :notices, list)}

  def handle_info({:kiri, sock, :gone}, socket), do: {:noreply, drop(socket, sock)}
  def handle_info({:kiri, _, _}, socket), do: {:noreply, socket}

  @doc false
  # The panels in their order: those waiting for the person first, then the newest.
  def ordered(panels) do
    Enum.sort_by(Map.values(panels), &{waits(&1) == [] and open_notices(&1.notices) == [], -&1.started, &1.cwd})
  end

  @doc false
  # The Claude Code sessions waiting for the person (#104).
  def waits(panel), do: Enum.filter(panel.agents, &(&1["state"] in ["permission", "reply"]))

  defp open_notices(notices), do: Enum.filter(notices, &((&1["count"] || 0) > 0))

  defp waiting?(panel), do: waits(panel) != [] or open_notices(panel.notices) != []

  @impl true
  def render(assigns) do
    ~H"""
    <header>
      <.nav token={@token} here={:all} />
      <span id="count" class="idle">{count(@panels)}</span>
      <div id="status">{status(@state, @panels)}</div>
    </header>
    <div :if={@local} id="projects">
      <form id="open" phx-submit="open">
        open a project:
        <input name="dir" size="48" autocomplete="off" placeholder="~/work/project" disabled={@opening != nil} />
        <button type="submit" class="switch" disabled={@opening != nil}>open</button>
      </form>
      <div :if={@recent != []} class="recent">
        recent:
        <button
          :for={d <- @recent}
          type="button"
          class="switch"
          phx-click="open"
          phx-value-dir={d}
          disabled={@opening != nil}
        >
          {home(d)}
        </button>
      </div>
      <div :if={@opening} class="idle">opening {home(@opening)}… (kiri starts there if none works there)</div>
      <div :if={@said} id="said" class="waiting">{@said}</div>
      <div id="stophub">
        <button
          :if={not @stopping}
          id="stop-hub"
          type="button"
          class="switch"
          phx-click="quit"
          data-confirm="Stop the hub? Its pages close, and the kiri it started end (kiri-hub starts it again)."
        >
          stop the hub
        </button>
        <span :if={@stopping} class="waiting">the hub is stopping: start it again with kiri-hub</span>
        <div :if={@unsaved} id="unsaved" class="waiting">
          not stopped: unsaved in the kiri the hub started: {Enum.join(Enum.map(@unsaved, &home/1), ", ")}
          <button
            id="stop-hub-anyway"
            type="button"
            class="switch"
            phx-click="quit"
            phx-value-force="true"
            data-confirm="Stop the hub anyway? What is unsaved in those files is lost."
          >
            stop anyway
          </button>
        </div>
      </div>
    </div>
    <.live_component :if={@local and @tasks != nil} module={KiriHubWeb.TasksPanel}
      id="tasks"
      view={@tasks}
      token={@token}
      kiri={for p <- ordered(@panels), do: {p.cwd, p.key}}
    />
    <div id="sessions">
      <section
        :for={p <- ordered(@panels)}
        id={"s-" <> p.key}
        class={["session", waiting?(p) && "waits"]}
      >
        <div class="shead">
          <b class="scwd">{home(p.cwd)}</b>
          <a href={Pick.url("/", @token, p.key)}>now</a>
          <a href={Pick.url("/fog", @token, p.key)}>fog</a>
          <a href={Pick.url("/edit", @token, p.key)}>files</a>
          <a href={Pick.url("/doc", @token, p.key)}>docs</a>
          <a :if={@local} href={Pick.url("/desk", @token, p.key)}>desk</a>
          <button
            :if={@local and p.owned}
            type="button"
            class="switch"
            phx-click="close"
            phx-value-socket={p.socket}
            title="quit this kiri, which the hub started (not while a buffer is unsaved)"
          >
            close
          </button>
        </div>
        <div :if={waiting?(p)} class="swaiting">
          <b>waiting for you:</b>
          <span :for={a <- waits(p)} class="waiting">
            {who(a)}: {if a["state"] == "permission", do: "allow?", else: "your turn"}
          </span>
          <span :for={n <- open_notices(p.notices)} class="notice">{n["label"]}: {n["count"]}</span>
        </div>
        <div class="sfog">
          deep fog <span class={["badge", p.fog["deepfog"] && "on"]}>{if p.fog["deepfog"], do: "on", else: "off"}</span>
          <span :if={p.fog["deepfog"]} class="idle">{fog_files(p.fog)}</span>
        </div>
        <div class="sagents">
          <span>{agents_head(p.agents)}</span>
          <span :for={a <- Enum.filter(p.agents, &(&1["role"] in ["agent", "resident"]))} class="agent">
            {who(a)}{if a["role"] == "resident", do: " (browser)"}<span :if={a["state"] == "working"} class="idle"> at work</span>
          </span>
        </div>
        <div :for={g <- Enum.filter(p.agents, &KiriHub.lookout?/1)} class="slookout">
          lookout {g["name"] || "#" <> to_string(g["connection"])}:
          <span class={if (g["report"] || []) != [], do: "found", else: "idle"}>{found(g["report"])}</span>
        </div>
      </section>
    </div>
    """
  end

  defp count(panels) when map_size(panels) == 1, do: "1 kiri"
  defp count(panels), do: "#{map_size(panels)} kiri"

  defp status(:connecting, _), do: "connecting…"

  defp status(:refused, _),
    do: "the URL needs the token the hub printed when it started, or a key it gave you (one taken back no longer opens)"

  defp status(:live, panels) when map_size(panels) == 0,
    do: "no kiri sessions: waiting for one (kiri --listen, or :Listen)"

  defp status(:live, _), do: ""

  # The directory, with the home as ~.
  defp home(cwd) do
    h = System.user_home() || ""

    cond do
      h == "" -> cwd
      cwd == h -> "~"
      String.starts_with?(cwd, h <> "/") -> "~" <> String.replace_prefix(cwd, h, "")
      true -> cwd
    end
  end

  defp agents_head(agents) do
    case Enum.count(agents, &(&1["role"] in ["agent", "resident"])) do
      0 -> "no agents"
      1 -> "1 agent:"
      n -> "#{n} agents:"
    end
  end

  defp fog_files(fog) do
    n = length(fog["files"] || [])
    joined = if fog["members"], do: ", #{fog["members"]} joined", else: ""
    "#{n} #{if n == 1, do: "file", else: "files"} changed#{joined}"
  end

  defp found(items) when is_list(items) and items != [], do: "#{length(items)} found"
  defp found(_), do: "nothing found"

  # A Claude Code session whose bridge has not connected has no connection (#104).
  defp who(%{"name" => name}) when is_binary(name), do: name
  defp who(%{"connection" => nil} = a), do: "#{a["agent"] || "claude"} #{a["cell"] || a["agent_pid"]}"
  defp who(a), do: "##{a["connection"]}"
end
