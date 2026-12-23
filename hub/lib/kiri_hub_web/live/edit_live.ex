defmodule KiriHubWeb.EditLive do
  @moduledoc """
  The editor in the browser (#146, #159), for people who do not use Vim:
  `/edit?path=…` edits one file of the kiri the page names (`?s=`, #153,
  `KiriHubWeb.Pick`; else the one the hub puts first), `/edit` lists the
  files to pick from (the buffers open in kiri, then the files git knows,
  committed or not, but not those it ignores): a folder at a time (its
  folders, then its files; at the top, the buffers open in kiri and the git
  worktrees under kiri's directory, as Claude Code's `.claude/worktrees/`,
  each listed by its own git when first opened), or, once something is
  typed, every file whose path has it. A document or an HTML page has a
  `preview`, in a new tab of the browser: the documents' page, or the page
  by itself (`KiriHubWeb.RawController`).

  The page's hook (assets/js/editor.js, CodeMirror 6) keeps in step with
  the file's `KiriHub.Doc` through this LiveView: it asks for the text
  (`doc`), sends what was typed (`push`), and asks for kiri's `save`,
  `undo` and `redo`; the doc's updates come to it as the event `updates`.
  Writing goes through the person's own connection to kiri
  (`KiriHub.Kiri.Resident`), and only with a key that may write (#161,
  `KiriHub.Invites`): the person at this machine's (named as the page
  says: `name` in the connect params, else "browser"), or a key given
  with `write` (named by the key). Whether a page may write is never
  told by the peer's address: a page through `ssh -L` comes from
  127.0.0.1 too. A key taken back stops writing at the next push.
  The links carry the page's own key, never this machine's.

  At the top, kiri's fog switches (`KiriHub.Kiri.Resident.switches/0`:
  the deep fog, `:Fog`, `:FogOfWar`), turned by a click as `:Toggles`
  turns them, so for everyone (`:Fog` and `:FogOfWar` change what kiri's
  screen shows), by a page that may write. Clearing the deep fog while a
  Claude Code session is at work takes a second click, as the bridge's
  `clear` asks for `force`. The fog drawn in the editor itself is the
  hook's, and the page's only.

  A memo of the desk (#199, `KiriHub.Desk.memo?/1`: a file under
  `.kiri/memo/`) is saved after each push, as a notepad is: nothing of it
  is left unsaved in kiri.
  """

  use KiriHubWeb, :live_view

  alias KiriHub.Doc
  alias KiriHub.Kiri.{Finder, Resident, Session}
  alias KiriHubWeb.Pick

  @list_max 5_000
  @shown_max 500

  # In a panel of the desk (#192, `live_render`): the desk gives the file,
  # the key, the kiri and the person's name; the panel's ids are its own
  # (several editors on one page), and a file picked opens in the panel.
  @impl true
  def mount(:not_mounted_at_router, %{"embed" => id} = session, socket) do
    params = %{"path" => session["path"], "line" => session["line"], "t" => session["token"], "s" => session["pick"]}
    mount(params, session, assign(socket, embed: id, dom: "panel-#{id}-", given_name: session["name"]))
  end

  def mount(params, _session, socket) do
    {pick, sock} = Pick.session(params)

    socket =
      assign(socket,
        embed: socket.assigns[:embed],
        dom: socket.assigns[:dom] || "",
        given_name: socket.assigns[:given_name],
        editor: true,
        pick: pick,
        state: :connecting,
        sock: nil,
        cwd: "",
        path: params["path"],
        # The line to open at (from 1, #160: a line of a diff in the window).
        line: line(params["line"]),
        abs: nil,
        # Who is in kiri now, those of them at this file (#160), and this
        # page's own name there when it writes.
        agents: [],
        here: [],
        me: nil,
        files: [],
        # The buffers open in kiri, the git worktrees under kiri's directory
        # and those listed already, and the folder listed ("": kiri's own).
        opened: [],
        worktrees: [],
        loaded: [],
        # The files git ignores, when asked for (a click: every one, however
        # many), and the directories ("", worktrees) they were read in.
        ignored: false,
        ign: MapSet.new(),
        ign_read: [],
        dir: "",
        preview: nil,
        # An image or a PDF: its preview, no editor.
        still: false,
        filter: "",
        shown: [],
        more: 0,
        modified: false,
        # A memo of the desk (#199): saved after each push.
        memo: false,
        fog: false,
        resident: nil,
        writable: false,
        ready: false,
        why: nil,
        # The page's own key (the URL's, which the router checked).
        token: params["t"],
        invite: nil,
        session: nil,
        switches: Map.new(Resident.switches(), &{&1, false}),
        confirm: nil,
        said: nil
      )
      |> KiriHubWeb.Title.put("files", sock, params["path"])

    if connected?(socket) do
      t = if socket.assigns.embed, do: params["t"], else: get_connect_params(socket)["t"]

      case KiriHub.Invites.find(t) do
        nil -> {:ok, assign(socket, state: :refused)}
        who -> {:ok, socket |> assign(token: t, invite: who) |> open(sock)}
      end
    else
      {:ok, socket}
    end
  end

  # The key may write now (it may have been taken back since the page opened).
  defp may_write?(socket) do
    match?(%{write: true}, socket.assigns.invite && KiriHub.Invites.find(socket.assigns.token))
  end

  defp line(text) when is_binary(text) do
    case Integer.parse(text) do
      {n, ""} when n >= 1 -> n
      _ -> nil
    end
  end

  defp line(_), do: nil

  defp open(socket, nil), do: assign(socket, state: :none)

  defp open(socket, sock) do
    case Registry.lookup(KiriHub.Kiri.Registry, sock) do
      [{session, _}] ->
        Phoenix.PubSub.subscribe(KiriHub.PubSub, Session.topic(sock))
        snap = Session.snapshot(session)
        cwd = snap.state["cwd"] || ""

        socket =
          assign(socket,
            sock: sock,
            session: session,
            cwd: cwd,
            fog: snap.fog["deepfog"] || false,
            agents: snap.agents || [],
            state: :live
          )

        socket =
          case Session.call(session, "toggles") do
            {:ok, %{"toggles" => list}} -> switches(socket, list)
            _ -> socket
          end

        case socket.assigns.path do
          nil -> socket |> files(snap.state, cwd) |> listed()
          path -> edit(socket, path)
        end

      [] ->
        assign(socket, state: :none)
    end
  end

  # One file: its doc, and the person's connection when they may write.
  # An image or a PDF is not text to edit: only its preview.
  defp edit(socket, path) do
    cwd = socket.assigns.cwd
    abs = Path.expand(path, cwd)

    cond do
      not inside?(abs, cwd) ->
        assign(socket, state: :outside)

      kind(path) in [:image, :pdf] ->
        assign(socket, still: true, preview: preview(socket, path, abs))

      true ->
        text(socket, path, abs)
    end
  end

  defp text(socket, path, abs) do
    sock = socket.assigns.sock
    Phoenix.PubSub.subscribe(KiriHub.PubSub, Doc.topic(sock, abs))
    me = if may_write?(socket), do: name(socket)
    resident = if me, do: resident(sock, me)

    socket
    |> assign(abs: abs, writable: resident != nil, resident: resident, me: resident && me)
    |> assign(memo: KiriHub.Desk.memo?(Path.relative_to(abs, socket.assigns.cwd)))
    |> assign(preview: preview(socket, path, abs))
    |> here()
  end

  defp inside?(abs, cwd), do: abs == cwd or String.starts_with?(abs, String.trim_trailing(cwd, "/") <> "/")

  # The person at this machine names themself on the page; anyone else is
  # the name of their key.
  defp name(%{assigns: %{invite: %{name: "local"}}} = socket) do
    name = if socket.assigns.embed, do: socket.assigns.given_name, else: get_connect_params(socket)["name"]
    name = if is_binary(name), do: name |> String.trim() |> String.slice(0, 40), else: ""
    if name == "", do: "browser", else: name
  end

  defp name(socket), do: socket.assigns.invite.name

  defp resident(sock, name) do
    case Resident.start(sock, name) do
      {:ok, pid} -> pid
      _ -> nil
    end
  end

  defp switches(socket, list) when is_list(list) do
    on = for %{"name" => n, "on" => v} <- list, n in Resident.switches(), into: %{}, do: {n, v}
    assign(socket, switches: Map.merge(socket.assigns.switches, on))
  end

  defp switches(socket, _), do: socket

  # The Claude Code sessions at work now (their hooks say so, #104).
  defp busy(socket) do
    for a <- Session.snapshot(socket.assigns.session).agents,
        a["state"] == "working",
        do: a["name"] || a["agent"] || "an agent"
  end

  # Where the file is seen as it shows, in a new tab: a document in the
  # documents' page (the buffer's text), an HTML page, an image or a PDF by
  # itself (the disk's).
  defp preview(socket, path, abs) do
    %{token: t, pick: pick, cwd: cwd} = socket.assigns

    case kind(path) do
      :doc -> Pick.url("/doc", t, pick, path: path)
      nil -> nil
      _ -> KiriHubWeb.RawController.url(t, cwd, abs)
    end
  end

  @images ~w(.png .jpg .jpeg .gif .webp .svg .avif .bmp .ico)

  defp kind(path) do
    ext = String.downcase(Path.extname(path))

    cond do
      KiriHub.Docs.doc?(path) -> :doc
      ext in ~w(.html .htm) -> :html
      ext in @images -> :image
      ext == ".pdf" -> :pdf
      true -> nil
    end
  end

  defp files(socket, st, cwd) do
    open = Enum.uniq(for %{"path" => p} <- st["buffers"] || [], is_binary(p), do: shown(p, cwd))
    assign(socket, opened: open, files: Enum.uniq(open ++ git_files(cwd, "")), worktrees: worktrees(cwd))
  end

  # The files git knows in `dir` (kiri's directory, or a worktree in it),
  # committed or not, not those it ignores, as paths from kiri's directory
  # (`pre` before them); or those it ignores, all of them. (A repository
  # inside, not git's here: `x/`.)
  defp git_files(dir, pre, ignored \\ false) do
    {args, max} =
      if ignored,
        do: {["ls-files", "--others", "--ignored", "--exclude-standard"], :infinity},
        else: {["ls-files", "--cached", "--others", "--exclude-standard"], @list_max}

    case System.cmd("git", args, cd: dir, stderr_to_stdout: true) do
      {out, 0} ->
        lines = String.split(out, "\n", trim: true)

        for f <- if(max == :infinity, do: lines, else: Enum.take(lines, max)),
            not String.ends_with?(f, "/"),
            do: pre <> f

      _ ->
        []
    end
  end

  # The git worktrees under kiri's directory, from it: `%{path, branch}`.
  defp worktrees(cwd) do
    real = Finder.real(cwd)

    case System.cmd("git", ["worktree", "list", "--porcelain"], cd: cwd, stderr_to_stdout: true) do
      {out, 0} ->
        for block <- String.split(out, "\n\n", trim: true),
            ["worktree " <> path | rest] <- [String.split(block, "\n")],
            rel = Path.relative_to(Finder.real(path), real),
            Path.type(rel) == :relative and rel != "." do
          branch = Enum.find_value(rest, "detached", &(match?("branch " <> _, &1) && branch(&1)))
          %{path: rel, branch: branch}
        end

      _ ->
        []
    end
  end

  defp branch("branch " <> ref), do: String.replace_prefix(ref, "refs/heads/", "")

  defp shown(path, cwd) do
    rel = Path.relative_to(Path.expand(path, cwd), cwd)
    if Path.type(rel) == :absolute, do: path, else: rel
  end

  @impl true
  def handle_event("doc", _, %{assigns: %{abs: abs}} = socket) when is_binary(abs) do
    case Doc.join(socket.assigns.sock, abs) do
      {:ok, d} ->
        socket = assign(socket, ready: true, modified: d.modified)
        reply = %{text: d.text, version: d.version, writable: socket.assigns.writable, fog_lines: d.fog_lines}
        {:reply, reply, socket}

      {:error, reason} ->
        {:reply, %{error: message(reason)}, socket}
    end
  end

  def handle_event("push", %{"version" => v, "updates" => ups, "changes" => changes}, socket)
      when is_integer(v) do
    %{sock: sock, abs: abs, resident: resident} = socket.assigns
    operated(socket)

    reply =
      if resident && may_write?(socket) do
        case Doc.push(sock, abs, v, ups, changes, resident) do
          :ok -> saved(socket)
          {:error, :stale} -> %{ok: false, stale: true}
          {:error, e} -> %{ok: false, error: message(e)}
        end
      else
        %{ok: false, error: "read only"}
      end

    {:reply, reply, socket}
  end

  def handle_event(what, _, %{assigns: %{resident: r, abs: abs}} = socket)
      when what in ["save", "undo", "redo"] and r != nil do
    operated(socket)

    result =
      case may_write?(socket) && what do
        false -> {:error, "read only: the key may no longer write"}
        "save" -> Resident.save(r, abs)
        "undo" -> Resident.undo(r, abs)
        "redo" -> Resident.redo(r, abs)
      end

    case result do
      {:ok, %{"moved" => false}} -> {:reply, %{error: "nothing to #{what}"}, socket}
      {:ok, _} -> {:reply, %{}, socket}
      {:error, e} -> {:reply, %{error: message(e)}, socket}
    end
  end

  def handle_event(what, _, socket) when what in ["push", "save", "undo", "redo", "doc"],
    do: {:reply, %{error: "read only"}, socket}

  # One of kiri's fog switches, by a click: turned over, for everyone.
  def handle_event("switch", %{"name" => name}, %{assigns: %{resident: r}} = socket) when r != nil do
    cond do
      name not in Resident.switches() ->
        {:noreply, socket}

      not may_write?(socket) ->
        {:noreply, assign(socket, said: "read only: the key may no longer write")}

      true ->
        switch(socket, name, not socket.assigns.switches[name])
    end
  end

  def handle_event("switch", _, socket), do: {:noreply, assign(socket, said: "read only")}

  def handle_event("filter", %{"q" => q}, socket), do: {:noreply, socket |> assign(filter: q) |> listed()}

  # A folder picked (a folder of the list, or one of the path above it).
  def handle_event("dir", %{"dir" => dir}, socket) when is_binary(dir) do
    dir = String.trim(dir, "/")
    {:noreply, socket |> assign(dir: dir, filter: "") |> load(dir) |> listed()}
  end

  # The files git ignores too, or no longer.
  def handle_event("ignored", _, socket) do
    on = not socket.assigns.ignored
    socket = assign(socket, ignored: on)
    socket = if on, do: Enum.reduce(["" | socket.assigns.loaded], socket, &read_ignored(&2, &1)), else: socket
    {:noreply, listed(socket)}
  end

  # A file picked in a desk's panel: the desk opens it there (a new editor
  # in the panel, and this one goes).
  def handle_event("open", %{"path" => path}, %{assigns: %{embed: id, sock: sock}} = socket)
      when is_binary(id) and is_binary(path) do
    KiriHub.Desk.open(sock, id, path)
    {:noreply, socket}
  end

  @impl true
  def handle_info({:doc, _, {:updates, from, ups}}, %{assigns: %{ready: true}} = socket),
    do: {:noreply, push_event(socket, "updates" <> events(socket), %{from: from, updates: ups})}

  def handle_info({:doc, _, {:meta, %{modified: m}}}, socket), do: {:noreply, assign(socket, modified: m)}

  def handle_info({:doc, _, {:fog_lines, lines}}, %{assigns: %{ready: true}} = socket),
    do: {:noreply, push_event(socket, "fogmarks" <> events(socket), %{lines: lines})}

  def handle_info({:doc, _, :gone}, socket),
    do: {:noreply, socket |> assign(state: :gone) |> push_event("gone" <> events(socket), %{why: status(:gone)})}

  def handle_info({:doc, _, _}, socket), do: {:noreply, socket}
  def handle_info({:kiri, _, {:fog, fog}}, socket), do: {:noreply, assign(socket, fog: fog["deepfog"] || false)}
  def handle_info({:kiri, _, {:toggled, params}}, socket), do: {:noreply, switches(socket, params["toggles"])}
  def handle_info({:kiri, _, {:agents, agents}}, socket), do: {:noreply, socket |> assign(agents: agents) |> here()}

  def handle_info({:kiri, _, :gone}, socket),
    do: {:noreply, socket |> assign(state: :gone) |> push_event("gone" <> events(socket), %{why: status(:gone)})}

  def handle_info({:kiri, _, _}, socket), do: {:noreply, socket}

  # Clearing the deep fog while someone is at work takes a second click.
  defp switch(socket, name, on) do
    busy = if name == "deepfog" and not on and socket.assigns.confirm != name, do: busy(socket), else: []

    if busy != [] do
      {:noreply, assign(socket, confirm: name, said: "#{Enum.join(busy, ", ")} at work: click again to clear")}
    else
      socket = assign(socket, confirm: nil, said: nil)

      case Resident.toggle(socket.assigns.resident, name, on) do
        {:ok, %{"on" => v}} -> {:noreply, assign(socket, switches: Map.put(socket.assigns.switches, name, v))}
        {:error, e} -> {:noreply, assign(socket, said: message(e))}
      end
    end
  end

  # What is pushed to the hook, named for the desk's panel when in one: a
  # page's pushed events go to every hook of the page (#192).
  # A push taken. A memo is written at once (#199); its failure is the
  # page's to say, though the push is in.
  defp saved(%{assigns: %{memo: true, resident: r, abs: abs}}) do
    case Resident.save(r, abs) do
      {:ok, _} -> %{ok: true}
      {:error, e} -> %{ok: true, error: "not saved: " <> message(e)}
    end
  end

  defp saved(_), do: %{ok: true}

  defp events(%{assigns: %{embed: id}}) when is_binary(id), do: ":" <> id
  defp events(_), do: ""

  defp message(%{"message" => m}), do: m
  defp message(m) when is_binary(m), do: m
  defp message(m), do: inspect(m)

  @impl true
  def render(%{embed: id} = assigns) when is_binary(id) do
    ~H"""
    <div class="embedded">
      <div class="ebar">
        <a :if={@preview} href={@preview} target="_blank" rel="noopener" class="preview" title={preview_title(@path)}>
          preview
        </a>
        <span :if={@modified} class="waiting">modified</span>
        <span :if={@state == :live and @path != nil and not @writable and not @still} class="idle">read only</span>
        <span :if={@fog} class="on">deep fog</span>
        <span :if={@here != []}>
          here: <span :for={a <- @here}>{a.name}<span :if={a.state} class="idle"> {a.state}</span> </span>
        </span>
        <span :if={@state != :live}>{status(@state)}</span>
      </div>
      <div
        :if={@abs}
        id={@dom <> "editor"}
        class="eeditor"
        phx-hook="Editor"
        phx-update="ignore"
        data-path={@path}
        data-line={@line}
        data-embed="1"
        data-events={":" <> @embed}
      >
      </div>
      <.still :if={@still} path={@path} preview={@preview} />
      <div :if={@state == :live and @path == nil} class="efiles">
        <form id={@dom <> "filter"} phx-change="filter" phx-submit="filter">
          <input name="q" value={@filter} placeholder="a file to edit" autocomplete="off" phx-debounce="100" />
          <.ignored on={@ignored} ign={@ign} />
        </form>
        <div :if={String.trim(@filter) == ""} class="crumbs">
          <span :for={{label, d} <- crumbs(@dir, @cwd)}><a href="#" phx-click="dir" phx-value-dir={d}>{label}</a> / </span>
        </div>
        <ul>
          <li :for={e <- @shown} class={[Atom.to_string(e.kind), e.ign && "ignored"]}>
            <a :if={e.kind in [:dir, :worktree]} href="#" phx-click="dir" phx-value-dir={e.path}>{e.label}</a>
            <a :if={e.kind not in [:dir, :worktree]} href="#" phx-click="open" phx-value-path={e.path}>{e.label}</a>
          </li>
          <li :if={@more > 0} class="idle">{more(@more)}</li>
        </ul>
      </div>
    </div>
    """
  end

  def render(assigns) do
    ~H"""
    <header>
      <.nav token={@token} pick={@pick} here={if @path, do: nil, else: :files} />
      <span :if={@path}>
        · <b id="editpath">{@path}</b>
        <span :if={@modified} id="modified" class="waiting">modified</span>
        <span :if={@state == :live and not @writable and not @still} class="idle">read only</span>
        <a
          :if={@preview}
          id="preview"
          href={@preview}
          target="_blank"
          rel="noopener"
          class="preview"
          title={preview_title(@path)}
        >
          preview
        </a>
      </span>
      <span :if={@fog} id="fogbadge" class="on">deep fog: your edits go into it</span>
      <span :if={@here != []} id="here">
        · here:
        <span :for={a <- @here}>
          {a.name}<span :if={a.state} class={if a.state == "working", do: "idle", else: "waiting"}> {a.state}</span>
        </span>
      </span>
      <div :if={@state == :live and @path != nil} id="switches">
        kiri:
        <button
          :for={{name, label} <- [{"deepfog", "deep fog"}, {"fog", "fog"}, {"fog-of-war", "fog of war"}]}
          id={"switch-" <> name}
          class={["switch", @switches[name] && "on", @confirm == name && "ask"]}
          phx-click="switch"
          phx-value-name={name}
          disabled={not @writable}
          title={switch_title(name)}
        >
          {label}
        </button>
        <span :if={@said} id="said" class="waiting">{@said}</span>
      </div>
      <span :if={local?(@invite)} class="name">
        name <input id="name" phx-update="ignore" size="12" placeholder="browser" />
      </span>
      <span :if={not local?(@invite)} class="name">{@invite.name}</span>
      <div id="status">{status(@state)}</div>
    </header>
    <div :if={@abs} id="editor" phx-hook="Editor" phx-update="ignore" data-path={@path} data-line={@line}></div>
    <.still :if={@still} path={@path} preview={@preview} />
    <div :if={@state == :live and @path == nil} id="files">
      <form id="filter" phx-change="filter" phx-submit="filter">
        <input name="q" value={@filter} placeholder="filter" autocomplete="off" phx-debounce="100" />
        <.ignored on={@ignored} ign={@ign} />
      </form>
      <div :if={String.trim(@filter) == ""} id="crumbs" class="crumbs">
        <span :for={{label, d} <- crumbs(@dir, @cwd)}><a href="#" phx-click="dir" phx-value-dir={d}>{label}</a> / </span>
      </div>
      <ul>
        <li :for={e <- @shown} class={[Atom.to_string(e.kind), e.ign && "ignored"]}>
          <a :if={e.kind in [:dir, :worktree]} href="#" phx-click="dir" phx-value-dir={e.path}>{e.label}</a>
          <a :if={e.kind not in [:dir, :worktree]} href={Pick.url("/edit", @token, @pick, path: e.path)}>{e.label}</a>
        </li>
        <li :if={@more > 0} id="more" class="idle">{more(@more)}</li>
      </ul>
    </div>
    """
  end

  attr :path, :string, required: true
  attr :preview, :string, required: true

  # An image or a PDF: not edited here, seen in a new tab.
  defp still(assigns) do
    ~H"""
    <div class="still">
      <a href={@preview} target="_blank" rel="noopener" class="preview">open {Path.basename(@path)} in a new tab</a>
      <span class="idle">an image or a PDF is seen there, not edited here</span>
    </div>
    """
  end

  attr :on, :boolean, required: true
  attr :ign, :any, required: true

  defp ignored(assigns) do
    ~H"""
    <button
      type="button"
      class={["switch", "ignored", @on && "on"]}
      phx-click="ignored"
      title="the files git ignores too (.gitignore), all of them: slower with many"
    >
      ignored too<span :if={@on}> ({MapSet.size(@ign)})</span>
    </button>
    """
  end

  # The agents and people whose last file is this one (#160): not viewers
  # nor lookouts, and not this page's own connection.
  defp here(%{assigns: %{abs: abs, agents: agents, cwd: cwd, me: me}} = socket) when is_binary(abs) do
    here =
      for a <- agents,
          a["role"] in ["agent", "resident"],
          not (a["role"] == "resident" and a["name"] == me),
          is_binary(a["file"]) and same_file?(Path.expand(a["file"], cwd), abs) do
        %{name: a["name"] || a["agent"] || "##{a["connection"]}", state: shown_state(a["state"])}
      end

    assign(socket, here: here)
  end

  defp here(socket), do: socket

  # The same path, or the same file by another (macOS's /var is /private/var).
  defp same_file?(a, a), do: true

  defp same_file?(a, b) do
    with {:ok, %File.Stat{major_device: d, inode: i}} <- File.stat(a),
         {:ok, %File.Stat{major_device: ^d, inode: ^i}} <- File.stat(b) do
      true
    else
      _ -> false
    end
  end

  defp shown_state("working"), do: "at work"
  defp shown_state("permission"), do: "allow?"
  defp shown_state("reply"), do: "your turn"
  defp shown_state(_), do: nil

  # The person at this machine (before the page connects, the URL's key).
  defp local?(nil), do: true
  defp local?(invite), do: invite.name == "local"

  # The person at this machine typed here: the task manager follows them
  # to this kiri's project and counts no idle time (#255).
  defp operated(socket) do
    if match?(%{name: "local"}, socket.assigns[:invite]), do: KiriHub.Tasks.operated(socket.assigns.sock)
  end

  defp switch_title("deepfog"), do: "kiri's deep fog: every change goes into one diff, shown when it clears"
  defp switch_title("fog"), do: "kiri's :Fog: fog on kiri's screen, around its cursor"
  defp switch_title("fog-of-war"), do: "kiri's :FogOfWar: fog on kiri's screen over the lines not seen there"

  # The files to pick from as listed: the folder's, or with a filter every
  # file it takes; the first @shown_max, and how many more there are (said,
  # not dropped unsaid: a project of 920 files once lost its last ones, the
  # long paths deep in `workflows/`, which looked like a limit on a path's
  # length). An entry is `%{kind: :open | :worktree | :dir | :file, label,
  # path, ign}`, `ign` when git ignores it (a folder: all in it).
  defp listed(%{assigns: %{files: files, filter: q}} = socket) do
    q = q |> String.trim() |> String.downcase()
    ign = if socket.assigns.ignored, do: socket.assigns.ign, else: MapSet.new()

    taken =
      if q == "" do
        folder(socket.assigns, ign)
      else
        for f <- files ++ Enum.sort(ign),
            String.contains?(String.downcase(f), q),
            do: %{kind: :file, label: f, path: f, ign: MapSet.member?(ign, f)}
      end

    {shown, rest} = Enum.split(taken, @shown_max)
    assign(socket, shown: shown, more: length(rest))
  end

  # A folder: at kiri's own, the buffers open in kiri and the worktrees
  # first; then its folders and its files, by name. (A buffer outside
  # kiri's directory has an absolute path: it is at the top only.) A
  # worktree's folder is there before its files are listed.
  defp folder(%{files: files, opened: opened, worktrees: wts, dir: dir}, ign) do
    pre = if dir == "", do: "", else: dir <> "/"
    top = dir == ""
    opened = if top, do: opened, else: []
    {dirs, here} = inside(files ++ Enum.map(wts, &(&1.path <> "/")), pre)
    {ign_dirs, ign_here} = inside(ign, pre)

    for(f <- opened, do: %{kind: :open, label: f, path: f, ign: false}) ++
      for(
        w <- if(top, do: wts, else: []),
        do: %{kind: :worktree, label: "#{w.path} (#{w.branch})", path: w.path, ign: false}
      ) ++
      for(
        d <- Enum.sort(Enum.uniq(dirs ++ ign_dirs)),
        do: %{kind: :dir, label: d <> "/", path: pre <> d, ign: d not in dirs}
      ) ++
      for(f <- Enum.sort(here), f not in opened, do: %{kind: :file, label: f, path: pre <> f, ign: false}) ++
      for(f <- Enum.sort(ign_here), do: %{kind: :file, label: f, path: pre <> f, ign: true})
  end

  # The folders and the files right under `pre`, by name.
  defp inside(paths, pre) do
    under =
      for f <- paths, Path.type(f) == :relative, String.starts_with?(f, pre), do: String.replace_prefix(f, pre, "")

    {deeper, here} = Enum.split_with(under, &String.contains?(&1, "/"))
    {deeper |> Enum.map(&hd(String.split(&1, "/", parts: 2))) |> Enum.uniq(), here}
  end

  # The files git ignores in kiri's directory ("") or in a worktree, once.
  defp read_ignored(%{assigns: a} = socket, root) do
    if root in a.ign_read do
      socket
    else
      {dir, pre} = if root == "", do: {a.cwd, ""}, else: {Path.join(a.cwd, root), root <> "/"}
      assign(socket, ign_read: [root | a.ign_read], ign: MapSet.union(a.ign, MapSet.new(git_files(dir, pre, true))))
    end
  end

  # A worktree's files, the first time a folder in it is listed.
  defp load(%{assigns: a} = socket, dir) do
    case Enum.find(a.worktrees, &(dir == &1.path or String.starts_with?(dir, &1.path <> "/"))) do
      %{path: wt} when is_binary(wt) ->
        cond do
          wt in a.loaded ->
            socket

          true ->
            socket =
              assign(socket,
                loaded: [wt | a.loaded],
                files: Enum.uniq(a.files ++ git_files(Path.join(a.cwd, wt), wt <> "/"))
              )

            if a.ignored, do: read_ignored(socket, wt), else: socket
        end

      nil ->
        socket
    end
  end

  defp preview_title(path) do
    if KiriHub.Docs.doc?(path),
      do: "the documents' page, in a new tab (the text as in kiri, saved or not)",
      else: "the page by itself, in a new tab, its scripts run (the file as saved on the disk)"
  end

  # The path to the folder, each part a folder to go back to.
  defp crumbs(dir, cwd) do
    top = {Path.basename(cwd), ""}
    parts = if dir == "", do: [], else: String.split(dir, "/")

    [top | for(n <- 1..length(parts)//1, do: {Enum.at(parts, n - 1), Enum.join(Enum.take(parts, n), "/")})]
  end

  defp more(n), do: "#{n} more: type to narrow the list"

  defp status(:connecting), do: "connecting…"

  defp status(:refused),
    do: "the URL needs the token the hub printed when it started, or a key it gave you (one taken back no longer opens)"

  defp status(:none), do: "no kiri session (kiri --listen, or :Listen in kiri)"
  defp status(:outside), do: "only the files under kiri's directory can be edited here"
  defp status(:gone), do: "the kiri session has ended: reload the page"
  defp status(:live), do: ""
end
