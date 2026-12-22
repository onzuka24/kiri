defmodule KiriHubWeb.TitleTest do
  use ExUnit.Case, async: true

  alias KiriHubWeb.Title

  test "the project and the page, or the file open" do
    assert Title.title("desk", "myapp", nil) == "myapp · desk"
    assert Title.title("docs", "myapp", "") == "myapp · docs"
    assert Title.title("docs", "myapp", "docs/dev/hub.md") == "myapp · hub.md"
  end

  test "no project: the layout's default" do
    assert Title.title("fog", nil, "README.md") == nil
    assert Title.project(nil) == nil
    assert Title.project("/no/such/kiri.sock") == nil
  end

  test "a page in a panel of the desk leaves the tab alone" do
    socket = %Phoenix.LiveView.Socket{assigns: %{__changed__: %{}, embed: "p1"}}
    assert Title.put(socket, "now", nil).assigns[:page_title] == nil
    socket = %Phoenix.LiveView.Socket{assigns: %{__changed__: %{}, embed: nil}}
    assert Map.has_key?(Title.put(socket, "now", nil).assigns, :page_title)
  end
end
