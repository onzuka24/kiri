#!/usr/bin/env python3
"""Let several Claude Code agents fix kiri itself, in one kiri session.

usage: python3 tools/agent_dogfood.py <results dir> [--model opus]

Runs real agents (`claude -p`), so it costs money. Starts kiri with a
screen (in a PTY) and `--listen` at the root of this repository, on the
current branch, and one agent per item below. Each agent reads and edits
the code through the kiri MCP tools only (tools/kiri_mcp.py --socket), may
run only the commands in COMMANDS, and commits its own change with
kiri_commit. The working tree must be clean: the agents' commits go onto
the current branch.

Writes <results dir>/results.json (per agent: time, turns, cost, tool
calls, failed calls) and the transcripts beside it.
"""
import argparse, json, os, pty, select, shutil, subprocess, sys, threading, time

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
BRIDGE = os.path.join(ROOT, "tools", "kiri_mcp.py")
KIRI_TOOLS = ["kiri_list_buffers", "kiri_read", "kiri_replace", "kiri_substitute", "kiri_edit", "kiri_insert", "kiri_write",
              "kiri_search", "kiri_save", "kiri_commit", "kiri_wait_changes"]
# Prefix rules: the command must start with this.
COMMANDS = ["cargo build --release", "cargo test", "cargo clippy --all-targets", "python3 tools/vim_compat.py", "grep -n", "grep -rn"]
ATTRIBUTION = "Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>"

COMMON = f"""You are working on kiri, a Vim-compatible editor in Rust (this repository; read CLAUDE.md for how it is built and checked).
Two other agents are fixing other items of issue #46 AT THE SAME TIME, in the same files (most likely src/editor.rs and
tools/vim_compat.py), through the same editor session. So:

- Read and change files ONLY with the kiri tools (kiri_read, kiri_search, kiri_replace, kiri_write, ...). Do not use any other
  way to edit files. `grep -n` / `grep -rn` may help to find things, but they read the disk, which can lag the editor.
- Change only what your item needs. Make each change complete in one call when you can, and save it (`save: true`): the
  build and the tests read the disk, and the other agents build the same files. Never leave a saved file that does not compile.
- If the build or a test fails in code you did not touch, someone else is in the middle of a change: call
  kiri_wait_changes (timeout_seconds 60) and try again. Do not "fix" their code.
- An edit can be refused because the text changed under you: read again and redo it.
- You may run only these commands: {", ".join(f"`{c} ...`" for c in COMMANDS)}. The build is shared: it may wait for a lock.
- Check your fix with the differential test against Neovim, e.g. `python3 tools/vim_compat.py --no-vim -k "dge" target/release/kiri`
  (after `cargo build --release`), and run `cargo test` before you commit.
- Add your keys as cases to CASES in tools/vim_compat.py (text, keys), next to the other cases of issue #46 if there are any.
- When it all passes, commit your own changes with kiri_commit (wait_seconds 180), with the message given below. Never use git
  yourself. Then reply with two or three sentences: what was wrong and what you changed.
"""

ITEMS = {
    "dge": """Your item: `dge` at the very start of the buffer.

In Neovim, `ge` at the first character of the buffer fails, so `dge` there does nothing (and a failed motion ends the
command: in `dgex` the `x` still runs, as typed keys). kiri deletes the first character instead. Neovim, on the text
"one two\\nthree four\\nfive six\\n" with the cursor at the start:
- `dge`  -> text unchanged, cursor 1:1, no register written
- `dgex` -> "ne two\\n...", register " holds "o"
- `wdge` and `lldge` already match Neovim (they delete back to the end of the previous word / the start); keep them working.
Commit message: "Do nothing on dge at the start of the buffer (#46)".""",
    "count": """Your item: a count on the last line, for doubled linewise operators.

In Neovim, on the LAST line of the buffer, `2>>`, `3>>`, `3dd` and `3gUU` (a count greater than 1 for an operator applied
to lines, `>>` `<<` `dd` `cc` `yy` `gUU` `guu` `g~~` `gqq` ...) do nothing: the command fails. On any other line a count larger
than the lines left still works up to the end (`j5dd` on a 3-line buffer deletes lines 2 and 3, `j3>>` indents 2 and 3).
kiri instead applies them to the last line. Neovim, on "one two\\nthree four\\nfive six\\n":
- `G3>>`, `G2>>`, `G3dd`, `G3gUU` -> text unchanged, cursor 3:1, no register written
- `j3>>`, `j3dd`, `j5dd`, `Gdd` already match Neovim; keep them working.
Commit message: "Fail on a count past the last line for doubled operators (#46)".""",
    "vp": """Your item: `vp` (put in Visual mode) when the register is empty.

In Neovim, putting an empty register over a selection still deletes the selection, and the deleted text goes to the
registers as any delete would. kiri does nothing. Neovim, on "one two\\nthree four\\nfive six\\n" with nothing yanked yet:
- `vp`   -> "ne two\\n...", cursor 1:1, register " holds "o" (characterwise)
- `vpx`  -> "e two\\n...", register " holds "n"
- `lvlp` -> "o two\\n...", cursor 1:2, register " holds "ne"
- `Vp`   -> "three four\\nfive six\\n", register " holds "one two\\n" (linewise)
- `"avp` -> "ne two\\n...", register " holds "o"
- `vyjvp` (a non-empty register) already matches Neovim; keep it working.
Commit message: "Delete the selection on vp with an empty register (#46)".""",
}


def run_agent(name, prompt, mcp, out, model, log):
    allowed = [f"mcp__kiri__{t}" for t in KIRI_TOOLS] + [f"Bash({c}:*)" for c in COMMANDS]
    cmd = ["claude", "-p", prompt, "--model", model, "--output-format", "stream-json", "--verbose", "--no-session-persistence",
           "--strict-mcp-config", "--mcp-config", mcp, "--tools", "Bash", "--allowedTools", ",".join(allowed), "--max-budget-usd", "10"]
    t = time.time()
    with open(out, "w") as f:
        p = subprocess.run(cmd, cwd=ROOT, stdout=f, stderr=subprocess.PIPE, text=True, timeout=3600)
    wall = time.time() - t
    calls, failed, result = {}, [], {}
    names = {}
    for line in open(out):
        try:
            ev = json.loads(line)
        except ValueError:
            continue
        if ev.get("type") == "assistant":
            for b in ev["message"].get("content", []):
                if b.get("type") == "tool_use":
                    n = b["name"].replace("mcp__kiri__", "")
                    names[b["id"]] = (n, json.dumps(b["input"], ensure_ascii=False)[:160])
                    calls[n] = calls.get(n, 0) + 1
        elif ev.get("type") == "user":
            for b in ev["message"].get("content", []):
                if isinstance(b, dict) and b.get("type") == "tool_result" and b.get("is_error"):
                    c = b.get("content")
                    text = c if isinstance(c, str) else " ".join(x.get("text", "") for x in c if isinstance(x, dict))
                    failed.append({"tool": names.get(b["tool_use_id"], ("?", ""))[0], "input": names.get(b["tool_use_id"], ("", ""))[1], "error": text[:300]})
        elif ev.get("type") == "result":
            result = ev
    r = {"agent": name, "wall_s": round(wall, 1), "turns": result.get("num_turns"), "cost_usd": result.get("total_cost_usd"),
         "tool_calls": calls, "failed": failed, "reply": (result.get("result") or "")[:800], "exit": p.returncode,
         "stderr": p.stderr[-400:] if p.returncode else ""}
    log(f"{time.strftime('%H:%M:%S')} {name} done: {r['wall_s']} s, {r['turns']} turns, ${r['cost_usd']}, {len(failed)} failed calls")
    return r


def main():
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("results")
    ap.add_argument("--model", default="opus")
    ap.add_argument("--only", nargs="*", help="run only these items")
    opts = ap.parse_args()
    if subprocess.run(["git", "status", "--porcelain", "--untracked-files=no"], cwd=ROOT, capture_output=True, text=True).stdout.strip():
        sys.exit("the working tree has changes: commit or stash them first (the agents commit onto the current branch)")
    os.makedirs(opts.results, exist_ok=True)
    results = os.path.abspath(opts.results)
    sock = os.path.join(os.environ.get("TMPDIR", "/tmp"), f"kd{os.getpid()}.sock")
    head = subprocess.run(["git", "rev-parse", "HEAD"], cwd=ROOT, capture_output=True, text=True).stdout.strip()

    pid, fd = pty.fork()
    if pid == 0:
        os.chdir(ROOT)
        os.environ["TERM"] = "xterm-256color"
        os.execv(os.path.join(ROOT, "target", "release", "kiri"), ["kiri", "--clean", "--listen", sock, "src/editor.rs"])
    def drain():
        while True:
            try:
                if select.select([fd], [], [], 0.1)[0] and not os.read(fd, 65536):
                    return
            except OSError:
                return
    threading.Thread(target=drain, daemon=True).start()
    for _ in range(100):
        if os.path.exists(sock):
            break
        time.sleep(0.05)

    lock = threading.Lock()
    def log(s):
        with lock:
            print(s, flush=True)
    items = {k: v for k, v in ITEMS.items() if not opts.only or k in opts.only}
    out = {}
    def go(name, text):
        mcp = os.path.join(results, f"mcp-{name}.json")
        json.dump({"mcpServers": {"kiri": {"command": sys.executable, "args": [BRIDGE, "--socket", sock, "--log", os.path.join(results, f"bridge-{name}.log")]}}}, open(mcp, "w"))
        prompt = COMMON + "\n" + text.replace("Commit message: \"", "Commit message (then a blank line and \"" + ATTRIBUTION + "\"): \"")
        out[name] = run_agent(name, prompt, mcp, os.path.join(results, f"transcript-{name}.jsonl"), opts.model, log)
    log(f"{time.strftime('%H:%M:%S')} starting {', '.join(items)} with {opts.model}")
    t = time.time()
    threads = [threading.Thread(target=go, args=kv) for kv in items.items()]
    for th in threads:
        th.start()
    for th in threads:
        th.join()
    wall = time.time() - t
    try:
        os.write(fd, b"\x1b:qa!\r")
    except OSError:
        pass
    for _ in range(60):
        if os.waitpid(pid, os.WNOHANG)[0]:
            break
        time.sleep(0.05)
    else:
        os.kill(pid, 9)
    commits = subprocess.run(["git", "log", "--format=%h %s", f"{head}..HEAD"], cwd=ROOT, capture_output=True, text=True).stdout.splitlines()
    dirty = subprocess.run(["git", "status", "--porcelain", "--untracked-files=no"], cwd=ROOT, capture_output=True, text=True).stdout
    summary = {"wall_s": round(wall, 1), "cost_usd": round(sum(r["cost_usd"] or 0 for r in out.values()), 2), "commits": commits,
               "left_uncommitted": dirty.splitlines(), "agents": out}
    json.dump(summary, open(os.path.join(results, "results.json"), "w"), ensure_ascii=False, indent=1)
    log(json.dumps({k: summary[k] for k in ("wall_s", "cost_usd", "commits", "left_uncommitted")}, ensure_ascii=False, indent=1))


if __name__ == "__main__":
    main()
