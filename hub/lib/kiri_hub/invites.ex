defmodule KiriHub.Invites do
  @moduledoc """
  Who may open the hub's pages (#154): a key per person, carried in the
  page's URL (`?t=`). Each key has the person's name and whether they may
  write (the editor from another machine, #161). The keys are new at each
  start and never written to disk.

  The person at this machine has the key the hub prints when it starts
  (`KiriHub.token/0`, the name `local`, may write). Anyone else gets a key
  of their own with `invite` on the tools' socket (`KiriHub.ToolSocket`),
  and is shown the pages through `ssh -L` (or ssh over Tailscale) to this
  machine: the hub listens on 127.0.0.1 only, so it has no TLS and no
  door of its own to the network. The window's page gives keys too, to
  the person at this machine only (`KiriHubWeb.ViewLive`). `revoke` takes
  a key back; the pages already open with it are refused at their next
  connection. Each change goes out on `topic/0` as `{:invites, list()}`.
  """

  use Agent

  @local "local"
  @name ~r/\A[A-Za-z0-9][A-Za-z0-9._-]{0,31}\z/

  def start_link(_opts) do
    Agent.start_link(fn -> %{KiriHub.token() => %{name: @local, write: true}} end, name: __MODULE__)
  end

  @doc "The person `key` is for (`%{name: _, write: _}`), or nil. Every key is compared in constant time."
  def find(key) when is_binary(key) do
    Agent.get(__MODULE__, fn keys ->
      Enum.reduce(keys, nil, fn {k, who}, found -> if Plug.Crypto.secure_compare(k, key), do: who, else: found end)
    end)
  end

  def find(_key), do: nil

  def topic, do: "hub:invites"

  @doc "A new key for `name`, who may write or not; a key `name` had before is taken back."
  def create(name, write) when is_boolean(write) do
    with :ok <- check(name) do
      key = Base.url_encode64(:crypto.strong_rand_bytes(24), padding: false)
      Agent.update(__MODULE__, fn keys -> keys |> drop(name) |> Map.put(key, %{name: name, write: write}) end)
      changed()
      {:ok, key}
    end
  end

  @doc "Takes back `name`'s key."
  def revoke(name) do
    with :ok <- check(name) do
      Agent.get_and_update(__MODULE__, fn keys ->
        left = drop(keys, name)
        {if(map_size(left) < map_size(keys), do: :ok, else: {:error, "#{name} has no key"}), left}
      end)
      |> tap(fn r -> if r == :ok, do: changed() end)
    end
  end

  @doc "The people with a key (never the keys), `local` first."
  def list do
    Agent.get(__MODULE__, &Map.values/1) |> Enum.sort_by(&{&1.name != @local, &1.name})
  end

  defp changed, do: Phoenix.PubSub.broadcast(KiriHub.PubSub, topic(), {:invites, list()})

  defp check(@local), do: {:error, "#{@local} is the person at this machine: its key is the one the hub printed"}

  defp check(name) when is_binary(name) do
    if Regex.match?(@name, name),
      do: :ok,
      else: {:error, "a name is 1 to 32 letters, digits, `.`, `_` or `-`, not #{inspect(name)}"}
  end

  defp check(name), do: {:error, "a name is 1 to 32 letters, digits, `.`, `_` or `-`, not #{inspect(name)}"}

  defp drop(keys, name), do: keys |> Enum.reject(fn {_k, who} -> who.name == name end) |> Map.new()
end
