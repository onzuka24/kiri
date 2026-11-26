#!/usr/bin/env python3
"""A branch and a draft pull request for one deep fog (#123).

In the deep fog (#75, #88) nobody commits until the end, when the whole
change becomes one commit. So the branch and the pull request can be made
when the fog comes, and each member writes their own part of the PR's
description while they work. The last one puts the fog's diff on the branch
as one commit.

The pull request is the fog's, not one task's: work in a fog mixes, and
everyone who changes something while it lasts is in its diff, whatever
their task (a session that only edits is told so on its first edit). So it
starts with a name for the fog, and gets its title when it is finished.

    kiri_fog_pr.py start [--title "..."] [--branch fog/x] [--base main]
        Make the branch on the remote (an empty commit on the base, as
        GitHub opens no pull request for a branch with no commits), open a
        draft pull request, and write the description's draft file. Says
        the branch, the pull request and the draft. The title defaults to
        "deep fog <date>", the branch to fog/<date>-<time>.
    kiri_fog_pr.py show
        The fog's pull request and draft file, if there is one.
    kiri_fog_pr.py note
        Put the draft file on the pull request as its description.
    kiri_fog_pr.py finish --diff FILE [--diff FILE2] [-m MESSAGE] [--title T]
        Put the fog's diff (what kiri_fog answers when it clears, saved in a
        file by the bridge) on the branch as one commit, push it, and put
        the draft on the pull request (and `--title` as its title, for all
        that went in). The pull request stays a draft. The
        fixes made after the fog cleared are not in its diff: make them in
        a fog of their own and give its diff too, after the first.
    kiri_fog_pr.py drop
        Forget the fog's pull request (it and the branch stay on GitHub).
    kiri_fog_pr.py sync [--log]
        Bring the branch up to its upstream after a pull request was merged
        (#133): the changes it took are often in the working tree already,
        uncommitted, and `git pull` refuses then. A file left as it was
        gets the new text, one that has it already stays, one changed since
        stays and is named; then HEAD and the index move (`git reset`,
        not `--hard`). Nothing changes when the branch has commits of its
        own, or the index has changes. `start` and `finish` run it first,
        and the plugin's SessionStart hook in the background (`--log`:
        into `<git dir>/kiri/sync.log`).

The working tree and its checkout are never touched: the person and other
sessions may be working there, on another branch. The branch is made on
the remote only, and the commit is made with a temporary index from the
fog's diff, so what was in the working tree before the fog does not go in.

The draft is a file outside the working tree (`<git dir>/kiri/pr/`), which
the members edit through kiri like any other file: an edit is refused when
the text it replaces has changed, so nobody's part is lost, and the file
always holds everyone's parts, so whoever puts it on the pull request last
loses nothing either. Only the standard library is used; `gh` must be on
PATH and logged in.
"""

import argparse, fcntl, json, os, re, subprocess, sys, tempfile, time

TEMPLATE = """<!-- deep fog (kiri, #123). Everyone who changes something in the fog, whatever their task, writes their own part
under "Parts" through kiri (kiri_replace with save: true: replace the "parts end" line with your part followed by that line,
with `Closes #N` for an issue it settles) and keeps the others' parts. The one who finishes writes the summary and gives
the title. `kiri_fog_pr.py note` puts this file on the pull request. -->

## Summary

(the last one writes this when the fog clears)

## Parts

<!-- parts end: add yours above this line -->
"""


class Fail(Exception):
    pass


def run(args, cwd, env=None, input=None, check=True):
    p = subprocess.run(args, cwd=cwd, env=None if env is None else {**os.environ, **env}, input=input,
                       capture_output=True, text=True)
    if check and p.returncode != 0:
        raise Fail(f"{' '.join(args[:3])} failed: {(p.stderr or p.stdout).strip()}")
    return p


def git(cwd, *args, **kw):
    return run(["git", *args], cwd, **kw)


class Repo:
    def __init__(self, cwd):
        p = git(cwd, "rev-parse", "--path-format=absolute", "--show-toplevel", "--git-common-dir", "--absolute-git-dir", check=False)
        if p.returncode != 0:
            raise Fail("not in a git repository")
        self.top, common, gitdir = p.stdout.splitlines()
        self.gitdirs = [os.path.realpath(common), os.path.realpath(gitdir)]
        self.dir = os.path.join(common, "kiri", "pr")
        self.state = os.path.join(self.dir, "current.json")

    def git(self, *args, **kw):
        return git(self.top, *args, **kw)

    def current(self):
        try:
            with open(self.state) as f:
                return json.load(f)
        except FileNotFoundError:
            return None


def current(cwd):
    """The fog's pull request for the repository at `cwd`, or None (for the
    bridge: it never fails)."""
    try:
        return Repo(cwd).current()
    except (Fail, OSError, ValueError):
        return None


def describe(pr):
    return f"branch: {pr['branch']} (on {pr['remote']}, base {pr['base']})\npull request: {pr['url']}\ndraft: {pr['draft']}"


def sync(repo):
    """`sync`: (whether HEAD moved or a file wants a look, what to say)."""
    # Not the temporary index of a commit being made by hand (#123).
    env = {k: v for k, v in os.environ.items() if k not in ("GIT_INDEX_FILE", "GIT_DIR", "GIT_WORK_TREE")}

    def g(*args, check=True, input=None):
        p = subprocess.run(["git", *args], cwd=repo.top, env=env, input=input, capture_output=True, text=True)
        if check and p.returncode != 0:
            raise Fail(f"git {args[0]} failed: {(p.stderr or p.stdout).strip()}")
        return p
    branch = g("symbolic-ref", "-q", "--short", "HEAD", check=False).stdout.strip()
    if not branch:
        return False, "not on a branch: nothing to bring up"
    up = g("rev-parse", "--abbrev-ref", "--symbolic-full-name", "@{upstream}", check=False).stdout.strip()
    if not up:
        return False, f"{branch} has no upstream: nothing to bring up"
    gitdir = repo.gitdirs[1]
    busy = [n for n in ("MERGE_HEAD", "CHERRY_PICK_HEAD", "REVERT_HEAD", "rebase-merge", "rebase-apply", "BISECT_LOG")
            if os.path.exists(os.path.join(gitdir, n))]
    if busy:
        return False, f"{branch}: a {busy[0]} is in progress, nothing changed"
    kiri = os.path.dirname(repo.dir)
    os.makedirs(kiri, exist_ok=True)
    with open(os.path.join(kiri, "sync.lock"), "w") as lock:
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            return False, "another sync is running"
        remote = g("config", f"branch.{branch}.remote", check=False).stdout.strip() or "origin"
        p = g("fetch", "-q", remote, check=False)
        if p.returncode != 0:
            return False, f"git fetch {remote} failed: {(p.stderr or p.stdout).strip()}"
        old, new = g("rev-parse", "HEAD", "@{upstream}").stdout.split()
        if old == new:
            return False, f"{branch} is up to date with {up}"
        if g("merge-base", "--is-ancestor", old, new, check=False).returncode != 0:
            return False, f"{branch} has commits that {up} has not: nothing changed (pull by hand)"
        if g("diff", "--cached", "--quiet", "HEAD", check=False).returncode != 0:
            return False, f"{branch}: the index has changes, nothing changed"
        # What each changed file is at either end, and in the working tree.
        names = g("diff", "--name-only", "--no-renames", "-z", old, new).stdout.split("\0")[:-1]

        def blobs(commit):
            out = {}
            for row in g("ls-tree", "-r", "-z", "--full-tree", commit, "--", *names).stdout.split("\0")[:-1]:
                meta, name = row.split("\t", 1)
                mode, _, sha = meta.split()
                out[name] = (mode, sha)
            return out
        was, now = blobs(old), blobs(new)
        plain = [n for n in names if os.path.isfile(os.path.join(repo.top, n)) and not os.path.islink(os.path.join(repo.top, n))]
        shas = g("hash-object", "--stdin-paths", input="".join(n + "\n" for n in plain)).stdout.split() if plain else []
        here = dict(zip(plain, shas))
        update, remove, already, left = [], [], [], []
        for n in names:
            path = os.path.join(repo.top, n)
            w = here.get(n) if n in here else (None if not os.path.lexists(path) else "?")
            o, t = was.get(n), now.get(n)
            special = any(x and x[0] in ("120000", "160000") for x in (o, t))
            if not special and w == (t and t[1]):
                already.append(n)
            elif not special and w == (o and o[1]):
                (update if t else remove).append(n)
            else:
                left.append(n)
        g("reset", "-q", new)
        if update:
            g("checkout", "-q", "--pathspec-from-file=-", "--pathspec-file-nul", input="".join(n + "\0" for n in update))
        for n in remove:
            os.remove(os.path.join(repo.top, n))
    said = f"{branch}: {old[:9]}..{new[:9]} from {up}, {len(names)} file(s): {len(already)} were so in the working tree already, " \
           f"{len(update) + len(remove)} brought up"
    if left:
        said += f"; changed here too, the working tree's kept (see git diff): {', '.join(left)}"
    return True, said


def sync_first(repo):
    """`sync` before `start` and `finish`: said only when it did something,
    and never in their way."""
    try:
        moved, said = sync(repo)
    except (Fail, OSError) as e:
        moved, said = True, f"not brought up to the upstream: {e}"
    if moved:
        print(f"sync: {said}")


def sync_log(repo, said):
    """`sync --log`: a line in `<git dir>/kiri/sync.log`, of which the last
    200 stay."""
    path = os.path.join(os.path.dirname(repo.dir), "sync.log")
    try:
        with open(path) as f:
            lines = f.readlines()[-199:]
    except OSError:
        lines = []
    lines.append(time.strftime("%Y-%m-%d %H:%M:%S ") + said.replace("\n", " ") + "\n")
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w") as f:
        f.writelines(lines)


def start(repo, a):
    sync_first(repo)
    if (pr := repo.current()):
        raise Fail(f"this repository has a fog pull request already (`drop` forgets it):\n{describe(pr)}")
    remote = a.remote
    base = a.base
    if not base:
        p = repo.git("symbolic-ref", "--short", f"refs/remotes/{remote}/HEAD", check=False)
        base = p.stdout.strip().split("/", 1)[1] if p.returncode == 0 and "/" in p.stdout else "main"
    branch = a.branch or time.strftime("fog/%Y%m%d-%H%M%S")
    a.title = a.title or time.strftime("deep fog %Y-%m-%d %H:%M")
    if repo.git("ls-remote", "--exit-code", "--heads", remote, f"refs/heads/{branch}", check=False).returncode == 0:
        raise Fail(f"{remote} has a branch {branch} already")
    repo.git("fetch", "-q", remote, f"+refs/heads/{base}:refs/remotes/{remote}/{base}")
    base_commit = repo.git("rev-parse", f"refs/remotes/{remote}/{base}").stdout.strip()
    empty = repo.git("commit-tree", f"{base_commit}^{{tree}}", "-p", base_commit, "-m", f"deep fog: {a.title} (in progress)").stdout.strip()
    repo.git("push", "-q", remote, f"{empty}:refs/heads/{branch}")
    os.makedirs(repo.dir, exist_ok=True)
    draft = os.path.join(repo.dir, branch.replace("/", "%") + ".md")
    with open(draft, "w") as f:
        f.write(TEMPLATE)
    p = run(["gh", "pr", "create", "--draft", "--base", base, "--head", branch, "--title", a.title, "--body-file", draft],
            repo.top, check=False)
    if p.returncode != 0:
        repo.git("push", "-q", remote, f":refs/heads/{branch}", check=False)
        raise Fail(f"gh pr create failed (the branch was taken back): {(p.stderr or p.stdout).strip()}")
    url = p.stdout.strip().splitlines()[-1]
    pr = {"branch": branch, "remote": remote, "base": base, "base_commit": base_commit, "empty": empty,
          "url": url, "draft": draft, "title": a.title}
    with open(repo.state, "w") as f:
        json.dump(pr, f, indent=1)
    print(describe(pr))
    print("Tell the members the draft file: each writes their part there through kiri before leaving the fog.")


def need(repo):
    if not (pr := repo.current()):
        raise Fail("this repository has no fog pull request (`start` opens one)")
    return pr


def note(repo, pr):
    p = run(["gh", "pr", "edit", pr["url"], "--body-file", pr["draft"]], repo.top, check=False)
    if p.returncode != 0:
        raise Fail(f"gh pr edit failed: {(p.stderr or p.stdout).strip()}")


def files_of(diff):
    """The diff split by file: (old name, new name, the hunks' lines). The
    hunks are counted from their headers, so that a removed line starting
    with `--` is not taken for the next file."""
    out, lines, i = [], diff.splitlines(keepends=True), 0
    while i < len(lines):
        if lines[i].startswith("--- ") and i + 1 < len(lines) and lines[i + 1].startswith("+++ "):
            n = hunks_len(lines[i + 2:])
            out.append((lines[i][4:].rstrip("\n"), lines[i + 1][4:].rstrip("\n"), lines[i + 2:i + 2 + n]))
            i += 2 + n
        else:
            i += 1
    return out


def hunks_len(lines):
    """How many lines the hunks at the start of `lines` take."""
    n = 0
    while n < len(lines):
        m = re.match(r"@@ -\d+(?:,(\d+))? \+\d+(?:,(\d+))? @@", lines[n])
        if not m:
            break
        old, new = int(m.group(1) or 1), int(m.group(2) or 1)
        n += 1
        while (old > 0 or new > 0) and n < len(lines):
            c = lines[n][:1]
            old -= c in " -"
            new -= c in " +"
            n += 1
        while n < len(lines) and lines[n].startswith("\\"):
            n += 1
    return n


def finish(repo, pr, a):
    sync_first(repo)
    diffs = [sys.stdin.read() if d == "-" else open(d).read() for d in a.diff]
    cwd = os.path.abspath(a.cwd or os.getcwd())
    remote, branch = pr["remote"], pr["branch"]
    repo.git("fetch", "-q", remote, f"+refs/heads/{branch}:refs/remotes/{remote}/{branch}")
    tip = repo.git("rev-parse", f"refs/remotes/{remote}/{branch}").stdout.strip()
    # The empty commit made at `start` gives way to the fog's commit: the
    # branch ends with one commit. If someone pushed to it since, build on
    # what they pushed.
    parent = pr["base_commit"] if tip == pr["empty"] else tip
    top = os.path.realpath(repo.top)
    draft = os.path.realpath(pr["draft"])
    taken, skipped, fuzzy = {}, {}, ""
    with tempfile.TemporaryDirectory() as tmp:
        env = {"GIT_INDEX_FILE": os.path.join(tmp, "index")}
        repo.git("read-tree", parent, env=env)
        # Each diff goes on after the one before it (a second fog, for the
        # fixes made after the first cleared).
        for n, diff in enumerate(diffs, 1):
            patch = []
            for old, new, hunks in files_of(diff):
                name = new[2:] if new.startswith("b/") else new
                path = os.path.realpath(name if os.path.isabs(name) else os.path.join(cwd, name))
                rel = os.path.relpath(path, top)
                if (path == draft or rel.startswith("..") or any(path == d or path.startswith(d + os.sep) for d in repo.gitdirs)
                        or not os.path.isfile(path)):
                    skipped[name] = True
                    continue
                exists = repo.git("cat-file", "-e", f":{rel}", env=env, check=False).returncode == 0
                patch.append(f"--- {'a/' + rel if exists else '/dev/null'}\n+++ b/{rel}\n")
                patch.extend(hunks)
                taken[rel] = True
            if not patch:
                continue
            with open(os.path.join(tmp, "fog.patch"), "w") as f:
                f.write("".join(patch))
            # A fog's diff is against the working tree when the fog came,
            # which may have had changes of its own near the fog's (the
            # person's work on another branch): then its context does not
            # match the branch, and a hunk goes on with one line of context,
            # as `patch` tries with less context.
            for context in ([], ["-C1"]):
                p = repo.git("apply", "--cached", *context, os.path.join(tmp, "fog.patch"), env=env, check=False)
                if p.returncode == 0:
                    break
                fuzzy = " (with less context: the working tree had changes of its own in these files before the fog; look at the commit)"
            else:
                which = f" {n}" if len(diffs) > 1 else ""
                raise Fail(f"the fog's diff{which} does not go onto the branch (nothing was committed; the files may have changed "
                           f"before the fog in the working tree, or the base moved):\n{p.stderr.strip()}")
        if not taken:
            raise Fail("nothing to commit: no file of the working tree in the diff" + (f" (left out: {', '.join(skipped)})" if skipped else ""))
        tree = repo.git("write-tree", env=env).stdout.strip()
        if tree == repo.git("rev-parse", f"{parent}^{{tree}}").stdout.strip():
            raise Fail("nothing to commit: the branch has these changes already")
        message = a.message or a.title or pr["title"]
        commit = repo.git("commit-tree", tree, "-p", parent, "-F", "-", input=message + "\n").stdout.strip()
    push = ["push", "-q"] + ([] if parent == tip else [f"--force-with-lease=refs/heads/{branch}:{tip}"])
    repo.git(*push, remote, f"{commit}:refs/heads/{branch}")
    os.remove(repo.state)
    noted = ""
    try:
        note(repo, pr)
    except Fail as e:
        noted = f"\nThe description was not put on the pull request ({e}); it is in {pr['draft']}."
    if a.title:
        p = run(["gh", "pr", "edit", pr["url"], "--title", a.title], repo.top, check=False)
        if p.returncode != 0:
            noted += f"\nThe title was not changed: {(p.stderr or p.stdout).strip()}"
    print(f"committed {commit[:9]} on {branch} ({len(taken)} file(s): {', '.join(taken)}) and pushed it{fuzzy}.")
    if skipped:
        print(f"Left out (not files of the working tree): {', '.join(skipped)}.")
    print(f"The pull request stays a draft: {pr['url']}{noted}")


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    sub = ap.add_subparsers(dest="cmd", required=True)
    s = sub.add_parser("start", help="make the branch and the draft pull request")
    s.add_argument("--title", help="default: deep fog <date>; the fog's pull request gets its title at finish")
    s.add_argument("--branch", help="default: fog/<date>-<time>")
    s.add_argument("--base", help="the branch to merge into (default: the remote's default branch)")
    s.add_argument("--remote", default="origin")
    sub.add_parser("show", help="the fog's pull request and draft file")
    sub.add_parser("note", help="put the draft on the pull request")
    f = sub.add_parser("finish", help="commit the fog's diff on the branch and push it")
    f.add_argument("--diff", required=True, action="append",
                   help="the fog's diff (- for stdin); again for a later fog's, which goes on after it")
    f.add_argument("-m", "--message", help="the commit message (default: the title)")
    f.add_argument("--title", help="the pull request's title now, for all that went in")
    f.add_argument("--cwd", help="the directory the diff's names are relative to: kiri's (default: this one)")
    sub.add_parser("drop", help="forget the fog's pull request")
    y = sub.add_parser("sync", help="bring the branch up to its upstream, keeping the working tree's changes")
    y.add_argument("--log", action="store_true", help="say it in <git dir>/kiri/sync.log (for the SessionStart hook)")
    a = ap.parse_args(argv)
    try:
        repo = Repo(os.getcwd())
        if a.cmd == "start":
            start(repo, a)
        elif a.cmd == "show":
            print(describe(need(repo)))
        elif a.cmd == "note":
            pr = need(repo)
            note(repo, pr)
            print(f"put {pr['draft']} on {pr['url']}")
        elif a.cmd == "finish":
            finish(repo, need(repo), a)
        elif a.cmd == "drop":
            need(repo)
            os.remove(repo.state)
            print("forgot the fog's pull request (it and the branch stay on the remote)")
        elif a.cmd == "sync":
            try:
                said = sync(repo)[1]
            except (Fail, OSError) as e:
                said = f"failed: {e}"
            if a.log:
                sync_log(repo, said)
            else:
                print(said)
    except Fail as e:
        print(f"kiri_fog_pr: {e}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
