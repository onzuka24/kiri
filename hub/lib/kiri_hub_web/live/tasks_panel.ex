defmodule KiriHubWeb.TasksPanel do
  @moduledoc """
  The task manager's panel on `/all` (#252, `KiriHub.Tasks`), for the
  person at this machine. As my-task-manager's overlay, it shows the next
  move only: the current step, "step N of M" and its interruption note,
  and the whole list only when asked. No keyboard shortcuts (#251): every
  operation is a button.

  Surfaces: `:next` (the current step), `:list` (every task's title, the
  steps of one task at a time; a step chosen there becomes the current
  one), `:create` and `:edit` (a task's words only), `:idea` (one line put
  down, #253: it touches nothing else; the ideas show only at the end of
  the list, and one chosen there opens `:create` with its words, to become
  a task), `:wait` (#254: the minutes and what is waited for). While
  resting, `:next` says only that the position is kept. An intervention
  (#254) shows above every surface until it is answered. Which surface is open
  is the page's own, forgotten when it closes; the state is the task
  manager's, the same on every page (`AllLive` hands it in again at each
  change, `{:tasks, view}`).
  """

  use KiriHubWeb, :live_component

  alias KiriHub.Tasks
  alias KiriHub.Tasks.State

  # my-task-manager's switching tips: room in the head, not on the desk.
  @tips [
    "Write down where you stopped: don't carry it in your head",
    "Decide the first move for when you come back: restarting is less of a worry",
    "Write down what bothers you too, and let it go for now",
    "Leave the files, screens and URLs to open when you come back: less to remember",
    "Close the tabs and windows you are done with: less in sight, easier to move on",
    "Take a breath and settle before you move on"
  ]

  # my-task-manager's resting tips (against tension headaches).
  @rest_tips [
    "Look far away (6 m or more, out of a window) for about 20 seconds",
    "Drink a glass of water",
    "Leave your phone: looking down strains the neck, a near screen the eyes",
    "Shrug your shoulders, hold them for 5 seconds, and drop them (3 times)",
    "Tilt your head slowly to the left and to the right, stretching",
    "Unclench your teeth and breathe out slowly",
    "Stand up and walk a little"
  ]

  @impl true
  def mount(socket) do
    today = KiriHub.Tasks.WorkLog.local().day.(System.os_time(:millisecond))
    socket = assign(socket, surface: :next, open: nil, editing: nil, promoting: nil, back_to: :next, said: nil)
    {:ok, assign(socket, from: Date.to_iso8601(Date.beginning_of_month(today)), to: Date.to_iso8601(today))}
  end

  @impl true
  def update(assigns, socket), do: {:ok, socket |> assign_new(:kiri, fn -> [] end) |> assign(assigns) |> derive()}

  defp derive(socket) do
    st = socket.assigns.view.state
    editing = socket.assigns.editing
    task = editing && Enum.find(st.tasks, &(&1.id == editing))
    socket = assign(socket, cur: State.current(st), task: task, here: st.here, tips: @tips, rest_tips: @rest_tips)
    assign(socket, projects: projects(st), tags_used: State.tags_used(st))
  end

  # The projects a task may belong to (#256): the tasks', the kiri the hub
  # follows and the hub's recent ones, as kiri tells its directory (links
  # followed: `/private/var/…`, not `/var/…`).
  defp projects(st) do
    kiri = for %{cwd: c} <- KiriHub.Kiri.Watcher.sessions(KiriHubWeb.Pick.watcher()), is_binary(c), do: c
    others = for d <- kiri ++ KiriHub.Projects.recent(), p = State.project(d), p != nil, do: KiriHub.Kiri.Finder.real(p)

    (Enum.map(st.tasks, & &1.project) ++ others)
    |> Enum.map(&State.project/1)
    |> Enum.reject(&is_nil/1)
    |> Enum.uniq()
    |> Enum.sort_by(&{Path.basename(&1), &1})
  catch
    :exit, _ -> []
  end

  # After a change, the task manager's state now (its message to the page comes after).
  defp refresh(socket), do: socket |> assign(view: Tasks.view()) |> derive()

  defp to(socket, surface, said), do: socket |> assign(surface: surface, said: said) |> refresh()

  @impl true
  def handle_event("step", %{"do" => "switch"} = p, socket) do
    case Tasks.switch(p["note"], p["shown"]) do
      {:ok, :moved} -> {:noreply, to(socket, :next, "Switched: here is the next step.")}
      {:ok, :last} -> {:noreply, to(socket, :next, "That is the last step of the task: the position stays.")}
      {:error, m} -> {:noreply, assign(socket, said: m)}
    end
  end

  def handle_event("step", %{"do" => "done"} = p, socket) do
    case Tasks.complete(p["note"], p["shown"]) do
      :ok ->
        open = socket.assigns.cur && socket.assigns.cur.task.id
        {:noreply, socket |> assign(open: open) |> to(:list, "Done. Choose where to go next.")}

      {:error, m} ->
        {:noreply, assign(socket, said: m)}
    end
  end

  def handle_event("step", %{"do" => "back"} = p, socket) do
    case Tasks.back(p["note"], p["shown"]) do
      :ok -> {:noreply, to(socket, :next, "Back to the main work.")}
      {:error, m} -> {:noreply, assign(socket, said: m)}
    end
  end

  def handle_event("step", _, socket), do: {:noreply, socket}

  def handle_event("rest", _, socket) do
    case Tasks.rest() do
      :ok -> {:noreply, to(socket, :next, nil)}
      {:error, m} -> {:noreply, assign(socket, said: m)}
    end
  end

  def handle_event("wake", _, socket) do
    case Tasks.wake() do
      :ok -> {:noreply, to(socket, :next, "The rest is over: continuous work counts from now.")}
      {:error, m} -> {:noreply, assign(socket, said: m)}
    end
  end

  def handle_event("wait", _, socket), do: {:noreply, assign(socket, surface: :wait, said: nil)}

  def handle_event("startwait", p, socket) do
    case Tasks.wait(p["minutes"], p["label"]) do
      :ok -> {:noreply, to(socket, :next, nil)}
      {:error, m} -> {:noreply, assign(socket, said: m)}
    end
  end

  def handle_event("answer", %{"choice" => choice}, socket) when choice in ["yes", "no"] do
    case Tasks.answer(String.to_existing_atom(choice)) do
      :ok -> {:noreply, to(socket, :next, nil)}
      {:error, m} -> {:noreply, assign(socket, said: m)}
    end
  end

  def handle_event("list", _, socket) do
    open = socket.assigns.here && socket.assigns.here.task
    {:noreply, assign(socket, surface: :list, open: open, said: nil)}
  end

  def handle_event("open", %{"task" => id}, socket), do: {:noreply, assign(socket, open: id, said: nil)}

  def handle_event("select", %{"step" => id}, socket) do
    case Tasks.select(id) do
      :ok -> {:noreply, to(socket, :next, nil)}
      {:error, m} -> {:noreply, assign(socket, said: m)}
    end
  end

  def handle_event("new", _, socket) do
    {:noreply, assign(socket, surface: :create, promoting: nil, back_to: socket.assigns.surface, said: nil)}
  end

  # An idea of the list to a task: the create surface with its words.
  def handle_event("promote", %{"idea" => id}, socket) do
    case Enum.find(socket.assigns.view.state.ideas, &(&1.id == id)) do
      nil -> {:noreply, assign(socket, said: "That idea is gone.")}
      idea -> {:noreply, assign(socket, surface: :create, promoting: idea, back_to: :list, said: nil)}
    end
  end

  def handle_event("idea", _, socket), do: {:noreply, assign(socket, surface: :idea, said: nil)}

  def handle_event("capture", %{"idea" => text}, socket) do
    case Tasks.capture(text) do
      :ok -> {:noreply, to(socket, :next, "Idea put down.")}
      {:error, m} -> {:noreply, assign(socket, said: m)}
    end
  end

  def handle_event("edit", %{"task" => id}, socket) do
    {:noreply, socket |> assign(surface: :edit, editing: id, back_to: socket.assigns.surface, said: nil) |> derive()}
  end

  def handle_event("back", _, socket) do
    back = if socket.assigns.surface in [:create, :edit], do: socket.assigns.back_to, else: :next
    {:noreply, assign(socket, surface: back, promoting: nil, said: nil)}
  end

  def handle_event("create", p, socket) do
    start = p["do"] == "start"

    from = socket.assigns.promoting && socket.assigns.promoting.id

    case Tasks.create(p["title"], p["steps"], start, from: from, project: p["project"], tags: tags_of(p)) do
      :ok when start -> {:noreply, socket |> assign(promoting: nil) |> to(:next, "Created, and on its first step.")}
      :ok -> {:noreply, socket |> assign(promoting: nil) |> to(socket.assigns.back_to, "Created.")}
      {:error, m} -> {:noreply, assign(socket, said: m)}
    end
  end

  def handle_event("save", p, socket) do
    opts =
      [project: p["project"], tags: tags_of(p)]
      |> Enum.filter(fn {k, _} -> Map.has_key?(p, if(k == :tags, do: "tag1", else: "project")) end)

    case Tasks.edit(p["task"], p["title"], p["step"] || %{}, p["more"], opts) do
      :ok -> {:noreply, to(socket, socket.assigns.back_to, "Saved.")}
      {:error, m} -> {:noreply, assign(socket, said: m)}
    end
  end

  # The work log's days (#255): the download's link follows them.
  def handle_event("range", p, socket), do: {:noreply, assign(socket, from: p["from"] || "", to: p["to"] || "")}

  def handle_event("import_work", _, socket) do
    case Tasks.import_work() do
      {:ok, n} -> {:noreply, to(socket, :list, "Brought in #{n} work segments from my-task-manager.")}
      {:error, m} -> {:noreply, assign(socket, said: m)}
    end
  end

  def handle_event("import", _, socket) do
    case Tasks.import() do
      {:ok, n} ->
        {:noreply, to(socket, :next, "Brought in #{n} #{if n == 1, do: "task", else: "tasks"} from my-task-manager.")}

      {:error, m} ->
        {:noreply, assign(socket, said: m)}
    end
  end

  defp tags_of(p), do: [p["tag1"], p["tag2"]]

  # The two tags of a task, free text for the reports (the work log's CSV),
  # the ones used before offered.
  defp tag_fields(assigns) do
    ~H"""
    <div class="ttags">
      <input
        :for={i <- [1, 2]}
        name={"tag#{i}"}
        value={Enum.at(@tags, i - 1)}
        list={"#{@id}-tags#{i}"}
        autocomplete="off"
        placeholder={"tag #{i} (for the reports: free text)"}
        aria-label={"tag #{i}"}
      />
      <datalist :for={i <- [1, 2]} id={"#{@id}-tags#{i}"}>
        <option :for={t <- Enum.at(@used, i - 1)} value={t} />
      </datalist>
    </div>
    """
  end

  # The project of a task (#256): its kiri's status cells show where it is.
  defp project_choice(assigns) do
    ~H"""
    <label class="tprojectchoice">
      project
      <select name="project" aria-label="project">
        <option value="">none</option>
        <option :for={p <- @projects} value={p} selected={p == @chosen} title={p}>
          {Path.basename(p)} — {p}
        </option>
      </select>
    </label>
    """
  end

  defp csv_url(token, from, to, more \\ %{}),
    do: "/worklog.csv?" <> URI.encode_query(Map.merge(%{"t" => token, "from" => from, "to" => to}, more))

  # The key of a kiri working in `project` (`State.project_of/2`, as the
  # person's operations go), among `/all`'s (`{cwd, key}`), or nil.
  defp kiri_of(st, kiri, project),
    do: Enum.find_value(kiri, fn {cwd, key} -> State.project_of(st, cwd) == project && key end)

  defp here_task?(here, task), do: here != nil and here.task == task.id
  defp here_step?(here, step), do: here != nil and here.step == step.id

  @impl true
  def render(assigns) do
    ~H"""
    <section id="tasks" class="tasks">
      <div class="thead">
        <b>tasks</b>
        <span :if={@said} id="tsaid" class="idle">{@said}</span>
      </div>
      <div :if={@view.broken} class="waiting">
        The task manager's file could not be read, and was set aside: {@view.broken}
      </div>
      <div :if={@view.pending} id="tpending" class="tpending">
        <% {text, yes, no} = KiriHub.Tasks.Clock.prompt(@view.pending, @view.by_ai) %>
        <span>{text}</span>
        <button type="button" class="switch" phx-click="answer" phx-value-choice="yes" phx-target={@myself}>
          {yes}
        </button>
        <button type="button" class="switch" phx-click="answer" phx-value-choice="no" phx-target={@myself}>
          {no}
        </button>
      </div>

      <div :if={@surface == :next and @cur != nil and @view.resting} id="trest" class="tnext">
        <p class="tstep">Resting.</p>
        <p class="tpos">The current step is kept; continuous work is not counted.</p>
        <div class="tbuttons">
          <button type="button" class="switch" phx-click="wake" phx-target={@myself}>end the rest</button>
          <button type="button" class="switch" phx-click="idea" phx-target={@myself}>idea</button>
          <span class="tgap"></span>
          <button type="button" class="switch" phx-click="new" phx-target={@myself}>new task</button>
          <button type="button" class="switch" phx-click="list" phx-target={@myself}>tasks</button>
        </div>
        <details id="trtips" phx-update="ignore">
          <summary>resting tips</summary>
          <ul>
            <li :for={t <- @rest_tips}>{t}</li>
          </ul>
        </details>
      </div>

      <div :if={@surface == :next and @cur == nil} class="tnext">
        <p class="tstep idle">No current step: not started.</p>
        <div class="tbuttons">
          <button type="button" class="switch" phx-click="new" phx-target={@myself}>new task</button>
          <button type="button" class="switch" phx-click="list" phx-target={@myself}>tasks</button>
          <button
            :if={@view.importable}
            id="timport"
            type="button"
            class="switch"
            phx-click="import"
            phx-target={@myself}
            data-confirm="Bring in my-task-manager's tasks, current step and ideas? (Its database is only read.)"
          >
            import from my-task-manager
          </button>
        </div>
      </div>

      <form
        :if={@surface == :next and @cur != nil and not @view.resting}
        id="tnote"
        class="tnext"
        phx-submit="step"
        phx-target={@myself}
      >
        <p class="tstep">{@cur.step.content}</p>
        <p class="tpos">step {@cur.n} of {@cur.m}</p>
        <p :if={@view.wait} id="twaiting" class="tpos">
          waiting{if @view.wait.label, do: ": " <> @view.wait.label}
        </p>
        <input type="hidden" name="shown" value={@cur.step.note || ""} />
        <textarea
          id={"tnote-" <> @cur.step.id}
          name="note"
          rows="2"
          spellcheck="false"
          placeholder="where you stopped: make some room"
        >{@cur.step.note}</textarea>
        <div class="tbuttons">
          <button type="submit" name="do" value="done" class="switch">done</button>
          <button type="submit" name="do" value="switch" class="switch">switch</button>
          <button type="button" class="switch" phx-click="idea" phx-target={@myself}>idea</button>
          <button :if={@view.wait} type="submit" name="do" value="back" class="switch">back to the main work</button>
          <button
            :if={!@view.wait}
            type="button"
            class="switch"
            phx-click="wait"
            phx-target={@myself}
            title="wait for an AI or anything else, doing something short meanwhile"
          >
            wait
          </button>
          <span class="tgap"></span>
          <button type="button" class="switch" phx-click="new" phx-target={@myself}>new task</button>
          <button type="button" class="switch" phx-click="edit" phx-value-task={@cur.task.id} phx-target={@myself}>
            edit task
          </button>
          <button type="button" class="switch" phx-click="list" phx-target={@myself}>tasks</button>
        </div>
        <div class="tbuttons">
          <button type="button" class="switch" phx-click="rest" phx-target={@myself}>rest</button>
        </div>
        <details id="ttips" phx-update="ignore">
          <summary>switching tips</summary>
          <ul>
            <li :for={t <- @tips}>{t}</li>
          </ul>
        </details>
      </form>

      <div :if={@surface == :list} id="tlist" class="tlist">
        <div :for={t <- State.visible(@view.state)} class="ttask">
          <button
            type="button"
            class={["trow", "ttitle", t.id == @open && "open"]}
            phx-click="open"
            phx-value-task={t.id}
            phx-target={@myself}
          >
            <span class="there">{if here_task?(@here, t), do: "●"}</span>{t.title}<span
              :if={t.project}
              class="tproject"
              title={t.project}
            >{Path.basename(t.project)}</span>
          </button>
          <button
            :if={t.id == @open}
            type="button"
            class="switch"
            phx-click="edit"
            phx-value-task={t.id}
            phx-target={@myself}
          >
            edit
          </button>
          <%= if t.id == @open and t.project do %>
            <%= if key = kiri_of(@view.state, @kiri, t.project) do %>
              <a
                class="switch tdesk"
                href={KiriHubWeb.Pick.url("/desk", @token, key)}
                title={"the desk of the kiri in " <> t.project}
              >
                desk
              </a>
            <% else %>
              <button
                type="button"
                class="switch tdesk"
                phx-click="open"
                phx-value-dir={t.project}
                title={"start a kiri in " <> t.project <> ", then its desk"}
              >
                open
              </button>
            <% end %>
          <% end %>
          <div :if={t.id == @open} class="tsteps">
            <button
              :for={st <- t.steps}
              type="button"
              class={["trow", here_step?(@here, st) && "here"]}
              phx-click="select"
              phx-value-step={st.id}
              phx-target={@myself}
              title="make this the current step"
            >
              <span class="tmark">{if st.done, do: "✓"}</span><span class="there">{if here_step?(@here, st), do: "▸"}</span>{st.content}
            </button>
          </div>
        </div>
        <p :if={State.visible(@view.state) == []} class="idle">No tasks yet.</p>
        <div :if={@view.state.ideas != []} id="tideas" class="tideas">
          <div class="tideashead">ideas</div>
          <button
            :for={i <- State.ideas(@view.state)}
            type="button"
            class="trow"
            phx-click="promote"
            phx-value-idea={i.id}
            phx-target={@myself}
            title="make a task of it"
          >
            {i.content}
          </button>
        </div>
        <div class="tbuttons">
          <button type="button" class="switch" phx-click="new" phx-target={@myself}>new task</button>
          <button type="button" class="switch" phx-click="back" phx-target={@myself}>back</button>
        </div>
        <form id="tworklog" class="tworklog" phx-change="range" phx-submit="range" phx-target={@myself}>
          work log (CSV of the active time, day by step):
          <input type="date" name="from" value={@from} aria-label="from" />
          to <input type="date" name="to" value={@to} aria-label="to" />
          <a id="tcsv" class="switch" href={csv_url(@token, @from, @to)} download>download</a>
          <a
            id="traw"
            class="switch"
            href={csv_url(@token, @from, @to, %{"raw" => "1"})}
            title="the segments as recorded, a row each: start, end, work / wait / idle"
            download
          >
            raw
          </a>
          <button
            :if={@view.work_importable}
            id="timportwork"
            type="button"
            class="switch"
            phx-click="import_work"
            phx-target={@myself}
            data-confirm="Bring in my-task-manager's work log? (Once; its database is only read.)"
          >
            import my-task-manager's work log
          </button>
        </form>
      </div>

      <form :if={@surface == :wait} id="twait" class="tform" phx-submit="startwait" phx-target={@myself}>
        <div class="idle">
          Back when the minutes are up, or when an AI starts waiting for you. The current step now is where you come back to.
        </div>
        <label>minutes <input name="minutes" autocomplete="off" value={@view.wait_minutes} class="tminutes" /></label>
        <input name="label" autocomplete="off" placeholder="what you wait for (may stay empty)" />
        <div class="tbuttons">
          <button type="submit" class="switch">wait</button>
          <button type="button" class="switch" phx-click="back" phx-target={@myself}>cancel</button>
        </div>
      </form>

      <form :if={@surface == :idea} id="tidea" class="tform" phx-submit="capture" phx-target={@myself}>
        <input name="idea" autocomplete="off" placeholder="an idea, in one line: put it down and let it go" />
        <div class="tbuttons">
          <button type="submit" class="switch">put down</button>
          <button type="button" class="switch" phx-click="back" phx-target={@myself}>cancel</button>
        </div>
      </form>

      <form :if={@surface == :create} id="tcreate" class="tform" phx-submit="create" phx-target={@myself}>
        <div :if={@promoting} class="idle">from an idea: it goes once the task is made</div>
        <input
          id={"tcreate-title-" <> ((@promoting && @promoting.id) || "new")}
          name="title"
          autocomplete="off"
          placeholder="the task's title"
          value={@promoting && @promoting.content}
        />
        <textarea
          id={"tcreate-steps-" <> ((@promoting && @promoting.id) || "new")}
          name="steps"
          rows="5"
          spellcheck="false"
          placeholder="one line, one step"
        >{@promoting && @promoting.content}</textarea>
        <.project_choice projects={@projects} chosen={@cur && @cur.task.project} />
        <.tag_fields id="tcreate" used={@tags_used} tags={["", ""]} />
        <div class="tbuttons">
          <button type="submit" name="do" value="create" class="switch">create</button>
          <button type="submit" name="do" value="start" class="switch">create and start</button>
          <button type="button" class="switch" phx-click="back" phx-target={@myself}>cancel</button>
        </div>
      </form>

      <form :if={@surface == :edit and @task != nil} id="tedit" class="tform" phx-submit="save" phx-target={@myself}>
        <input type="hidden" name="task" value={@task.id} />
        <input name="title" autocomplete="off" value={@task.title} aria-label="title" />
        <input
          :for={{st, i} <- Enum.with_index(@task.steps, 1)}
          name={"step[#{st.id}]"}
          autocomplete="off"
          value={st.content}
          aria-label={"step #{i}"}
        />
        <textarea
          name="more"
          rows="3"
          spellcheck="false"
          placeholder="steps to add at the end: one line, one step (may stay empty)"
        ></textarea>
        <.project_choice projects={@projects} chosen={@task.project} />
        <.tag_fields id="tedit" used={@tags_used} tags={@task.tags} />
        <div class="tbuttons">
          <button type="submit" class="switch">save</button>
          <button type="button" class="switch" phx-click="back" phx-target={@myself}>cancel</button>
        </div>
      </form>
      <div :if={@surface == :edit and @task == nil} class="idle">
        That task is gone. <button type="button" class="switch" phx-click="back" phx-target={@myself}>back</button>
      </div>
    </section>
    """
  end
end
