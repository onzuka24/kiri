defmodule KiriHub.Application do
  @moduledoc false

  use Application

  @impl true
  def start(_type, _args) do
    children =
      [
        {Phoenix.PubSub, name: KiriHub.PubSub},
        # Who may open the pages (#154).
        KiriHub.Invites,
        {Registry, keys: :unique, name: KiriHub.Kiri.Registry},
        {DynamicSupervisor, name: KiriHub.Kiri.Sessions, strategy: :one_for_one}
      ] ++ kiri() ++ [KiriHubWeb.Endpoint]

    with {:ok, pid} <- Supervisor.start_link(children, strategy: :one_for_one, name: KiriHub.Supervisor) do
      say_url()
      {:ok, pid}
    end
  end

  # The window's URL carries the token made at this start (#149).
  defp say_url do
    if Phoenix.Endpoint.server?(:kiri_hub, KiriHubWeb.Endpoint) do
      IO.puts("kiri hub: the window is at #{KiriHub.url()}")
    end
  end

  # Following kiri and the tools' socket (#148); the tests start their own.
  defp kiri do
    conf = Application.get_env(:kiri_hub, :kiri, [])

    # The hub of every kiri also starts kiri in a directory (#195), and has
    # the task manager, one for the machine (#251).
    projects = if conf[:all], do: [KiriHub.Projects, KiriHub.Tasks], else: []

    if conf[:watch] do
      [
        {KiriHub.Kiri.Watcher, cwd: conf[:cwd], socket: conf[:socket], once: conf[:once], all: conf[:all]},
        {KiriHub.ToolSocket, path: conf[:tool_socket]}
      ] ++ projects
    else
      []
    end
  end

  @impl true
  def config_change(changed, _new, removed) do
    KiriHubWeb.Endpoint.config_change(changed, removed)
    :ok
  end
end
