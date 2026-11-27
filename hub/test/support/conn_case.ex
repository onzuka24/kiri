defmodule KiriHubWeb.ConnCase do
  @moduledoc false

  use ExUnit.CaseTemplate

  using do
    quote do
      @endpoint KiriHubWeb.Endpoint

      use KiriHubWeb, :verified_routes

      import Plug.Conn
      import Phoenix.ConnTest
      import KiriHubWeb.ConnCase
    end
  end

  setup _tags do
    {:ok, conn: Phoenix.ConnTest.build_conn()}
  end
end
