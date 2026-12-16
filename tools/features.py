#!/usr/bin/env python3
"""Check kiri's Cargo features one by one, in a target directory thrown away
at the end (#229).

    python3 tools/features.py [FEATURE ...] [--clippy] [--keep DIR]

Runs `cargo clippy --all-targets -- -D warnings` and `cargo test` with no
built-in features, with each feature alone (`--no-default-features
--features X`), and, as CI does, clippy with each feature outside the default
build (`--features claude`, ...) and the tests with all of them together.
Names given narrow it to the runs about them. The default build is not run
here: `cargo test` in the repository does it, in target/.

Every run of a combination leaves its own build behind (about 300MB each,
2026-12-14), and cargo never removes it: in target/ they piled up to tens of
GB. So the builds go to a temporary directory (CARGO_TARGET_DIR), removed at
the end, without incremental compilation (each is built once). `--keep DIR`
builds in DIR and leaves it there, to run again faster.

Exit code 0 when every run passed.
"""

import argparse
import json
import os
import shutil
import subprocess
import sys
import tempfile
import time

# Outside the default build (Cargo.toml): CI runs clippy with each of them on
# top of the default features, and the tests with all of them at once.
EXTRA = ["claude", "lsp", "tabzoom"]
CLIPPY = ["--all-targets", "--", "-D", "warnings"]


def features(root):
    out = subprocess.run(["cargo", "metadata", "--no-deps", "--format-version", "1"], cwd=root,
                         capture_output=True, text=True, check=True).stdout
    pkg = next(p for p in json.loads(out)["packages"] if p["name"] == "kiri")
    return sorted(f for f in pkg["features"] if f != "default")


def runs(names, clippy_only):
    """(label, cargo arguments, the features it is about)."""
    out = []

    def both(label, args, about):
        out.append((f"clippy {label}", ["clippy", *args, *CLIPPY], about))
        if not clippy_only:
            out.append((f"test {label}", ["test", *args], about))

    both("--no-default-features", ["--no-default-features"], set())
    for f in names:
        both(f"--features {f} alone", ["--no-default-features", "--features", f], {f})
    for f in EXTRA:
        out.append((f"clippy --features {f}", ["clippy", "--features", f, *CLIPPY], {f}))
    if not clippy_only:
        together = ",".join(EXTRA)
        out.append((f"test --features {together}", ["test", "--features", together], set(EXTRA)))
    return out


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("only", nargs="*", metavar="FEATURE", help="only the runs about these features")
    ap.add_argument("--clippy", action="store_true", help="clippy only, no tests")
    ap.add_argument("--keep", metavar="DIR", help="build in DIR and leave it there")
    opts = ap.parse_args()

    root = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
    names = features(root)
    unknown = [f for f in opts.only if f not in names]
    if unknown:
        sys.exit(f"not a feature of kiri: {', '.join(unknown)} (they are: {', '.join(names)})")
    todo = runs(names, opts.clippy)
    if opts.only:
        todo = [r for r in todo if r[2] & set(opts.only)]

    target = os.path.abspath(opts.keep) if opts.keep else tempfile.mkdtemp(prefix="kiri-features-")
    env = dict(os.environ, CARGO_TARGET_DIR=target, CARGO_INCREMENTAL="0", CARGO_TERM_COLOR="never")
    failed = []
    try:
        for i, (label, args, _) in enumerate(todo, 1):
            start = time.monotonic()
            print(f"[{i}/{len(todo)}] cargo {label} ...", end=" ", flush=True)
            r = subprocess.run(["cargo", *args], cwd=root, env=env, stdout=subprocess.PIPE,
                               stderr=subprocess.STDOUT, text=True)
            took = time.monotonic() - start
            if r.returncode == 0:
                print(f"ok ({took:.0f}s)", flush=True)
            else:
                print(f"FAILED ({took:.0f}s)", flush=True)
                print("\n".join("    " + l for l in r.stdout.splitlines()[-40:]), flush=True)
                failed.append(label)
    except KeyboardInterrupt:
        failed.append("(stopped)")
    finally:
        if not opts.keep:
            shutil.rmtree(target, ignore_errors=True)
    if failed:
        print(f"\n{len(failed)} failed: " + "; ".join(failed))
        return 1
    print(f"\nall {len(todo)} passed")
    return 0


if __name__ == "__main__":
    sys.exit(main())
