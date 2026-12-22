defmodule KiriHubWeb.Layouts do
  @moduledoc """
  The window's page (#149). Every script carries the page's nonce
  (`KiriHubWeb.Guard`); mermaid.js is loaded by window.js only when there
  is a diagram to draw. The editor (#159, `editor.js`, built from
  `assets/`) is loaded only on the editor's page, before window.js, which
  takes its hook. The chat room's page (#165) has `chat.js` and
  `chat.css` the same way, and the desk (#192) `desk.js` (xterm.js, built
  from `assets/` too) with the editor's. The tab's icon is kiri's mark,
  `favicon.svg` (a k with the fog rising over it).
  The tab's title is the page's (`KiriHubWeb.Title`, #249), `kiri hub`
  when it shows no kiri.
  """

  use KiriHubWeb, :html

  def root(assigns) do
    ~H"""
    <!DOCTYPE html>
    <html lang="en">
      <head>
        <meta charset="utf-8" />
        <meta name="viewport" content="width=device-width, initial-scale=1" />
        <meta name="csrf-token" content={get_csrf_token()} />
        <.live_title default="kiri hub">{assigns[:page_title]}</.live_title>
        <link rel="icon" type="image/svg+xml" href="/assets/favicon.svg" />
        <link rel="stylesheet" href="/assets/window.css" />
        <link :if={assigns[:chat]} rel="stylesheet" href="/assets/chat.css" />
        <script nonce={@nonce} src="/assets/phoenix.min.js">
        </script>
        <script nonce={@nonce} src="/assets/phoenix_live_view.min.js">
        </script>
        <script :if={assigns[:editor]} nonce={@nonce} src="/assets/editor.js" defer>
        </script>
        <script :if={assigns[:chat]} nonce={@nonce} src="/assets/chat.js" defer>
        </script>
        <script :if={assigns[:desk]} nonce={@nonce} src="/assets/desk.js" defer>
        </script>
        <script nonce={@nonce} src="/assets/window.js" defer>
        </script>
      </head>
      <body data-fade={KiriHub.View.fade()} data-mermaid={KiriHubWeb.Guard.mermaid_url()}>
        {@inner_content}
      </body>
    </html>
    """
  end
end
