#!/usr/bin/env python3
"""Compare how fast AI agents edit with and without kiri.

usage: python3 tools/agent_compare.py target/release/kiri <results dir> [--only NAME] [--reps N] [--model M]
       [--local MODEL [--base-url URL]]

Runs real Claude Code agents (`claude -p`), so it costs money: 60 runs
(one to three agents each) by default. Results are appended to
<results dir>/results.jsonl, with the transcript of every agent beside it;
a run that is already there is skipped, so the script can be stopped and
started again.

Comparison 1: one agent, the same task with two sets of tools
    standard    Claude Code's own Read / Edit / Write
    kiri        the kiri MCP tools only (plugin/kiri_mcp.py --embed)
  on three tasks: one fix in a 30-line file, a rename with 6 call sites in a
  300-line file, and the same small change in 20 places of a 1500-line file.

Comparison 2: one job in three parts, in one file
    one-agent       one agent does all three parts (standard tools)
    three-kiri      three agents at once in one kiri session (--listen)
    three-standard  three agents at once with the standard tools
    three-kiri-commit  as three-kiri, in a git repository: each agent also
                    commits its own functions (kiri_commit). Checked: three
                    commits, each touching only that agent's functions

Comparison 3 (`big/...`): a larger job, with places that every agent has to
change. toolkit.py has thirty functions to write, in three groups of ten;
each function must also be listed in COMMANDS at the end of the file, and
each group adds 1 to VERSION, so the agents meet on the same lines.
    one-standard       one agent, standard tools
    one-kiri           one agent, kiri tools
    three-standard     three agents at once, standard tools
    three-kiri-commit  three agents at once in one kiri session; each
                       commits its own changes (kiri_commit)

Comparison 4 (`debug/...`): a job that needs several rounds of thinking.
mathbox.py has twelve functions with bugs, four in each of three groups,
and a test file per group that fails. The agents run the tests (exactly
`python3 test_<group>.py`, nothing else), fix, and run them again; each
function they fix goes into the FIXED list at the end of the file.
    one-standard, one-kiri, three-standard, three-kiri-commit  (as above)
    three-kiri-peerfog three agents as equals (#88): each joins the fog itself
                       (`--fog peer`), and leaves when its tests pass; the
                       last to leave runs all the tests and commits the
                       fog's diff once. Checked: one commit, HEAD == disk
    three-kiri-fog     three agents in one kiri session in deep fog (#75):
                       no commits by the agents (their bridges do not offer
                       kiri_commit or kiri_fog); when all are done, the fog
                       clears and the diff becomes one commit
The tests read the file on disk: with kiri, edits count once saved. With
three agents, one agent's half-done work can break another's test run.

With `--local` (#74), Claude Code runs on a model of Ollama on this machine
(its Anthropic-compatible API at `--base-url`): nothing is paid, and the
cost recorded is Claude Code's guess. The tool search is off, so the
model sees the tools at once (small models got lost behind it). Ollama's
context must hold Claude Code's system prompt (`OLLAMA_CONTEXT_LENGTH`):
the input tokens of a run say how much it took. Run the one-agent runs
(`--only single/`, `--only debug/one-`): there is one GPU.

Each run is checked by a test the agents do not see. What is recorded: wall
time, turns, cost, tokens, tool calls and failed tool calls (for kiri, the
conflicts the bridge reports), and whether the result is right.
"""
import argparse, datetime, json, os, pty, select, shutil, signal, subprocess, sys, tempfile, textwrap, threading, time

HERE = os.path.dirname(os.path.abspath(__file__))
BRIDGE = os.path.join(os.path.dirname(HERE), "plugin", "kiri_mcp.py")
KIRI_TOOLS = ["kiri_list_buffers", "kiri_read", "kiri_replace", "kiri_substitute", "kiri_edit", "kiri_insert", "kiri_write", "kiri_search", "kiri_save", "kiri_commit", "kiri_fog", "kiri_wait_changes"]
# In deep fog the agents only edit: committing and the fog are the caller's.
FOG_TOOLS = [t for t in KIRI_TOOLS if t not in ("kiri_commit", "kiri_fog")]
DONE = "The task is done when the file on disk holds the change. Do not run anything. Reply with one short sentence when you are done."
# `--local` (#74): what Claude Code is given to run on Ollama, and how long
# an agent may take.
LOCAL_ENV = {}
AGENT_TIMEOUT = 1500
# The most one agent may spend, in dollars (Claude Code stops it there).
BUDGET = 3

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

# The thirty functions of comparison 3: (name, parameters, docstring, a body
# that is right (for --selfcheck only), tests).
TOOLKIT = {
    "text": [
        ("slugify", "text", "Lower-case `text`, replace each run of characters that are not ASCII letters or digits with one hyphen, and strip hyphens from both ends: slugify('Hello, World!') == 'hello-world'.",
         'return re.sub(r"[^a-z0-9]+", "-", text.lower()).strip("-")', ["slugify('Hello, World!') == 'hello-world'", "slugify('  a  b ') == 'a-b'"]),
        ("truncate", "text, width", "If `text` is longer than `width`, cut it to `width - 3` characters and add '...'; otherwise return it unchanged: truncate('abcdefgh', 6) == 'abc...'.",
         'return text if len(text) <= width else text[:width - 3] + "..."', ["truncate('abcdefgh', 6) == 'abc...'", "truncate('abc', 6) == 'abc'", "truncate('abcdef', 6) == 'abcdef'"]),
        ("count_words", "text", "Number of whitespace-separated words: count_words(' a  bb c ') == 3.", "return len(text.split())", ["count_words(' a  bb c ') == 3", "count_words('') == 0"]),
        ("title_case", "text", "Upper-case the first letter of every whitespace-separated word and lower-case the rest; the words are joined by single spaces: title_case('hELLO  wORLD') == 'Hello World'.",
         'return " ".join(w[:1].upper() + w[1:].lower() for w in text.split())', ["title_case('hELLO  wORLD') == 'Hello World'", "title_case('a') == 'A'"]),
        ("reverse_words", "text", "The whitespace-separated words in reverse order, joined by single spaces: reverse_words('a b  c') == 'c b a'.", 'return " ".join(reversed(text.split()))', ["reverse_words('a b  c') == 'c b a'"]),
        ("is_palindrome", "text", "True if `text` reads the same both ways, ignoring case and every character that is not a letter or digit: is_palindrome('A man, a plan, a canal: Panama') is True.",
         "t = [c.lower() for c in text if c.isalnum()]\n    return t == t[::-1]", ["is_palindrome('A man, a plan, a canal: Panama') is True", "is_palindrome('ab') is False"]),
        ("strip_comment", "line", "`line` without everything from the first '#' on, and without trailing blanks: strip_comment('x = 1  # one') == 'x = 1'.",
         'return line.split("#", 1)[0].rstrip()', ["strip_comment('x = 1  # one') == 'x = 1'", "strip_comment('y  ') == 'y'", "strip_comment('# all') == ''"]),
        ("indent", "text, n", "Put `n` spaces in front of every non-empty line of `text` (lines are separated by a newline): indent('a\\n\\nb', 2) == '  a\\n\\n  b'.",
         'return "\\n".join(" " * n + l if l else l for l in text.split("\\n"))', ["indent('a\\n\\nb', 2) == '  a\\n\\n  b'"]),
        ("squeeze", "text", "Replace every run of spaces and tabs with one space, and strip both ends: squeeze('  a \\t b  ') == 'a b'.", 'return re.sub(r"[ \\t]+", " ", text).strip()', ["squeeze('  a \\t b  ') == 'a b'"]),
        ("initials", "name", "The upper-cased first letters of the whitespace-separated words, each followed by a dot: initials('ada lovelace') == 'A.L.'.",
         'return "".join(w[0].upper() + "." for w in name.split())', ["initials('ada lovelace') == 'A.L.'", "initials('') == ''"]),
    ],
    "numbers": [
        ("clamp", "x, low, high", "`x` limited to the range low..high: clamp(15, 0, 10) == 10.", "return max(low, min(high, x))", ["clamp(15, 0, 10) == 10", "clamp(-1, 0, 10) == 0", "clamp(5, 0, 10) == 5"]),
        ("mean", "values", "Arithmetic mean of a list of numbers; 0.0 for an empty list.", "return sum(values) / len(values) if values else 0.0", ["mean([1, 2, 3, 6]) == 3", "mean([]) == 0.0"]),
        ("median", "values", "Median of a non-empty list; for an even number of values, the mean of the two middle ones: median([4, 1, 3, 2]) == 2.5.",
         "v = sorted(values)\n    m = len(v) // 2\n    return v[m] if len(v) % 2 else (v[m - 1] + v[m]) / 2", ["median([4, 1, 3, 2]) == 2.5", "median([5, 1, 3]) == 3"]),
        ("percent", "part, whole", "`part` as a percentage of `whole`, rounded to 1 decimal; 0.0 when `whole` is 0: percent(1, 3) == 33.3.", "return round(part / whole * 100, 1) if whole else 0.0", ["percent(1, 3) == 33.3", "percent(1, 0) == 0.0"]),
        ("round_half_up", "x", "`x` rounded to the nearest integer, a half going up (towards positive infinity): round_half_up(2.5) == 3 and round_half_up(-2.5) == -2.",
         "return math.floor(x + 0.5)", ["round_half_up(2.5) == 3", "round_half_up(-2.5) == -2", "round_half_up(0.4) == 0"]),
        ("gcd", "a, b", "Greatest common divisor of two non-negative integers: gcd(12, 18) == 6 and gcd(0, 5) == 5.", "while b:\n        a, b = b, a % b\n    return a", ["gcd(12, 18) == 6", "gcd(0, 5) == 5"]),
        ("is_prime", "n", "True if the integer `n` is a prime number (nothing below 2 is).", "return n > 1 and all(n % k for k in range(2, int(n ** 0.5) + 1))", ["is_prime(97) is True", "is_prime(1) is False", "is_prime(91) is False", "is_prime(2) is True"]),
        ("factorial", "n", "n! for n >= 0 (factorial(0) == 1); raise ValueError for a negative `n`.",
         'if n < 0:\n        raise ValueError("negative")\n    return math.prod(range(1, n + 1))', ["factorial(5) == 120", "factorial(0) == 1", "raises(ValueError, factorial, -1)"]),
        ("fib", "n", "The n-th Fibonacci number, with fib(0) == 0 and fib(1) == 1: fib(10) == 55.", "a, b = 0, 1\n    for _ in range(n):\n        a, b = b, a + b\n    return a", ["fib(10) == 55", "fib(0) == 0", "fib(1) == 1"]),
        ("to_base", "n, base", "The non-negative integer `n` written in `base` (2 to 16), with the digits 0-9 and lower-case a-f: to_base(255, 16) == 'ff' and to_base(0, 2) == '0'.",
         'digits = ""\n    while True:\n        digits = "0123456789abcdef"[n % base] + digits\n        n //= base\n        if n == 0:\n            return digits', ["to_base(255, 16) == 'ff'", "to_base(0, 2) == '0'", "to_base(5, 2) == '101'"]),
    ],
    "lists": [
        ("chunk", "items, size", "Split `items` into lists of `size` items; the last one may be shorter: chunk([1, 2, 3, 4, 5], 2) == [[1, 2], [3, 4], [5]].",
         "return [items[i:i + size] for i in range(0, len(items), size)]", ["chunk([1, 2, 3, 4, 5], 2) == [[1, 2], [3, 4], [5]]", "chunk([], 3) == []"]),
        ("flatten", "lists", "One list with the items of all the lists, in order: flatten([[1, 2], [], [3]]) == [1, 2, 3].", "return [x for l in lists for x in l]", ["flatten([[1, 2], [], [3]]) == [1, 2, 3]"]),
        ("unique", "items", "The items without duplicates, keeping the first occurrence of each: unique([3, 1, 3, 2, 1]) == [3, 1, 2].", "return list(dict.fromkeys(items))", ["unique([3, 1, 3, 2, 1]) == [3, 1, 2]"]),
        ("pairwise", "items", "Tuples of neighbours: pairwise([1, 2, 3]) == [(1, 2), (2, 3)]; fewer than two items give [].", "return list(zip(items, items[1:]))", ["pairwise([1, 2, 3]) == [(1, 2), (2, 3)]", "pairwise([1]) == []"]),
        ("rotate", "items, k", "`items` rotated left by `k` places (`k` may be larger than the length; an empty list stays empty): rotate([1, 2, 3, 4], 1) == [2, 3, 4, 1].",
         "if not items:\n        return []\n    k %= len(items)\n    return items[k:] + items[:k]", ["rotate([1, 2, 3, 4], 1) == [2, 3, 4, 1]", "rotate([1, 2, 3], 4) == [2, 3, 1]", "rotate([], 2) == []"]),
        ("interleave", "a, b", "The items of `a` and `b` alternately, starting with `a`; what is left of the longer one comes at the end: interleave([1, 2, 3], ['x']) == [1, 'x', 2, 3].",
         "out = []\n    for i in range(max(len(a), len(b))):\n        out += a[i:i + 1] + b[i:i + 1]\n    return out", ["interleave([1, 2, 3], ['x']) == [1, 'x', 2, 3]", "interleave([], [1]) == [1]"]),
        ("group_by_length", "words", "A dict from word length to the words of that length, in their original order: group_by_length(['a', 'bb', 'c']) == {1: ['a', 'c'], 2: ['bb']}.",
         "out = {}\n    for w in words:\n        out.setdefault(len(w), []).append(w)\n    return out", ["group_by_length(['a', 'bb', 'c']) == {1: ['a', 'c'], 2: ['bb']}"]),
        ("top_n", "items, n", "The `n` largest items, largest first: top_n([3, 1, 4, 1, 5], 2) == [5, 4].", "return sorted(items, reverse=True)[:n]", ["top_n([3, 1, 4, 1, 5], 2) == [5, 4]"]),
        ("running_total", "numbers", "The sums so far: running_total([1, 2, 3]) == [1, 3, 6].", "out, t = [], 0\n    for x in numbers:\n        t += x\n        out.append(t)\n    return out", ["running_total([1, 2, 3]) == [1, 3, 6]", "running_total([]) == []"]),
        ("partition", "items, limit", "A pair of lists: the items below `limit`, and the others, each in the original order: partition([5, 1, 8, 2], 3) == ([1, 2], [5, 8]).",
         "return [x for x in items if x < limit], [x for x in items if x >= limit]", ["partition([5, 1, 8, 2], 3) == ([1, 2], [5, 8])"]),
    ],
}

def task_toolkit(d, solved=()):
    """toolkit.py with thirty stubs (the groups in `solved` written out, for
    --selfcheck) and the hidden check."""
    out = ['"""Toolkit: small helpers in three groups (text, numbers, lists).\n\nEvery function is listed in COMMANDS at the end of the file, under its own\nname. VERSION counts the groups that are implemented.\n"""',
           "import math\nimport re\n\nVERSION = %d\n" % len(solved)]
    for group, funcs in TOOLKIT.items():
        out.append(f"\n# ---- {group} " + "-" * (60 - len(group)) + "\n")
        for name, params, doc, body, _ in funcs:
            out.append(f'\ndef {name}({params}):\n    """{doc}"""\n    {body if group in solved else "raise NotImplementedError"}\n')
    entries = "".join(f'    "{f[0]}": {f[0]},\n' for g in solved for f in TOOLKIT[g])
    out.append("\n# ---- commands " + "-" * 52 + "\n\n# Every function above, once it is implemented: \"name\": name.\nCOMMANDS = {\n" + entries + "}\n")
    open(os.path.join(d, "toolkit.py"), "w").write("\n".join(out))
    tests = {f[0]: f[4] for funcs in TOOLKIT.values() for f in funcs}
    check = textwrap.dedent(f'''\
        import json, toolkit
        from toolkit import *
        def raises(exc, fn, *a):
            try:
                fn(*a)
            except exc:
                return True
            return False
        tests = {tests!r}
        ok = {{}}
        for name, exprs in tests.items():
            try:
                ok[name] = all(eval(e) for e in exprs)
            except Exception as e:
                ok[name] = False
        listed = sum(1 for n in tests if toolkit.COMMANDS.get(n) is getattr(toolkit, n, None))
        extra = sorted(set(toolkit.COMMANDS) - set(tests))
        print("RESULT", json.dumps({{"functions_ok": sum(ok.values()), "failed": sorted(n for n in ok if not ok[n]), "listed": listed, "extra": extra, "version": toolkit.VERSION}}))
        assert all(ok.values()) and listed == 30 and not extra and toolkit.VERSION == 3
        ''')
    return check

# Comparison 4: (name, buggy source, right source, visible tests, hidden tests).
DEBUG = {
    "text": [
        ("wrap", '''def wrap(text, width):
    """Greedy word wrap: the words of `text` (split on whitespace) in lines
    of at most `width` characters, joined by single spaces. A word longer
    than `width` stands on a line of its own."""
    lines, line = [], ""
    for word in text.split():
        if line and len(line) + len(word) > width:
            lines.append(line)
            line = word
        else:
            line = f"{line} {word}" if line else word
    if line:
        lines.append(line)
    return lines
''', "if line and len(line) + 1 + len(word) > width:",
         ["wrap('aa bb cc', 5) == ['aa bb', 'cc']", "wrap('aaa bb', 5) == ['aaa', 'bb']", "wrap('', 4) == []"],
         ["wrap('a b c d', 3) == ['a b', 'c d']", "wrap('abcdefg hi', 4) == ['abcdefg', 'hi']"]),
        ("camel_to_snake", '''def camel_to_snake(name):
    """CamelCase or camelCase to snake_case. A run of capitals is one word,
    except for its last capital when a lower-case letter follows:
    'HTTPServer' gives 'http_server', 'getHTTP' gives 'get_http'."""
    out = []
    for i, c in enumerate(name):
        if c.isupper() and i > 0:
            out.append("_")
        out.append(c.lower())
    return "".join(out)
''', None,
         ["camel_to_snake('CamelCase') == 'camel_case'", "camel_to_snake('HTTPServer') == 'http_server'", "camel_to_snake('getHTTP') == 'get_http'"],
         ["camel_to_snake('aB') == 'a_b'", "camel_to_snake('ABCDef') == 'abc_def'", "camel_to_snake('x') == 'x'"]),
        ("count_vowels", '''def count_vowels(text):
    """Number of vowels (a, e, i, o, u, in either case) in `text`."""
    return sum(1 for c in text if c in "aeiou")
''', 'return sum(1 for c in text if c.lower() in "aeiou")',
         ["count_vowels('Hello World') == 3", "count_vowels('AEIOU') == 5"], ["count_vowels('xyz') == 0", "count_vowels('Banana') == 3"]),
        ("normalize_spaces", '''def normalize_spaces(text):
    """`text` with every run of spaces made one space, and no spaces at
    either end."""
    return text.replace("  ", " ").strip()
''', None,
         ["normalize_spaces('  a    b  ') == 'a b'", "normalize_spaces('a b') == 'a b'"], ["normalize_spaces('a      b   c') == 'a b c'", "normalize_spaces('   ') == ''"]),
    ],
    "numbers": [
        ("parse_duration", '''def parse_duration(text):
    """Seconds in a duration like '1h30m', '45s' or '2h5m10s' (hours,
    minutes and seconds, each optional, in that order)."""
    m = re.fullmatch(r"(?:(\\d+)h)?(?:(\\d+)m)?(?:(\\d+)s)?", text)
    if not m or not text:
        raise ValueError(f"bad duration: {text!r}")
    h, mi, s = (int(g) if g else 0 for g in m.groups())
    return h * 3600 + mi * 100 + s
''', "return h * 3600 + mi * 60 + s",
         ["parse_duration('1h30m') == 5400", "parse_duration('45s') == 45", "raises(ValueError, parse_duration, 'x')"],
         ["parse_duration('2h5m10s') == 7510", "parse_duration('7m') == 420", "raises(ValueError, parse_duration, '')"]),
        ("mean_of_positive", '''def mean_of_positive(values):
    """Mean of the values greater than 0; None if there are none."""
    pos = [v for v in values if v > 0]
    if not pos:
        return None
    return sum(pos) / len(values)
''', "return sum(pos) / len(pos)",
         ["mean_of_positive([2, -1, 4]) == 3", "mean_of_positive([-1, 0]) is None"], ["mean_of_positive([5]) == 5", "mean_of_positive([1, 2, 0, -3, 3]) == 2"]),
        ("roman", '''def roman(n):
    """`n` (1 to 3999) in Roman numerals: roman(1994) == 'MCMXCIV'."""
    table = [(1000, "M"), (500, "D"), (100, "C"), (50, "L"), (10, "X"), (9, "IX"), (5, "V"), (4, "IV"), (1, "I")]
    out = ""
    for value, letters in table:
        while n >= value:
            out += letters
            n -= value
    return out
''', None,
         ["roman(1994) == 'MCMXCIV'", "roman(4) == 'IV'", "roman(3999) == 'MMMCMXCIX'"], ["roman(40) == 'XL'", "roman(400) == 'CD'", "roman(1) == 'I'"]),
        ("round_to", '''def round_to(x, step):
    """`x` rounded to the nearest multiple of `step` (> 0); a half goes up:
    round_to(7, 5) == 5, round_to(8, 5) == 10, round_to(-7, 5) == -5."""
    return int(x / step) * step
''', "return math.floor(x / step + 0.5) * step",
         ["round_to(7, 5) == 5", "round_to(8, 5) == 10", "round_to(-7, 5) == -5"], ["round_to(2.5, 5) == 5", "round_to(-8, 5) == -10", "round_to(0.26, 0.5) == 0.5"]),
    ],
    "lists": [
        ("merge_sorted", '''def merge_sorted(a, b):
    """The items of the sorted lists `a` and `b`, in one sorted list."""
    out, i, j = [], 0, 0
    while i < len(a) and j < len(b):
        if a[i] <= b[j]:
            out.append(a[i])
            i += 1
        else:
            out.append(b[j])
            j += 1
    return out + a[i:]
''', "return out + a[i:] + b[j:]",
         ["merge_sorted([1, 4], [2, 3, 5]) == [1, 2, 3, 4, 5]", "merge_sorted([], [1]) == [1]"], ["merge_sorted([5, 6], [1]) == [1, 5, 6]", "merge_sorted([], []) == []"]),
        ("window_max", '''def window_max(items, k):
    """The largest item of each run of `k` neighbours, from the left:
    window_max([1, 3, 2, 5], 2) == [3, 3, 5]. [] if there are fewer than k."""
    return [max(items[i:i + k]) for i in range(len(items) - k)]
''', "return [max(items[i:i + k]) for i in range(len(items) - k + 1)]",
         ["window_max([1, 3, 2, 5], 2) == [3, 3, 5]", "window_max([4], 1) == [4]"], ["window_max([1, 2], 3) == []", "window_max([2, 1, 3, 1], 3) == [3, 3]"]),
        ("dedupe_keep_last", '''def dedupe_keep_last(items):
    """The items without duplicates, each where it occurs for the LAST time:
    dedupe_keep_last([1, 2, 1, 3]) == [2, 1, 3]."""
    seen, out = set(), []
    for x in items:
        if x not in seen:
            seen.add(x)
            out.append(x)
    return out
''', None,
         ["dedupe_keep_last([1, 2, 1, 3]) == [2, 1, 3]", "dedupe_keep_last([]) == []"], ["dedupe_keep_last([3, 3, 3]) == [3]", "dedupe_keep_last(['a', 'b', 'a', 'b']) == ['a', 'b']"]),
        ("split_by", '''def split_by(items, pred):
    """A pair of lists: the items for which `pred` is true, then the others,
    each in the original order."""
    yes = [x for x in items if pred(x)]
    no = [x for x in items if not pred(x)]
    return no, yes
''', "return yes, no",
         ["split_by([1, 2, 3, 4], lambda x: x % 2 == 0) == ([2, 4], [1, 3])"], ["split_by([], bool) == ([], [])", "split_by([0, 1], bool) == ([1], [0])"]),
    ],
}

# Right versions of the functions whose fix is more than one line.
DEBUG_RIGHT = {
    "camel_to_snake": '''def camel_to_snake(name):
    """CamelCase or camelCase to snake_case. A run of capitals is one word,
    except for its last capital when a lower-case letter follows:
    'HTTPServer' gives 'http_server', 'getHTTP' gives 'get_http'."""
    return re.sub(r"(?<=[a-z0-9])(?=[A-Z])|(?<=[A-Z])(?=[A-Z][a-z])", "_", name).lower()
''',
    "normalize_spaces": '''def normalize_spaces(text):
    """`text` with every run of spaces made one space, and no spaces at
    either end."""
    return re.sub(r" +", " ", text).strip()
''',
    "roman": '''def roman(n):
    """`n` (1 to 3999) in Roman numerals: roman(1994) == 'MCMXCIV'."""
    table = [(1000, "M"), (900, "CM"), (500, "D"), (400, "CD"), (100, "C"), (90, "XC"), (50, "L"), (40, "XL"), (10, "X"), (9, "IX"), (5, "V"), (4, "IV"), (1, "I")]
    out = ""
    for value, letters in table:
        while n >= value:
            out += letters
            n -= value
    return out
''',
    "dedupe_keep_last": '''def dedupe_keep_last(items):
    """The items without duplicates, each where it occurs for the LAST time:
    dedupe_keep_last([1, 2, 1, 3]) == [2, 1, 3]."""
    last = {x: i for i, x in enumerate(items)}
    return [x for i, x in enumerate(items) if last[x] == i]
''',
}

def _right(name, src, fix):
    if name in DEBUG_RIGHT:
        return DEBUG_RIGHT[name]
    # The one line that differs: the first line whose stripped form starts as `fix` does.
    head = fix.split("(")[0].split(" ")[0]
    lines = src.split("\n")
    for i, l in enumerate(lines):
        if l.strip().startswith(head) and l.strip() != fix and (head != "return" or i == max(k for k, x in enumerate(lines) if x.strip().startswith("return"))):
            lines[i] = l[:len(l) - len(l.lstrip())] + fix
            return "\n".join(lines)
    raise AssertionError(name)

def task_debug(d, solved=()):
    """mathbox.py with the bugs (the groups in `solved` fixed, for
    --selfcheck), the visible tests, and the hidden check."""
    out = ['"""Mathbox: small helpers in three groups (text, numbers, lists).\n\nSome of them have bugs; test_<group>.py says which.\n"""\n',
           "import math\nimport re\n"]
    for group, funcs in DEBUG.items():
        out.append(f"\n# ---- {group} " + "-" * (60 - len(group)) + "\n\n")
        for name, src, fix, _, _ in funcs:
            out.append((_right(name, src, fix) if group in solved else src) + "\n\n")
    fixed = [f[0] for g in solved for f in DEBUG[g]]
    out.append("\n# ---- fixed " + "-" * 55 + "\n\n# The name of every function above that was fixed, once.\nFIXED = [\n" + "".join(f'    "{n}",\n' for n in fixed) + "]\n")
    open(os.path.join(d, "mathbox.py"), "w").write("".join(out))
    for group, funcs in DEBUG.items():
        cases = [(f[0], e) for f in funcs for e in f[3]]
        open(os.path.join(d, f"test_{group}.py"), "w").write(textwrap.dedent(f'''\
            """Tests of the {group} group of mathbox.py: python3 test_{group}.py"""
            import sys, traceback
            from mathbox import *

            def raises(exc, fn, *a):
                try:
                    fn(*a)
                except exc:
                    return True
                return False

            failed = 0
            for name, expr in {cases!r}:
                try:
                    ok = eval(expr)
                    got = "" if ok else " (got " + repr(eval(expr.rsplit(" == ", 1)[0].rsplit(" is ", 1)[0])) + ")"
                except Exception:
                    ok, got = False, " (raised " + traceback.format_exc().strip().splitlines()[-1] + ")"
                if not ok:
                    failed += 1
                    print(f"FAIL {{name}}: {{expr}}{{got}}")
            print(f"{{failed}} failed" if failed else "all {group} tests pass")
            sys.exit(1 if failed else 0)
            '''))
    hidden = {f[0]: f[3] + f[4] for funcs in DEBUG.values() for f in funcs}
    return textwrap.dedent(f'''\
        import json, mathbox
        from mathbox import *
        def raises(exc, fn, *a):
            try:
                fn(*a)
            except exc:
                return True
            return False
        ok = {{}}
        for name, exprs in {hidden!r}.items():
            try:
                ok[name] = all(eval(e) for e in exprs)
            except Exception:
                ok[name] = False
        fixed = list(mathbox.FIXED)
        print("RESULT", json.dumps({{"functions_ok": sum(ok.values()), "failed": sorted(n for n in ok if not ok[n]), "fixed_listed": len(set(fixed) & set(ok)), "fixed_extra": sorted(set(fixed) - set(ok)), "fixed_twice": len(fixed) != len(set(fixed))}}))
        assert all(ok.values()) and set(fixed) == set(ok) and len(fixed) == len(set(fixed))
        ''')

def debug_prompt(groups, others, tools, commit):
    what = (f"the four functions of the \"{groups[0]}\" group (the section that starts with \"# ---- {groups[0]}\")" if len(groups) == 1
            else "the twelve functions of the three groups")
    job = (f"mathbox.py in the current directory has bugs in {what}. Find and fix them so that the tests pass. Run the tests with "
           + " and ".join(f"`python3 test_{g}.py`" for g in groups)
           + " (exactly that command, nothing else), fix, and run them again until they pass. Change only mathbox.py, not the tests. "
             "Add the name of each function you fix to the FIXED list at the end of mathbox.py.")
    if tools == "kiri":
        job += " The tests read the file on disk: save your changes (`save: true`, or kiri_save) before you run them."
    if others:
        job += (" Two other agents are fixing the other two groups in this same file at the same time: change only your own functions and "
                "your own entries of FIXED. Their functions may be broken while they work; only your own tests matter to you.")
    if commit == "peer":
        return job + (" You work in the session's deep fog: call kiri_fog with action \"join\" before anything else. When your tests pass, "
                      "call kiri_fog with action \"leave\". If its answer says you were the last to leave (last: true), the whole change "
                      "is yours to finish: save every file in the diff it shows (kiri_save), run all three tests (`python3 test_text.py`, "
                      "`python3 test_numbers.py`, `python3 test_lists.py`), fix what fails, then `git add` exactly the files in the diff and "
                      "`git commit -m \"Fix the mathbox bugs\"`. If you were not the last, you are done. Reply with one short sentence.")
    if commit:
        return job + f" When your tests pass, commit your own changes with kiri_commit and the message \"Fix the {groups[0]} group\". Reply with one short sentence when you are done."
    return job + " The task is done when your tests pass on the file on disk. Reply with one short sentence when you are done."

def toolkit_prompt(groups, others, commit):
    job = (f"toolkit.py in the current directory has functions that raise NotImplementedError. Implement all ten functions of the "
           f"\"{groups[0]}\" group (the section that starts with \"# ---- {groups[0]}\") according to their docstrings. Add each of them to "
           f"COMMANDS at the end of the file (\"name\": name). Then add 1 to VERSION, once.")
    if len(groups) == 3:
        job = ("toolkit.py in the current directory has thirty functions that raise NotImplementedError, in three groups. Implement all of "
               "them according to their docstrings. Add each of them to COMMANDS at the end of the file (\"name\": name). Add 1 to VERSION "
               "for each of the three groups.")
    if others:
        job += (" Two other agents are doing the same for the other two groups in this same file at the same time: change only your own "
                "functions, your own entries of COMMANDS, and VERSION (which they change too, so it must end up counting all of you). "
                "Expect the file to change while you work.")
    if commit:
        return job + f" When you are done, commit your own changes with kiri_commit and the message \"Implement the {groups[0]} group\". Do not run anything. Reply with one short sentence when you are done."
    return f"{job} {DONE}"

# ---- running agents ----------------------------------------------------

def run_agent(prompt, cwd, tools, out, model, mcp=None, commands=(), extra=()):
    """One `claude -p`. `tools`: "standard" or "kiri". `commands`: shell
    commands the agent may run (exactly these). `extra`: more of Claude
    Code's tools it may use (Glob, Grep). Returns its figures."""
    # On Ollama nothing is paid: Claude Code's guess of the cost would stop it.
    cmd = ["claude", "-p", prompt, "--model", model, "--output-format", "stream-json", "--verbose", "--no-session-persistence",
           "--strict-mcp-config", "--setting-sources", "", "--max-budget-usd", "1000" if LOCAL_ENV else str(BUDGET)]
    shell = [f"Bash({c})" for c in commands]
    if tools == "standard":
        cmd += ["--tools", ",".join(["Read", "Edit", "Write", *extra, *(["Bash"] if shell else [])]),
                "--allowedTools", ",".join(["Read", "Edit", "Write", *extra, *shell]), "--permission-mode", "acceptEdits"]
    else:
        cmd += ["--tools", ",".join([*extra, *(["Bash"] if shell else [])]), "--mcp-config", mcp,
                "--allowedTools", ",".join([*(f"mcp__kiri__{t}" for t in KIRI_TOOLS), *extra, *shell])]
    t = time.time()
    # No bytecode files: two writes of the same size in the same second
    # would let Python run a stale one.
    env = {**os.environ, "PYTHONDONTWRITEBYTECODE": "1", **LOCAL_ENV}
    answered, stderr = None, ""
    with open(out, "w") as f, tempfile.TemporaryFile("w+") as err:
        # Its own process group, to stop whatever it started too.
        p = subprocess.Popen(cmd, cwd=cwd, stdout=f, stderr=err, text=True, env=env, start_new_session=True)
        seen = 0
        while p.poll() is None:
            time.sleep(0.5)
            now = time.time()
            if answered is None:
                with open(out) as r:
                    r.seek(seen)
                    for line in iter(r.readline, ""):
                        if not line.endswith("\n"):
                            break
                        seen += len(line.encode())
                        try:
                            if json.loads(line).get("type") == "result":
                                answered = now
                        except ValueError:
                            pass
            # Once it has answered, it is done: a `claude` that has not ended
            # 15 s later is waiting on something it started (once, 15 minutes).
            late = answered is not None and now - answered > 15
            if late or now - t > AGENT_TIMEOUT:
                if not late:
                    stderr = f"no end in {AGENT_TIMEOUT}s"
                try:
                    os.killpg(p.pid, signal.SIGKILL)
                except (ProcessLookupError, PermissionError):
                    # Gone, or (macOS: EPERM) a group whose leader has
                    # just exited: stop the process itself.
                    p.kill()
                p.wait()
                break
        err.seek(0)
        stderr = stderr or err.read()
    returncode = -9 if stderr.startswith("no end") else 0 if answered is not None else p.returncode
    p = subprocess.CompletedProcess(cmd, returncode, stderr=stderr)
    wall = (answered or time.time()) - t
    calls, errors, result, cut, refused = {}, 0, {}, 0, None
    stall, last = 0.0, None
    for line in open(out):
        try:
            ev = json.loads(line)
        except ValueError:
            continue
        if ev.get("isSynthetic"):
            cut += 1   # Claude Code resumes an answer that was cut off mid-stream
        # The longest wait for the model: from any event to the next answer
        # (a long tool run ends at its result, not at an answer).
        stamp = ev.get("timestamp")
        if stamp:
            try:
                when = datetime.datetime.fromisoformat(stamp.replace("Z", "+00:00")).timestamp()
            except ValueError:
                when = None
            if when is not None:
                if last is not None and ev.get("type") == "assistant":
                    stall = max(stall, when - last)
                last = when
        if ev.get("type") == "assistant":
            # An answer the API refused (`authentication_failed` when the
            # login ran out, on 2026-12-03): the run ends at once, at no cost.
            if ev.get("error") and ev.get("isApiErrorMessage", ev.get("is_api_error_message", True)):
                refused = ev["error"]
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
        # What went wrong outside the agent: `usage_limit_reached` and the
        # like, and answers cut off mid-stream (each cost Claude Code about
        # 15 minutes of waiting on 2026-12-01).
        "api_error": result.get("api_error") or refused
        or ("api_error" if result.get("terminal_reason") == "api_error" else None), "cut_off": cut,
        # and waits for an answer with no sign at all (two of 16 minutes in
        # one run on 2026-12-03, while its API time was under 3 minutes).
        "stall_s": round(stall, 1),
    }

class Unusable(Exception):
    """A run that measured the service, not the agents: stop, record nothing."""

def usable(figures, stall=300):
    """Raise Unusable if an agent hit the usage limit, kept being cut off,
    or waited `stall` seconds (5 minutes) or more for an answer. A harder
    task may want more: there an answer that thinks long takes over 5
    minutes (tools/kiri_task.py, 2026-12-08)."""
    for a in figures:
        if a.get("api_error"):
            raise Unusable(f"the API said {a['api_error']}")
        if a.get("cut_off", 0) >= 2:
            raise Unusable(f"{a['cut_off']} answers were cut off mid-stream")
        if a.get("stall_s", 0) >= stall:
            raise Unusable(f"an answer took {a['stall_s']:.0f} s to come")

class Slept:
    """Whether the machine slept meanwhile: the wall clock runs on in sleep,
    `time.monotonic` (mach_absolute_time on macOS) does not. A run the Mac
    slept in waited for the network, not for the agents."""
    def __init__(self):
        self.wall, self.mono = time.time(), time.monotonic()

    def seconds(self):
        return (time.time() - self.wall) - (time.monotonic() - self.mono)

def verify(d, check):
    open(os.path.join(d, "_check.py"), "w").write(check)
    r = subprocess.run([sys.executable, "_check.py"], cwd=d, capture_output=True, text=True, timeout=60)
    return r.returncode == 0, (r.stdout + r.stderr)[-600:]

def mcp_config(d, name, args):
    path = os.path.join(d, name)
    json.dump({"mcpServers": {"kiri": {"command": sys.executable, "args": [BRIDGE, *args]}}}, open(path, "w"))
    return path

class Session:
    """A kiri with a screen (in a PTY) that agents join over a socket:
    `sock`, relative to `d` or absolute (kiri does not start when the full
    path of the socket is longer than 100 bytes)."""
    def __init__(self, kiri, d, file, sock="k.sock"):
        self.pid, self.fd = pty.fork()
        if self.pid == 0:
            os.chdir(d); os.environ["TERM"] = "xterm"
            os.execv(kiri, [kiri, "--clean", "--listen", sock, file])
        threading.Thread(target=self._drain, daemon=True).start()
        for _ in range(100):
            if os.path.exists(os.path.join(d, sock)):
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

def rpc(d, method, sock="k.sock", **params):
    """One call to the RPC of the session in `d` (for the deep fog arm)."""
    import socket
    s = socket.socket(socket.AF_UNIX)
    here = os.getcwd()
    path = os.path.join(d, sock)
    os.chdir(os.path.dirname(path))   # a socket path is short only when relative
    try:
        s.connect(os.path.basename(path))
    finally:
        os.chdir(here)
    f = s.makefile("rw", encoding="utf-8")
    f.write(json.dumps({"id": 1, "method": method, "params": params}) + "\n"); f.flush()
    while True:
        msg = json.loads(f.readline())
        if msg.get("id") == 1:
            s.close()
            if "error" in msg:
                raise RuntimeError(f"{method}: {msg['error']}")
            return msg["result"]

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

def big(opts, arm, rep_no, d):
    """Comparison 3: thirty functions, with COMMANDS and VERSION to share."""
    check = task_toolkit(d)
    commit = arm.endswith("-commit")
    tools = "kiri" if "kiri" in arm else "standard"
    if commit:
        for c in (["init", "-q"], ["add", "toolkit.py"], ["commit", "-q", "-m", "Add the toolkit skeleton"]):
            subprocess.run(["git", *c], cwd=d, check=True, capture_output=True)
    groups = list(TOOLKIT)
    if arm.startswith("one-"):
        jobs = [(groups, "all")]
    else:
        jobs = [([g], g) for g in groups]
    session = Session(opts.kiri, d, "toolkit.py") if tools == "kiri" and len(jobs) > 1 else None
    def mcp(tag):
        if tools != "kiri":
            return None
        how = ["--socket", "k.sock"] if session else ["--embed", opts.kiri]
        return mcp_config(d, f"mcp-{tag}.json", [*how, "--log", os.path.join(d, f"bridge-{tag}.log")])
    out = [None] * len(jobs)
    def go(i, gs, tag):
        out[i] = run_agent(toolkit_prompt(gs, len(jobs) > 1, commit), d, tools, os.path.join(d, f"transcript-{tag}.jsonl"), opts.model, mcp(tag))
    t = time.time()
    threads = [threading.Thread(target=go, args=(i, *j)) for i, j in enumerate(jobs)]
    for th in threads: th.start()
    for th in threads: th.join()
    wall = time.time() - t
    if session:
        session.close()
    correct, detail = verify(d, check)
    res = {}
    for line in detail.splitlines():
        if line.startswith("RESULT "):
            res = json.loads(line[7:])
    extra = toolkit_commits(d) if commit else {}
    return {
        **extra, **{k: res.get(k) for k in ("functions_ok", "failed", "listed", "version")},
        "wall_s": round(wall, 1), "agents": out, "correct": correct and extra.get("commits_ok", True), "check": detail[-500:],
        "cost_usd": round(sum(a["cost_usd"] or 0 for a in out), 4), "turns": sum(a["turns"] or 0 for a in out),
        "output_tokens": sum(a["output_tokens"] or 0 for a in out), "tool_errors": sum(a["tool_errors"] for a in out),
        "conflicts": sum(conflicts(os.path.join(d, f"bridge-{tag}.log")) for _, tag in jobs),
    }

def debug(opts, arm, rep_no, d):
    """Comparison 4: fix twelve functions, running the tests."""
    check = task_debug(d)
    commit = arm.endswith("-commit")
    peer = arm.endswith("-peerfog")
    fog = arm.endswith("-fog") and not peer
    tools = "kiri" if "kiri" in arm else "standard"
    if commit or fog or peer:
        for c in (["init", "-q"], ["add", "."], ["commit", "-q", "-m", "Add mathbox and its tests"]):
            subprocess.run(["git", *c], cwd=d, check=True, capture_output=True)
    groups = list(DEBUG)
    jobs = [(groups, "all")] if arm.startswith("one-") else [([g], g) for g in groups]
    session = Session(opts.kiri, d, "mathbox.py") if tools == "kiri" and len(jobs) > 1 else None
    def mcp(tag):
        if tools != "kiri":
            return None
        how = ["--socket", "k.sock"] if session else ["--embed", opts.kiri]
        only = ["--tools", ",".join(FOG_TOOLS)] if fog else ["--fog", "peer", "--name", tag] if peer else []
        return mcp_config(d, f"mcp-{tag}.json", [*how, *only, "--log", os.path.join(d, f"bridge-{tag}.log")])
    if fog:
        rpc(d, "fog", enter=True)
    out = [None] * len(jobs)
    def go(i, gs, tag):
        out[i] = run_agent(debug_prompt(gs, len(jobs) > 1, tools, "peer" if peer else commit), d, tools, os.path.join(d, f"transcript-{tag}.jsonl"),
                           opts.model, mcp(tag), commands=[f"python3 test_{g}.py" for g in (DEBUG if peer else gs)] + (["git add:*", "git commit:*"] if peer else []))
    t = time.time()
    threads = [threading.Thread(target=go, args=(i, *j)) for i, j in enumerate(jobs)]
    for th in threads: th.start()
    for th in threads: th.join()
    extra = {}
    if fog:
        # The fog clears; what the agents made goes in as one commit.
        cleared = rpc(d, "fog", clear=True)
        for f in cleared["files"]:
            rpc(d, "save", path=f["path"])
        subprocess.run(["git", "commit", "-q", "-am", "Fix the mathbox bugs"], cwd=d, capture_output=True)
        git = lambda *a: subprocess.run(["git", *a], cwd=d, capture_output=True, text=True).stdout
        clean = git("show", "HEAD:mathbox.py") == open(os.path.join(d, "mathbox.py")).read()
        extra = {"fog_files": cleared["files"], "diff_lines": len((cleared.get("diff") or "").splitlines()),
                 "commits_ok": len(git("rev-list", "HEAD").split()) == 2 and clean, "head_is_disk": clean}
    wall = time.time() - t
    if session:
        session.close()
    correct, detail = verify(d, check)
    res = {}
    for line in detail.splitlines():
        if line.startswith("RESULT "):
            res = json.loads(line[7:])
    if commit:
        extra = debug_commits(d)
    if peer:
        git = lambda *a: subprocess.run(["git", *a], cwd=d, capture_output=True, text=True).stdout
        clean = git("show", "HEAD:mathbox.py") == open(os.path.join(d, "mathbox.py")).read()
        extra = {"commits_ok": len(git("rev-list", "HEAD").split()) == 2 and clean, "head_is_disk": clean,
                 "committed": git("show", "--stat", "--format=%s", "HEAD").strip()[:300]}
    test_runs = sum(sum(v for k, v in a["tool_calls"].items() if k == "Bash") for a in out)
    return {
        **extra, **res, "test_runs": test_runs,
        "wall_s": round(wall, 1), "agents": out, "correct": correct and extra.get("commits_ok", True), "check": detail[-500:],
        "cost_usd": round(sum(a["cost_usd"] or 0 for a in out), 4), "turns": sum(a["turns"] or 0 for a in out),
        "output_tokens": sum(a["output_tokens"] or 0 for a in out), "tool_errors": sum(a["tool_errors"] for a in out),
        "conflicts": sum(conflicts(os.path.join(d, f"bridge-{tag}.log")) for _, tag in jobs),
    }

def debug_commits(d):
    """The commits of comparison 4: each must change the functions (and
    FIXED entries) of the group its message names, and nothing else."""
    import ast
    def git(*a):
        return subprocess.run(["git", *a], cwd=d, capture_output=True, text=True).stdout
    def parts(rev):
        tree = ast.parse(git("show", f"{rev}:mathbox.py"))
        fns = {n.name: ast.dump(n) for n in tree.body if isinstance(n, ast.FunctionDef)}
        fixed = set()
        for n in tree.body:
            if isinstance(n, ast.Assign) and getattr(n.targets[0], "id", "") == "FIXED" and isinstance(n.value, ast.List):
                fixed = {e.value for e in n.value.elts if isinstance(e, ast.Constant)}
        return fns, fixed
    revs = git("rev-list", "--reverse", "HEAD").split()
    commits, ok = [], len(revs) == 4
    for parent, rev in zip(revs, revs[1:]):
        subject = git("log", "-1", "--format=%s", rev).strip()
        try:
            (f0, x0), (f1, x1) = parts(parent), parts(rev)
        except SyntaxError:
            commits.append({"subject": subject, "only_its_own": False, "error": "does not parse"}); ok = False
            continue
        changed = set(n for n in f1 if f0.get(n) != f1[n]) | (set(f0) - set(f1))
        added = x1 - x0
        group = next((g for g in DEBUG if g in subject), None)
        names = {f[0] for f in DEBUG.get(group, [])}
        mine = group is not None and changed <= names and added <= names and bool(changed)
        ok = ok and mine
        commits.append({"subject": subject, "functions_changed": sorted(changed), "fixed_added": sorted(added), "only_its_own": mine})
    clean = git("show", "HEAD:mathbox.py") == open(os.path.join(d, "mathbox.py")).read()
    return {"commits": commits, "commits_ok": ok and clean, "head_is_disk": clean}

def toolkit_commits(d):
    """For the commits of comparison 3: the functions and COMMANDS entries
    each one changed must be those of the group its message names."""
    import ast
    def git(*a):
        return subprocess.run(["git", *a], cwd=d, capture_output=True, text=True).stdout
    def parts(rev):
        tree = ast.parse(git("show", f"{rev}:toolkit.py"))
        fns = {n.name: ast.dump(n) for n in tree.body if isinstance(n, ast.FunctionDef)}
        cmds = set()
        for n in tree.body:
            if isinstance(n, ast.Assign) and getattr(n.targets[0], "id", "") == "COMMANDS" and isinstance(n.value, ast.Dict):
                cmds = {k.value for k in n.value.keys if isinstance(k, ast.Constant)}
        return fns, cmds
    revs = git("rev-list", "--reverse", "HEAD").split()
    commits, ok = [], len(revs) == 4
    for parent, rev in zip(revs, revs[1:]):
        subject = git("log", "-1", "--format=%s", rev).strip()
        try:
            (f0, c0), (f1, c1) = parts(parent), parts(rev)
        except SyntaxError:
            commits.append({"subject": subject, "only_its_own": False, "error": "does not parse"}); ok = False
            continue
        changed = sorted(n for n in f1 if f0.get(n) != f1[n])
        added = sorted(c1 - c0)
        group = next((g for g in TOOLKIT if g in subject), None)
        names = sorted(f[0] for f in TOOLKIT.get(group, []))
        mine = group is not None and changed == names and added == names
        ok = ok and mine
        commits.append({"subject": subject, "functions_changed": len(changed), "commands_added": len(added), "only_its_own": mine,
                        "foreign": sorted((set(changed) | set(added)) - set(names))})
    clean = git("show", "HEAD:toolkit.py") == open(os.path.join(d, "toolkit.py")).read()
    return {"commits": commits, "commits_ok": ok and clean, "head_is_disk": clean}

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

def selfcheck(base):
    """The hidden test of comparison 3 must fail on the stubs and on a job
    half done, and pass on a right solution."""
    for solved, want in (((), False), (("text", "numbers"), False), (("text", "numbers", "lists"), True)):
        d = os.path.join(base, f"selfcheck-{len(solved)}"); shutil.rmtree(d, ignore_errors=True); os.makedirs(d)
        ok, detail = verify(d, task_toolkit(d, solved))
        line = next((l for l in detail.splitlines() if l.startswith("RESULT")), detail[-300:])
        print(f"{len(solved)} group(s) solved: passes={ok} (want {want})  {line}")
        if ok != want:
            sys.exit(1)
    print(f"toolkit.py: {sum(1 for _ in open(os.path.join(d, 'toolkit.py')))} lines when solved")
    # Comparison 4: the visible tests fail on the bugs and pass on the
    # fixes; so does the hidden check, which also wants FIXED complete.
    for solved, want in (((), False), (("text",), False), (tuple(DEBUG), True)):
        d = os.path.join(base, f"selfcheck-debug-{len(solved)}"); shutil.rmtree(d, ignore_errors=True); os.makedirs(d)
        ok, detail = verify(d, task_debug(d, solved))
        line = next((l for l in detail.splitlines() if l.startswith("RESULT")), detail[-300:])
        runs = {g: subprocess.run([sys.executable, f"test_{g}.py"], cwd=d, capture_output=True, text=True) for g in DEBUG}
        visible = {g: r.returncode == 0 for g, r in runs.items()}
        print(f"debug, {len(solved)} group(s) fixed: hidden passes={ok} (want {want}); visible tests pass: {visible}  {line}")
        if ok != want or any(visible[g] != (g in solved) for g in DEBUG):
            for g, r in runs.items():
                print("   ", g, r.stdout.strip().replace("\n", " | ")[:300])
            sys.exit(1)
    print(f"mathbox.py: {sum(1 for _ in open(os.path.join(d, 'mathbox.py')))} lines")

def main():
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("kiri"); ap.add_argument("results")
    ap.add_argument("--reps", type=int, default=3)
    ap.add_argument("--model", default="sonnet")
    ap.add_argument("--only", help="run only the runs whose name contains this (e.g. single/small, multi/three-kiri)")
    ap.add_argument("--selfcheck", action="store_true", help="check the tasks and their hidden tests with solutions written here (no agents, no cost)")
    ap.add_argument("--local", metavar="MODEL", help="run Claude Code on this model of Ollama on this machine (#74)")
    ap.add_argument("--base-url", default="http://localhost:11434", help="--local: Ollama's address")
    ap.add_argument("--timeout", type=float, default=1500, help="seconds an agent may take")
    opts = ap.parse_args()
    global AGENT_TIMEOUT
    AGENT_TIMEOUT = opts.timeout
    if opts.local:
        opts.model = opts.local
        LOCAL_ENV.update({
            "ANTHROPIC_BASE_URL": opts.base_url, "ANTHROPIC_AUTH_TOKEN": "ollama", "ANTHROPIC_API_KEY": "",
            "ANTHROPIC_MODEL": opts.local, "ANTHROPIC_DEFAULT_HAIKU_MODEL": opts.local,
            "ANTHROPIC_DEFAULT_SONNET_MODEL": opts.local, "ANTHROPIC_DEFAULT_OPUS_MODEL": opts.local,
            "ENABLE_TOOL_SEARCH": "false", "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC": "1",
        })
    if opts.selfcheck:
        return selfcheck(opts.results)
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
        for arm in ["one-standard", "one-kiri", "three-standard", "three-kiri-commit"]:
            plan.append((f"big/{arm}/{rep}", lambda d, arm=arm, rep=rep: big(opts, arm, rep, d)))
        for arm in ["one-standard", "one-kiri", "three-standard", "three-kiri-commit", "three-kiri-fog", "three-kiri-peerfog"]:
            plan.append((f"debug/{arm}/{rep}", lambda d, arm=arm, rep=rep: debug(opts, arm, rep, d)))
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
