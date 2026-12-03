defmodule KiriHubWeb.DeskLive do
  @moduledoc """
  The desk (#192, `/desk`): the panels of a kiri's `KiriHub.Desk` on one
  page, as the Ghostty grid's cells are panels in Ghostty's window (#103):
  AI agents, the lookout and shells are terminals (`KiriHubWeb.TermLive`
  in the panel), an editor is the editor's page (`KiriHubWeb.EditLive` in
  the panel), the status is the hub's top page (`KiriHubWeb.ViewLive` in
  the panel: its agents bring their panels to the front, its files open in
  an editor's panel). A panel brought to the front so lights up a moment.
  A kiri the hub started for the project (`KiriHub.Projects`, #195) is the
  `K` panel, a terminal too, which is not closed here (kiri ends with `:q`). A panel moves by its bar and is
  sized by its corner (the page's hook, assets/js/desk.js), comes to the
  front when touched, hides in the dock and fills the desk; the bar above
  adds panels. Where the panels are is the desk's, so another page of the
  same kiri shows the same desk. The lookout's panel has a strip of what
  to ask it (`KiriHub.Lookout`): a button types its request into the
  lookout's terminal, and another opens the project's focus file
  (`.kiri/lookout.md`) in an editor's panel. `+ memo` (#199) opens a new
  empty file under `.kiri/memo/` in an editor's panel: the browser's
  editor, not Vim's keys, saved as it is typed. `+ AI` (#200) opens a strip
  to pick the AI service (`KiriHub.Desk.services/0`) and to write its
  arguments, then starts it; the page keeps the last pick for the next.

  Only the person at this machine (the hub's own key, `local`) has the
  desk: its terminals run anything.
  """

  use KiriHubWeb, :live_view

  alias KiriHub.{Desk, Lookout, Term}
  alias KiriHubWeb.Pick

  # How long the request's text has in the terminal before its Enter: sent
  # together, Claude Code can take the Enter as a pasted line break.
  @enter_after 300

  @impl true
  def mount(params, _session, socket) do
    {pick, sock} = Pick.session(params)

    socket =
      assign(socket,
        editor: true,
        desk: true,
        pick: pick,
        sock: sock,
        token: params["t"],
        name: nil,
        panels: [],
        state: :connecting,
        said: nil,
        # The strip picking an agent's service (#200), and the last pick.
        picking: false,
        service: "claude",
        args: ""
      )

    if connected?(socket) do
      t = get_connect_params(socket)["t"]
      name = get_connect_params(socket)["name"]
      socket = assign(socket, token: t, name: if(is_binary(name) and name != "", do: name, else: "browser"))

      cond do
        not match?(%{name: "local"}, KiriHub.Invites.find(t)) -> {:ok, assign(socket, state: :refused)}
        sock == nil -> {:ok, assign(socket, state: :none)}
        true -> {:ok, open(socket, sock)}
      end
    else
      {:ok, socket}
    end
  end

  defp open(socket, sock) do
    Phoenix.PubSub.subscribe(KiriHub.PubSub, Desk.topic(sock))

    case Desk.join(sock) do
      nil -> assign(socket, state: :none)
      panels -> assign(socket, panels: panels, state: :live)
    end
  end

  @impl true
  def handle_event("add", %{"kind" => kind}, %{assigns: %{state: :live, sock: sock}} = socket)
      when kind in ~w(agent shell editor lookout status) do
    case Desk.add(sock, kind) do
      {:ok, _} -> {:noreply, assign(socket, said: nil)}
      {:error, e} -> {:noreply, assign(socket, said: e)}
    end
  end

  def handle_event("pick", _, %{assigns: %{state: :live}} = socket),
    do: {:noreply, assign(socket, picking: not socket.assigns.picking, said: nil)}

  # An agent of the service picked, with the arguments written (one line:
  # it is typed into the panel's shell).
  def handle_event("agent", params, %{assigns: %{state: :live, sock: sock}} = socket) do
    service = params["service"]
    args = String.trim(params["args"] || "")

    cond do
      service not in Enum.map(Desk.services(), & &1.cmd) ->
        {:noreply, assign(socket, said: "pick an AI service")}

      args =~ ~r/[\x00-\x1f\x7f]/ or String.length(args) > 400 ->
        {:noreply, assign(socket, said: "the arguments are one line (up to 400 characters)")}

      true ->
        cmd = if args == "", do: service, else: service <> " " <> args

        case Desk.add(sock, "agent", cmd: cmd) do
          {:ok, _} -> {:noreply, assign(socket, picking: false, service: service, args: args, said: nil)}
          {:error, e} -> {:noreply, assign(socket, said: e)}
        end
    end
  end

  def handle_event("memo", _, %{assigns: %{state: :live, sock: sock}} = socket) do
    case Desk.memo(sock) do
      {:ok, _} -> {:noreply, assign(socket, said: nil)}
      {:error, e} -> {:noreply, assign(socket, said: e)}
    end
  end

  # The lookout's strip: a request typed into its terminal, then Enter; or
  # the project's focus file in an editor's panel.
  def handle_event("ask", %{"id" => id, "key" => key}, %{assigns: %{state: :live, sock: sock}} = socket) do
    case {Enum.find(socket.assigns.panels, &(&1.id == id and &1.kind == "lookout")), key} do
      {nil, _} ->
        {:noreply, socket}

      {_, "focus"} ->
        {:noreply, focus_file(socket, sock)}

      {_, key} ->
        if text = Lookout.ask(key) do
          Term.input(sock, id, text)
          Process.send_after(self(), {:enter, id}, @enter_after)
          Desk.front(sock, id)
        end

        {:noreply, assign(socket, said: nil)}
    end
  end

  def handle_event(what, %{"id" => id} = params, %{assigns: %{state: :live, sock: sock}} = socket) do
    p = Enum.find(socket.assigns.panels, &(&1.id == id))

    case {what, p} do
      {_, nil} -> :ok
      {"front", _} -> Desk.front(sock, id)
      {"min", _} -> Desk.set(sock, id, %{"min" => true})
      {"restore", _} -> Desk.set(sock, id, %{"min" => false})
      {"max", p} -> Desk.set(sock, id, %{"max" => not p.max})
      {"close", _} -> Desk.close(sock, id)
      {"place", _} -> Desk.place(sock, id, params)
      _ -> :ok
    end

    {:noreply, socket}
  end

  def handle_event(_, _, socket), do: {:noreply, socket}

  @impl true
  def handle_info({:desk, panels}, socket), do: {:noreply, assign(socket, panels: panels)}
  def handle_info({:desk_focus, id}, socket), do: {:noreply, push_event(socket, "desk-focus", %{id: id})}

  def handle_info({:enter, id}, socket) do
    Term.input(socket.assigns.sock, id, "\r")
    {:noreply, socket}
  end

  def handle_info(_, socket), do: {:noreply, socket}

  @impl true
  def render(assigns) do
    ~H"""
    <div class="deskpage">
      <header>
        <.nav token={@token} pick={@pick} here={:desk} />
        <span :if={@state == :live} id="adds">
          add:
          <button
            :for={{kind, label} <- [{"agent", "AI"}, {"editor", "editor"}, {"shell", "shell"}, {"lookout", "lookout"}, {"status", "status"}]}
            id={"add-" <> kind}
            class={["switch", kind == "agent" and @picking && "on"]}
            phx-click={if kind == "agent", do: "pick", else: "add"}
            phx-value-kind={kind}
          >
            + {label}
          </button>
          <button id="add-memo" class="switch" phx-click="memo" title="a new empty file under .kiri/memo/, saved as it is typed">
            + memo
          </button>
        </span>
        <span :if={@said} class="waiting">{@said}</span>
        <span :if={@state != :live} id="status">{status(@state)}</span>
      </header>
      <form :if={@state == :live and @picking} id="pick-agent" class="pickagent" phx-submit="agent">
        AI:
        <label :for={s <- Desk.services()} title={s.cmd}>
          <input type="radio" name="service" value={s.cmd} checked={s.cmd == @service} /> {s.label}
        </label>
        <input
          type="text"
          name="args"
          value={@args}
          placeholder="arguments (e.g. --model sonnet)"
          autocomplete="off"
          size="36"
          phx-mounted={Phoenix.LiveView.JS.focus()}
        />
        <button type="submit" class="switch">start</button>
        <button type="button" class="switch" phx-click="pick">cancel</button>
      </form>
      <div id="desk" class="desk" phx-hook="Desk">
        <section
          :for={p <- @panels}
          id={"panel-" <> p.id}
          class={["panel", "panel-" <> p.kind, p.min && "min", p.max && "max"]}
          style={place(p)}
          data-id={p.id}
          data-z={p.z}
        >
          <div class="panelbar" data-drag>
            <span class="ptitle">{p.title}</span>
            <span class="pbuttons">
              <button phx-click="min" phx-value-id={p.id} title="hide in the dock">_</button>
              <button phx-click="max" phx-value-id={p.id} title={if p.max, do: "back", else: "fill the desk"}>
                {if p.max, do: "❐", else: "□"}
              </button>
              <button
                :if={p.kind != "kiri"}
                phx-click="close"
                phx-value-id={p.id}
                title="close"
                data-confirm={if p.kind not in ["editor", "status"], do: "Close #{p.title}? Its terminal stops."}
              >
                ×
              </button>
            </span>
          </div>
          <div class="panelbody">
            {body(assigns, p)}
          </div>
          <div class="grip" data-resize></div>
        </section>
      </div>
      <footer class="dock">
        <button :for={p <- Enum.filter(@panels, & &1.min)} class="switch" phx-click="restore" phx-value-id={p.id}>
          {p.title}
        </button>
      </footer>
    </div>
    """
  end

  defp body(assigns, %{kind: "status"} = p) do
    session = %{"embed" => p.id, "token" => assigns.token, "pick" => assigns.pick}
    live_render(assigns.socket, KiriHubWeb.ViewLive, id: "live-" <> p.id, session: session)
  end

  defp body(assigns, %{kind: "editor"} = p) do
    session = %{
      "embed" => p.id,
      "path" => p.path,
      "line" => p.line && to_string(p.line),
      "token" => assigns.token,
      "pick" => assigns.pick,
      "name" => assigns.name
    }

    # Another file, or another line to go to: an editor made again.
    id = "live-#{p.id}-#{:erlang.phash2({p.path, p.line})}"
    live_render(assigns.socket, KiriHubWeb.EditLive, id: id, session: session)
  end

  defp body(assigns, %{kind: "lookout"} = p) do
    assigns = assign(assigns, p: p, asks: Lookout.asks(), focus: Lookout.focus_file())

    ~H"""
    <div class="lookoutask" id={"ask-" <> @p.id}>
      <span class="idle">It looks when asked, changes nothing, and tells what does not fit. Ask:</span>
      <button
        :for={a <- @asks}
        class="switch"
        phx-click="ask"
        phx-value-id={@p.id}
        phx-value-key={a.key}
        title={a.text <> if(a.key == "keep", do: "\n(Each change it looks at is a turn of Claude Code: it costs while it watches.)", else: "")}
      >
        {a.label}
      </button>
      <button
        class="switch"
        phx-click="ask"
        phx-value-id={@p.id}
        phx-value-key="focus"
        title={"What this project wants it to look at, or to leave alone: #{@focus}, in an editor (made the first time)"}
      >
        {@focus}
      </button>
    </div>
    {term(assigns, @p)}
    """
  end

  defp body(assigns, p), do: term(assigns, p)

  defp term(assigns, p) do
    session = %{"socket" => assigns.sock, "id" => p.id, "token" => assigns.token}
    live_render(assigns.socket, KiriHubWeb.TermLive, id: "live-" <> p.id, session: session)
  end

  # The project's focus file (#188) in an editor's panel, made from the
  # template when there is none.
  defp focus_file(socket, sock) do
    with [{session, _}] <- Registry.lookup(KiriHub.Kiri.Registry, sock),
         cwd when is_binary(cwd) <- KiriHub.Kiri.Session.snapshot(session).state["cwd"],
         :ok <- Lookout.prepare(cwd),
         {:ok, _} <- Desk.edit(sock, Lookout.focus_file()) do
      assign(socket, said: nil)
    else
      {:error, e} -> assign(socket, said: "#{Lookout.focus_file()}: #{inspect(e)}")
      _ -> assign(socket, said: "#{Lookout.focus_file()}: this kiri is gone")
    end
  end

  defp place(p) do
    pc = &"#{Float.round(&1 * 100, 3)}%"
    "left: #{pc.(p.x)}; top: #{pc.(p.y)}; width: #{pc.(p.w)}; height: #{pc.(p.h)}; z-index: #{p.z}"
  end

  defp status(:connecting), do: "connecting…"
  defp status(:refused), do: "the desk is for the person at this machine: open it with the URL the hub printed"
  defp status(:none), do: "no kiri session (kiri --listen, or :Listen in kiri)"
end
