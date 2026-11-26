defmodule KiriHub.Application do
  @moduledoc false

  use Application

  @impl true
  def start(_type, _args) do
    children =
      [
        {Phoenix.PubSub, name: KiriHub.PubSub},
        {Registry, keys: :unique, name: KiriHub.Kiri.Registry},
        {DynamicSupervisor, name: KiriHub.Kiri.Sessions, strategy: :one_for_one}
      ] ++ kiri() ++ [KiriHubWeb.Endpoint]

    Supervisor.start_link(children, strategy: :one_for_one, name: KiriHub.Supervisor)
  end

  # Following kiri and the tools' socket (#148); the tests start their own.
  defp kiri do
    conf = Application.get_env(:kiri_hub, :kiri, [])

    if conf[:watch] do
      [
        {KiriHub.Kiri.Watcher, cwd: conf[:cwd], socket: conf[:socket]},
        {KiriHub.ToolSocket, path: conf[:tool_socket]}
      ]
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
