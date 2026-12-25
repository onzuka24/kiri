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
  editor, not Vim's keys, saved as it is typed. `+ draw` (#265) opens a
  drawing's panel (`KiriHub.Desk.draw/1`): the page's hook (assets/js/draw.js)
  draws, and asks here for its shapes (`sketch_load`), writes them as they
  change (`sketch_save`) and its picture when it is saved (⌘S) or copied
  (`sketch_png`):
  for an AI to be told with a picture, as a person draws on a whiteboard.
  A picture may lie under it, to draw on (`sketch_base`: kept beside the
  shapes as `.base.png` or `.base.jpg`).
  `+ AI` (#200) opens a strip
  to pick the AI service (`KiriHub.Desk.services/0`) and to write its
  arguments, then starts it; the page keeps the last pick for the next.
  `+ web` (#225) opens a strip to write the address of a web app running
  on this machine (`KiriHub.Desk.web_url/1`), shown in a frame of a
  panel: its bar changes the address, loads it again, reloads it on each
  save of kiri's (`reload`, off at first: an app with hot reloading does
  it itself), and opens it in a tab. The hub asks the app once whether it
  answers and may be framed (`KiriHub.Desk.framing/1`), and the panel
  says so when not. An app that keeps out of frames is shown through the
  hub's relay (#226, `KiriHub.Relay`) at once, unless the person turned the
  panel's `relay` off; it is turned on by hand for a browser on another
  machine. The relay's address is on the page's host (127.0.0.1 or
  localhost, as the person opened the hub: one site for its cookie).

  Only the person at this machine (the hub's own key, `local`) has the
  desk: its terminals run anything.
  """

  use KiriHubWeb, :live_view

  alias KiriHub.{Desk, Lookout, Term}
  alias KiriHubWeb.Pick

  # The most a drawing's shapes or picture (base64) may be (#265).
  @sketch_max 16_000_000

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
        args: "",
        # The strip of a web panel's address (#225), the last written, and
        # what each web panel's app answered: id => {url, answer}.
        webbing: false,
        web: "http://localhost:",
        notes: %{},
        host: page_host(socket)
      )
      |> KiriHubWeb.Title.put("desk", sock)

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

  # Why a drawing's file was not written (#265): the desk's words, or the file's.
  # The picture under a drawing, by its shapes' file: {abs, rel, type} or nil.
  defp base_of(abs, rel) do
    Enum.find_value([{".png", "image/png"}, {".jpg", "image/jpeg"}], fn {ext, type} ->
      file = Path.rootname(abs) <> ".base" <> ext
      if File.regular?(file), do: {file, Path.rootname(rel) <> ".base" <> ext, type}
    end)
  end

  # The pictures under a drawing taken away (before another is kept).
  defp unbase(abs) do
    for ext <- [".png", ".jpg"], do: File.rm(Path.rootname(abs) <> ".base" <> ext)
    :ok
  end

  defp base_bytes(nil), do: {:ok, nil, nil}

  defp base_bytes(b64) do
    with true <- byte_size(b64) <= @sketch_max,
         {:ok, bytes} <- Base.decode64(b64) do
      case bytes do
        <<137, 80, 78, 71, 13, 10, 26, 10, _::binary>> -> {:ok, bytes, ".png"}
        <<0xFF, 0xD8, 0xFF, _::binary>> -> {:ok, bytes, ".jpg"}
        _ -> {:error, "not a PNG or a JPEG"}
      end
    else
      _ -> {:error, "not a picture, or too large"}
    end
  end

  defp format(e) when is_binary(e), do: e
  defp format(e), do: to_string(:file.format_error(e))

  # The host the person opened the hub at (the relay's addresses are on it).
  defp page_host(socket) do
    case get_connect_info(socket, :uri) do
      %URI{host: host} when host in ["127.0.0.1", "localhost"] -> host
      _ -> "127.0.0.1"
    end
  end

  defp open(socket, sock) do
    Phoenix.PubSub.subscribe(KiriHub.PubSub, Desk.topic(sock))
    # (The saves, for the web panels that reload on them.)
    Phoenix.PubSub.subscribe(KiriHub.PubSub, KiriHub.Kiri.Session.topic(sock))

    case Desk.join(sock) do
      nil -> assign(socket, state: :none)
      panels -> socket |> assign(panels: panels, state: :live) |> probe()
    end
  end

  # Each web panel's app asked once for its address (`Desk.framing/1`).
  defp probe(socket) do
    Enum.reduce(socket.assigns.panels, socket, fn
      %{kind: "web", id: id, url: url}, socket ->
        case socket.assigns.notes[id] do
          {^url, _} ->
            socket

          _ ->
            socket
            |> assign(notes: Map.put(socket.assigns.notes, id, {url, :asking}))
            |> start_async({:probe, id, url}, fn -> Desk.framing(url) end)
        end

      _, socket ->
        socket
    end)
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

  def handle_event("web", _, %{assigns: %{state: :live}} = socket),
    do: {:noreply, assign(socket, webbing: not socket.assigns.webbing, said: nil)}

  def handle_event("add_web", %{"url" => url}, %{assigns: %{state: :live, sock: sock}} = socket) do
    case Desk.add(sock, "web", url: url) do
      {:ok, _} -> {:noreply, assign(socket, webbing: false, web: url, said: nil)}
      {:error, e} -> {:noreply, assign(socket, web: url, said: e)}
    end
  end

  def handle_event("go", %{"panel" => id, "url" => url}, %{assigns: %{state: :live, sock: sock}} = socket) do
    case Desk.go(sock, id, url) do
      :ok -> {:noreply, assign(socket, said: nil)}
      {:error, e} -> {:noreply, assign(socket, said: e)}
    end
  end

  def handle_event("reload", %{"id" => id}, %{assigns: %{state: :live, sock: sock}} = socket) do
    case Enum.find(socket.assigns.panels, &(&1.id == id)) do
      %{kind: "web", reload: on} -> Desk.reload(sock, id, not on)
      _ -> :ok
    end

    {:noreply, socket}
  end

  def handle_event("relay", %{"id" => id}, %{assigns: %{state: :live, sock: sock}} = socket) do
    case Enum.find(socket.assigns.panels, &(&1.id == id)) do
      %{kind: "web", relay: relay} ->
        case Desk.relay(sock, id, not is_map(relay)) do
          :ok -> {:noreply, assign(socket, said: nil)}
          {:error, e} -> {:noreply, assign(socket, said: e)}
        end

      _ ->
        {:noreply, socket}
    end
  end

  # Loaded again (the page's hook does it): the app asked again too.
  def handle_event("probe", %{"id" => id}, %{assigns: %{state: :live}} = socket),
    do: {:noreply, socket |> assign(notes: Map.delete(socket.assigns.notes, id)) |> probe()}

  def handle_event("memo", _, %{assigns: %{state: :live, sock: sock}} = socket) do
    case Desk.memo(sock) do
      {:ok, _} -> {:noreply, assign(socket, said: nil)}
      {:error, e} -> {:noreply, assign(socket, said: e)}
    end
  end

  def handle_event("draw", _, %{assigns: %{state: :live, sock: sock}} = socket) do
    case Desk.draw(sock) do
      {:ok, _} -> {:noreply, assign(socket, said: nil)}
      {:error, e} -> {:noreply, assign(socket, said: e)}
    end
  end

  # A drawing's panel (#265): the shapes it had (none: a new file), and the
  # names of its files for the text the hook copies with the picture.
  def handle_event("sketch_load", %{"id" => id}, %{assigns: %{state: :live, sock: sock}} = socket) do
    case Desk.sketch(sock, id) do
      {:ok, shapes, _, {json, png}} ->
        doc =
          with {:ok, text} <- File.read(shapes),
               {:ok, %{"shapes" => list} = doc} when is_list(list) <- Jason.decode(text),
               do: doc,
               else: (_ -> %{"shapes" => []})

        reply = %{shapes: doc["shapes"], json: json, png: png, height: doc["height"]}

        reply =
          case base_of(shapes, json) do
            {abs, rel, type} ->
              case File.read(abs) do
                {:ok, bytes} ->
                  Map.merge(reply, %{base: "data:#{type};base64," <> Base.encode64(bytes), base_path: rel})

                _ ->
                  reply
              end

            nil ->
              reply
          end

        {:reply, reply, socket}

      {:error, e} ->
        {:reply, %{error: e}, socket}
    end
  end

  # Its shapes, as they change.
  def handle_event(
        "sketch_save",
        %{"id" => id, "doc" => %{"shapes" => list} = doc},
        %{assigns: %{state: :live}} = socket
      )
      when is_list(list) do
    text = Jason.encode!(doc, pretty: true) <> "\n"

    with true <- byte_size(text) <= @sketch_max,
         {:ok, shapes, _, _} <- Desk.sketch(socket.assigns.sock, id),
         :ok <- File.write(shapes, text) do
      {:reply, %{ok: true}, socket}
    else
      false -> {:reply, %{error: "the drawing is too large to keep"}, socket}
      {:error, e} -> {:reply, %{error: "not kept: #{format(e)}"}, socket}
    end
  end

  # Its picture, when it is saved (⌘S) or copied: a PNG only.
  def handle_event("sketch_png", %{"id" => id, "png" => b64}, %{assigns: %{state: :live}} = socket)
      when is_binary(b64) do
    with true <- byte_size(b64) <= @sketch_max,
         {:ok, <<137, 80, 78, 71, 13, 10, 26, 10, _::binary>> = png} <- Base.decode64(b64),
         {:ok, _, picture, {_, rel}} <- Desk.sketch(socket.assigns.sock, id),
         :ok <- File.write(picture, png) do
      {:reply, %{png: rel}, socket}
    else
      {:error, e} -> {:reply, %{error: "the picture is not written: #{format(e)}"}, socket}
      _ -> {:reply, %{error: "the picture is not written: not a PNG, or too large"}, socket}
    end
  end

  # The picture under it: a PNG or a JPEG kept beside the shapes, or none
  # (`data` null: taken away).
  def handle_event("sketch_base", %{"id" => id, "data" => b64}, %{assigns: %{state: :live}} = socket)
      when is_binary(b64) or is_nil(b64) do
    with {:ok, shapes, _, {json, _}} <- Desk.sketch(socket.assigns.sock, id),
         {:ok, bytes, ext} <- base_bytes(b64),
         :ok <- unbase(shapes) do
      if bytes do
        rel = Path.rootname(json) <> ".base" <> ext

        case File.write(Path.rootname(shapes) <> ".base" <> ext, bytes) do
          :ok -> {:reply, %{base: rel}, socket}
          {:error, e} -> {:reply, %{error: "the picture under the drawing is not kept: #{format(e)}"}, socket}
        end
      else
        {:reply, %{base: nil}, socket}
      end
    else
      {:error, e} -> {:reply, %{error: "the picture under the drawing is not kept: #{format(e)}"}, socket}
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
  def handle_info({:desk, panels}, socket) do
    ids = MapSet.new(panels, & &1.id)
    notes = Map.filter(socket.assigns.notes, fn {id, _} -> MapSet.member?(ids, id) end)
    {:noreply, socket |> assign(panels: panels, notes: notes) |> probe()}
  end

  # A save in kiri: the web panels that reload on it load again.
  def handle_info({:kiri, _, {:saved, _}}, socket) do
    socket =
      Enum.reduce(socket.assigns.panels, socket, fn
        %{kind: "web", reload: true, id: id}, socket -> push_event(socket, "reload:" <> id, %{})
        _, socket -> socket
      end)

    {:noreply, socket}
  end

  def handle_info({:desk_focus, id}, socket), do: {:noreply, push_event(socket, "desk-focus", %{id: id})}

  def handle_info({:enter, id}, socket) do
    Term.input(socket.assigns.sock, id, "\r")
    {:noreply, socket}
  end

  def handle_info(_, socket), do: {:noreply, socket}

  @impl true
  def handle_async({:probe, id, url}, result, socket) do
    answer =
      case result do
        {:ok, answer} -> answer
        {:exit, _} -> {:down, "it could not be asked"}
      end

    # An app that keeps out of frames: through the relay (#226), unless
    # the person turned it off.
    with {:refused, _} <- answer, %{relay: nil} <- Enum.find(socket.assigns.panels, &(&1.id == id)) do
      Desk.relay(socket.assigns.sock, id, true)
    end

    case socket.assigns.notes[id] do
      {^url, _} -> {:noreply, assign(socket, notes: Map.put(socket.assigns.notes, id, {url, answer}))}
      _ -> {:noreply, socket}
    end
  end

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
          <button
            id="add-draw"
            class="switch"
            phx-click="draw"
            title="a drawing for the AI: lines, boxes, arrows, text; copied as a picture (Ctrl-V in Claude Code) and its shapes (⌘V)"
          >
            + draw
          </button>
          <button
            id="add-web"
            class={["switch", @webbing && "on"]}
            phx-click="web"
            title="a web app running on this machine (localhost), in a panel"
          >
            + web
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
      <form :if={@state == :live and @webbing} id="web-address" class="pickagent" phx-submit="add_web">
        web app:
        <input
          type="text"
          name="url"
          value={@web}
          placeholder="http://localhost:3000"
          autocomplete="off"
          spellcheck="false"
          size="36"
          phx-mounted={Phoenix.LiveView.JS.focus()}
        />
        <button type="submit" class="switch">open</button>
        <button type="button" class="switch" phx-click="web">cancel</button>
        <span class="idle">localhost or 127.0.0.1 only</span>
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
                data-confirm={if p.kind not in ["editor", "status", "web", "draw"], do: "Close #{p.title}? Its terminal stops."}
              >
                ×
              </button>
            </span>
          </div>
          <div class="panelbody">
            {body(assigns, p)}
          </div>
          <div class="edge" data-resize="x"></div>
          <div class="panelfoot" data-resize="y"><div class="grip" data-resize="xy"></div></div>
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

  # A drawing (#265): the hook (assets/js/draw.js) makes its tools and canvas.
  defp body(assigns, %{kind: "draw"} = p) do
    assigns = assign(assigns, p: p)

    ~H"""
    <div id={"draw-" <> @p.id} class="drawing" phx-hook="Draw" phx-update="ignore" data-id={@p.id}></div>
    """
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

  defp body(assigns, %{kind: "web"} = p) do
    {src, relay} =
      case p.relay do
        %{port: port, key: key} -> {KiriHub.Relay.address(assigns.host, port, key, p.url), port}
        _ -> {p.url, nil}
      end

    assigns = assign(assigns, p: p, src: src, relay: relay, note: web_note(assigns.notes[p.id], relay))

    ~H"""
    <div class="webpanel" id={"web-" <> @p.id} phx-hook="Web" data-id={@p.id}>
      <form class="webbar" phx-submit="go">
        <input type="hidden" name="panel" value={@p.id} />
        <input type="text" name="url" value={@p.url} autocomplete="off" spellcheck="false" />
        <button type="button" class="switch" data-reload phx-click="probe" phx-value-id={@p.id} title="load it again">
          ⟳
        </button>
        <button
          type="button"
          class={["switch", @p.reload && "on"]}
          phx-click="reload"
          phx-value-id={@p.id}
          title="load it again on each save in kiri (off for an app that reloads itself)"
        >
          on save
        </button>
        <button
          type="button"
          class={["switch", @relay && "on"]}
          phx-click="relay"
          phx-value-id={@p.id}
          title={
            if @relay,
              do: "through the hub at port #{@relay} (from another machine, forward that port too: ssh -L #{@relay}:127.0.0.1:#{@relay})",
              else: "through the hub: for an app that keeps out of frames, or a browser on another machine"
          }
        >
          {if @relay, do: "relay :#{@relay}", else: "relay"}
        </button>
        <a class="switch" href={@src} target="_blank" rel="noopener noreferrer" title="open it in a tab of its own">↗</a>
      </form>
      <div :if={@note} class="webnote">{@note}</div>
      <iframe
        id={"frame-#{@p.id}-#{:erlang.phash2({@p.url, @relay})}"}
        src={@src}
        title={@p.title}
        sandbox="allow-scripts allow-forms allow-same-origin allow-popups allow-modals allow-downloads"
        referrerpolicy="no-referrer"
      >
      </iframe>
    </div>
    """
  end

  defp body(assigns, p), do: term(assigns, p)

  # What a web panel says of its app's answer (`Desk.framing/1`).
  # (Through the relay, an app's keeping out of frames is taken away.)
  defp web_note({_, {:refused, why}}, nil),
    do: "This app keeps out of frames (#{why}): show it through the hub (relay), or in a tab of its own (↗)."

  defp web_note({_, {:down, why}}, _), do: "No app here: #{why}. ⟳ when it runs."
  defp web_note(_, _), do: nil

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
