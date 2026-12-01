defmodule KiriHubWeb.FileController do
  @moduledoc """
  `/file?t=…&path=…` (#179): an image of kiri's working tree, for the
  documents' page (`KiriHubWeb.DocLive`), as it is on the disk. The router
  has checked the key (`KiriHubWeb.Guard.token/2`); here, `path` must be
  under the directory of the kiri the URL names (`s`, #153,
  `KiriHubWeb.Pick`; else the one the hub puts first) (symbolic links
  followed, `:filelib.safe_relative_path/2`), a file of at most
  `#{10 * 1024 * 1024}` bytes, and an image by its first bytes, not its
  name: PNG, JPEG, GIF, WebP or SVG.

  An SVG can hold scripts. The page loads it with `<img>`, where none
  runs; opened by itself, its `Content-Security-Policy` (`sandbox`, no
  script) keeps them from running too.
  """

  import Plug.Conn

  alias KiriHub.Kiri.Session

  @max 10 * 1024 * 1024

  def init(opts), do: opts

  def call(conn, _opts) do
    with {:ok, cwd} <- cwd(conn.query_params),
         {:ok, file} <- under(conn.query_params["path"], cwd),
         {:ok, bytes} <- read(file),
         {:ok, type} <- kind(bytes) do
      conn
      |> put_resp_header("content-type", type)
      |> put_resp_header("content-security-policy", "default-src 'none'; style-src 'unsafe-inline'; sandbox")
      |> put_resp_header("x-content-type-options", "nosniff")
      |> put_resp_header("referrer-policy", "no-referrer")
      |> put_resp_header("cache-control", "no-store")
      |> send_resp(200, bytes)
    else
      {:error, status, text} ->
        conn
        |> put_resp_content_type("text/plain")
        |> send_resp(status, text <> "\n")
    end
  end

  defp cwd(params) do
    with {_, sock} when is_binary(sock) <- KiriHubWeb.Pick.session(params),
         [{session, _}] <- Registry.lookup(KiriHub.Kiri.Registry, sock),
         cwd when is_binary(cwd) and cwd != "" <- Session.snapshot(session).state["cwd"] do
      {:ok, cwd}
    else
      _ -> {:error, 404, "no kiri session"}
    end
  end

  defp under(path, cwd) when is_binary(path) and path != "" do
    rel = Path.relative_to(Path.expand(path, cwd), cwd)

    case Path.type(rel) == :relative and :filelib.safe_relative_path(rel, cwd) do
      safe when is_binary(safe) or is_list(safe) -> {:ok, Path.join(cwd, safe)}
      _ -> {:error, 403, "only the files under kiri's directory"}
    end
  end

  defp under(_, _), do: {:error, 400, "the URL needs the file's path"}

  defp read(file) do
    case File.stat(file) do
      {:ok, %{type: :regular, size: size}} when size <= @max ->
        case File.read(file) do
          {:ok, bytes} when byte_size(bytes) <= @max -> {:ok, bytes}
          {:ok, _} -> too_large()
          _ -> {:error, 404, "no such file"}
        end

      {:ok, %{type: :regular}} ->
        too_large()

      _ ->
        {:error, 404, "no such file"}
    end
  end

  defp too_large, do: {:error, 413, "larger than #{div(@max, 1024 * 1024)}MB"}

  @doc "The media type of an image by its first bytes, as kiri's `imagefile::sniff` (with SVG), or an error."
  def kind(<<0x89, "PNG\r\n", 0x1A, "\n", _::binary>>), do: {:ok, "image/png"}
  def kind(<<0xFF, 0xD8, 0xFF, _::binary>>), do: {:ok, "image/jpeg"}
  def kind(<<"GIF8", v, "a", _::binary>>) when v in [?7, ?9], do: {:ok, "image/gif"}
  def kind(<<"RIFF", _::binary-4, "WEBP", _::binary>>), do: {:ok, "image/webp"}

  def kind(bytes) do
    if svg?(bytes), do: {:ok, "image/svg+xml"}, else: {:error, 415, "not an image (PNG, JPEG, GIF, WebP or SVG)"}
  end

  # An SVG: its first element is `<svg`, after an XML declaration,
  # comments and a doctype, if any.
  defp svg?(bytes) do
    head = bytes |> binary_part(0, min(byte_size(bytes), 4096)) |> String.trim_leading("﻿")
    Regex.match?(~r/\A\s*(<\?xml[^>]*\?>\s*)?(<!--.*?-->\s*|<!DOCTYPE[^>]*>\s*)*<svg[\s>]/s, head)
  end
end
