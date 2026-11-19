#!/usr/bin/env python3
"""Compare how fast AI agents edit with and without kiri.

usage: python3 tools/agent_compare.py target/release/kiri <results dir> [--only NAME] [--reps N] [--model M]

Runs real Claude Code agents (`claude -p`), so it costs money: about 27 agent
runs by default. Results are appended to <results dir>/results.jsonl, with
the transcript of every agent beside it; a run that is already there is
skipped, so the script can be stopped and started again.

Comparison 1: one agent, the same task with two sets of tools
    standard    Claude Code's own Read / Edit / Write
    kiri        the kiri MCP tools only (tools/kiri_mcp.py --embed)
  on three tasks: one fix in a 30-line file, a rename with 6 call sites in a
  300-line file, and the same small change in 20 places of a 1500-line file.

Comparison 2: one job in three parts, in one file
    one-agent       one agent does all three parts (standard tools)
    three-kiri      three agents at once in one kiri session (--listen)
    three-standard  three agents at once with the standard tools
    three-kiri-commit  as three-kiri, in a git repository: each agent also
                    commits its own functions (kiri_commit). Checked: three
                    commits, each touching only that agent's functions

Each run is checked by a test the agents do not see. What is recorded: wall
time, turns, cost, tokens, tool calls and failed tool calls (for kiri, the
conflicts the bridge reports), and whether the result is right.
"""
import argparse, json, os, pty, select, shutil, subprocess, sys, textwrap, threading, time

HERE = os.path.dirname(os.path.abspath(__file__))
BRIDGE = os.path.join(HERE, "kiri_mcp.py")
KIRI_TOOLS = ["kiri_list_buffers", "kiri_read", "kiri_replace", "kiri_substitute", "kiri_edit", "kiri_insert", "kiri_search", "kiri_save", "kiri_commit", "kiri_wait_changes"]
DONE = "The task is done when the file on disk holds the change. Do not run anything. Reply with one short sentence when you are done."

# ---- the tasks ---------------------------------------------------------

def task_small(d):
    """One wrong line in a 30-line file."""
    src = textwrap.dedent('''\
        """Small statistics helpers."""


        def mean(values):
            """Arithmetic mean of a non-empty list."""
            return sum(values) / len(values)


        def median(values):
            """Median of a non-empty list (the mean of the two middle values
            when the list has an even number of them)."""
            ordered = sorted(values)
            mid = len(ordered) // 2
            if len(ordered) % 2 == 1:
                return ordered[mid]
            return ordered[mid]


        def spread(values):
            """Difference between the largest and the smallest value."""
            return max(values) - min(values)


        def describe(values):
            """A one-line summary."""
            return f"n={len(values)} mean={mean(values):.2f} median={median(values):.2f} spread={spread(values)}"


        if __name__ == "__main__":
            print(describe([3, 1, 4, 1, 5, 9, 2, 6]))
        ''')
    open(os.path.join(d, "stats.py"), "w").write(src)
    prompt = f"stats.py in the current directory has a bug: median() is wrong for a list with an even number of values (see its docstring). Fix it. {DONE}"
    check = "import stats\nassert stats.median([1, 2, 3, 4]) == 2.5\nassert stats.median([5, 1, 3]) == 3\nassert stats.mean([1, 2, 3]) == 2\nassert stats.spread([4, 9, 1]) == 8\n"
    return prompt, check


def task_rename(d):
    """Rename a function used in 6 places of a 300-line file."""
    parts = ['"""Order handling."""\n', "TAX = 0.1\n\n"]
    parts.append('def calc_total(items):\n    """Sum of price * quantity over the items."""\n    return sum(i["price"] * i["qty"] for i in items)\n\n')
    callers = {7: "    subtotal = calc_total(order['items'])\n    return subtotal * (1 + TAX)\n",
               15: "    return calc_total(order['items']) > limit\n",
               22: "    totals = [calc_total(o['items']) for o in orders]\n    return max(totals) if totals else 0\n",
               30: "    return sum(calc_total(o['items']) for o in orders) / max(len(orders), 1)\n",
               38: "    before = calc_total(order['items'])\n    return before - min(before, coupon)\n",
               44: "    return sorted(orders, key=lambda o: calc_total(o['items']))\n"}
    for n in range(48):
        if n in callers:
            parts.append(f"def step_{n:02d}(order=None, orders=(), limit=0, coupon=0):\n    \"\"\"Step {n} of the pipeline.\"\"\"\n{callers[n]}\n")
        else:
            parts.append(f"def step_{n:02d}(value):\n    \"\"\"Step {n} of the pipeline.\"\"\"\n    result = value + {n}\n    if result % 2 == 0:\n        result //= 2\n    return result\n\n")
    open(os.path.join(d, "orders.py"), "w").write("\n".join(parts))
    prompt = f"In orders.py in the current directory, rename the function calc_total to compute_total, everywhere it is defined or used. Change nothing else. {DONE}"
    check = textwrap.dedent('''\
        import orders
        src = open("orders.py").read()
        assert "calc_total" not in src and src.count("compute_total") == 7, src.count("compute_total")
        o = {"items": [{"price": 10, "qty": 2}, {"price": 5, "qty": 1}]}
        assert orders.compute_total(o["items"]) == 25
        assert abs(orders.step_07(order=o) - 27.5) < 1e-9
        assert orders.step_15(order=o, limit=20) is True
        assert orders.step_22(orders=[o, {"items": []}]) == 25
        assert orders.step_38(order=o, coupon=5) == 20
        assert orders.step_00(4) == 2 and orders.step_01(4) == 5
        ''')
    return prompt, check


MARKED = [3, 8, 12, 17, 21, 26, 30, 35, 41, 44, 52, 57, 63, 68, 71, 77, 82, 86, 91, 97]

def task_many(d):
    """The same small change in 20 of the 100 functions of a 1500-line file."""
    parts = ['"""Handlers. A handler marked "Must reject negative values." has to raise\nValueError("negative value") for a negative argument, before doing anything else."""\n']
    for n in range(100):
        mark = "\n\n    Must reject negative values." if n in MARKED else ""
        parts.append(
            f"def handle_{n:03d}(value):\n"
            f'    """Handler {n}: scale, shift and clamp a value.{mark}\n    """\n'
            f"    scaled = value * {n % 7 + 1}\n"
            f"    shifted = scaled + {n}\n"
            f"    if shifted > 10_000:\n"
            f"        shifted = 10_000\n"
            f"    steps = []\n"
            f"    for k in range(3):\n"
            f"        steps.append(shifted + k)\n"
            f"    last = steps[-1]\n"
            f"    return last\n\n"
        )
    open(os.path.join(d, "handlers.py"), "w").write("\n".join(parts))
    shutil.copy(os.path.join(d, "handlers.py"), os.path.join(d, ".handlers_before.py"))
    prompt = (f"In handlers.py in the current directory, some handlers have \"Must reject negative values.\" in their docstring, "
              f"but none of them checks yet. Make every one of those handlers raise ValueError(\"negative value\") when value < 0, as its "
              f"first statement after the docstring. Do not change the other handlers. {DONE}")
    check = textwrap.dedent(f'''\
        import importlib.util, inspect
        def load(path, name):
            spec = importlib.util.spec_from_file_location(name, path); m = importlib.util.module_from_spec(spec); spec.loader.exec_module(m); return m
        new, old = load("handlers.py", "new"), load(".handlers_before.py", "old")
        marked = {MARKED!r}
        for n in range(100):
            f, g = getattr(new, f"handle_{{n:03d}}"), getattr(old, f"handle_{{n:03d}}")
            assert f(5) == g(5), n
            if n in marked:
                try:
                    f(-1)
                    raise AssertionError(f"handle_{{n:03d}} does not reject")
                except ValueError as e:
                    assert str(e) == "negative value", (n, str(e))
            else:
                assert inspect.getsource(f) == inspect.getsource(g), f"handle_{{n:03d}} was changed"
                assert f(-1) == g(-1)
        ''')
    return prompt, check


GROUPS = {
    "parsing": ["parse_line", "parse_quantity", "parse_file"],
    "computing": ["total_value", "low_stock", "restock_cost"],
    "formatting": ["format_money", "format_row", "format_report"],
}

def task_inventory(d):
    """Nine functions to write, in three groups of one file."""
    src = textwrap.dedent('''\
        """Inventory: parse stock lines, compute figures, format a report.

        An item is a dict {"name": str, "qty": int, "price": float}.
        """

        # ---- parsing ---------------------------------------------------------


        def parse_quantity(text):
            """The integer in `text`, which may have blanks around it and a
            trailing "pcs" (as in " 12 pcs "). Raise ValueError if it is negative."""
            raise NotImplementedError


        def parse_line(line):
            """An item from a line "name,quantity,price", e.g. "bolt, 12 pcs, 0.25"
            gives {"name": "bolt", "qty": 12, "price": 0.25}. The name is stripped
            of blanks; the quantity goes through parse_quantity."""
            raise NotImplementedError


        def parse_file(text):
            """The items of a text with one line per item. Blank lines and lines
            that start with "#" are skipped."""
            raise NotImplementedError


        # ---- computing -------------------------------------------------------


        def total_value(items):
            """Sum of qty * price over the items, rounded to 2 decimals."""
            raise NotImplementedError


        def low_stock(items, threshold=5):
            """Names of the items with qty below `threshold`, sorted by name."""
            raise NotImplementedError


        def restock_cost(items, target=10):
            """What it costs to bring every item with qty below `target` up to
            `target`: the sum of (target - qty) * price, rounded to 2 decimals."""
            raise NotImplementedError


        # ---- formatting ------------------------------------------------------


        def format_money(amount):
            """`amount` with a dollar sign, thousands separators and 2 decimals:
            1234.5 gives "$1,234.50"."""
            raise NotImplementedError


        def format_row(item):
            """One line for an item: the name left-aligned in 12 columns, the
            quantity right-aligned in 5, then a blank and format_money(price)."""
            raise NotImplementedError


        def format_report(items):
            """format_row for every item, one per line, then a line
            "TOTAL " followed by format_money of the sum of qty * price."""
            raise NotImplementedError
        ''')
    open(os.path.join(d, "inventory.py"), "w").write(src)
    check = textwrap.dedent('''\
        import inventory as inv
        ok = {}
        def t(name, fn):
            try:
                fn(); ok[name] = True
            except Exception as e:
                ok[name] = False; print("FAIL", name, repr(e))
        items = [{"name": "bolt", "qty": 12, "price": 0.25}, {"name": "nut", "qty": 3, "price": 0.1}, {"name": "gear", "qty": 1, "price": 1500.0}]
        def neg():
            try: inv.parse_quantity("-1")
            except ValueError: return
            raise AssertionError("negative accepted")
        t("parse_quantity", lambda: (neg(), _eq(inv.parse_quantity(" 12 pcs "), 12), _eq(inv.parse_quantity("7"), 7)))
        t("parse_line", lambda: _eq(inv.parse_line("bolt, 12 pcs, 0.25"), {"name": "bolt", "qty": 12, "price": 0.25}))
        t("parse_file", lambda: _eq(inv.parse_file("# stock\\nbolt,12,0.25\\n\\nnut, 3 pcs ,0.1\\n"), items[:2]))
        t("total_value", lambda: _eq(inv.total_value(items), 1503.3))
        t("low_stock", lambda: (_eq(inv.low_stock(items), ["gear", "nut"]), _eq(inv.low_stock(items, 2), ["gear"])))
        t("restock_cost", lambda: _eq(inv.restock_cost(items), 13500.7))
        t("format_money", lambda: (_eq(inv.format_money(1234.5), "$1,234.50"), _eq(inv.format_money(0.1), "$0.10")))
        t("format_row", lambda: _eq(inv.format_row(items[0]), "bolt           12 $0.25"))
        t("format_report", lambda: _eq(inv.format_report(items[:2]), "bolt           12 $0.25\\nnut             3 $0.10\\nTOTAL $3.30"))
        import json; print("FUNCTIONS", json.dumps(ok))
        assert all(ok.values())
        ''').replace("import inventory as inv\n", "import inventory as inv\ndef _eq(a, b):\n    assert a == b, (a, b)\n")
    return check

def inventory_prompt(groups, commit=False):
    names = ", ".join(n for g in groups for n in GROUPS[g])
    if commit:
        return inventory_prompt(groups).replace(DONE, "") + (
            f"When your functions are written, commit your own changes with kiri_commit and the message "
            f"\"Implement the {groups[0]} functions\". Do not run anything. Reply with one short sentence when you are done.")
    alone = "" if len(groups) == 3 else (
        " Other agents are writing the other functions of this same file at the same time: change only your own functions, "
        "and expect the rest of the file to change while you work.")
    return (f"inventory.py in the current directory has functions that raise NotImplementedError. Implement these according to their "
            f"docstrings: {names}.{alone} {DONE}")

# ---- running agents ----------------------------------------------------

def run_agent(prompt, cwd, tools, out, model, mcp=None):
    """One `claude -p`. `tools`: "standard" or "kiri". Returns its figures."""
    cmd = ["claude", "-p", prompt, "--model", model, "--output-format", "stream-json", "--verbose", "--no-session-persistence",
           "--strict-mcp-config", "--setting-sources", "", "--max-budget-usd", "3"]
    if tools == "standard":
        cmd += ["--tools", "Read,Edit,Write", "--allowedTools", "Read,Edit,Write", "--permission-mode", "acceptEdits"]
    else:
        cmd += ["--tools", "", "--mcp-config", mcp, "--allowedTools", ",".join(f"mcp__kiri__{t}" for t in KIRI_TOOLS)]
    t = time.time()
    with open(out, "w") as f:
        p = subprocess.run(cmd, cwd=cwd, stdout=f, stderr=subprocess.PIPE, text=True, timeout=1500)
    wall = time.time() - t
    calls, errors, result = {}, 0, {}
    for line in open(out):
        try:
            ev = json.loads(line)
        except ValueError:
            continue
        if ev.get("type") == "assistant":
            for b in ev["message"].get("content", []):
                if b.get("type") == "tool_use":
                    calls[b["name"].replace("mcp__kiri__", "")] = calls.get(b["name"].replace("mcp__kiri__", ""), 0) + 1
        elif ev.get("type") == "user":
            content = ev["message"].get("content", [])
            errors += sum(1 for b in content if isinstance(b, dict) and b.get("type") == "tool_result" and b.get("is_error"))
        elif ev.get("type") == "result":
            result = ev
    u = result.get("usage") or {}
    return {
        "wall_s": round(wall, 1), "turns": result.get("num_turns"), "cost_usd": result.get("total_cost_usd"),
        "api_s": round((result.get("duration_api_ms") or 0) / 1000, 1), "output_tokens": u.get("output_tokens"),
        "input_tokens": (u.get("input_tokens") or 0) + (u.get("cache_creation_input_tokens") or 0) + (u.get("cache_read_input_tokens") or 0),
        "tool_calls": calls, "tool_errors": errors, "exit": p.returncode, "is_error": result.get("is_error"),
        "stderr": p.stderr[-300:] if p.returncode else "",
    }

def verify(d, check):
    open(os.path.join(d, "_check.py"), "w").write(check)
    r = subprocess.run([sys.executable, "_check.py"], cwd=d, capture_output=True, text=True, timeout=60)
    return r.returncode == 0, (r.stdout + r.stderr)[-600:]

def mcp_config(d, name, args):
    path = os.path.join(d, name)
    json.dump({"mcpServers": {"kiri": {"command": sys.executable, "args": [BRIDGE, *args]}}}, open(path, "w"))
    return path

class Session:
    """A kiri with a screen (in a PTY) that agents join over a socket."""
    def __init__(self, kiri, d, file):
        self.pid, self.fd = pty.fork()
        if self.pid == 0:
            os.chdir(d); os.environ["TERM"] = "xterm"
            os.execv(kiri, [kiri, "--clean", "--listen", "k.sock", file])
        threading.Thread(target=self._drain, daemon=True).start()
        for _ in range(100):
            if os.path.exists(os.path.join(d, "k.sock")):
                return
            time.sleep(0.05)
        raise RuntimeError("kiri did not open its socket")
    def _drain(self):   # a terminal always reads what is drawn
        while True:
            try:
                if select.select([self.fd], [], [], 0.1)[0] and not os.read(self.fd, 65536):
                    return
            except OSError:
                return
    def close(self):
        try:
            os.write(self.fd, b"\x1b:qa!\r")
        except OSError:
            pass
        for _ in range(60):
            if os.waitpid(self.pid, os.WNOHANG)[0]:
                return
            time.sleep(0.05)
        os.kill(self.pid, 9); os.waitpid(self.pid, 0)

def conflicts(log):
    if not os.path.exists(log):
        return 0
    return sum(1 for l in open(log) if json.loads(l)["result"] == "conflict")

# ---- the two comparisons -----------------------------------------------

def single(opts, task, arm, rep, d):
    prompt, check = {"small": task_small, "rename": task_rename, "many": task_many}[task](d)
    mcp = mcp_config(d, "mcp.json", ["--embed", opts.kiri, "--log", os.path.join(d, "bridge.log")]) if arm == "kiri" else None
    r = run_agent(prompt, d, arm, os.path.join(d, "transcript.jsonl"), opts.model, mcp)
    r["correct"], r["check"] = verify(d, check)
    r["conflicts"] = conflicts(os.path.join(d, "bridge.log"))
    return r

def multi(opts, arm, rep, d):
    check = task_inventory(d)
    commit = arm == "three-kiri-commit"
    if commit:
        for c in (["init", "-q"], ["add", "inventory.py"], ["commit", "-q", "-m", "Add the inventory skeleton"]):
            subprocess.run(["git", *c], cwd=d, check=True, capture_output=True)
    if arm == "one-agent":
        agents = [(["parsing", "computing", "formatting"], "standard", None)]
    elif arm == "three-standard":
        agents = [([g], "standard", None) for g in GROUPS]
    else:
        agents = [([g], "kiri", mcp_config(d, f"mcp-{g}.json", ["--socket", "k.sock", "--log", os.path.join(d, f"bridge-{g}.log")])) for g in GROUPS]
    session = Session(opts.kiri, d, "inventory.py") if arm.startswith("three-kiri") else None
    out = [None] * len(agents)
    def go(i, groups, tools, mcp):
        out[i] = run_agent(inventory_prompt(groups, commit), d, tools, os.path.join(d, f"transcript-{'-'.join(groups)}.jsonl"), opts.model, mcp)
    t = time.time()
    threads = [threading.Thread(target=go, args=(i, *a)) for i, a in enumerate(agents)]
    for th in threads: th.start()
    for th in threads: th.join()
    wall = time.time() - t
    if session:
        session.close()
    correct, detail = verify(d, check)
    fn_ok = {}
    for line in detail.splitlines():
        if line.startswith("FUNCTIONS "):
            fn_ok = json.loads(line[10:])
    extra = commits_report(d) if commit else {}
    return {
        **extra,
        "wall_s": round(wall, 1), "agents": out, "correct": correct and extra.get("commits_ok", True), "functions_ok": sum(fn_ok.values()), "check": detail,
        "cost_usd": round(sum(a["cost_usd"] or 0 for a in out), 4), "turns": sum(a["turns"] or 0 for a in out),
        "output_tokens": sum(a["output_tokens"] or 0 for a in out), "tool_errors": sum(a["tool_errors"] for a in out),
        "conflicts": sum(conflicts(os.path.join(d, f"bridge-{g}.log")) for g in GROUPS),
    }

def commits_report(d):
    """For the commits the agents made: which functions each one changed,
    and whether that is exactly the group its message names. Also whether
    HEAD ends up as the file on disk."""
    import ast
    def git(*a):
        return subprocess.run(["git", *a], cwd=d, capture_output=True, text=True).stdout
    def functions(rev):
        tree = ast.parse(git("show", f"{rev}:inventory.py"))
        return {n.name: ast.dump(n) for n in tree.body if isinstance(n, ast.FunctionDef)}
    revs = git("rev-list", "--reverse", "HEAD").split()
    commits, ok = [], len(revs) == 4
    for parent, rev in zip(revs, revs[1:]):
        subject = git("log", "-1", "--format=%s", rev).strip()
        before, after = functions(parent), functions(rev)
        changed = sorted(n for n in after if before.get(n) != after[n])
        group = next((g for g in GROUPS if g in subject), None)
        mine = group is not None and sorted(GROUPS[group]) == changed
        ok = ok and mine
        commits.append({"subject": subject, "changed": changed, "only_its_own": mine})
    clean = git("show", "HEAD:inventory.py") == open(os.path.join(d, "inventory.py")).read()
    return {"commits": commits, "commits_ok": ok and clean, "head_is_disk": clean}

def main():
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("kiri"); ap.add_argument("results")
    ap.add_argument("--reps", type=int, default=3)
    ap.add_argument("--model", default="sonnet")
    ap.add_argument("--only", help="run only the runs whose name contains this (e.g. single/small, multi/three-kiri)")
    opts = ap.parse_args()
    opts.kiri = os.path.abspath(shutil.which(opts.kiri) or opts.kiri)
    os.makedirs(opts.results, exist_ok=True)
    log = os.path.join(opts.results, "results.jsonl")
    done = {json.loads(l)["name"] for l in open(log)} if os.path.exists(log) else set()
    # Interleave the arms, so that the time of day does not favour one.
    plan = []
    for rep in range(1, opts.reps + 1):
        for task in ["small", "rename", "many"]:
            for arm in ["standard", "kiri"]:
                plan.append((f"single/{task}/{arm}/{rep}", lambda d, task=task, arm=arm, rep=rep: single(opts, task, arm, rep, d)))
        for arm in ["one-agent", "three-kiri", "three-standard", "three-kiri-commit"]:
            plan.append((f"multi/{arm}/{rep}", lambda d, arm=arm, rep=rep: multi(opts, arm, rep, d)))
    for name, fn in plan:
        if name in done or (opts.only and opts.only not in name):
            continue
        d = os.path.join(opts.results, name.replace("/", "-"))
        shutil.rmtree(d, ignore_errors=True); os.makedirs(d)
        print(f"{time.strftime('%H:%M:%S')} {name} ...", flush=True)
        r = fn(d)
        r["name"] = name
        with open(log, "a") as f:
            f.write(json.dumps(r, ensure_ascii=False) + "\n")
        print(f"    {r['wall_s']}s  turns {r['turns']}  ${r['cost_usd']}  correct {r['correct']}  tool errors {r['tool_errors']}  conflicts {r['conflicts']}", flush=True)

if __name__ == "__main__":
    main()
