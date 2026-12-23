defmodule KiriHubWeb.WorkLogController do
  @moduledoc """
  `/worklog.csv?t=…&from=YYYY-MM-DD&to=YYYY-MM-DD` (#255): the task
  manager's work log as CSV (`KiriHub.Tasks.csv/2`), downloaded from the
  task manager's panel on `/all`. Only for the person at this machine's
  key (the router has checked the key, `KiriHubWeb.Guard.token/2`), as
  the panel is. `from` is the first of this month and `to` today when
  left out (local days, both in), as my-task-manager's export script.
  With `raw=1` (#257), the segments as recorded instead, a row each
  (`KiriHub.Tasks.raw/2`), in `work-log-raw-….csv`.
  """

  import Plug.Conn

  alias KiriHub.Tasks.WorkLog

  def init(opts), do: opts

  def call(conn, _opts) do
    p = conn.query_params
    today = WorkLog.local().day.(System.os_time(:millisecond))

    with true <- match?(%{name: "local"}, conn.assigns[:invite]) || {:error, 403, "only the person at this machine"},
         true <- KiriHub.Tasks.running?() || {:error, 404, "this hub has no task manager (the hub of every kiri has)"},
         {:ok, from} <- date(p["from"], Date.beginning_of_month(today)),
         {:ok, to} <- date(p["to"], today),
         true <- Date.compare(from, to) != :gt || {:error, 400, "from (#{from}) is after to (#{to})"},
         raw = p["raw"] == "1",
         {:ok, csv} <- if(raw, do: KiriHub.Tasks.raw(from, to), else: KiriHub.Tasks.csv(from, to)) do
      name = if raw, do: "work-log-raw-#{from}-#{to}.csv", else: "work-log-#{from}-#{to}.csv"

      conn
      |> put_resp_header("content-type", "text/csv; charset=utf-8")
      |> put_resp_header("content-disposition", ~s(attachment; filename="#{name}"))
      |> put_resp_header("x-content-type-options", "nosniff")
      |> put_resp_header("referrer-policy", "no-referrer")
      |> put_resp_header("cache-control", "no-store")
      |> send_resp(200, csv)
    else
      {:error, status, text} ->
        conn
        |> put_resp_content_type("text/plain")
        |> send_resp(status, text <> "\n")
    end
  end

  defp date(v, default) when v in [nil, ""], do: {:ok, default}

  defp date(v, _) do
    case Date.from_iso8601(v) do
      {:ok, d} -> {:ok, d}
      _ -> {:error, 400, "not a date (YYYY-MM-DD): #{v}"}
    end
  end
end
