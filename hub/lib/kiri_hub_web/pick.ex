defmodule KiriHubWeb.Pick do
  @moduledoc """
  Which kiri a page shows (#153). A hub may follow several
  (`KiriHub.Kiri.Watcher`): a page names one by its key (`?s=`, from the
  page of them all, `KiriHubWeb.AllLive`), and its links carry the key on;
  a page that names none shows the one the watcher puts first (`current`).
  """

  alias KiriHub.Kiri.Watcher

  def watcher, do: Application.get_env(:kiri_hub, :watcher, Watcher)

  @doc """
  The page's choice, from its parameters: `{key, socket}`. The key is nil
  when the page names none; the socket nil when there is no such session
  (now: a page that names one waits for that one).
  """
  def session(params) do
    case params["s"] do
      key when is_binary(key) and key != "" -> {key, Watcher.find(watcher(), key)}
      _ -> {nil, Watcher.current(watcher())}
    end
  end

  @doc "Whether a session that has come is the page's: the one it names, or (naming none) the one first now."
  def mine?(nil, sock), do: Watcher.current(watcher()) == sock
  def mine?(key, sock), do: Watcher.key(sock) == key

  @doc "A page of the hub's, with the page's own key (`t`, #161) and its session's (`s`) first."
  def url(path, token, key, query \\ []) do
    path <> "?" <> URI.encode_query([t: token || ""] ++ if(key, do: [s: key], else: []) ++ query)
  end
end
