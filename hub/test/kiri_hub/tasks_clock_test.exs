defmodule KiriHub.TasksClockTest do
  # The task manager's timing (#254): rest, the interventions and waiting,
  # as my-task-manager timed them. Times in milliseconds.
  use ExUnit.Case, async: true

  alias KiriHub.Tasks.{Clock, State}

  @t 1_789_000_000_000
  @min 60_000

  # Working on "one" (of a, with two steps) since @t, and b with one step.
  defp working do
    t0 = State.iso(@t)
    {:ok, s} = State.create(State.new(), "a", "one\ntwo", true, t0)
    {:ok, s} = State.create(s, "b", "x", false, t0)
    {Clock.new(s, @t), s}
  end

  # A tick at `now`, the one before 10 seconds earlier (no sleep).
  defp at(c, s, now, ai \\ MapSet.new()), do: Clock.tick(%{c | last: now - 10_000}, s, now, ai)

  defp step(s, task, i), do: Enum.at(Enum.at(s.tasks, task).steps, i).id

  test "continuous work over the threshold asks for a rest, once, until answered; a switch does not reset it" do
    {c, s} = working()
    {c, s, nil} = at(c, s, @t + 49 * @min)
    {:ok, s, :moved} = State.switch(s, "", "", State.iso(@t + 49 * @min))
    {c, s, :rest} = at(c, s, @t + 50 * @min)
    assert c.pending == :rest
    {c, s, nil} = at(c, s, @t + 51 * @min)

    # Later: again after the grace (15 minutes), not before.
    {:ok, c, s} = Clock.answer(c, s, :no, @t + 51 * @min)
    assert c.pending == nil
    {c, s, nil} = at(c, s, @t + 65 * @min)
    {_, _, :rest} = at(c, s, @t + 66 * @min)
  end

  test "resting: nothing counted; the prompt to come back after the rest's length; a bit more; ending" do
    {c, s} = working()
    {c, s, :rest} = at(c, s, @t + 50 * @min)
    {:ok, c, s} = Clock.answer(c, s, :yes, @t + 50 * @min)
    assert State.resting?(s) and c.pending == nil and c.rest_since == @t + 50 * @min
    {c, s, nil} = at(c, s, @t + 59 * @min)
    {c, s, :return} = at(c, s, @t + 60 * @min)

    {:ok, c, s} = Clock.answer(c, s, :no, @t + 60 * @min)
    assert State.resting?(s)
    {c, s, nil} = at(c, s, @t + 69 * @min)
    {c, s, :return} = at(c, s, @t + 70 * @min)

    {:ok, c, s} = Clock.answer(c, s, :yes, @t + 70 * @min)
    refute State.resting?(s)
    assert s.here.since == State.iso(@t + 70 * @min)
    {_, _, nil} = at(c, s, @t + 119 * @min)
  end

  test "the prompt to come back stays when the rest is ended by hand; answering it then changes nothing" do
    {c, s} = working()
    {:ok, c, s} = Clock.rest(c, s, @t)
    {c, s, :return} = at(c, s, @t + 10 * @min)
    {:ok, c, s} = Clock.wake(c, s, @t + 11 * @min)
    assert c.pending == :return
    # One intervention at a time: the rest's waits.
    {c, s, nil} = at(c, s, @t + 70 * @min)
    {:ok, c2, s2} = Clock.answer(c, s, :yes, @t + 70 * @min)
    assert s2 == s and c2.pending == nil
    assert {:error, _} = Clock.wake(c2, s2, @t)
    assert {:error, _} = Clock.rest(c2, State.rest(s2), @t)
  end

  test "sleep: left out of continuous work; as long as the threshold, a rest taken" do
    {c, s} = working()
    {c2, s2, nil} = Clock.tick(%{c | last: @t + 10 * @min}, s, @t + 40 * @min)
    assert State.ms(s2.here.since) == @t + 30 * @min - 10_000
    {_, _, nil} = at(c2, s2, @t + 75 * @min)

    {_, s3, nil} = Clock.tick(%{c | last: @t + 10 * @min}, s, @t + 70 * @min)
    assert s3.here.since == State.iso(@t + 70 * @min)

    # A wobble of the tick is not sleep.
    assert Clock.slept(30_000) == 0
    assert Clock.slept(31_000) == 21_000
  end

  test "resting while the hub starts counts the rest from then" do
    {_, s} = working()
    s = State.rest(s)
    c = Clock.new(s, @t + 100 * @min)
    {_, _, :return} = at(c, s, @t + 110 * @min)
  end

  test "settings: the threshold of the state's settings" do
    {c, s} = working()
    s = %{s | settings: %{"rest_threshold_seconds" => "600"}}
    {_, _, :rest} = at(c, s, @t + 10 * @min)
  end

  test "waiting: the minutes up, or an AI starting to wait for the person" do
    {c, s} = working()
    assert {:error, _} = Clock.wait(c, s, "0", "", @t)
    assert {:error, _} = Clock.wait(c, s, "1441", "", @t)
    assert {:error, _} = Clock.wait(c, s, "x", "", @t)
    assert {:error, _} = Clock.wait(c, State.rest(s), "5", "", @t)

    a = MapSet.new([:a])
    ab = MapSet.new([:a, :b])
    {:ok, c, s} = Clock.wait(c, s, " 5 ", " build ", @t, a)
    assert %{label: "build", length: 300_000} = c.wait
    assert {:error, _} = Clock.wait(c, s, "5", "", @t)

    # An AI waiting already does not end it; one starting does.
    {c, s, nil} = at(c, s, @t + @min, a)
    {c, s, :wait} = at(c, s, @t + 2 * @min, ab)
    assert c.by_ai
    {:ok, c, s} = Clock.answer(c, s, :no, @t + 2 * @min)
    assert c.wait != nil and c.pending == nil
    {c, s, nil} = at(c, s, @t + 3 * @min, ab)
    # b stops, and starts again.
    {c, s, nil} = at(c, s, @t + 4 * @min, a)
    {c, s, :wait} = at(c, s, @t + 5 * @min, ab)
    {:ok, c, s} = Clock.answer(c, s, :no, @t + 5 * @min)

    # The minutes, after "a bit more".
    {c, s, nil} = at(c, s, @t + 9 * @min, ab)
    {c, s, :wait} = at(c, s, @t + 10 * @min, ab)
    refute c.by_ai
    {:ok, c, _} = Clock.answer(c, s, :yes, @t + 10 * @min)
    assert c.wait == nil
  end

  test "back to the main work: from another task, the note on the step left; within the task, nothing moves" do
    {c, s} = working()
    main = s.here.step
    {:ok, c, s} = Clock.wait(c, s, "5", "", @t)
    {:ok, s} = State.select(s, step(s, 1, 0), State.iso(@t))
    {:ok, c2, s2} = Clock.back_to_work(c, s, "b was here", "")
    assert s2.here.step == main and c2.wait == nil
    assert Enum.at(s2.tasks, 1).steps |> hd() |> Map.get(:note) == "b was here"

    {:ok, s3, :moved} = State.switch(s2, "", "", State.iso(@t))
    {:ok, c3, s3} = Clock.wait(c2, s3, "5", "", @t)
    {:ok, _, s4} = Clock.back_to_work(c3, s3, "kept?", "")
    assert s4 == s3
    assert {:error, _} = Clock.back_to_work(%{c3 | wait: nil}, s3, "", "")
  end

  test "resting while waiting goes back first, and ends the wait (and its prompt)" do
    {c, s} = working()
    main = s.here.step
    {:ok, c, s} = Clock.wait(c, s, "5", "", @t)
    {:ok, s} = State.select(s, step(s, 1, 0), State.iso(@t))
    {c, s, :wait} = at(c, s, @t + 5 * @min)
    {:ok, c, s} = Clock.rest(c, s, @t + 6 * @min)
    assert State.resting?(s) and s.here.step == main
    assert c.wait == nil and c.pending == nil
  end
end
