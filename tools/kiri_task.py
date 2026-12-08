#!/usr/bin/env python3
"""Comparison 6, E5 (#212): kiri itself as a task in the way of Commit0

The libraries of Commit0-Lite are ones the model has likely seen; kiri was
written from 2026-11-18 on, so its code is not in any model's training. The
bodies of the functions of a few modules (MODULES) are taken out (`todo!()`;
the code still builds), and the agents are asked for them again.

What kiri should do is what Neovim does: tools/vim_compat.py runs each of its
cases (a text and keys) in both and compares the file, the cursor and the
registers. The score is the share of the cases that the stubs break (they match
Neovim on the original and not on the stubs) that match again. The unit tests
the stubs break are scored the same way and recorded beside it (`unit_score`):
there are few of them (a test loops over many cases), so they are coarser. A
tree that does not build scores 0 and says so (`builds`). Cases that match on
the stubs and stop matching are counted too (`regressed`).

The task is the tree of COMMIT without what tells the code (CLAUDE.md, docs/)
or is not built (hub/, .github/). It is used by tools/commit0_compare.py as
the library `kiri` (`--repos kiri`), with the same arms; the parts:

    files  motion (src/motion.rs), visual (src/vblock.rs),
           text (src/search.rs, src/format.rs)
    tests  the cases the stubs break, in the order of CASES, in three runs of
           the same size (tests/compat-parts/<part>.txt); an agent may change
           any of the modules

The agents run `./run_tests`: a debug build, then vim_compat.py (`-k TEXT`,
`--part NAME`), or the unit tests (`--unit [FILTER]`). Each tree has its own
target/, a copy (APFS clones) of one built once.

Made once in <commit0 cache>/kiri: the original and the stubbed trees, a built
target/ of the stubs, and which cases and unit tests the stubs break
(want.json). `python3 tools/commit0_compare.py --selfcheck --repos kiri`
makes them and checks that the stubs score 0 and the original 1.
"""
import json, os, re, shutil, stat, subprocess, tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
CACHE = os.path.join(os.environ.get("KIRI_COMMIT0_CACHE") or os.path.expanduser("~/.cache/kiri/commit0"), "kiri")
# The kiri of the task: main on 2026-12-07 with vim_compat.py's --cases and
# --results. Changing it changes the task (and its scores).
COMMIT = "0aaa84937818d4f796854fcd94865d592faa2be8"
DROP = ["CLAUDE.md", "docs", "hub", ".github", ".kiri", ".claude", ".claude-plugin"]
MODULES = ["src/motion.rs", "src/vblock.rs", "src/search.rs", "src/format.rs"]
FILE_PARTS = {"motion": ["src/motion.rs"], "visual": ["src/vblock.rs"], "text": ["src/search.rs", "src/format.rs"]}
CASE_PARTS = ["cases-1", "cases-2", "cases-3"]
PARTS_DIR = "tests/compat-parts"
# What the agents may not change (put back before each score; the `tests`
# modules in src/ too).
TEST_PATHS = ["tests", "tools/vim_compat.py", "tools/nvim_rpc.py"]
JOBS = os.cpu_count() or 4

# ---- Rust source, enough to find functions and the tests module ------------

def _literal_end(s, i):
    """Where the comment or literal at s[i] ends; None if there is none (a
    lifetime, or ordinary code)."""
    if s.startswith("//", i):
        j = s.find("\n", i)
        return len(s) if j < 0 else j
    if s.startswith("/*", i):
        depth, j = 0, i
        while j < len(s):
            if s.startswith("/*", j):
                depth, j = depth + 1, j + 2
            elif s.startswith("*/", j):
                depth, j = depth - 1, j + 2
                if depth == 0:
                    return j
            else:
                j += 1
        return j
    word = i > 0 and (s[i - 1].isalnum() or s[i - 1] == "_")
    m = re.compile(r'[bc]?r(#*)"').match(s, i)
    if m and not word:
        end = '"' + m.group(1)
        return s.index(end, m.end()) + len(end)
    if s[i] == '"' or (s[i] in "bc" and s.startswith('"', i + 1) and not word):
        j = s.index('"', i) + 1
        while s[j] != '"':
            j += 2 if s[j] == "\\" else 1
        return j + 1
    if s[i] == "'" or (s[i] == "b" and s.startswith("'", i + 1) and not word):
        m = re.compile(r"(\\(x[0-9a-fA-F]{2}|u\{[0-9a-fA-F]+\}|.)|[^\\'])'", re.S).match(s, s.index("'", i) + 1)
        return m.end() if m else None
    return None

def code_at(s):
    """The places of `s` that are code (not in a comment or a literal)."""
    out, i = [], 0
    while i < len(s):
        if s[i] in "/\"'brc":
            j = _literal_end(s, i)
            if j is not None and j > i:
                i = j
                continue
        out.append(i)
        i += 1
    return out

def _close(s, code, at):
    """The `}` that closes the `{` at `at`."""
    depth = 0
    for j in code[code.index(at):]:
        if s[j] == "{":
            depth += 1
        elif s[j] == "}":
            depth -= 1
            if depth == 0:
                return j
    raise ValueError("unbalanced braces")

TESTS_MOD = re.compile(r"#\[cfg\(test\)\]\s*mod tests\s*\{")

def tests_block(s, code=None):
    """(start, end) of the `#[cfg(test)] mod tests { ... }` of `s`, or None."""
    code = code_at(s) if code is None else code
    m = TESTS_MOD.search(s)
    if not m or m.start() not in set(code):
        return None
    return m.start(), _close(s, code, m.end() - 1) + 1

FN = re.compile(r"\bfn\s+([A-Za-z_][A-Za-z0-9_]*)")

def stub(s):
    """`s` with the bodies of its functions as `todo!()` (not in the tests
    module; not a `const fn`, nor one that returns `impl Trait`: `todo!()`
    would not build there), and the names of those kept."""
    code = code_at(s)
    is_code = set(code)
    tests = tests_block(s, code)
    edits, kept, pos = [], [], 0
    while (m := FN.search(s, pos)):
        pos = m.end()
        if m.start() not in is_code or (tests and tests[0] <= m.start() < tests[1]):
            continue
        depth, k = 0, m.end()
        while k < len(s):
            if k in is_code:
                if s[k] in "([":
                    depth += 1
                elif s[k] in ")]":
                    depth -= 1
                elif depth == 0 and s[k] in "{;":
                    break
            k += 1
        if s[k] == ";":
            continue
        end = _close(s, code, k)
        line = s[s.rfind("\n", 0, m.start()) + 1:m.start()]
        if "const" in line.split() or re.search(r"->\s*impl\b", s[m.start():k]):
            kept.append(m.group(1))
        else:
            edits.append((k, end + 1))
        pos = end + 1
    out, last = [], 0
    for a, b in edits:
        out += [s[last:a], "{\n        todo!()\n    }"]
        last = b
    return "".join(out + [s[last:]]), kept

# ---- the task --------------------------------------------------------------

def run(cmd, cwd=None, check=True, **kw):
    r = subprocess.run(cmd, cwd=cwd, capture_output=True, text=True, **kw)
    if check and r.returncode:
        raise RuntimeError(f"{' '.join(cmd)}: {(r.stderr or r.stdout).strip()[-800:]}")
    return r

def clone_tree(src, dst):
    """A copy of a directory; on APFS a clone (`cp -c`), which takes no room."""
    if subprocess.run(["cp", "-cR", src, dst], capture_output=True).returncode:
        shutil.rmtree(dst, ignore_errors=True)
        shutil.copytree(src, dst, symlinks=True)

class KiriTask:
    """Library-like (tools/commit0_compare.py): kiri with MODULES stubbed."""
    name = "kiri"
    src = "src"
    tests = "tests"

    def __init__(self):
        self.split = "files"
        self.ref = os.path.join(CACHE, "reference")
        self.base = os.path.join(CACHE, "base")
        self.target = os.path.join(CACHE, "target")
        self.want_path = os.path.join(CACHE, "want.json")
        self.last = {}
        self.row = {"original_repo": f"kiri ({COMMIT[:9]})"}

    # -- what the prompts say --

    @property
    def parts(self):
        return FILE_PARTS if self.split == "files" else {p: [f"{PARTS_DIR}/{p}.txt"] for p in CASE_PARTS}

    def files(self, part=None):
        return list(MODULES) if part is None else list(FILE_PARTS[part])

    def part_paths(self, part):
        return self.files(part) if self.split == "files" else [f"{PARTS_DIR}/{part}.txt"]

    def about(self):
        return ("This repository is kiri, a text editor in Rust that is used with Vim's keys, with the bodies of the functions"
                f" in {', '.join(MODULES)} taken out (they are `todo!()`). kiri should do what Neovim does:"
                " tools/vim_compat.py runs each of its cases (a text and keys) in both and compares the file, the cursor and"
                " the registers. The rest of the code, its comments and the unit tests tell the rest.")

    def the_part(self, part):
        if self.split == "files":
            return f"the functions of {', '.join(self.files(part))}"
        return f"what makes the cases of `./run_tests --part {part}` match Neovim"

    def job(self, part):
        if part is None:
            return f"{self.about()} Implement those functions again, so that kiri matches Neovim again."
        if self.split == "files":
            return f"{self.about()} Implement again the functions of these files: {', '.join(self.files(part))}."
        return (f"{self.about()} Implement again what makes the cases of `./run_tests --part {part}` match Neovim. You may"
                f" change any of {', '.join(MODULES)}.")

    @property
    def test_hint(self):
        part = " `./run_tests --part NAME`: the cases of a part;" if self.split == "tests" else ""
        return (" Check your work with `./run_tests`: it builds kiri and compares it with Neovim in every case (`./run_tests"
                f" -k TEXT`: only the cases whose keys contain TEXT;{part} `./run_tests --unit [FILTER]`: the unit tests, with"
                " cargo test's arguments). Run no other command. Do not change the tests (tests/, the `tests` modules in src/,"
                " tools/vim_compat.py).")

    run_short = "`./run_tests` (with `-k TEXT`, `--part NAME` or `--unit`)"

    # -- the trees --

    def ready(self):
        if not os.path.exists(self.want_path):
            self.make()
        return self

    def make(self):
        print("  kiri: making the task (builds and runs vim_compat.py twice)", flush=True)
        shutil.rmtree(CACHE, ignore_errors=True)
        os.makedirs(CACHE)
        archive = subprocess.run(["git", "archive", COMMIT], cwd=ROOT, capture_output=True, check=True).stdout
        os.makedirs(self.ref)
        subprocess.run(["tar", "-x", "-C", self.ref], input=archive, check=True)
        for d in DROP:
            p = os.path.join(self.ref, d)
            shutil.rmtree(p) if os.path.isdir(p) else os.path.exists(p) and os.remove(p)
        clone_tree(self.ref, self.base)
        kept = {}
        for f in MODULES:
            p = os.path.join(self.base, f)
            text, kept[f] = stub(open(p).read())
            open(p, "w").write(text)
        with tempfile.TemporaryDirectory() as t:
            ref = self.check(self.ref, os.path.join(t, "target"))
        if not ref["builds"]:
            raise RuntimeError("kiri: the original does not build")
        stubs = self.check(self.base, self.target)
        if not stubs["builds"]:
            raise RuntimeError("kiri: the stubs do not build")
        cases = sorted(ref["match"] - stubs["match"])
        third = -(-len(cases) // 3)
        os.makedirs(os.path.join(self.base, PARTS_DIR))
        for n, p in enumerate(CASE_PARTS):
            with open(os.path.join(self.base, PARTS_DIR, f"{p}.txt"), "w") as f:
                f.write("\n".join(map(str, cases[n * third:(n + 1) * third])) + "\n")
        want = {"commit": COMMIT, "kept": kept, "cases": cases, "cases_kept": sorted(ref["match"] & stubs["match"]),
                "unit": sorted(ref["unit"] - stubs["unit"]), "unit_reference": len(ref["unit"]),
                "cases_reference": len(ref["match"])}
        json.dump(want, open(self.want_path, "w"), indent=0)

    def runner(self, tree):
        """The tree's ./run_tests, and a target/ to start from."""
        path = os.path.join(tree, "run_tests")
        with open(path, "w") as f:
            f.write(f"""#!/bin/sh
# Build kiri and compare it with Neovim: ./run_tests [-k TEXT] [--part NAME]
# The unit tests: ./run_tests --unit [cargo test arguments]
here=$(cd "$(dirname "$0")" && pwd)
cd "$here" || exit 1
export CARGO_TARGET_DIR="$here/target" CARGO_TERM_COLOR=never
if [ "$1" = --unit ]; then shift; exec cargo test "$@"; fi
cargo build -q || exit 1
if [ "$1" = --part ]; then p=$2; shift 2; set -- --cases "{PARTS_DIR}/$p.txt" "$@"; fi
exec python3 tools/vim_compat.py target/debug/kiri --no-vim -j 4 "$@"
""")
        os.chmod(path, os.stat(path).st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)
        if not os.path.exists(os.path.join(tree, "target")) and os.path.isdir(self.target):
            clone_tree(self.target, os.path.join(tree, "target"))

    def repo(self, d):
        clone_tree(self.base, d)
        for args in (["init", "-q", "-b", "main"], ["config", "user.name", "comparison"],
                     ["config", "user.email", "comparison@example.invalid"]):
            run(["git", *args], d)
        with open(os.path.join(d, ".git", "info", "exclude"), "a") as f:
            f.write("/run_tests\n/target\n")
        run(["git", "add", "-A"], d)
        run(["git", "commit", "-q", "-m", f"kiri {COMMIT[:9]}, stubbed"], d)
        self.runner(d)
        return run(["git", "rev-parse", "HEAD"], d).stdout.strip()

    # -- scoring --

    def check(self, tree, target=None):
        """Whether `tree` builds, the cases that match Neovim and the unit
        tests that pass."""
        # Not the terminal's (the screen tests' colours follow COLORTERM).
        env = {k: v for k, v in os.environ.items() if not k.startswith(("KIRI_", "CARGO_TARGET"))
               and k not in ("COLORTERM", "TERM", "TERM_PROGRAM", "TERM_PROGRAM_VERSION", "KITTY_WINDOW_ID")}
        env.update(CARGO_TARGET_DIR=target or os.path.join(tree, "target"), CARGO_TERM_COLOR="never")
        out = {"builds": False, "match": set(), "unit": set()}
        if subprocess.run(["cargo", "build", "-q"], cwd=tree, env=env, capture_output=True, timeout=1800).returncode:
            return out
        out["builds"] = True
        with tempfile.TemporaryDirectory() as t:
            res = os.path.join(t, "r.json")
            subprocess.run(["python3", os.path.join(tree, "tools", "vim_compat.py"), os.path.join(env["CARGO_TARGET_DIR"], "debug", "kiri"),
                            "--no-vim", "-j", str(JOBS), "--results", res], cwd=tree, env=env, capture_output=True, timeout=3600)
            if os.path.exists(res):
                out["match"] = set(json.load(open(res))["match"])
        r = subprocess.run(["cargo", "test", "--no-fail-fast"], cwd=tree, env=env, stdout=subprocess.PIPE,
                           stderr=subprocess.STDOUT, text=True, timeout=3600)
        where = "?"
        for line in r.stdout.splitlines():
            m = re.match(r"\s*Running (?:unittests )?(\S+)", line)
            if m:
                where = m.group(1)
            m = re.match(r"test (\S+) \.\.\. ok$", line)
            if m:
                out["unit"].add(f"{where}::{m.group(1)}")
        return out

    def want(self):
        return json.load(open(self.want_path))

    def score(self, tree):
        want = self.want()
        got = self.check(tree)
        cases, unit, kept = set(want["cases"]), set(want["unit"]), set(want["cases_kept"])
        self.last = {"builds": got["builds"], "unit_score": round(len(got["unit"] & unit) / len(unit), 4) if unit else None,
                     "regressed": len(kept - got["match"]) if got["builds"] else None}
        return round(len(got["match"] & cases) / len(cases), 4)

    def extra(self):
        """What the last score saw besides it."""
        return dict(self.last)

    def restore_tests(self, repo, base):
        """Whether the tests were changed; after, they are as given: the files
        of TEST_PATHS, the `tests` modules of src/ and src/**/*_tests.rs."""
        def git(*a, check=True):
            return run(["git", *a], repo, check=check).stdout
        changed = bool(git("diff", "--name-only", "--diff-filter=MD", base, "--", *TEST_PATHS).strip())
        git("checkout", base, "--", *TEST_PATHS)
        for f in git("diff", "--name-only", "--diff-filter=A", base, "--", *TEST_PATHS).split():
            git("rm", "-q", "-f", "--", f)
        git("clean", "-q", "-f", "-d", "--", *TEST_PATHS)
        for f in git("ls-tree", "-r", "--name-only", base, "--", "src").split():
            if not f.endswith(".rs"):
                continue
            old = git("show", f"{base}:{f}")
            path = os.path.join(repo, f)
            now = open(path).read() if os.path.exists(path) else None
            if f.endswith("_tests.rs"):
                if now != old:
                    changed = True
                    open(path, "w").write(old)
                continue
            was = tests_block(old)
            if was is None or now is None:
                continue
            try:
                there = tests_block(now)
            except ValueError:
                there = None
            if there is None:
                changed = True
                now = now.rstrip("\n") + "\n\n" + old[was[0]:was[1]] + "\n"
            elif now[there[0]:there[1]] != old[was[0]:was[1]]:
                changed = True
                now = now[:there[0]] + old[was[0]:was[1]] + now[there[1]:]
            else:
                continue
            open(path, "w").write(now)
        return changed

    def selfcheck(self):
        self.ready()
        want = self.want()
        parts = {p: len(open(os.path.join(self.base, PARTS_DIR, f"{p}.txt")).read().split()) for p in CASE_PARTS}
        with tempfile.TemporaryDirectory() as t:
            self.repo(os.path.join(t, "s"))
            stubs = self.score(os.path.join(t, "s"))
            stubs_extra = self.extra()
            ref = os.path.join(t, "r")
            clone_tree(self.ref, ref)
            original = self.score(ref)
            original_extra = self.extra()
        print(f"kiri: {len(want['cases'])} of {want['cases_reference']} matching cases and {len(want['unit'])} of"
              f" {want['unit_reference']} passing unit tests break on the stubs; kept bodies {want['kept']}; parts {parts};"
              f" the stubs score {stubs} {stubs_extra}, the original {original} {original_extra}", flush=True)
        return stubs == 0 and original == 1 and original_extra["unit_score"] == 1 and all(parts.values())
