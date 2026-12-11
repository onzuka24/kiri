#!/usr/bin/env python3
"""Comparison 6, E2 (#209): how long kiri's own pull requests stayed broken, from their history

Since 2026-12-01 CI does not run while a pull request is a draft (agents push at
every kiri_commit). This measures what that costs: every commit of every pull
request is checked again here, and set against what CI really ran.

What a commit is checked with (`--what`):
  ci     (the default) the commands of CI's test and compat jobs in that
         commit's .github/workflows/ci.yml that run here: cargo's (clippy and
         the tests, with and without the features) and the tests of the tools
         (tools/*_test.py); not the differential test against Vim and Neovim
         (vim_compat.py, a minute a commit), the installs, nor the hub's
         workflow (its failures are counted from CI's runs)
  basic  `cargo clippy --all-targets -- -D warnings` and `cargo test` only

usage:
  python3 tools/ci_history.py collect <dir> [--since 2026-11-20]
      the pull requests, their commits, ready/draft events and CI runs (gh),
      and a mirror clone of the repository in <dir>/repo.git
  python3 tools/ci_history.py check <dir> [--what ci] [-j 2] [--jobs-per-build 4] [--prs 142,183]
      every commit, each worker in a worktree and a target directory of its
      own under <dir> (the working tree of this checkout and its target/ are
      not touched); results go to <dir>/checks-<what>.jsonl, and a second
      call goes on where the first stopped
  python3 tools/ci_history.py report <dir> [--what ci]

A commit whose diff from its parent touches only files the checks do not read
(SKIP) takes its parent's result instead of being checked (`inherited`). A
step that fails is run once more: if it then passes, it counts as passing and
the commit's `flaky` is set. The terminal's environment (COLORTERM, ...) is not
passed on: CI has none.

Periods are by when the pull request was opened: before 2026-12-01 (JST) CI ran
at every push, from then on not while it is a draft.
"""
import argparse
import concurrent.futures
import datetime as dt
import json
import os
import re
import subprocess
import sys
import threading
import time

SKIP = {"basic": ("docs/", "hub/", "tools/", ".github/", ".kiri/", ".claude-plugin/", ".gitignore"),
        "ci": ("docs/", "hub/", "tools/tla/", ".kiri/", ".claude-plugin/", ".gitignore", ".github/workflows/hub.yml",
               ".github/workflows/tla.yml", ".github/workflows/release.yml")}
BASIC = ["cargo clippy --all-targets -- -D warnings", "cargo test"]
BOUNDARY = "2026-11-30T15:00:00Z"   # 2026-12-01 00:00 JST
STEP_S = 1500
# A command of ci.yml that runs here (as the whole line, or in a `- run:`).
STEP = re.compile(r"^(?:-\s*)?(?:run:\s*)?((?:for \w+ in [^;]+; do )?(?:cargo (?:test|clippy|build)\b|python3 tools/\S+_test\.py\b).*)$")
# What the terminal tells kiri, which CI does not have: some of the older
# screen tests compare colours that 'termguicolors' (from COLORTERM) changes.
TERMINAL = {"COLORTERM", "TERM", "TERM_PROGRAM", "TERM_PROGRAM_VERSION", "KITTY_WINDOW_ID"}
TAIL = 40


def gh(*args):
    return subprocess.run(["gh", *args], capture_output=True, text=True, check=True).stdout


def gh_pages(path):
    """All pages of a list endpoint, flattened."""
    pages = json.loads(gh("api", "--paginate", "--slurp", path))
    out = []
    for p in pages:
        out.extend(p["workflow_runs"] if isinstance(p, dict) and "workflow_runs" in p else p)
    return out


def when(s):
    return dt.datetime.fromisoformat(s.replace("Z", "+00:00"))


def collect(opts):
    os.makedirs(opts.dir, exist_ok=True)
    repo = json.loads(gh("repo", "view", "--json", "nameWithOwner"))["nameWithOwner"]
    prs = json.loads(gh("pr", "list", "--state", "all", "--limit", "1000", "--search", f"created:>={opts.since}",
                        "--json", "number,title,createdAt,mergedAt,closedAt,state,headRefName,baseRefName,isDraft"))
    prs.sort(key=lambda p: p["number"])
    for p in prs:
        n = p["number"]
        p["commits"] = [{"sha": c["sha"], "parents": [x["sha"] for x in c["parents"]],
                         "at": c["commit"]["committer"]["date"], "message": c["commit"]["message"].split("\n")[0]}
                        for c in gh_pages(f"repos/{repo}/pulls/{n}/commits?per_page=100")]
        p["events"] = [{"event": e["event"], "at": e["created_at"]}
                       for e in gh_pages(f"repos/{repo}/issues/{n}/timeline?per_page=100")
                       if e.get("event") in ("ready_for_review", "convert_to_draft")]
        print(f"#{n}: {len(p['commits'])} commits, {len(p['events'])} ready/draft events", flush=True)
    since = opts.since
    runs = [{"id": r["id"], "workflow": r["name"], "event": r["event"], "branch": r["head_branch"], "sha": r["head_sha"],
             "status": r["status"], "conclusion": r["conclusion"], "created": r["created_at"], "updated": r["updated_at"],
             "started": r.get("run_started_at"), "prs": [x["number"] for x in r.get("pull_requests") or []]}
            for r in gh_pages(f"repos/{repo}/actions/runs?per_page=100&created=%3E%3D{since}")]
    print(f"{len(runs)} workflow runs", flush=True)
    json.dump({"repo": repo, "since": since, "collected": dt.datetime.now(dt.timezone.utc).isoformat(),
               "prs": prs, "runs": runs}, open(os.path.join(opts.dir, "history.json"), "w"), indent=1)
    mirror = os.path.join(opts.dir, "repo.git")
    if os.path.exists(mirror):
        subprocess.run(["git", "-C", mirror, "remote", "update", "--prune"], check=True)
    else:
        subprocess.run(["gh", "repo", "clone", repo, mirror, "--", "--mirror"], check=True)


def run(cmd, cwd, env, limit):
    t = time.time()
    try:
        p = subprocess.run(cmd, cwd=cwd, env=env, capture_output=True, text=True, timeout=limit)
        code, out = p.returncode, p.stdout + p.stderr
    except subprocess.TimeoutExpired as e:
        code, out = "timeout", (e.stdout or b"").decode(errors="replace") + (e.stderr or b"").decode(errors="replace")
    return code, round(time.time() - t, 1), "\n".join(out.splitlines()[-TAIL:])


def ci_steps(mirror, sha):
    """The commands of CI at `sha` that run here (see `--what ci`), in order."""
    yml = subprocess.run(["git", "-C", mirror, "show", f"{sha}:.github/workflows/ci.yml"],
                         capture_output=True, text=True).stdout
    out = []
    for line in yml.splitlines():
        m = STEP.match(line.strip())
        if m and "vim_compat" not in m.group(1) and m.group(1) not in out:
            out.append(m.group(1))
    return out


def check(opts):
    h = json.load(open(os.path.join(opts.dir, "history.json")))
    mirror = os.path.join(opts.dir, "repo.git")
    path = os.path.join(opts.dir, f"checks-{opts.what}.jsonl")
    skip = SKIP[opts.what]
    results = {}
    if os.path.exists(path):
        for line in open(path):
            r = json.loads(line)
            results[r["sha"]] = r
    lock = threading.Lock()
    # One queue entry per pull request, in commit order, so that a commit's
    # parent is checked before it and the worktree moves a few files at a time.
    todo = [p for p in h["prs"] if p["commits"] and (not opts.prs or p["number"] in opts.prs)]

    def changed(parent, sha):
        out = subprocess.run(["git", "-C", mirror, "diff", "--name-only", parent, sha],
                             capture_output=True, text=True, check=True).stdout
        return [f for f in out.splitlines() if f]

    def worker(w, prs):
        wt, target = os.path.join(opts.dir, f"wt{w}"), os.path.join(opts.dir, f"target{w}")
        if not os.path.exists(wt):
            subprocess.run(["git", "-C", mirror, "worktree", "add", "--detach", wt], check=True,
                           capture_output=True)
        env = {k: v for k, v in os.environ.items() if not k.startswith(("KIRI_", "CARGO_TARGET")) and k not in TERMINAL}
        env.update(CARGO_TARGET_DIR=target, CARGO_BUILD_JOBS=str(opts.jobs_per_build),
                   XDG_STATE_HOME=os.path.join(opts.dir, f"state{w}"), CARGO_TERM_COLOR="never")
        for p in prs:
            for c in p["commits"]:
                sha = c["sha"]
                with lock:
                    if sha in results:
                        continue
                parent = c["parents"][0] if c["parents"] else None
                with lock:
                    base = results.get(parent)
                if base and all(f.startswith(skip) for f in changed(parent, sha)):
                    r = {"sha": sha, "pr": p["number"], "ok": base["ok"], "why": base["why"], "inherited": parent}
                else:
                    subprocess.run(["git", "-C", wt, "checkout", "-q", "-f", "--detach", sha], check=True)
                    subprocess.run(["git", "-C", wt, "clean", "-q", "-fdx"], check=True)
                    # The tests of ci.yml run `target/release/kiri`, built in the
                    # worktree's own target in CI; here the build is in `target`.
                    os.symlink(target, os.path.join(wt, "target"))
                    steps, why, flaky = [], [], False
                    for cmd in BASIC if opts.what == "basic" else ci_steps(mirror, sha):
                        res = run(["nice", "-n", "10", "sh", "-c", cmd], wt, env, STEP_S)
                        again = run(["nice", "-n", "10", "sh", "-c", cmd], wt, env, STEP_S) if res[0] != 0 else None
                        passed = res[0] == 0 or (again is not None and again[0] == 0)
                        flaky |= res[0] != 0 and passed
                        if not passed:
                            why.append(cmd)
                        steps.append({"cmd": cmd, "code": res[0], "s": res[1], "tail": res[2] if res[0] else "",
                                      "again": None if again is None else again[0]})
                    r = {"sha": sha, "pr": p["number"], "ok": not why, "why": why, "flaky": flaky, "steps": steps}
                with lock:
                    results[sha] = r
                    with open(path, "a") as f:
                        f.write(json.dumps(r) + "\n")
                    print(f"#{p['number']} {sha[:7]} {'ok' if r['ok'] else 'BROKEN ' + ','.join(r['why'])}"
                          f"{' (inherited)' if r.get('inherited') else ''}{' (flaky)' if r.get('flaky') else ''}"
                          f"  [{len(results)}]", flush=True)

    # Hand out the pull requests round-robin, the largest first.
    todo.sort(key=lambda p: -len(p["commits"]))
    shares = [todo[i::opts.j] for i in range(opts.j)]
    with concurrent.futures.ThreadPoolExecutor(opts.j) as ex:
        for f in [ex.submit(worker, i, s) for i, s in enumerate(shares)]:
            f.result()


def hours(seconds):
    return round(seconds / 3600, 2)


def report(opts):
    h = json.load(open(os.path.join(opts.dir, "history.json")))
    results = {}
    for line in open(os.path.join(opts.dir, f"checks-{opts.what}.jsonl")):
        r = json.loads(line)
        results[r["sha"]] = r
    now = when(h["collected"])
    periods = {"before": "PRs opened 11-20..11-30 (CI at every push)",
               "after": "PRs opened 12-01.. (no CI while a draft)"}
    stats = {k: {"prs": 0, "commits": 0, "checked": 0, "broken": 0, "broken_mid": 0, "broken_last": 0,
                 "head_broken_s": 0, "head_broken_draft_s": 0, "open_s": 0, "streaks": [], "ready": 0,
                 "ready_fail": 0, "ready_fail_prs": [], "runs": {}, "flaky": 0, "missing": 0, "failed_steps": {}}
             for k in periods}
    per_pr = []
    for p in h["prs"]:
        if not p["commits"]:
            continue
        k = "before" if p["createdAt"] < BOUNDARY else "after"
        s = stats[k]
        s["prs"] += 1
        end = when(p["mergedAt"] or p["closedAt"]) if (p["mergedAt"] or p["closedAt"]) else now
        # Draft or not over time: a ready_for_review event means it was a draft before.
        events = sorted(p["events"], key=lambda e: e["at"])
        draft_at_start = bool(events and events[0]["event"] == "ready_for_review") or (not events and p["isDraft"])

        def draft_spans():
            spans, draft, t = [], draft_at_start, when(p["createdAt"])
            for e in events:
                if draft:
                    spans.append((t, when(e["at"])))
                draft, t = e["event"] == "convert_to_draft", when(e["at"])
            if draft:
                spans.append((t, end))
            return spans
        drafts = draft_spans()

        def overlap(a, b, spans):
            return sum(max(0, (min(b, y) - max(a, x)).total_seconds()) for x, y in spans)
        cs = p["commits"]
        rows, streak = [], None
        s["open_s"] += max(0, (end - when(cs[0]["at"])).total_seconds())
        for i, c in enumerate(cs):
            r = results.get(c["sha"])
            s["commits"] += 1
            if r is None:
                s["missing"] += 1
                rows.append({"sha": c["sha"][:7], "ok": None})
                continue
            s["checked"] += 1
            s["flaky"] += bool(r.get("flaky"))
            a = when(c["at"])
            b = when(cs[i + 1]["at"]) if i + 1 < len(cs) else end
            b = max(a, b)
            if not r["ok"]:
                s["broken"] += 1
                for cmd in r["why"]:
                    s["failed_steps"][cmd] = s["failed_steps"].get(cmd, 0) + 1
                s["broken_last" if i + 1 == len(cs) else "broken_mid"] += 1
                s["head_broken_s"] += (b - a).total_seconds()
                s["head_broken_draft_s"] += overlap(a, b, drafts)
                if streak is None:
                    streak = {"pr": p["number"], "commits": 0, "from": a}
                streak["commits"] += 1
                streak["to"] = b
            elif streak is not None:
                s["streaks"].append(streak)
                streak = None
            rows.append({"sha": c["sha"][:7], "ok": r["ok"], "why": r["why"], "at": c["at"]})
        if streak is not None:
            s["streaks"].append(streak)
        # CI: the runs of this pull request's branch while it was open.
        mine = [r for r in h["runs"] if r["branch"] == p["headRefName"]
                and when(p["createdAt"]) - dt.timedelta(minutes=5) <= when(r["created"]) <= end + dt.timedelta(minutes=5)]
        for r in mine:
            key = f"{r['workflow']}: {r['conclusion'] or r['status']}"
            s["runs"][key] = s["runs"].get(key, 0) + 1
        for e in events:
            if e["event"] != "ready_for_review":
                continue
            t = when(e["at"])
            at_ready = [r for r in mine if r["workflow"] == "CI" and abs((when(r["created"]) - t).total_seconds()) <= 120]
            if at_ready:
                s["ready"] += 1
                if any(r["conclusion"] == "failure" for r in at_ready):
                    s["ready_fail"] += 1
                    s["ready_fail_prs"].append(p["number"])
        per_pr.append({"pr": p["number"], "period": k, "commits": len(cs),
                       "broken": sum(1 for x in rows if x["ok"] is False),
                       "last_ok": rows[-1]["ok"], "ci_runs": len(mine)})
    out = {"periods": {}, "prs": per_pr}
    for k, s in stats.items():
        st = s["streaks"]
        out["periods"][k] = {
            "what": periods[k], "prs": s["prs"], "commits": s["commits"], "checked": s["checked"],
            "missing": s["missing"], "flaky": s["flaky"], "failed_steps": s["failed_steps"],
            "broken": s["broken"], "broken_share": round(s["broken"] / s["checked"], 3) if s["checked"] else None,
            "broken_mid": s["broken_mid"], "broken_last": s["broken_last"],
            "head_broken_h": hours(s["head_broken_s"]), "head_broken_while_draft_h": hours(s["head_broken_draft_s"]),
            "open_h": hours(s["open_s"]),
            "streaks": len(st), "streak_commits_max": max((x["commits"] for x in st), default=0),
            "streak_h_max": hours(max(((x["to"] - x["from"]).total_seconds() for x in st), default=0)),
            "streak_h_median": hours(sorted((x["to"] - x["from"]).total_seconds() for x in st)[len(st) // 2]) if st else 0,
            "ready_events_with_ci": s["ready"], "ready_ci_failed": s["ready_fail"], "ready_ci_failed_prs": s["ready_fail_prs"],
            "ci_runs": dict(sorted(s["runs"].items())), "ci_runs_total": sum(s["runs"].values()),
        }
    json.dump(out, open(os.path.join(opts.dir, f"report-{opts.what}.json"), "w"), indent=1)
    for k, v in out["periods"].items():
        print(f"== {v['what']}")
        for key, val in v.items():
            if key != "what":
                print(f"  {key}: {val}")


def main():
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("command", choices=["collect", "check", "report"])
    ap.add_argument("dir")
    ap.add_argument("--since", default="2026-11-20")
    ap.add_argument("--what", choices=["ci", "basic"], default="ci", help="what a commit is checked with")
    ap.add_argument("-j", type=int, default=2, help="commits checked at once")
    ap.add_argument("--jobs-per-build", type=int, default=4)
    ap.add_argument("--prs", type=lambda s: [int(x) for x in s.split(",")], help="check only these pull requests")
    opts = ap.parse_args()
    opts.dir = os.path.abspath(opts.dir)
    {"collect": collect, "check": check, "report": report}[opts.command](opts)


if __name__ == "__main__":
    sys.exit(main())
