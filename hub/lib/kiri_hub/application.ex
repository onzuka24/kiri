defmodule KiriHub.Application do
  @moduledoc false

  use Application

  @impl true
  def start(_type, _args) do
    children = [
      {Phoenix.PubSub, name: KiriHub.PubSub},
      KiriHubWeb.Endpoint
    ]

    Supervisor.start_link(children, strategy: :one_for_one, name: KiriHub.Supervisor)
  end

  @impl true
  def config_change(changed, _new, removed) do
    KiriHubWeb.Endpoint.config_change(changed, removed)
    :ok
  end
end
