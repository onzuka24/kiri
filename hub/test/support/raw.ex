defmodule KiriHub.Test.Raw do
  @moduledoc false
  # A plain connection to a kiri socket or to the hub's, for the tests:
  # `call/3` waits for the answer, notifications are kept for `note/3`.

  use GenServer

  alias KiriHub.Kiri.Conn

  def start!(path) do
    {:ok, pid} = GenServer.start_link(__MODULE__, path)
    pid
  end

  def call(pid, method, params \\ %{}), do: GenServer.call(pid, {:call, method, params}, 10_000)

  @doc "The params of the first notification `method` that came, waiting up to `timeout` ms."
  def note(pid, method, timeout) do
    case GenServer.call(pid, {:take, method}) do
      nil when timeout > 0 ->
        Process.sleep(50)
        note(pid, method, timeout - 50)

      nil ->
        raise "no #{method} came"

      params ->
        params
    end
  end

  @impl true
  def init(path) do
    {:ok, sock} = Conn.open(path)
    {:ok, %{sock: sock, buf: "", n: 0, waiting: %{}, notes: []}}
  end

  @impl true
  def handle_call({:call, method, params}, from, s) do
    n = s.n + 1
    Conn.send_line(s.sock, %{id: n, method: method, params: params})
    {:noreply, %{s | n: n, waiting: Map.put(s.waiting, n, from)}}
  end

  def handle_call({:take, method}, _from, s) do
    case Enum.split_while(s.notes, &(&1["method"] != method)) do
      {before, [msg | rest]} -> {:reply, msg["params"], %{s | notes: before ++ rest}}
      _ -> {:reply, nil, s}
    end
  end

  @impl true
  def handle_info({:tcp, _, data}, s) do
    {lines, rest} = Conn.lines(s.buf <> data)
    {:noreply, Enum.reduce(lines, %{s | buf: rest}, &line/2)}
  end

  def handle_info(_, s), do: {:noreply, s}

  defp line(text, s) do
    case Jason.decode!(text) do
      %{"id" => id} = msg when is_map_key(s.waiting, id) ->
        {from, waiting} = Map.pop(s.waiting, id)
        GenServer.reply(from, if(msg["error"], do: {:error, msg["error"]}, else: {:ok, msg["result"]}))
        %{s | waiting: waiting}

      msg ->
        %{s | notes: s.notes ++ [msg]}
    end
  end
end
