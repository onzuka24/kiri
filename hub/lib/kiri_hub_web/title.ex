defmodule KiriHubWeb.Title do
  @moduledoc """
  The browser tab's title of a hub's page (#249): the name of the project
  the page shows (the last name of its kiri's working directory) and the
  page's own (the word of `KiriHubWeb.Nav`, or the name of the file open),
  so that the tabs of several projects tell themselves apart. A page that
  shows no kiri keeps the root layout's `kiri hub`. A page in a panel of
  the desk (`embed`) leaves the tab alone: the desk names it.
  """

  import Phoenix.Component, only: [assign: 3]

  alias KiriHub.Kiri.Watcher
  alias KiriHubWeb.Pick

  @doc "The socket with the title of page `page` of the kiri at `sock` (`path`: a file open in it)."
  def put(socket, page, sock, path \\ nil)
  def put(%{assigns: %{embed: id}} = socket, _, _, _) when id != nil, do: socket
  def put(socket, page, sock, path), do: assign(socket, :page_title, title(page, project(sock), path))

  @doc "The title, or nil (the layout's default) when there is no project."
  def title(_, nil, _), do: nil
  def title(_, project, path) when is_binary(path) and path != "", do: title(Path.basename(path), project, nil)
  def title(page, project, _), do: project <> " · " <> page

  @doc "The project of the kiri at `sock`: the last name of its working directory, or nil."
  def project(nil), do: nil

  def project(sock) do
    case Enum.find(Watcher.sessions(Pick.watcher()), &(&1.socket == sock)) do
      %{cwd: cwd} when is_binary(cwd) and cwd != "" -> Path.basename(cwd)
      _ -> nil
    end
  end
end
