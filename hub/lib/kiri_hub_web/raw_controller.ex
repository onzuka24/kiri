defmodule KiriHubWeb.RawController do
  @moduledoc """
  `/raw/<key>/<path>`: an HTML page, an image or a PDF of kiri's working
  tree as it is on the disk, by itself in a tab of the browser (the
  editor's `preview`), with the files it loads by relative paths (its CSS,
  scripts, images).

  The page's scripts run, so they must not reach the person's key: the
  URL carries a key of its own (`url/3`), encrypted (the page could read
  a signed one) and good for reading under one directory only (the git
  worktree of the file, if it is one under kiri's directory, else kiri's
  directory), for #{div(12 * 3600, 3600)} hours, and while the person's
  key is good (taken back, #154, it no longer opens). The page is sandboxed
  (`Content-Security-Policy: sandbox`, no `allow-same-origin`): its origin
  is none of the hub's, so it reaches neither the hub's pages nor what the
  browser keeps for them. It may still load from other sites and send to
  them, as the page would in any browser; `Referrer-Policy: no-referrer`
  keeps its key out of those requests.

  A PDF is not sandboxed: the browser's PDF viewer does not run in a
  sandboxed document (Chrome shows nothing). The viewer runs none of the
  file's scripts but a few of its own (Chrome's: form fields).
  """

  import Plug.Conn

  alias KiriHub.Kiri.Finder

  @salt "kiri raw"
  @age 12 * 3600
  @max 50 * 1024 * 1024

  @doc "The URL of `abs` (a file under `cwd`, kiri's directory) for the person of `token`."
  def url(token, cwd, abs) do
    root = root(cwd, abs)
    key = Phoenix.Token.encrypt(KiriHubWeb.Endpoint, @salt, {token, root})
    rel = abs |> Finder.real() |> Path.relative_to(root) |> Path.split()
    "/raw/" <> key <> "/" <> Enum.map_join(rel, "/", &URI.encode(&1, fn c -> URI.char_unreserved?(c) end))
  end

  # The worktree of the file when it is under kiri's directory (Claude
  # Code's `.claude/worktrees/…`), else kiri's directory.
  defp root(cwd, abs) do
    real = Finder.real(cwd)

    case System.cmd("git", ["rev-parse", "--show-toplevel"], cd: Path.dirname(abs), stderr_to_stdout: true) do
      {top, 0} ->
        top = top |> String.trim() |> Finder.real()
        if top == real or String.starts_with?(top, real <> "/"), do: top, else: real

      _ ->
        real
    end
  end

  def init(opts), do: opts

  def call(%{path_params: %{"key" => key, "path" => path}} = conn, _opts) do
    with {:ok, root} <- root_of(key),
         {:ok, file} <- under(path, root),
         {:ok, file} <- index(file) do
      conn
      |> put_resp_header("content-type", type(file))
      |> sandbox(type(file))
      |> put_resp_header("referrer-policy", "no-referrer")
      |> put_resp_header("x-content-type-options", "nosniff")
      |> put_resp_header("cache-control", "no-store")
      |> send_file(200, file)
    else
      {:error, status, text} ->
        conn
        |> put_resp_content_type("text/plain")
        |> send_resp(status, text <> "\n")
    end
  end

  defp sandbox(conn, "application/pdf"), do: conn

  defp sandbox(conn, _),
    do: put_resp_header(conn, "content-security-policy", "sandbox allow-scripts allow-popups allow-forms allow-modals")

  defp root_of(key) do
    case Phoenix.Token.decrypt(KiriHubWeb.Endpoint, @salt, key, max_age: @age) do
      {:ok, {token, root}} when is_binary(root) ->
        if KiriHub.Invites.find(token), do: {:ok, root}, else: {:error, 403, "the key was taken back"}

      _ ->
        {:error, 403, "the link has expired (open the preview again from the editor)"}
    end
  end

  defp under(parts, root) do
    rel = Path.join(["." | parts])

    case :filelib.safe_relative_path(rel, root) do
      safe when is_binary(safe) or is_list(safe) -> {:ok, Path.join(root, safe)}
      _ -> {:error, 403, "only the files under the preview's directory"}
    end
  end

  # A directory's index.html; a file of at most @max bytes.
  defp index(file) do
    case File.stat(file) do
      {:ok, %{type: :directory}} -> index(Path.join(file, "index.html"))
      {:ok, %{type: :regular, size: size}} when size <= @max -> {:ok, file}
      {:ok, %{type: :regular}} -> {:error, 413, "larger than #{div(@max, 1024 * 1024)}MB"}
      _ -> {:error, 404, "no such file"}
    end
  end

  defp type(file) do
    case MIME.from_path(file) do
      "text/" <> _ = t -> t <> "; charset=utf-8"
      "application/javascript" -> "text/javascript; charset=utf-8"
      t -> t
    end
  end
end
