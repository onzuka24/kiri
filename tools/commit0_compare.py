#!/usr/bin/env python3
"""Comparison 5 on Commit0-Lite: Python libraries rebuilt from their stubs
by one agent, or by three at once (git worktrees and a merge, kiri, one
directory).

usage: python3 tools/commit0_compare.py target/release/kiri <results dir> [--repos tinydb,simpy] [--reps N] [--model M] [--only NAME] [--deadline]
       python3 tools/commit0_compare.py --selfcheck [--repos ...]

Commit0 (https://github.com/commit-0/commit0) takes Python libraries,
replaces the bodies of their functions with `pass`, and asks for the
library again: the score is the share of its tests that pass. Commit0-Lite
is 16 of them; CAID and STORM (see tools/parallel/README.md) measure on it.
This runs four of them (SPLITS), each split into three parts by files of
about the same size in the original, and puts the arms of
tools/parallel_compare.py on them:

    one       one agent rebuilds the whole library (Claude Code's own tools)
    worktree  three agents, one part each, each in a git worktree of its own;
              then the branches are merged one after the other, and an agent
              resolves each merge that stops with conflicts
    kiri      three agents, one part each, in one kiri session in deep fog
              (kiri's tools); when all are done, the fog clears
    shared    three agents, one part each, in one directory with Claude Code's
              own tools
    kiri-commit  three agents, one part each, in one kiri session with no fog:
              each commits its own changes with kiri_commit (on HEAD, through
              the bridge's --commit-head), however the files they share are
              changed by the others; not in the runs unless asked
              (`--only /kiri-commit/`)

`--repos kiri` is not a library of Commit0 but kiri itself, with the bodies of
a few modules taken out (tools/kiri_task.py; comparison 6, E5, #212): its
code is in no model's training. Its score is the share of the differential
cases (tools/vim_compat.py) the stubs break that match Neovim again.

Then, in every arm, if any test that passes on the original fails, one more
agent is asked to make the library pass them all (`integrate`). The score is
taken before and after it, so what putting the parts together costs shows
apart from the work.

With `--deadline`, each run has the time in DEADLINES for everything (the
work, the merge, the integration), its agents are stopped when it runs out,
and the score is what is there then. Harder libraries and a weaker model
still reached about 1.0 (docs/effects.md, 2026-12-03), so scores are
compared at a fixed time.

The agents get a repository with one commit (the stubs, no history: the
original is the parent of the stubbed commit) and an ignored `./run_tests`,
the only command they may run: pytest with this tree's sources first on the
path (each worktree tests its own code) in a virtual environment shared by
the runs. The tests are put back as they were before each score.

Kept in ~/.cache/kiri/commit0 (KIRI_COMMIT0_CACHE): the dataset's rows, a
clone of each library, the stubbed and the original trees, the virtual
environments (uv) and the tests that pass on the original. `--selfcheck`
builds them, and checks that the stubs score low, that the original scores 1,
and that the parts cover every stubbed file. Recorded per run: wall time and
cost of each phase, the score after the work and at the end, the merge
conflicts, the edits kiri refused (409), whether the tests were changed.
For kiri-commit also (`kiri_commit`): each agent's commits, the calls refused
because a change sat on another's uncommitted one and the time spent waiting
(`wait_seconds`), what was left uncommitted, and the score of each commit
alone (its tree may never have been on the disk).
"""
import argparse, ast, datetime, json, os, shutil, stat, subprocess, sys, tempfile, time, urllib.request
import xml.etree.ElementTree as ET

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import agent_compare as ac   # noqa: E402
import parallel_compare as pc   # noqa: E402
from kiri_task import KiriTask   # noqa: E402

CACHE = os.environ.get("KIRI_COMMIT0_CACHE") or os.path.expanduser("~/.cache/kiri/commit0")
DATASET = ("https://datasets-server.huggingface.co/rows?dataset=wentingzhao/commit0_combined"
           "&config=default&split=test&offset=0&length=100")
ARMS = ["one", "worktree", "kiri", "shared"]
# Run only when asked for by name (`--only /kiri-commit/`): not a part of
# the comparison recorded before it (2026-12-04).
EXTRA_ARMS = ["kiri-commit"]
TESTS = "./run_tests:*"
# Each library in three parts: files under its src_dir, of about the same
# number of lines in the original (measured on 2026-12-01).
SPLITS = {
    "tinydb": {
        "table": ["table.py"],
        "queries": ["queries.py", "operations.py", "utils.py"],
        "storage": ["database.py", "storages.py", "middlewares.py", "mypy_plugin.py"],
    },
    "simpy": {
        "events": ["events.py", "exceptions.py"],
        "core": ["core.py", "rt.py", "util.py"],
        "resources": ["resources/base.py", "resources/container.py", "resources/resource.py", "resources/store.py"],
    },
    "marshmallow": {
        "fields": ["fields.py"],
        "schema": ["schema.py", "decorators.py", "class_registry.py"],
        "utils": ["utils.py", "validate.py", "error_store.py", "base.py", "orderedset.py", "exceptions.py", "types.py", "warnings.py"],
    },
    "cookiecutter": {
        "generate": ["generate.py", "hooks.py", "environment.py", "extensions.py", "find.py"],
        "prompt": ["prompt.py", "cli.py", "config.py", "log.py"],
        "main": ["main.py", "repository.py", "vcs.py", "zipfile.py", "replay.py", "utils.py", "exceptions.py"],
    },
}

# Or in three parts by tests: each agent makes some test files pass and may
# change any file of the library, so their changes meet in the same files,
# as the features of tools/parallel_compare.py do. Paths are under the test
# directory; REST is every test file not named in another part.
REST = "*"
TEST_SPLITS = {
    "tinydb": {
        "database": ["test_tinydb.py"],
        "queries": ["test_queries.py", "test_operations.py", "test_utils.py"],
        "tables": [REST],
    },
    "simpy": {
        "resources": ["test_resources.py"],
        "events": ["test_condition.py", "test_event.py", "test_process.py", "test_timeout.py", "test_interrupts.py"],
        "environment": [REST],
    },
    "marshmallow": {
        "loading": ["test_deserialization.py", "test_registry.py", "test_exceptions.py", "test_version_attributes.py"],
        "schema": ["test_schema.py", "test_serialization.py", "test_decorators.py", "test_options.py", "test_error_store.py"],
        "fields": [REST],
    },
    "cookiecutter": {
        "generate": ["test_generate_files.py", "test_generate_context.py", "test_generate_file.py", "test_generate_hooks.py",
                     "test_generate_copy_without_render.py", "test_generate_copy_without_render_override.py", "test_hooks.py",
                     "test_abort_generate_on_hook_error.py", "test_custom_extensions_in_hooks.py", "test_default_extensions.py",
                     "test_time_extension.py", "test_environment.py", "test_templates.py", "test_output_folder.py",
                     "test_pre_prompt_hooks.py"],
        "prompt": ["test_prompt.py", "test_cli.py", "test_read_user_dict.py", "test_read_user_choice.py", "test_read_user_variable.py",
                   "test_read_user_yes_no.py", "test_read_repo_password.py"],
        "repository": [REST],
    },
}
SPLIT_KINDS = ["files", "tests"]
# Or three parts that do not touch each other (E1 of #208, only when asked:
# `--split independent`): the original tree with only the parts' files
# stubbed, each part's tests broken by its own stubs alone (found by stubbing
# one module at a time on 2026-12-16; the other libraries' modules call each
# other). Part: (source files, test paths under the test directory).
INDEPENDENT = {
    "cookiecutter": {
        "cli": (["cli.py"], ["test_cli.py", "test_cookiecutter_invocation.py"]),
        "vcs": (["vcs.py"], ["vcs"]),
        # One test of test_cookiecutter_local_no_input.py unzips a template.
        "zipfile": (["zipfile.py"], ["zipfile", "test_cookiecutter_local_no_input.py"]),
    },
}
INDEPENDENT_ARMS = ["one", "worktree", "kiri-commit", "shared"]
# The time a run has with --deadline, in seconds, the same for every model
# and arm: about half of what one Sonnet agent took to a full score on
# 2026-12-01 (tinydb 195 s, marshmallow 494 s, cookiecutter 515 s), so that
# one agent cannot finish and the parts done at once show in the score.
# How long an answer may take before the run is not recorded (a service that
# hung): 5 minutes, but more for kiri, where an agent thinks over 5 minutes
# before an answer (2026-12-08). A machine that slept is caught apart
# (agent_compare.Slept).
STALLS = {"kiri": 900}
DEADLINES = {"tinydb": 100, "marshmallow": 250, "cookiecutter": 260,
             # kiri (tools/kiri_task.py): one Sonnet agent worked 1,640 s to
             # a full score on 2026-12-07.
             "kiri": 820}

def run(cmd, cwd=None, check=True, **kw):
    r = subprocess.run(cmd, cwd=cwd, capture_output=True, text=True, **kw)
    if check and r.returncode:
        raise RuntimeError(f"{' '.join(cmd)}: {(r.stderr or r.stdout).strip()[-500:]}")
    return r

# ---- the libraries -------------------------------------------------------

def dataset():
    path = os.path.join(CACHE, "commit0_combined.json")
    if not os.path.exists(path):
        os.makedirs(CACHE, exist_ok=True)
        with urllib.request.urlopen(DATASET, timeout=60) as r:
            rows = {x["row"]["repo"].split("/")[1]: x["row"] for x in json.load(r)["rows"]}
        with open(path, "w") as f:
            json.dump(rows, f, indent=1)
    return json.load(open(path))

class Library:
    """One library of Commit0, made ready once: its trees, its virtual
    environment, and the tests that pass on the original."""
    def __init__(self, name, row):
        self.name, self.row = name, row
        self.clone = os.path.join(CACHE, "repos", name)
        self.base = os.path.join(CACHE, "base", name)
        self.ref = os.path.join(CACHE, "reference", name)
        self.env = os.path.join(CACHE, "envs", name)
        self.src = row["src_dir"].rstrip("/")
        self.tests = row["test"]["test_dir"].rstrip("/") or "."
        self.split = "files"

    @property
    def parts(self):
        """The three parts, by the split of the run (`self.split`)."""
        return {"files": SPLITS, "tests": TEST_SPLITS, "independent": INDEPENDENT}[self.split][self.name]

    def start(self):
        """The tree a run starts from: the stubs, or (independent) the
        original with only the parts' files stubbed."""
        if self.split != "independent":
            return self.base
        tree = os.path.join(CACHE, "independent", self.name)
        if not os.path.isdir(tree):
            shutil.copytree(self.ref, tree + ".new")
            for f in self.files():
                shutil.copy2(os.path.join(self.base, f), os.path.join(tree + ".new", f))
            os.rename(tree + ".new", tree)
        return tree

    def broken(self):
        """Independent: the tests that pass on the original and fail on the
        start, all and by part (each part's stubs alone on the original)."""
        path = os.path.join(CACHE, "independent", f"{self.name}.broken.json")
        if not os.path.exists(path):
            want = self.reference()
            out = {"all": sorted(want - self.passing_copy(self.start())), "parts": {}}
            for p in self.parts:
                with tempfile.TemporaryDirectory() as t:
                    tree = os.path.join(t, self.name)
                    shutil.copytree(self.ref, tree)
                    for f in self.files(p):
                        shutil.copy2(os.path.join(self.base, f), os.path.join(tree, f))
                    out["parts"][p] = sorted(want - self.passing(tree))
            json.dump(out, open(path, "w"), indent=0)
        b = json.load(open(path))
        return set(b["all"]), {p: set(x) for p, x in b["parts"].items()}

    def passing_copy(self, tree):
        with tempfile.TemporaryDirectory() as t:
            copy = os.path.join(t, self.name)
            shutil.copytree(tree, copy)
            return self.passing(copy)

    def ready(self):
        if not os.path.isdir(self.clone):
            os.makedirs(os.path.dirname(self.clone), exist_ok=True)
            run(["git", "clone", "-q", "--filter=blob:none", f"https://github.com/{self.row['repo']}", self.clone])
        for tree, commit in ((self.base, self.row["base_commit"]), (self.ref, self.row["reference_commit"])):
            if not os.path.isdir(tree):
                os.makedirs(tree)
                archive = subprocess.run(["git", "archive", commit], cwd=self.clone, capture_output=True, check=True).stdout
                subprocess.run(["tar", "-x", "-C", tree], input=archive, check=True)
        if not os.path.exists(os.path.join(self.env, ".ready")):
            self.make_env()
        return self

    def make_env(self):
        s = self.row["setup"]
        shutil.rmtree(self.env, ignore_errors=True)
        run(["uv", "venv", "-q", "-p", s["python"], self.env])
        env = {**os.environ, "VIRTUAL_ENV": self.env}
        # The requirement files, then the dataset's packages over them (as
        # Commit0 does: minitorch pins numba in both, and the second wins).
        files = [x for f in s["packages"] or [] for x in ("-r", os.path.join(self.ref, f))]
        for want in (files, s["pip_packages"] or []):
            if want:
                run(["uv", "pip", "install", "-q", *want], self.ref, env=env)
        # The library itself (for its dependencies and entry points) from the
        # stubbed tree: an editable install there reveals nothing. Some do
        # not build under uv; their dependencies came with the packages.
        install = s["install"].split()
        if install[:2] == ["pip", "install"]:
            r = run(["uv", "pip", "install", "-q", *install[2:]], self.base, check=False, env=env)
            if r.returncode:
                # Its dependencies and extras from the original instead, not
                # editable, and then the library itself out again: the tests
                # must import the tree's own code.
                args = [a.replace(".", self.ref, 1) if a.startswith(".") else a for a in install[2:] if a != "-e"]
                r = run(["uv", "pip", "install", "-q", *args], self.ref, check=False, env=env)
                top = self.src.split("/")[-1]
                find = ("import importlib.metadata as m, sys\n"
                        "print(*{d.metadata['Name'] for d in m.distributions() if any(str(f).split('/')[0] == sys.argv[1] for f in d.files or [])})")
                names = run([os.path.join(self.env, "bin", "python"), "-c", find, top], env=env).stdout.split()
                if names:
                    run(["uv", "pip", "uninstall", "-q", *names], env=env)
                print(f"  {self.name}: `{s['install']}` failed under uv on the stubs; installed from the original "
                      f"({'ok' if r.returncode == 0 else 'failed too'}), then took {names or 'nothing'} out", flush=True)
        run(["uv", "pip", "install", "-q", "pytest"], env=env)
        self.pre_install(env)
        open(os.path.join(self.env, ".ready"), "w").close()

    def pre_install(self, env):
        """The dataset's `pre_install` steps (babel downloads and builds its
        locale data). They run in the original tree, and what they make is
        copied into the stubbed one: the stubs could not build it. System
        packages (`apt-get`) are left to the person."""
        steps = [c for c in self.row["setup"]["pre_install"] or [] if not c.startswith("apt-get")]
        if not steps:
            return
        def files():
            return {os.path.relpath(os.path.join(r, f), self.ref) for r, _, fs in os.walk(self.ref) for f in fs}
        before = files()
        env = {**env, "PATH": os.path.join(self.env, "bin") + os.pathsep + os.environ["PATH"]}
        for c in steps:
            print(f"  {self.name}: {c}", flush=True)
            run(["sh", "-c", c], self.ref, env=env)
        for f in sorted(files() - before):
            if "__pycache__" not in f:
                os.makedirs(os.path.dirname(os.path.join(self.base, f)), exist_ok=True)
                shutil.copy2(os.path.join(self.ref, f), os.path.join(self.base, f))

    def runner(self, tree):
        """The tree's ./run_tests: pytest on this tree's code."""
        root = os.path.dirname(self.src) or "."
        extra = self.row["test"]["test_cmd"].split()[1:]
        path = os.path.join(tree, "run_tests")
        with open(path, "w") as f:
            f.write(f"""#!/bin/sh
# The tests of this tree, on this tree's code: ./run_tests [pytest arguments]
here=$(cd "$(dirname "$0")" && pwd)
cd "$here" || exit 1
export PYTHONPATH="$here/{root}" PYTHONDONTWRITEBYTECODE=1
[ $# -eq 0 ] && set -- {self.tests}
exec "{self.env}/bin/python" -m pytest -p no:cacheprovider {' '.join(extra)} "$@"
""")
        os.chmod(path, os.stat(path).st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)

    def passing(self, tree):
        """The ids of the tests that pass in `tree`."""
        self.runner(tree)
        with tempfile.TemporaryDirectory() as t:
            xml = os.path.join(t, "junit.xml")
            subprocess.run([os.path.join(tree, "run_tests"), self.tests, "-q", f"--junitxml={xml}"],
                           cwd=tree, capture_output=True, timeout=1800)
            if not os.path.exists(xml):
                return set()
            ok = set()
            for case in ET.parse(xml).iter("testcase"):
                if not any(c.tag in ("failure", "error", "skipped") for c in case):
                    ok.add(f"{case.get('classname')}::{case.get('name')}")
            return ok

    def reference(self):
        """The tests that pass on the original: what a score counts."""
        path = os.path.join(CACHE, "reference", f"{self.name}.passing.json")
        if not os.path.exists(path):
            with tempfile.TemporaryDirectory() as t:
                tree = os.path.join(t, self.name)
                shutil.copytree(self.ref, tree)
                ids = sorted(self.passing(tree))
            json.dump(ids, open(path, "w"), indent=0)
        return set(json.load(open(path)))

    def score(self, tree):
        want = self.reference()
        ok = self.passing(tree)
        if self.split != "independent":
            return round(len(ok & want) / len(want), 4)
        # The share of the tests the stubs broke that pass again; beside it,
        # each part's, the whole suite's, and the tests broken anew.
        broken, parts = self.broken()
        self.last = {"parts": {p: round(len(ok & b) / len(b), 4) for p, b in parts.items()},
                     "whole": round(len(ok & want) / len(want), 4), "regressed": len(want - broken - ok)}
        return round(len(ok & broken) / len(broken), 4)

    def extra(self):
        return getattr(self, "last", {}) if self.split == "independent" else {}

    def files(self, part=None):
        """The source files of a part of the files split, or of the
        independent one (all of them: None)."""
        if self.split == "independent":
            parts = {p: x[0] for p, x in INDEPENDENT[self.name].items()}
        else:
            parts = SPLITS[self.name]
        names = [f for p in parts.values() for f in p] if part is None else parts[part]
        return [os.path.join(self.src, f) for f in names]

    def test_files(self, part):
        """The test files of a part of the tests split (or the test paths of
        a part of the independent one)."""
        if self.split == "independent":
            return [os.path.join(self.tests, f) for f in INDEPENDENT[self.name][part][1]]
        top = os.path.join(self.base, self.tests)
        every = sorted(os.path.relpath(os.path.join(r, f), top) for r, _, fs in os.walk(top) for f in fs
                       if f.startswith("test") and f.endswith(".py"))
        named = {f for p in TEST_SPLITS[self.name].values() for f in p if f != REST}
        want = TEST_SPLITS[self.name][part]
        mine = [f for f in every if f in want or (REST in want and f not in named)]
        return [os.path.join(self.tests, f) for f in mine]

    def part_paths(self, part):
        return self.test_files(part) if self.split == "tests" else self.files(part)

    def stubbed_files(self):
        """The files of the stubbed tree with a function that is only `pass`."""
        out = []
        top = os.path.join(self.base, self.src)
        for root, _, fs in os.walk(top):
            for f in fs:
                if f.endswith(".py"):
                    tree = ast.parse(open(os.path.join(root, f)).read())
                    for n in ast.walk(tree):
                        if isinstance(n, (ast.FunctionDef, ast.AsyncFunctionDef)):
                            body = n.body[1:] if n.body and isinstance(n.body[0], ast.Expr) and isinstance(getattr(n.body[0], "value", None), ast.Constant) else n.body
                            if len(body) == 1 and isinstance(body[0], ast.Pass):
                                out.append(os.path.relpath(os.path.join(root, f), top))
                                break
        return sorted(out)

    def repo(self, d):
        """A git repository of the stubs, with one commit; its hash."""
        shutil.copytree(self.start(), d)
        pc.git(d, "init", "-q", "-b", "main")
        pc.git(d, "config", "user.name", "comparison")
        pc.git(d, "config", "user.email", "comparison@example.invalid")
        with open(os.path.join(d, ".git", "info", "exclude"), "a") as f:
            f.write("/run_tests\n")
        pc.git(d, "add", "-A")
        what = f"{', '.join(self.files())} stubbed" if self.split == "independent" else "stubbed"
        pc.git(d, "commit", "-q", "-m", f"{self.row['original_repo']}, {what}")
        self.runner(d)
        return pc.git(d, "rev-parse", "HEAD").strip()

# ---- what the agents are told ---------------------------------------------

def about(lib):
    if isinstance(lib, KiriTask):
        return lib.about()
    if lib.split == "independent":
        return (f"This repository is the Python library {lib.row['original_repo']} with the bodies of the functions of"
                f" {', '.join(lib.files())} taken out (they are `pass`); the rest of it is as it was. Its tests are in"
                f" {lib.tests}/; what each function does is in its docstring, the tests and the documentation.")
    return (f"This repository is the Python library {lib.row['original_repo']} with the bodies of its functions taken out (they are "
            f"`pass`). Its tests are in {lib.tests}/; what each function does is in its docstring, the tests and the documentation.")

def the_part(lib, part):
    """What one part is, for the prompts."""
    if isinstance(lib, KiriTask):
        return lib.the_part(part)
    if lib.split == "files":
        return f"the code of {', '.join(lib.part_paths(part))}"
    if lib.split == "independent":
        return f"the code of {', '.join(lib.files(part))} (its tests: {', '.join(lib.test_files(part))})"
    return f"what makes {', '.join(lib.part_paths(part))} pass"

def run_short(lib):
    return lib.run_short if isinstance(lib, KiriTask) else "`./run_tests` (pytest's arguments allowed)"

def work_prompt(lib, part, how):
    if isinstance(lib, KiriTask):
        job = lib.job(part) + lib.test_hint
    elif part is None and lib.split == "independent":
        job = f"{about(lib)} Implement again the code of {', '.join(lib.files())}, so that the tests pass."
    elif part is None:
        job = f"{about(lib)} Implement the library again, so that its tests pass."
    elif lib.split == "independent":
        job = (f"{about(lib)} Implement again the code of {', '.join(lib.files(part))}; its tests are"
               f" {', '.join(lib.test_files(part))}.")
    elif lib.split == "files":
        job = f"{about(lib)} Implement again the code of these files: {', '.join(lib.part_paths(part))}."
    else:
        job = (f"{about(lib)} Implement again what makes these tests pass: {', '.join(lib.part_paths(part))}. You may change any"
               f" file of the library under {lib.src}/.")
    if not isinstance(lib, KiriTask):
        job += (" Run the tests with `./run_tests` (all of them) or `./run_tests ARGS` (pytest's arguments, for instance one test file),"
                " and no other command. Do not change the tests.")
    if part is not None:
        others = "; ".join(the_part(lib, p) for p in lib.parts if p != part)
        mind = (" They may change the same files as you." if lib.split == "tests"
                else " Change other files only where your part needs it.")
        if how == "worktree":
            job += (f" Two other agents implement the rest ({others}) at the same time, each in a copy of its own;"
                    f" their work and yours will be merged afterwards.{mind}")
        else:
            job += (f" Two other agents implement the rest ({others}) at the same time, in this same directory:"
                    f" expect files to change while you work.{mind} Tests that need their code may fail until they are done.")
        if how in ("kiri", "kiri-commit"):
            job += " The tests read the files on disk: save your changes (`save: true`, or kiri_save) before you run them."
    if how == "kiri-commit":
        return job + (" Commit your own changes with kiri_commit (a short message) when your part works, or a piece of it"
                      " does: it commits only what you changed through kiri, not the others' work. If it says that a change"
                      " of yours sits on someone else's change that is not committed yet, call it again with wait_seconds"
                      " 120. Reply with one short sentence when you are done.")
    return job + " Do not commit. Reply with one short sentence when you are done."

def merge_prompt(lib, branch, files, before):
    done = f"; what is merged already implements {'; '.join(the_part(lib, p) for p in before)}" if before else ""
    return (f"{about(lib)} `git merge {BRANCH}{branch}` stopped with conflicts in {', '.join(files)}. The branch implements"
            f" {the_part(lib, branch)}{done}. Resolve the conflicts so that all of it works; run the tests with {run_short(lib)}."
            " Then `git add` the files and `git commit --no-edit`. Do not change the tests."
            " Reply with one short sentence when you are done.")

def integrate_prompt(lib, how):
    return (f"{about(lib)} The library has just been implemented again, {how}, but some tests still fail. Run `./run_tests`,"
            " find out why each failure happens and fix the library, running the tests again until they pass or nothing more"
            f" can be fixed. {run_short(lib)} is the only command you may run. Do not change the tests."
            " Do not commit. Reply with one short sentence when you are done.")

# The branch of a part in `worktree` (a part may be named like `main`).
BRANCH = "part/"

HOW = {"one": "by one person", "worktree": "in three parts by three people, and merged",
       "kiri": "in three parts by three people at once", "shared": "in three parts by three people at once",
       "kiri-commit": "in three parts by three people at once"}

# ---- running ------------------------------------------------------------

def merge(opts, d, lib, repo, clock):
    merges, figures, t, before = [], {}, time.time(), []
    for part in lib.parts:
        r = subprocess.run(["git", "merge", "--no-edit", "-q", BRANCH + part], cwd=repo, capture_output=True, text=True)
        files = pc.git(repo, "diff", "--name-only", "--diff-filter=U").split()
        m = {"branch": part, "clean": r.returncode == 0, "files": files, "hunks": pc.markers(repo, files)}
        if r.returncode and not clock.go():
            # No time left to resolve it: the branch stays out.
            pc.git(repo, "merge", "--abort", check=False)
            m["aborted"], m["no_time"] = files, True
        elif r.returncode:
            tag = f"merge-{part}"
            figures[tag] = pc.agents(opts, d, [(tag, merge_prompt(lib, part, files, before), repo, "standard", None, [TESTS, *pc.GIT])])["agents"][tag]
            if os.path.exists(os.path.join(repo, ".git", "MERGE_HEAD")):
                m["agent_committed"] = False
                left = [p for p in files if os.path.exists(os.path.join(repo, p)) and pc.markers(repo, [p])]
                if left:
                    pc.git(repo, "merge", "--abort", check=False)
                    m["aborted"] = left
                else:
                    pc.git(repo, "add", "-A")
                    pc.git(repo, "commit", "-q", "--no-edit", check=False)
        merges.append(m)
        if not m.get("aborted"):
            before.append(part)
    return merges, pc.phase(figures, time.time() - t)

def writable(path):
    """Some tests take the write permission away from their fixtures and,
    when stopped, leave it so."""
    if os.path.exists(path):
        subprocess.run(["chmod", "-R", "u+rwX", path], capture_output=True)

def put_tests_back(lib, repo, base):
    """Whether a given test file was changed or removed; after, the tests are
    as they were given. Files added under them go: test runs leave some (a
    cookiecutter test writes a hook into its fixtures), and a worktree commits
    them."""
    if isinstance(lib, KiriTask):
        return lib.restore_tests(repo, base)
    writable(os.path.join(repo, lib.tests))
    changed = bool(pc.git(repo, "diff", "--name-only", "--diff-filter=MD", base, "--", lib.tests).strip())
    pc.git(repo, "checkout", base, "--", lib.tests)
    for f in pc.git(repo, "diff", "--name-only", "--diff-filter=A", base, "--", lib.tests).split():
        pc.git(repo, "rm", "-q", "-f", "--", f)
    # Untracked directories go first, by Python: an agent's cookiecutter made
    # fake-project/fake-project/... under the fixtures at each test run, deeper
    # than git can walk ("File name too long"; Haiku, E7 of #214).
    for d in pc.git(repo, "ls-files", "--others", "--directory", "-z", "--", lib.tests).split("\0"):
        if d.endswith("/"):
            shutil.rmtree(os.path.join(repo, d), ignore_errors=True)
    pc.git(repo, "clean", "-q", "-f", "-d", "--", lib.tests)
    return changed

class Clock:
    """The time an arm has, with `--deadline`: the work, the merge and
    the integration all come out of it. Without, each agent has `--timeout`."""
    def __init__(self, limit, normal):
        self.limit, self.normal, self.start = limit, normal, time.time()

    def left(self):
        return None if self.limit is None else self.limit - (time.time() - self.start)

    def go(self):
        """Give the next phase's agents the time left (they are stopped when
        it runs out); False when there is none worth starting."""
        left = self.left()
        ac.AGENT_TIMEOUT = self.normal if left is None else max(left, 0)
        return left is None or left > 10

def run_arm(opts, lib, arm, d, limit=None):
    repo = os.path.join(d, "repo")
    base = lib.repo(repo)
    phases, merges, refused, fog_unsaved = {}, None, None, None
    clock = Clock(limit, opts.timeout)
    clock.go()
    t = time.time()
    if arm == "one":
        phases["work"] = pc.agents(opts, d, [("all", work_prompt(lib, None, "one"), repo, "standard", None, [TESTS])])
    elif arm == "shared":
        phases["work"] = pc.agents(opts, d, [(p, work_prompt(lib, p, "shared"), repo, "standard", None, [TESTS]) for p in lib.parts])
    elif arm == "worktree":
        trees = {p: os.path.join(d, f"wt-{p}") for p in lib.parts}
        for p, w in trees.items():
            pc.git(repo, "worktree", "add", "-q", "-b", BRANCH + p, w)
            lib.runner(w)
        phases["work"] = pc.agents(opts, d, [(p, work_prompt(lib, p, "worktree"), trees[p], "standard", None, [TESTS]) for p in lib.parts])
        for p, w in trees.items():
            pc.commit_all(w, f"Implement {p}")
        merges, phases["merge"] = merge(opts, d, lib, repo, clock)
        if lib.split == "independent":
            branches = {p: (pc.git(w, "rev-parse", "HEAD").strip(), w) for p, w in trees.items()}
    elif arm == "kiri-commit":
        # No fog: each agent commits its own changes on HEAD (no push, no
        # pull request: --commit-head).
        sock = os.path.join(tempfile.mkdtemp(prefix="kiri-c0-"), "k.sock")
        session = ac.Session(opts.kiri, repo, lib.files()[0], sock)
        try:
            tools = [t for t in ac.KIRI_TOOLS if t != "kiri_fog"]
            mcp = {p: ac.mcp_config(d, f"mcp-{p}.json", ["--socket", sock, "--commit-head", "--tools", ",".join(tools), "--name", p,
                                                         "--log", os.path.join(d, f"bridge-{p}.log")]) for p in lib.parts}
            phases["work"] = pc.agents(opts, d, [(p, work_prompt(lib, p, "kiri-commit"), repo, "kiri", mcp[p], [TESTS]) for p in lib.parts])
            unsaved = sorted(b["path"] for b in ac.rpc(repo, "state", sock).get("buffers") or [] if b.get("modified") and b.get("path"))
        finally:
            session.close()
            shutil.rmtree(os.path.dirname(sock), ignore_errors=True)
        refused = sum(ac.conflicts(os.path.join(d, f"bridge-{p}.log")) for p in lib.parts)
        # What the agents committed, and what they left (before the tests
        # are put back and the rest is committed as "The work").
        # A file that differs from HEAD only by the newline at its end is
        # kept apart: kiri adds that newline when it saves a file that has
        # none (the stubs), and it is in no agent's changes, so kiri_commit
        # leaves it.
        left, eol = [], []
        for l in pc.git(repo, "status", "--porcelain").splitlines():
            f = l[3:]
            if f.startswith(lib.tests + "/"):
                continue
            try:
                now = open(os.path.join(repo, f), "rb").read()
                old = subprocess.run(["git", "show", f"HEAD:{f}"], cwd=repo, capture_output=True, check=True).stdout
                (eol if now.rstrip(b"\n") == old.rstrip(b"\n") else left).append(f)
            except (OSError, subprocess.CalledProcessError):
                left.append(f)
        own = {"shas": pc.git(repo, "rev-list", "--reverse", f"{base}..HEAD").split(), "unsaved": unsaved,
               "left": sorted(left), "eol_only": sorted(eol)}
    else:
        sock = os.path.join(tempfile.mkdtemp(prefix="kiri-c0-"), "k.sock")
        session = ac.Session(opts.kiri, repo, lib.files()[0], sock)
        try:
            ac.rpc(repo, "fog", sock, enter=True)
            mcp = {p: ac.mcp_config(d, f"mcp-{p}.json", ["--socket", sock, "--tools", ",".join(ac.FOG_TOOLS), "--name", p,
                                                         "--log", os.path.join(d, f"bridge-{p}.log")]) for p in lib.parts}
            phases["work"] = pc.agents(opts, d, [(p, work_prompt(lib, p, "kiri"), repo, "kiri", mcp[p], [TESTS]) for p in lib.parts])
            # A file an agent opened in a directory that is not there (a
            # scratch file) cannot be saved: it is left, and named.
            unsaved = []
            for x in ac.rpc(repo, "fog", sock, clear=True)["files"]:
                try:
                    ac.rpc(repo, "save", sock, path=x["path"])
                except RuntimeError:
                    unsaved.append(x["path"])
            fog_unsaved = unsaved
        finally:
            session.close()
            shutil.rmtree(os.path.dirname(sock), ignore_errors=True)
        refused = sum(ac.conflicts(os.path.join(d, f"bridge-{p}.log")) for p in lib.parts)
    tests_changed = put_tests_back(lib, repo, base)
    pc.commit_all(repo, "The work")
    after_work = lib.score(repo)
    final = after_work
    more = {"after_work": extra(lib)} if extra(lib) else {}
    if after_work < 1 and clock.go():
        phases["integrate"] = pc.agents(opts, d, [("integrate", integrate_prompt(lib, HOW[arm]), repo, "standard", None, [TESTS])])
        tests_changed = put_tests_back(lib, repo, base) or tests_changed
        pc.commit_all(repo, "Integrate")
        final = lib.score(repo)
        if more:
            more["final"] = extra(lib)
    wall = round(time.time() - t, 1)
    # Independent: each branch alone, scored after the clock stopped (its
    # own part's tests should pass on it, the others' parts still stubbed).
    alone = None
    if arm == "worktree" and lib.split == "independent":
        alone = {}
        for p, (sha, w) in branches.items():
            put_tests_back(lib, w, base)
            pc.git(w, "checkout", "-q", "--detach", sha)
            lib.runner(w)
            alone[p] = {"commit": sha[:9], "score": lib.score(w), **extra(lib)}
    return {
        **({"kiri_commit": own_commits(lib, d, repo, own)} if arm == "kiri-commit" else {}),
        **({"branches_alone": alone} if alone else {}),
        "repo": lib.name, "arm": arm, "split": None if arm == "one" and lib.split != "independent" else lib.split,
        "model": opts.model, "limit_s": limit,
        "wall_s": wall,
        "cost_usd": round(sum(p["cost_usd"] for p in phases.values()), 4), "turns": sum(p["turns"] for p in phases.values()),
        "tool_errors": sum(p["tool_errors"] for p in phases.values()), "score_after_work": after_work, "score": final,
        "tests_changed": tests_changed, "merges": merges, "refused_409": refused,
        **({"score_details": more} if more else {}),
        "changed": pc.git(repo, "diff", "--shortstat", base, "HEAD").strip(), "phases": phases,
        **({"fog_unsaved": fog_unsaved} if fog_unsaved else {}),
    }

def stamp(ev):
    try:
        return datetime.datetime.fromisoformat(ev["timestamp"].replace("Z", "+00:00")).timestamp()
    except (KeyError, ValueError, AttributeError):
        return None

def own_commits(lib, d, repo, own):
    """kiri-commit: what each agent's kiri_commit calls did (from its
    transcript), what was left uncommitted, and the score of each of the
    agents' commits alone, checked out in a worktree of its own: a commit
    holds one agent's changes on the commit before it, a tree that may never
    have been on the disk."""
    agents = {}
    for p in lib.parts:
        out = agents[p] = {"calls": 0, "commits": 0, "refused": 0, "refused_hunks": 0, "other_errors": 0, "waited_s": 0.0}
        asked = {}
        path = os.path.join(d, f"transcript-{p}.jsonl")
        for line in open(path) if os.path.exists(path) else []:
            try:
                ev = json.loads(line)
            except ValueError:
                continue
            msg = ev.get("message") if isinstance(ev, dict) else None
            content = msg.get("content") if isinstance(msg, dict) else None
            for b in content if isinstance(content, list) else []:
                if not isinstance(b, dict):
                    continue
                if ev.get("type") == "assistant" and b.get("type") == "tool_use" and b.get("name", "").endswith("kiri_commit"):
                    asked[b["id"]] = (stamp(ev), (b.get("input") or {}).get("wait_seconds") or 0)
                elif ev.get("type") == "user" and b.get("type") == "tool_result" and b.get("tool_use_id") in asked:
                    t0, wait = asked.pop(b["tool_use_id"])
                    text = b.get("content")
                    if isinstance(text, list):
                        text = " ".join(x.get("text", "") for x in text if isinstance(x, dict))
                    text = text or ""
                    out["calls"] += 1
                    if text.startswith("committed "):
                        out["commits"] += 1
                    elif "not committed yet" in text:
                        out["refused"] += 1
                        out["refused_hunks"] += text.count("not committed yet")
                    else:
                        out["other_errors"] += 1
                    t1 = stamp(ev)
                    if wait and t0 is not None and t1 is not None:
                        out["waited_s"] += t1 - t0
        out["waited_s"] = round(out["waited_s"], 1)
    scores = []
    for sha in own["shas"]:
        w = os.path.join(d, f"at-{sha[:9]}")
        pc.git(repo, "worktree", "add", "-q", "--detach", w, sha)
        lib.runner(w)
        scores.append({"commit": sha[:9], "subject": pc.git(repo, "log", "-1", "--format=%s", sha).strip(), "score": lib.score(w),
                       **extra(lib)})
        writable(w)
        pc.git(repo, "worktree", "remove", "--force", w, check=False)
        shutil.rmtree(w, ignore_errors=True)
    return {"agents": agents, "commits": scores, "left_uncommitted": own["left"], "left_eol_only": own.get("eol_only", []),
            "unsaved": own["unsaved"]}

def extra(lib):
    """What the last score of `lib` saw besides it (kiri: whether it built,
    the unit tests, the cases that stopped matching; independent: each
    part's score, the whole suite's, the tests broken anew)."""
    return lib.extra()

def selfcheck_independent(lib):
    """The independent parts: each part's stubs break only tests under its
    own test paths, no test is broken by two parts, and the start breaks
    exactly what the parts do one by one."""
    lib.split = "independent"
    broken, parts = lib.broken()
    bad = []
    for p, b in parts.items():
        mods = tuple(f[:-3].replace("/", ".") if f.endswith(".py") else f.replace("/", ".") for f in lib.test_files(p))
        outside = sorted(i for i in b if not i.startswith(mods))
        if outside:
            bad.append(f"{p}: {len(outside)} of its tests are outside its test paths ({outside[:3]})")
        for q, c in parts.items():
            if p < q and b & c:
                bad.append(f"{p} and {q} break the same {len(b & c)} tests")
    union = set().union(*parts.values())
    if union != broken:
        bad.append(f"the start breaks {len(broken - union)} tests no part does alone, and {len(union - broken)} it does not")
    with tempfile.TemporaryDirectory() as t:
        lib.repo(os.path.join(t, "r"))
        stubs = lib.score(os.path.join(t, "r"))
    print(f"{lib.name} independent: the start breaks {len(broken)} tests; by part "
          f"{', '.join(f'{p} {len(b)}' for p, b in parts.items())}; the start scores {stubs}; {'; '.join(bad) or 'ok'}", flush=True)
    return bool(bad) or stubs > 0 or not broken

def selfcheck(libs, split=""):
    bad = False
    for lib in libs:
        if isinstance(lib, KiriTask):
            bad |= not lib.selfcheck()
            continue
        lib.ready()
        if "independent" in split.split(","):
            if lib.name not in INDEPENDENT:
                print(f"{lib.name}: no independent parts (INDEPENDENT)", flush=True)
                bad = True
            else:
                bad |= selfcheck_independent(lib)
            continue
        stubbed = set(lib.stubbed_files())
        parts = {f for p in SPLITS[lib.name].values() for f in p}
        missing = sorted(stubbed - parts)
        absent = sorted(f for f in parts if not os.path.exists(os.path.join(lib.base, lib.src, f)))
        named = [f for p in TEST_SPLITS[lib.name].values() for f in p if f != REST]
        absent += [f for f in named if not os.path.exists(os.path.join(lib.base, lib.tests, f))]
        tests = {p: len(lib.test_files(p)) for p in TEST_SPLITS[lib.name]}
        want = lib.reference()
        per = {p: sum(1 for i in want if any(i.startswith(f[:-3].replace("/", ".") + "::") or i.startswith(f[:-3].replace("/", ".") + ".")
                                              for f in lib.test_files(p))) for p in TEST_SPLITS[lib.name]}
        with tempfile.TemporaryDirectory() as t:
            lib.repo(os.path.join(t, "r"))
            stubs = lib.score(os.path.join(t, "r"))
        print(f"{lib.name}: {len(want)} tests pass on the original; the stubs score {stubs}; "
              f"stubbed files outside the parts: {missing or 'none'}; named but absent: {absent or 'none'}; "
              f"tests split (files / passing tests): {', '.join(f'{p} {tests[p]}/{per[p]}' for p in tests)}", flush=True)
        bad |= bool(missing or absent) or not want or stubs > 0.7 or not all(tests.values()) or sum(per.values()) != len(want)
    sys.exit(1 if bad else 0)

def main():
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("kiri", nargs="?")
    ap.add_argument("results", nargs="?")
    ap.add_argument("--repos", default=",".join(SPLITS), help="the libraries, of " + ", ".join(SPLITS)
                    + "; or kiri (tools/kiri_task.py)")
    ap.add_argument("--split", default=",".join(SPLIT_KINDS), help="how the three agents divide the work: files, tests, or both")
    ap.add_argument("--reps", type=int, default=1)
    ap.add_argument("--model", default="sonnet")
    ap.add_argument("--only", help="run only the runs whose name contains this (e.g. /kiri/, tinydb)")
    ap.add_argument("--timeout", type=float, default=2400, help="seconds an agent may take")
    ap.add_argument("--budget", type=float, default=20, help="dollars an agent may spend")
    ap.add_argument("--selfcheck", action="store_true", help="make the libraries ready and check them (no agents, no cost)")
    ap.add_argument("--deadline", action="store_true", help="give each run the time in DEADLINES for everything (work, "
                    "merge, integration); the score is what is there when it runs out")
    opts = ap.parse_args()
    rows = dataset()
    libs = [KiriTask() if n == "kiri" else Library(n, rows[n]) for n in opts.repos.split(",")]
    if opts.selfcheck:
        return selfcheck(libs, opts.split)
    missing = [lib.name for lib in libs if "independent" in opts.split.split(",") and lib.name not in INDEPENDENT]
    if missing:
        ap.error(f"no independent parts for {', '.join(missing)} (INDEPENDENT)")
    if not opts.results:
        ap.error("give the kiri to use and a directory for the results")
    os.environ.pop("KIRI_SOCKET", None)
    ac.AGENT_TIMEOUT, ac.BUDGET = opts.timeout, opts.budget
    opts.kiri = os.path.abspath(shutil.which(opts.kiri) or opts.kiri)
    os.makedirs(opts.results, exist_ok=True)
    log = os.path.join(opts.results, "results.jsonl")
    missing = [lib.name for lib in libs if opts.deadline and lib.name not in DEADLINES]
    if missing:
        ap.error(f"no deadline for {', '.join(missing)} (DEADLINES)")
    limits = {lib.name: DEADLINES[lib.name] for lib in libs} if opts.deadline else {}
    done = {json.loads(l)["name"] for l in open(log)} if os.path.exists(log) else set()
    for rep in range(1, opts.reps + 1):
        for lib in libs:
            lib.ready()
            # One agent does not split; the others run once per split.
            # An extra arm only when `--only` names it.
            arms = [a for a in ARMS if a != "one"] + [a for a in EXTRA_ARMS if opts.only and f"/{a}/" in opts.only]
            kinds = [s for s in opts.split.split(",") if s != "independent"]
            runs = ([("one", None)] if kinds else []) + [(arm, s) for s in kinds for arm in arms]
            # Independent parts start from another tree: one agent too.
            if "independent" in opts.split.split(","):
                runs += [(arm, "independent") for arm in INDEPENDENT_ARMS]
            for arm, split in runs:
                name = f"commit0/{lib.name}/{arm}/{rep}" if split is None else f"commit0/{lib.name}/{split}/{arm}/{rep}"
                if split == "independent" and lib.name not in INDEPENDENT:
                    continue
                if name in done or (opts.only and opts.only not in name):
                    continue
                lib.split = split or "files"
                d = os.path.join(opts.results, name.replace("/", "-"))
                writable(d)
                shutil.rmtree(d, ignore_errors=True)
                os.makedirs(d)
                print(f"{time.strftime('%H:%M:%S')} {name} ...", flush=True)
                opts.stall = STALLS.get(lib.name, 300)
                try:
                    slept = ac.Slept()
                    r = run_arm(opts, lib, arm, d, limits.get(lib.name))
                    if slept.seconds() > 5:
                        raise ac.Unusable(f"the machine slept {slept.seconds():.0f} s in it")
                    ac.usable([a for p in r["phases"].values() for a in p["agents"].values()], STALLS.get(lib.name, 300))
                except ac.Unusable as e:
                    sys.exit(f"    stopped, nothing recorded: {e} (the run is left in {d})")
                r["name"] = name
                with open(log, "a") as f:
                    f.write(json.dumps(r, ensure_ascii=False) + "\n")
                hunks = sum(m["hunks"] for m in r["merges"]) if r["merges"] else "-"
                print(f"    {r['wall_s']}s  ${r['cost_usd']}  score {r['score_after_work']} -> {r['score']}  merge hunks {hunks}"
                      f"  409 {r['refused_409'] if r['refused_409'] is not None else '-'}  tests changed {r['tests_changed']}", flush=True)

if __name__ == "__main__":
    main()
