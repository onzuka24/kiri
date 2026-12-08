#!/usr/bin/env python3
"""Comparison 5: six features by three agents at once, kept apart in git
worktrees and merged, or shared in one kiri session.

usage: python3 tools/parallel_compare.py target/release/kiri <results dir> [--reps N] [--model M] [--only NAME]
       python3 tools/parallel_compare.py --selfcheck <dir>

Runs real Claude Code agents (`claude -p`), so it costs money. Results are
appended to <results dir>/results.jsonl, with the transcript of every agent
and the repository it worked in beside it; a run that is already there is
skipped, so the script can be stopped and started again. `--selfcheck` runs
no agent: it checks the hidden check on the project as it is (it must
fail) and with tools/parallel/solution laid over it (it must pass).

The project is tools/parallel/fixture: a small to-do list program in Python
(standard library only) with its tests, and the specs of six features to
add to it (specs/*.md), with a test file each. They meet in the same places:
the dataclass of a task and its JSON, the options of `add` and `list`, the
line `list` prints, the table of commands in README.md, the Unreleased
section of CHANGELOG.md; and two depend on features of another group
(repeating tasks keep the tags and the priority; search looks in the notes).
The three agents get two features each (GROUPS).

Arms:
    one       one agent adds the six features (Claude Code's own tools)
    worktree  three agents, one group each, each in a git worktree of its
              own (Claude Code's own tools); then the branches are merged one
              after the other, and an agent resolves each merge that stops
              with conflicts
    kiri      three agents, one group each, in one kiri session in deep
              fog (kiri's tools); when all are done, the fog clears and its
              diff is the change
    shared    three agents, one group each, in one directory with Claude
              Code's own tools (no kiri, nothing kept apart)
Every agent may also read with Glob and Grep, and run `python3 -m unittest`
with the test files of its features. Then, in every arm: if
`python3 -m unittest` fails on the result, one more agent is asked to make
it pass (what it costs to put the parts together). Last, the hidden check
(tools/parallel/check.py) says whether the result is right.

Recorded per run: wall time, cost, turns and tool errors of each phase
(work, merge, fix), the merge conflicts (files and hunks), the edits kiri
refused (409), whether the tests passed before the fix, the lines changed,
and each hidden check.
"""
import argparse, json, os, shutil, subprocess, sys, tempfile, threading, time

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import agent_compare as ac   # noqa: E402  (run_agent, Session, rpc, mcp_config, conflicts)

BASE = os.path.join(HERE, "parallel")
FIXTURE = os.path.join(BASE, "fixture")
SOLUTION = os.path.join(BASE, "solution")
CHECK = os.path.join(BASE, "check.py")
FEATURES = {"due": "due dates", "recurring": "repeating tasks", "tags": "tags", "notes": "notes", "priority": "priorities", "search": "search"}
# What each of the three agents adds (its branch in `worktree`).
GROUPS = {"due-recurring": ["due", "recurring"], "tags-notes": ["tags", "notes"], "priority-search": ["priority", "search"]}
ARMS = ["one", "worktree", "kiri", "shared"]
LOOK = ["Glob", "Grep"]
TESTS = "python3 -m unittest:*"
GIT = ["git status:*", "git diff:*", "git log:*", "git add:*", "git commit:*"]
ENV = {**os.environ, "PYTHONDONTWRITEBYTECODE": "1"}

# ---- the repository -----------------------------------------------------

def git(d, *a, check=True):
    r = subprocess.run(["git", *a], cwd=d, capture_output=True, text=True)
    if check and r.returncode:
        raise RuntimeError(f"git {' '.join(a)}: {r.stderr.strip()}")
    return r.stdout

def make_repo(d):
    """The fixture as a git repository with one commit; its hash."""
    shutil.copytree(FIXTURE, d, ignore=shutil.ignore_patterns("__pycache__"))
    git(d, "init", "-q", "-b", "main")
    git(d, "config", "user.name", "comparison")
    git(d, "config", "user.email", "comparison@example.invalid")
    git(d, "add", "-A")
    git(d, "commit", "-q", "-m", "todo 0.3.0")
    return git(d, "rev-parse", "HEAD").strip()

def commit_all(d, message):
    git(d, "add", "-A")
    git(d, "commit", "-q", "-m", message, check=False)   # nothing to commit is fine

def suite(d, tests=()):
    r = subprocess.run([sys.executable, "-m", "unittest", "-q", *tests], cwd=d, capture_output=True, text=True, timeout=120, env=ENV)
    return r.returncode == 0

def verify(d):
    r = subprocess.run([sys.executable, CHECK, FIXTURE], cwd=d, capture_output=True, text=True, timeout=180, env=ENV)
    for line in r.stdout.splitlines():
        if line.startswith("RESULT "):
            return r.returncode == 0, json.loads(line[7:])
    return False, {"check": (r.stdout + r.stderr)[-500:]}

def markers(d, files):
    return sum(sum(1 for l in open(os.path.join(d, p), errors="replace") if l.startswith("<<<<<<< ")) for p in files)

# ---- what the agents are told -------------------------------------------

def specs(features):
    return ", ".join(f"specs/{f}.md" for f in features)

def test_command(features):
    if len(features) == len(FEATURES):
        return "python3 -m unittest"
    return "python3 -m unittest " + " ".join(f"tests.test_{f}" for f in [*features, "core"])

def work_prompt(features, how):
    what = "the six features" if len(features) == len(FEATURES) else "the features"
    job = f"This repository is a small to-do list program (see README.md). Add {what} described in {specs(features)}."
    job += (f" Run the tests with `{test_command(features)}` (exactly that command, nothing else), fix, and run them again until they pass."
            " Do not change the test files that are there; you may add tests. Update README.md and CHANGELOG.md as the specs say.")
    others = [f for f in FEATURES if f not in features]
    if others and how == "worktree":
        job += f" Two other agents are adding {specs(others)} at the same time, each in a copy of its own; their work and yours will be merged afterwards."
    elif others:
        job += (f" Two other agents are adding {specs(others)} at the same time, in these same files: expect the files to change while you work,"
                " and change only what your features need. Their tests may fail while they work; only yours matter to you.")
    if how == "kiri":
        job += " The tests read the files on disk: save your changes (`save: true`, or kiri_save) before you run them."
    return job + " Do not commit. Reply with one short sentence when you are done."

def merge_prompt(branch, files, before):
    """`before`: the features merged already."""
    mine = GROUPS[branch]
    already = f"; what is merged already adds {', '.join(FEATURES[f] for f in before)} ({specs(before)})" if before else ""
    return (f"`git merge {branch}` stopped with conflicts in {', '.join(files)}. The branch adds {' and '.join(FEATURES[f] for f in mine)}"
            f" ({specs(mine)}){already}."
            f" Resolve the conflicts so that every feature merged so far works, and run `{test_command([*before, *mine])}` (exactly that command)"
            " until it passes. Then `git add` the files and `git commit --no-edit`. Do not change the test files that are there."
            " Reply with one short sentence when you are done.")

FIX = ("This repository is a small to-do list program (see README.md). Six features were just added to it at the same time, by different "
       f"people: {specs(FEATURES)}. Now `python3 -m unittest` fails. Find out why and fix it, running `python3 -m unittest` (exactly that command) "
       "until it passes. Do not change the test files that are there. Do not commit. Reply with one short sentence when you are done.")

# ---- running ------------------------------------------------------------

def agents(opts, d, jobs):
    """Run the jobs at once, each (tag, prompt, cwd, tools, mcp config,
    commands). Returns the figures of the phase."""
    out = {}
    def go(tag, prompt, cwd, tools, mcp, commands):
        out[tag] = ac.run_agent(prompt, cwd, tools, os.path.join(d, f"transcript-{tag}.jsonl"), opts.model, mcp, commands, LOOK)
    t = time.time()
    threads = [threading.Thread(target=go, args=j) for j in jobs]
    for th in threads:
        th.start()
    for th in threads:
        th.join()
    # A run that measured the service stops here, not after its merges and
    # integration (3 hours on 2026-12-03, after server errors in the work).
    ac.usable(out.values(), getattr(opts, "stall", 300))
    return phase(out, time.time() - t)

def phase(figures, wall):
    return {"wall_s": round(wall, 1), "cost_usd": round(sum(a["cost_usd"] or 0 for a in figures.values()), 4),
            "turns": sum(a["turns"] or 0 for a in figures.values()), "tool_errors": sum(a["tool_errors"] for a in figures.values()),
            "output_tokens": sum(a["output_tokens"] or 0 for a in figures.values()), "agents": figures}

def merge(opts, d, repo):
    """Merge the feature branches one after the other. A merge that stops
    with conflicts goes to an agent; what it leaves is recorded."""
    merges, figures, t = [], {}, time.time()
    before = []
    for f in GROUPS:
        r = subprocess.run(["git", "merge", "--no-edit", "-q", f], cwd=repo, capture_output=True, text=True)
        files = git(repo, "diff", "--name-only", "--diff-filter=U").split()
        m = {"branch": f, "clean": r.returncode == 0, "files": files, "hunks": markers(repo, files)}
        if r.returncode:
            figures[f] = agents(opts, d, [(f"merge-{f}", merge_prompt(f, files, before), repo, "standard", None, [TESTS, *GIT])])["agents"][f"merge-{f}"]
            if os.path.exists(os.path.join(repo, ".git", "MERGE_HEAD")):
                left = [p for p in git(repo, "diff", "--name-only", "HEAD").split() if os.path.exists(os.path.join(repo, p)) and markers(repo, [p])]
                m["agent_committed"] = False
                if left:   # still conflicted: this branch is not merged
                    git(repo, "merge", "--abort", check=False)
                    m["aborted"] = left
                else:
                    git(repo, "add", "-A")
                    git(repo, "commit", "-q", "--no-edit", check=False)
        merges.append(m)
        if not m.get("aborted"):
            before += GROUPS[f]
    return merges, phase(figures, time.time() - t)

def run(opts, arm, d):
    repo = os.path.join(d, "repo")
    base = make_repo(repo)
    phases, merges, refused = {}, None, None
    t = time.time()
    if arm == "one":
        phases["work"] = agents(opts, d, [("all", work_prompt(list(FEATURES), "one"), repo, "standard", None, [TESTS])])
        commit_all(repo, "Add the six features")
    elif arm == "shared":
        phases["work"] = agents(opts, d, [(g, work_prompt(fs, "shared"), repo, "standard", None, [TESTS]) for g, fs in GROUPS.items()])
        commit_all(repo, "Add the six features")
    elif arm == "worktree":
        trees = {g: os.path.join(d, f"wt-{g}") for g in GROUPS}
        for g, w in trees.items():
            git(repo, "worktree", "add", "-q", "-b", g, w)
        phases["work"] = agents(opts, d, [(g, work_prompt(fs, "worktree"), trees[g], "standard", None, [TESTS]) for g, fs in GROUPS.items()])
        for g, w in trees.items():
            commit_all(w, f"Add {' and '.join(FEATURES[f] for f in GROUPS[g])}")
        merges, phases["merge"] = merge(opts, d, repo)
    else:
        # The socket in a short directory: kiri does not start when its
        # full path is longer than 100 bytes.
        sock = os.path.join(tempfile.mkdtemp(prefix="kiri-p5-"), "k.sock")
        session = ac.Session(opts.kiri, repo, "README.md", sock)
        try:
            ac.rpc(repo, "fog", sock, enter=True)
            mcp = {g: ac.mcp_config(d, f"mcp-{g}.json", ["--socket", sock, "--tools", ",".join(ac.FOG_TOOLS), "--name", g,
                                                          "--log", os.path.join(d, f"bridge-{g}.log")]) for g in GROUPS}
            phases["work"] = agents(opts, d, [(g, work_prompt(fs, "kiri"), repo, "kiri", mcp[g], [TESTS]) for g, fs in GROUPS.items()])
            for x in ac.rpc(repo, "fog", sock, clear=True)["files"]:
                ac.rpc(repo, "save", sock, path=x["path"])
        finally:
            session.close()
            shutil.rmtree(os.path.dirname(sock), ignore_errors=True)
        refused = sum(ac.conflicts(os.path.join(d, f"bridge-{g}.log")) for g in GROUPS)
        commit_all(repo, "Add the six features")
    passed = suite(repo)
    if not passed:
        phases["fix"] = agents(opts, d, [("fix", FIX, repo, "standard", None, [TESTS])])
        commit_all(repo, "Make the tests pass")
    wall = time.time() - t
    correct, checks = verify(repo)
    return {
        "arm": arm, "model": opts.model, "wall_s": round(wall, 1), "cost_usd": round(sum(p["cost_usd"] for p in phases.values()), 4),
        "turns": sum(p["turns"] for p in phases.values()), "tool_errors": sum(p["tool_errors"] for p in phases.values()),
        "correct": correct, "checks": checks, "tests_before_fix": passed, "merges": merges, "refused_409": refused,
        "changed": git(repo, "diff", "--shortstat", base, "HEAD").strip(), "phases": phases,
    }

def selfcheck(base):
    """The hidden check fails on the project as it is and passes with the
    solution; the test file of each feature fails until it is there."""
    os.makedirs(base, exist_ok=True)
    for name, overlay, want in (("base", None, False), ("solution", SOLUTION, True)):
        d = os.path.join(base, f"selfcheck-{name}")
        shutil.rmtree(d, ignore_errors=True)
        make_repo(d)
        if overlay:
            shutil.copytree(overlay, d, dirs_exist_ok=True)
        ok, checks = verify(d)
        visible = {f: suite(d, [f"tests.test_{f}"]) for f in ["core", *FEATURES]}
        print(f"{name}: hidden check passes={ok} (want {want}); visible tests pass: {visible}")
        print(f"    {checks}")
        if ok != want or visible != {f: want or f == "core" for f in visible}:
            sys.exit(1)

def main():
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("kiri", nargs="?")
    ap.add_argument("results", nargs="?")
    ap.add_argument("--reps", type=int, default=3)
    ap.add_argument("--model", default="sonnet")
    ap.add_argument("--only", help="run only the runs whose name contains this (e.g. /kiri/, worktree)")
    ap.add_argument("--timeout", type=float, default=1500, help="seconds an agent may take")
    ap.add_argument("--selfcheck", metavar="DIR", help="check the hidden check in DIR (no agents, no cost)")
    opts = ap.parse_args()
    if opts.selfcheck:
        return selfcheck(opts.selfcheck)
    if not opts.results:
        ap.error("give the kiri to use and a directory for the results")
    # The agents use the kiri of each run, never the one this was started from.
    os.environ.pop("KIRI_SOCKET", None)
    ac.AGENT_TIMEOUT = opts.timeout
    opts.kiri = os.path.abspath(shutil.which(opts.kiri) or opts.kiri)
    os.makedirs(opts.results, exist_ok=True)
    log = os.path.join(opts.results, "results.jsonl")
    done = {json.loads(l)["name"] for l in open(log)} if os.path.exists(log) else set()
    # Interleave the arms, so that the time of day does not favour one.
    for rep in range(1, opts.reps + 1):
        for arm in ARMS:
            name = f"parallel/{arm}/{rep}"
            if name in done or (opts.only and opts.only not in name):
                continue
            d = os.path.join(opts.results, name.replace("/", "-"))
            shutil.rmtree(d, ignore_errors=True)
            os.makedirs(d)
            print(f"{time.strftime('%H:%M:%S')} {name} ...", flush=True)
            try:
                r = run(opts, arm, d)
                ac.usable([a for p in r["phases"].values() for a in p["agents"].values()])
            except ac.Unusable as e:
                sys.exit(f"    stopped, nothing recorded: {e} (the run is left in {d})")
            r["name"] = name
            with open(log, "a") as f:
                f.write(json.dumps(r, ensure_ascii=False) + "\n")
            hunks = sum(m["hunks"] for m in r["merges"]) if r["merges"] else "-"
            print(f"    {r['wall_s']}s  ${r['cost_usd']}  correct {r['correct']}  tests before fix {r['tests_before_fix']}"
                  f"  merge hunks {hunks}  409 {r['refused_409'] if r['refused_409'] is not None else '-'}  {r['changed']}", flush=True)
            if not r["correct"]:
                print(f"    {r['checks']}", flush=True)

if __name__ == "__main__":
    main()
