defmodule KiriHub.Tasks.Clock do
  @moduledoc """
  The task manager's timing (#254): rest, the interventions and waiting,
  as pure functions over the clock (this struct, never saved, as
  my-task-manager kept none of it), the state (`KiriHub.Tasks.State`) and
  the time in milliseconds. `KiriHub.Tasks` ticks it every 10 seconds and
  tells the person of an intervention (a notification) when `tick/4`
  raises one. my-task-manager's rules:

  - Continuous work is the time since the position last became active
    (`here.since`): only coming back from inactive resets it, never a
    switch. While resting nothing is counted.
  - A jump of the clock of more than 3 ticks is sleep: as long as the rest
    threshold or longer, a rest was taken (counted again from now);
    shorter, it is left out of continuous work (and of the grace).
  - One intervention shows at a time (`pending`), until it is answered;
    the others wait. `:rest`: continuous work reached the threshold (50
    minutes); "rest" rests, "later" asks again after the grace (15
    minutes). `:return`: resting for the rest's length (10 minutes, real
    time: sleep counts as rest); "end the rest", or "rest a bit more"
    (again after the length). `:wait`: the wait's minutes are up, or an AI
    session started waiting for the person (#251: any of them); "back to
    the main work", or "a bit more" (again after the minutes). Nothing
    ends by itself: they only prompt.
  - Waiting keeps where it started (the main work) to go back to. Going
    back moves there only from another task (the note field goes on the
    step left); within the same task nothing moves. Resting while waiting
    goes back first, and ends the wait.
  - Starting the hub while resting counts the rest from then.

  Settings, in seconds (`State.seconds/3`): `rest_threshold_seconds`
  (3000), `grace_period_seconds` (900), `rest_length_seconds` (600),
  `wait_length_seconds` (300).
  """

  alias KiriHub.Tasks.State

  @interval 10_000
  @factor 3
  @max_wait_minutes 24 * 60

  defstruct last: 0, grace: nil, rest_since: nil, return_at: nil, wait: nil, pending: nil, by_ai: false

  @doc "The tick's interval, in milliseconds."
  def interval, do: @interval

  def new(state, now), do: %__MODULE__{last: now, rest_since: if(State.resting?(state), do: now)}

  @doc "The settings in milliseconds."
  def settings(s) do
    %{
      threshold: State.seconds(s, "rest_threshold_seconds", 3000) * 1000,
      grace: State.seconds(s, "grace_period_seconds", 900) * 1000,
      rest: State.seconds(s, "rest_length_seconds", 600) * 1000,
      wait: State.seconds(s, "wait_length_seconds", 300) * 1000
    }
  end

  @doc "What an intervention says, and its two answers."
  def prompt(:rest, _), do: {"You have been working for a while: time for a rest.", "rest", "later"}
  def prompt(:return, _), do: {"You have been resting a while: time to come back.", "end the rest", "rest a bit more"}

  def prompt(:wait, true),
    do: {"An AI is waiting for you: time to go back to the main work.", "back to the main work", "a bit more"}

  def prompt(:wait, _), do: {"Time to go back to the main work.", "back to the main work", "a bit more"}

  @doc "Of a jump of the clock, the part that was sleep (0 for a tick's wobble)."
  def slept(jump), do: if(jump > @interval * @factor, do: max(jump - @interval, 0), else: 0)

  @doc """
  A tick at `now`: `{clock, state, raised}`, `raised` the intervention it
  raises (or nil). `ai`: the AI sessions waiting for the person now (any
  terms, a `MapSet`; looked at only while waiting).
  """
  def tick(c, s, now, ai \\ MapSet.new()) do
    set = settings(s)
    {c, s, raised} = work(c, s, now, set)
    {c, raised} = if raised, do: {c, raised}, else: back(c, s, now, set)
    {c, raised} = if raised, do: {c, raised}, else: waited(c, now, ai)
    {%{c | last: now, pending: raised || c.pending}, s, raised}
  end

  defp work(c, %{here: %{active: true} = here} = s, now, set) do
    slept = slept(now - c.last)

    if slept >= set.threshold do
      {%{c | grace: nil}, %{s | here: %{here | since: State.iso(now)}}, nil}
    else
      since = (State.ms(here.since) || now) + slept
      grace = c.grace && c.grace + slept
      s = if slept > 0, do: %{s | here: %{here | since: State.iso(since)}}, else: s
      raise = c.pending == nil and if(grace, do: now >= grace, else: now - since >= set.threshold)
      {%{c | grace: if(raise, do: nil, else: grace)}, s, if(raise, do: :rest)}
    end
  end

  defp work(c, s, _, _), do: {c, s, nil}

  defp back(c, s, now, set) do
    if State.resting?(s) and c.pending == nil and c.rest_since != nil and
         now >= (c.return_at || c.rest_since + set.rest),
       do: {%{c | return_at: nil}, :return},
       else: {c, nil}
  end

  defp waited(%{wait: nil} = c, _, _), do: {c, nil}

  defp waited(c, now, ai) do
    w = c.wait
    started = MapSet.difference(ai, w.ai)
    # An AI that stops waiting may start again.
    kept = %{w | ai: MapSet.intersection(w.ai, ai)}

    cond do
      c.pending != nil -> {%{c | wait: kept}, nil}
      MapSet.size(started) > 0 -> {%{c | wait: %{w | ai: ai}, by_ai: true}, :wait}
      now >= w.until -> {%{c | wait: %{w | ai: ai}, by_ai: false}, :wait}
      true -> {%{c | wait: kept}, nil}
    end
  end

  @doc "After a change of the state: resting counted from `now` if it began, forgotten if it ended."
  def sync(c, s, now) do
    cond do
      not State.resting?(s) -> %{c | rest_since: nil, return_at: nil}
      c.rest_since == nil -> %{c | rest_since: now}
      true -> c
    end
  end

  @doc "Resting (going back from a wait first): `{:ok, clock, state}` or `{:error, why}`."
  def rest(c, s, now) do
    cond do
      s.here == nil ->
        {:error, "there is no current step"}

      State.resting?(s) ->
        {:error, "resting already"}

      true ->
        {c, s} = if c.wait, do: go_back(c, s, "", ""), else: {c, s}
        pending = if c.pending in [:rest, :wait], do: nil, else: c.pending
        {:ok, %{c | rest_since: now, return_at: nil, grace: nil, pending: pending}, State.rest(s)}
    end
  end

  @doc "Ending the rest: active again, continuous work counted from now. A prompt to come back stays until answered."
  def wake(c, s, now) do
    if State.resting?(s),
      do: {:ok, %{c | rest_since: nil, return_at: nil}, State.wake(s, State.iso(now))},
      else: {:error, "not resting"}
  end

  @doc """
  Waiting `minutes` (text: a whole number from 1 to 1440) for `label`
  (may be empty); `ai`: the AI sessions waiting for the person already.
  """
  def wait(c, s, minutes, label, now, ai \\ MapSet.new()) do
    case Integer.parse(String.trim(to_string(minutes))) do
      _ when s.here == nil ->
        {:error, "there is no current step"}

      _ when not s.here.active ->
        {:error, "not while resting"}

      _ when c.wait != nil ->
        {:error, "waiting already"}

      {m, ""} when m >= 1 and m <= @max_wait_minutes ->
        label = String.trim(to_string(label))
        w = %{task: s.here.task, step: s.here.step, label: if(label != "", do: label), length: m * 60_000}
        {:ok, %{c | wait: Map.merge(w, %{until: now + w.length, ai: ai})}, s}

      _ ->
        {:error, "the minutes: a whole number from 1 to #{@max_wait_minutes}"}
    end
  end

  @doc "Going back to the main work (the note field on the step left, if another task's)."
  def back_to_work(c, s, note, shown) do
    if c.wait do
      {c, s} = go_back(c, s, note, shown)
      {:ok, c, s}
    else
      {:error, "not waiting"}
    end
  end

  defp go_back(c, s, note, shown) do
    w = c.wait

    s =
      if s.here != nil and s.here.task != w.task do
        s = State.note(s, note, shown)

        case State.select(s, w.step, State.iso(c.last)) do
          {:ok, s} -> s
          _ -> s
        end
      else
        s
      end

    {%{c | wait: nil, by_ai: false, pending: if(c.pending == :wait, do: nil, else: c.pending)}, s}
  end

  @doc "An answer to the intervention showing: `:yes` (the first) or `:no` (the second)."
  def answer(c, s, choice, now) do
    set = settings(s)

    {c, s} =
      case {c.pending, choice} do
        {:rest, :yes} -> ok(rest(c, s, now), c, s)
        {:rest, :no} -> {%{c | grace: now + set.grace}, s}
        {:return, :yes} -> ok(wake(c, s, now), c, s)
        {:return, :no} -> {if(State.resting?(s), do: %{c | return_at: now + set.rest}, else: c), s}
        {:wait, :yes} -> if c.wait, do: go_back(c, s, "", ""), else: {c, s}
        {:wait, :no} -> {if(c.wait, do: %{c | wait: %{c.wait | until: now + c.wait.length}}, else: c), s}
        _ -> {c, s}
      end

    {:ok, %{c | pending: nil, by_ai: false}, s}
  end

  defp ok({:ok, c, s}, _, _), do: {c, s}
  defp ok(_, c, s), do: {c, s}
end
