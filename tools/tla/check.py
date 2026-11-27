#!/usr/bin/env python3
"""Check the TLA+ models of kiri with TLC (#156).

    python3 tools/tla/check.py [-k NAME]

Every model in CASES is checked with its .cfg; a case either holds, or is
expected to break one property (a known limitation, or a bug kiri had):
then TLC must find that the property is violated, and a model that holds
there fails the check, as `KNOWN` does in tools/vim_compat.py.

TLC comes from tla2tools.jar, which this script does not download: give
its path in TLA2TOOLS, or put it at ~/.cache/kiri/tla2tools.jar (the
command to fetch it is printed when it is missing). A jar other than the
release named here is used, with a warning. Java 11 or later.
"""
import argparse
import hashlib
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time

VERSION = "1.7.4"   # TLC 2.19; .github/workflows/tla.yml fetches the same
URL = f"https://github.com/tlaplus/tlaplus/releases/download/v{VERSION}/tla2tools.jar"
SHA256 = "936a262061c914694dfd669a543be24573c45d5aa0ff20a8b96b23d01e050e88"
HERE = os.path.dirname(os.path.abspath(__file__))

# (model, config, the property TLC must find violated, or None if all hold)
CASES = [
    ("KiriEdits", "KiriEdits", None),
    ("KiriEdits", "KiriEditsVersion", None),
    ("KiriEdits", "KiriEditsBlind", "NoBlind"),
    ("KiriEdits", "KiriEditsJoinedSteps", "UndoOneAuthor"),
    ("DeepFogPeers", "DeepFogPeers", None),
]


def jar():
    path = os.environ.get("TLA2TOOLS") or os.path.expanduser("~/.cache/kiri/tla2tools.jar")
    if not os.path.isfile(path):
        sys.exit(f"tla2tools.jar not found at {path}: fetch it with\n"
                 f"  mkdir -p ~/.cache/kiri && curl -fsSL -o {path} {URL}\n"
                 f"or give its path in TLA2TOOLS")
    with open(path, "rb") as f:
        if hashlib.sha256(f.read()).hexdigest() != SHA256:
            print(f"warning: {path} is not the tla2tools.jar of v{VERSION}", file=sys.stderr)
    return path


def run(tools, model, cfg):
    """TLC's verdict on one model: None if every property holds, else the
    name of the one violated. Exits on anything else (a parse error)."""
    meta = tempfile.mkdtemp(prefix="kiri-tlc-")
    try:
        r = subprocess.run(["java", "-XX:+UseParallelGC", "-cp", tools, "tlc2.TLC", "-workers", "auto", "-deadlock",
                            "-cleanup", "-metadir", meta, "-config", f"{cfg}.cfg", f"{model}.tla"],
                           cwd=HERE, capture_output=True, text=True)
    finally:
        shutil.rmtree(meta, ignore_errors=True)
    out = r.stdout + r.stderr
    if "Model checking completed. No error has been found." in out:
        # The last count is the total (the progress lines before it have
        # commas in their numbers).
        states = re.findall(r"([\d,]+) distinct states found", out)
        return None, states[-1].replace(",", "") if states else "?"
    m = re.search(r"Error: (?:Invariant|Action property|Temporal properties were|Property) (\w+)? ?(?:is )?violated", out)
    if m and m.group(1):
        return m.group(1), out
    sys.exit(f"TLC failed on {model} with {cfg}.cfg:\n{out}")


def main():
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("-k", help="only the configs whose name has this in it")
    args = ap.parse_args()
    tools = jar()
    failed = 0
    for model, cfg, broken in CASES:
        if args.k and args.k not in cfg:
            continue
        t = time.time()
        got, detail = run(tools, model, cfg)
        took = f"{time.time() - t:.1f}s"
        if got == broken:
            what = f"{detail} states, every property holds" if got is None else f"{got} is violated, as expected"
            print(f"ok    {cfg:24} {what} ({took})")
            continue
        failed += 1
        if got is None:
            print(f"FAIL  {cfg:24} expected {broken} to be violated, but every property holds: "
                  f"take the case out of the expected failures ({took})")
        else:
            print(f"FAIL  {cfg:24} {got} is violated ({took}):\n{detail}")
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
