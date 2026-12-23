defmodule KiriHubWeb.Router do
  use KiriHubWeb, :router

  import KiriHubWeb.Guard, only: [token: 2, headers: 2]

  # The window (#149): the token first, so that nothing is made for a
  # request without it.
  pipeline :window do
    plug :token
    plug :accepts, ["html"]
    plug :fetch_session
    plug :protect_from_forgery
    plug :headers
    plug :put_root_layout, html: {KiriHubWeb.Layouts, :root}
  end

  # The images of the documents' page (#179): the key too.
  pipeline :file do
    plug :token
  end

  pipeline :api do
    plug :accepts, ["json"]
  end

  scope "/", KiriHubWeb do
    pipe_through :window

    live "/", ViewLive
    live "/edit", EditLive
    live "/chat", ChatLive
    live "/game", GameLive
    live "/doc", DocLive
  end

  scope "/", KiriHubWeb do
    pipe_through :file

    get "/file", FileController, :show
    # The task manager's work log (#255).
    get "/worklog.csv", WorkLogController, :show
  end

  # An HTML page by itself, the editor's preview: the URL's own key, not
  # the person's (the page's scripts run, and could read it).
  scope "/", KiriHubWeb do
    get "/raw/:key/*path", RawController, :show
  end

  scope "/api", KiriHubWeb do
    pipe_through :api
  end

  # The fog's page (#173).
  scope "/", KiriHubWeb do
    pipe_through :window

    live "/fog", FogLive
    # The desk of panels (#192).
    live "/desk", DeskLive
    # Every kiri the hub follows (#153).
    live "/all", AllLive
  end
end
