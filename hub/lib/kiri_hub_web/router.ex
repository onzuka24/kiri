defmodule KiriHubWeb.Router do
  use KiriHubWeb, :router

  pipeline :api do
    plug :accepts, ["json"]
  end

  scope "/api", KiriHubWeb do
    pipe_through :api
  end
end
