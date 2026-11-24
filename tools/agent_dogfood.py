#!/usr/bin/env python3
"""Let several Claude Code agents fix kiri itself, in one kiri session.

usage: python3 tools/agent_dogfood.py <results dir> [--model opus]

Runs real agents (`claude -p`), so it costs money. Starts kiri with a
screen (in a PTY) and `--listen` at the root of this repository, on the
current branch, and one agent per item below. Each agent reads and edits
the code through the kiri MCP tools only (plugin/kiri_mcp.py --socket), may
run only the commands in COMMANDS, and commits its own change with
kiri_commit. The working tree must be clean: the agents' commits go onto
the current branch.

Writes <results dir>/results.json (per agent: time, turns, cost, tool
calls, failed calls) and the transcripts beside it.

With --fog, the session is in deep fog (#75); `--set builtins` gives the
first stages of #14, #15 and #16, `--set builtins2` the rest of #15 and #16, `--set batch3` #88, #57 and #62, `--set fogs` #39, #40 and #41, `--set gates` the build features, `--set previews` #35, #36 and #71, `--set images` #61 and #34, `--set fold` #61 alone, `--set folds2` the rest of #61 with #30 and #66: the agents get neither
kiri_commit nor kiri_fog, they do not wait for each other's work to be
committed, and nothing is committed. When all are done the fog clears;
its diff goes to <results dir>/fog.diff, the changed files are saved, and
the change is left in the working tree for a person to check and commit.
"""
import argparse, json, os, pty, select, shutil, subprocess, sys, threading, time

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
BRIDGE = os.path.join(ROOT, "plugin", "kiri_mcp.py")
KIRI_TOOLS = ["kiri_list_buffers", "kiri_read", "kiri_replace", "kiri_substitute", "kiri_edit", "kiri_insert", "kiri_write",
              "kiri_search", "kiri_save", "kiri_commit", "kiri_wait_changes"]
# Prefix rules: the command must start with this.
COMMANDS = ["cargo build --release", "cargo test", "cargo clippy --all-targets", "python3 tools/vim_compat.py", "grep -n", "grep -rn",
            "nvim --clean --headless", "python3 tools/kiri_mcp_test.py", "python3 tools/kiri_view_test.py", "python3 tools/nvim_rpc.py"]
# How long one agent may run (--limit).
LIMIT_S = 3600
ATTRIBUTION = "Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>"

COMMON = f"""You are working on kiri, a Vim-compatible editor in Rust (this repository; read CLAUDE.md for how it is built and checked).
Other agents are fixing other items of issue #46 AT THE SAME TIME, in the same files (most likely src/editor.rs and
tools/vim_compat.py), through the same editor session. So:

- Read and change files ONLY with the kiri tools (kiri_read, kiri_search, kiri_replace, kiri_write, ...). Do not use any other
  way to edit files. `grep -n` / `grep -rn` may help to find things, but they read the disk, which can lag the editor.
- Change only what your item needs. Make each change complete in one call when you can, and save it (`save: true`): the
  build and the tests read the disk, and the other agents build the same files. Never leave a saved file that does not compile.
- If the build or a test fails in code you did not touch, someone else is in the middle of a change: call
  kiri_wait_changes (timeout_seconds 60) and try again. Do not "fix" their code.
- An edit can be refused because the text changed under you: read again and redo it.
- You may run only these commands: {", ".join(f"`{c} ...`" for c in COMMANDS)}. The build is shared: it may wait for a lock.
- Run each command on its own (no `;`, `&&` or pipes into other programs: they are refused). The fuzz test is run after
  you are done; do not run it.
- Check your fix with the differential test against Neovim, e.g. `python3 tools/vim_compat.py --no-vim -k "dge" target/release/kiri`
  (after `cargo build --release`), and run `cargo test` before you commit.
- Add your keys as cases to CASES in tools/vim_compat.py (text, keys), next to the other cases of issue #46 if there are any.
- When it all passes, commit your own changes with kiri_commit (wait_seconds 180), with the message given below. Never use git
  yourself. Then reply with two or three sentences: what was wrong and what you changed.
"""

# The deep fog run: three agents, two issues, the same files.
FOG_COMMON = f"""You are working on kiri, a Vim-compatible editor in Rust (this repository; read CLAUDE.md for how it is built and checked).
Two other agents are working on other items AT THE SAME TIME, in the same files (most likely src/editor.rs, src/ex.rs,
tools/vim_compat.py, README.md, CLAUDE.md), through the same editor session. The session is in "deep fog": nobody commits, and the
order in which the agents' changes land does not matter. When all of you are done, a person looks at the whole diff once,
runs the checks, and commits it. So:

- Read and change files ONLY with the kiri tools (kiri_read, kiri_search, kiri_replace, kiri_write, ...). Do not use any other
  way to edit files. `grep -n` / `grep -rn` may help to find things, but they read the disk, which can lag the editor.
- Change only what your item needs. Make each change complete in one call when you can, and save it (`save: true`): the
  build and the tests read the disk, and the other agents build the same files. Never leave a saved file that does not compile.
- If the build or a test fails in code you did not touch, someone else is in the middle of a change: call
  kiri_wait_changes (timeout_seconds 60) and try again. Do not "fix" their code.
- An edit can be refused because the text changed under you: read again and redo it.
- You may run only these commands: {", ".join(f"`{c} ...`" for c in COMMANDS)}. The build is shared: it may wait for a lock.
  `nvim --clean --headless` is the real Neovim 0.12, for finding out how it behaves (e.g.
  `nvim --clean --headless -c "echo &filetype &commentstring &shiftwidth" -c "qa!" /tmp/x.tf` prints to stderr). Always end
  with `-c "qa!"`: without it nvim waits for keys forever. nvim takes at most 10 `-c` arguments.
- Run each command on its own (no `;`, `&&` or pipes into other programs: they are refused). The fuzz test is run after
  you are done; do not run it.
- Run `cargo test` and `cargo clippy --all-targets` (no warnings) when you are done. Never use git. Then reply with two or
  three sentences: what you changed and how you checked it.
"""

FOG_ITEMS = {
    "terraform": """Your item: issue #18, the Terraform / HCL part (the SQL part is another agent's).

Add the file types `terraform` (`.tf`, `.tfvars` as Neovim names them; find out what Neovim 0.12 calls each) and `hcl`
(`.hcl`) to src/syntax.rs: detection from the file name (`filetype`), syntax colours (a `Lang` with Terraform's keywords
and types: resource, data, variable, output, module, provider, locals, terraform, for_each, count, depends_on, dynamic,
string, number, bool, list, map, object, true, false, null ...; comments `#`, `//` and `/* */`; strings in double quotes),
and 'commentstring' and the indent options that Neovim's ftplugin sets for them (find out with nvim). Add a unit test
in syntax.rs for the detection and the commentstring, and a line to README.md where the languages with colours are listed.
Mention in README.md that `terraform fmt` can be used as `:%!terraform fmt -` (no command of its own).""",
    "sql": """Your item: issue #18, the SQL part (the Terraform / HCL part is another agent's).

Add the file type `sql` (`.sql`) to src/syntax.rs: detection from the file name (`filetype`), syntax colours (a `Lang`
with the common SQL keywords, both upper and lower case: select, from, where, insert, update, delete, create, table, join,
group, order, by, ...; types such as integer, varchar, text, boolean, timestamp ...; comments `--` and `/* */`; strings in
single quotes), and 'commentstring' as Neovim's ftplugin sets it (find out with nvim). Add a unit test in syntax.rs for
the detection and the commentstring, and a line to README.md where the languages with colours are listed.""",
    "marks": """Your item: issue #28, part 3 only: the Ex commands `:delmarks` and `:marks` (not the jump list, not marks across files).

- `:delmarks {marks}` deletes the named marks of the current buffer: `:delmarks a`, `:delmarks a b`, `:delmarks a-d`,
  `:delmarks!` (all lowercase marks). Bad arguments give Neovim's error. Abbreviations as in Neovim (`:delm`).
- `:marks` lists the marks like Neovim (`mark line  col file/text`), shown the way `:ls` / `:reg` show their lists in
  kiri. `:marks aB` lists only those.
Find out the exact behaviour with nvim. Add cases to CASES in tools/vim_compat.py that show the deletion through its effect
(e.g. `ma` then `:delmarks a<CR>` then `'a` fails, so the keys after it still run: compare text, cursor and registers),
and check them with `python3 tools/vim_compat.py --no-vim -k delm target/release/kiri` after `cargo build --release`.
Add `:delmarks` and `:marks` to the Ex command list in README.md.""",
}

BUILTINS_COMMON = """
These are built-in features (issue #10): read in CLAUDE.md what that means before you start. In short: one feature is one
module in src/builtin/ (see comment.rs and mod.rs), called from editor.rs / ex.rs through few hooks; nothing is set up at
start-up (a thread or a child process is made when the feature is first used); no new crates; the keys of a feature are
`<Plug>(kiri-...)` names with default mappings in map.rs DEFAULTS. Commands that exist in Vim / Neovim behave as in Neovim 0.12
(find out with nvim); messages of features only kiri has are kiri's own words. Add unit tests (temporary directories under
std::env::temp_dir(), removed at the end) and, for what is drawn, a test in tests/screen.rs. Add the feature to README.md
(what it does; keep it short) and, where there is something a later developer must know that the code does not say, to
CLAUDE.md. Never run git yourself (your tests may make temporary repositories).
"""

BUILTIN_ITEMS = {
    "explorer": BUILTINS_COMMON + """
Your item: issue #14, stages 1 to 3: a buffer that lists a directory, instead of nvim-tree. src/builtin/explorer.rs, std::fs only.
1. `:e {directory}`, `:Explore` (`:Ex`, the directory of the current file) and `kiri {directory}` open a listing buffer:
   directories first, then files, by name; a trailing `/` on directories. `<CR>` opens a file or enters a directory, `-` goes
   to the parent, `gh` shows / hides dot files, `R` reads it again. No watching of the file system.
2. `:Lexplore` (`:Lex`): the listing in a narrow window on the left; typed again, it closes. `<Plug>(kiri-explore-here)` opens
   it with the cursor on the file being edited (the README's kirirc example maps `<leader>n` to it; no default key).
3. In the listing: `a` new file, `A` new directory, `r` rename, `d` delete (always asks to confirm, naming how many), `y` copy
   and `p` paste (into the directory under the cursor, or the listing's), `c` mark / unmark the entry, `x` unmark all, `J` / `K`
   extend the marks down / up, `o` open, `O` open in a split, `<CR>` open or enter. With marks, `y` and `d` act on the marked
   entries. Names are asked for on the command line (with a prompt). These keys act only in a listing buffer, not elsewhere.
Other agents are building `:Git` (#15) and quickfix / `:make` (#16) at the same time.""",
    "git": BUILTINS_COMMON + """
Your item: issue #15, stage 1 only: Git commands instead of vim-fugitive. src/builtin/git.rs; it runs the external `git`
(std::process), nothing more.
- `:Git {args}` and `:G {args}`: run `git {args}` at the top of the repository of the current file (or the working directory
  when the buffer has no file). One line of output (or none): shown as a message (an error as an error). More lines: in a
  scratch buffer in a split (not a file, not modified; file type `git`, or `diff` when the output is a diff, so that it gets
  colours). A failing git command shows git's message as the error.
- `:Gread`: replace the buffer with the file as it is in the index (`git show :path`), as one undo step; the buffer is then
  modified. `:Gwrite`: write the buffer and `git add` it.
- Outside a repository: a clear error, in kiri's own words.
- Not now: `:Git blame`, `:Gdiffsplit`, the status screen of `:Git` with no arguments (give a short message saying how to use it).
Other agents are building the directory listing (#14) and quickfix / `:make` (#16) at the same time.""",
    "quickfix": BUILTINS_COMMON + """
Your item: issue #16, stages 1 to 3: quickfix, `:make`, and lint on save, instead of ALE. Vim's way: 'makeprg' /
'errorformat' / quickfix.
1. Quickfix as in Neovim: `:copen` (a window at the bottom listing the entries as Neovim shows them; `<CR>` on an entry goes
   there), `:cclose`, `:cnext` `:cprev` (`:cNext`), `:cc [N]`, `:cfirst` `:clast`, `:clist`; their errors as Neovim's
   (E42 No Errors, E553 No more items, ...). Going to an entry opens its file and is a jump (the jump list, #28, is in jumps.rs).
2. `:make [args]`: run 'makeprg' (default "make"; `%` is the current file's name) through the shell, read its output with
   'errorformat', fill the quickfix list, go to the first error (`:make!` does not). 'errorformat' handles at least
   `%f:%l:%c: %m`, `%f:%l: %m` and `%f:%l:%c:%m` style patterns (with `%t` for the type if you can), comma-separated, the first
   that matches a line wins; lines that match none are text-only entries as in Vim. Both options as in Neovim (global-local:
   `:setlocal makeprg=...` for one buffer). Check `:make` and the quickfix commands against Neovim (a 'makeprg' like
   `cat errors.txt` gives a fixed output).
3. `silent! set lint` (kiri only, off by default): after a file is written, its buffer's 'makeprg' runs on a thread of its own
   (made the first time); writing and typing do not wait. When it ends, the quickfix list is replaced and the number of entries
   is shown as a message. The screen's loop (src/main.rs) has to hear about it: add what is needed there, without cost when lint
   is off.
Other agents are building the directory listing (#14) and `:Git` (#15) at the same time.""",
}

BUILTIN_ITEMS_2 = {
    "blame": BUILTINS_COMMON + """
Your item: issue #15, stage 2: `:Git blame` (and `:G blame`), in src/builtin/git.rs (which has `:Git`, `:Gread` and `:Gwrite`
already; read it first).
- A narrow window on the left of the file's window shows, for each line of the file, who last changed it: the short commit,
  the author and the date (`git blame --porcelain`), as vim-fugitive shows it. Lines not committed yet say so. The window is
  a scratch buffer (not a file, not modified, file type `fugitiveblame` or kiri's own name).
- The two windows scroll together. For this, build Vim's 'scrollbind' option (`:set scrollbind` / `:setlocal scb`): it is
  a WINDOW option in Vim, but kiri keeps window options globally for now (see CLAUDE.md), so this one needs a per-window value
  (e.g. a field of `Window`). Behave as Neovim with the default 'scrollopt' (vertical scrolling only, and the cursor line
  follows): scrolling or moving in one bound window moves the others by the same number of lines. Check it against Neovim
  with two windows (`:set scb` in both). Another agent builds the diff view (#15 stage 3) at the same time and will use your
  'scrollbind': make it a plain, reusable part of the windows (window.rs), not something only blame knows.
- `<CR>` on a line of the blame window shows that commit (`git show <hash>`) in a scratch buffer. `:q` closes the blame
  window as any window; when the file's window closes, the blame window goes too.
Other agents are building the diff view (`:Gdiffsplit`, #15 stage 3) and the sign column (#16) at the same time.""",
    "diff": BUILTINS_COMMON + """
Your item: issue #15, stage 3: the diff view, `:Gdiffsplit [rev]` and `:Gvdiffsplit [rev]`, in a new src/builtin/diffview.rs
(the git part goes in git.rs, which has `:Git`, `:Gread` and `:Gwrite`; read it first).
- `:Gdiffsplit` opens, in a split (`:Gvdiffsplit`: side by side), the file as it is in the index (or in `rev`, e.g. `HEAD`,
  `HEAD~1`), as a scratch buffer, and puts both windows in diff mode. The same diff mode as Vim's: the window option 'diff'
  (per window, as 'scrollbind' below), `:diffthis`, `:diffoff[!]`, `:diffupdate`. Lines are compared with src/diff.rs
  (Myers, already there; use it, do not write another).
- Drawn as Neovim draws it: added, changed and deleted lines in their colours (DiffAdd, DiffChange with the changed part of
  the line marked as DiffText, DiffDelete), and filler lines (`-` across the row) where the other side has lines this side
  does not, so that the two sides stay aligned. Check the screen against Neovim's (`nvim --clean --headless` with
  `nvim_ui_attach` and `screenstring()`, as CLAUDE.md describes, or just reason from the docs; do not spend long on colours).
- The windows scroll together, aligned through the diff. Another agent builds Vim's 'scrollbind' option (a per-window value
  in window.rs) at the same time for `:Git blame`: use it rather than building your own; if it is not there yet when you
  need it, build the rest first and `kiri_wait_changes`.
- `]c` / `[c`: the next / previous change (with a count; a jump); `do` / `dp` (`:diffget` / `:diffput`) for the change
  under the cursor between the two buffers. Check these against Neovim in the differential test where you can.
- Make the view usable for other callers: issue #17 (Claude Code's `openDiff`) will show "the file now" against "the file
  Claude proposes" with the same view, so keep the entry point a function that takes two buffers.
Other agents are building `:Git blame` (with 'scrollbind') and the sign column (#16) at the same time.""",
    "signs": BUILTINS_COMMON + """
Your item: issue #16, stage 4: a sign column for the quickfix entries and lint, in src/builtin/quickfix.rs (which has
quickfix, `:make` and 'lint' already; read it first) and src/render.rs.
- Vim's 'signcolumn' option (`auto`, the default: shown only when the buffer has signs; `yes`; `no`), two cells wide,
  left of the line numbers. kiri's 'showmarks' (marks beside the line numbers, in jumps.rs / render.rs) already uses two cells
  there: make the two share the one column (a sign wins over a mark on the same line), not two columns side by side.
  window::gutter_width is the one place the width comes from: the cursor, scrolling and wrapping follow it.
- The lines of the current buffer that have quickfix entries get a sign: `E>` for errors (type `E` or no type), `W>` for
  warnings (`W`), `I>` for the others, in colours (red, yellow, ...). The signs follow the entries when the quickfix list
  changes (`:make`, lint, `:cexpr` if there is one). Entry line numbers do not follow edits yet (CLAUDE.md says so):
  leave that as it is.
- When the cursor rests on a line with an entry, the entry's text is shown on the message line (as ALE does), unless
  another message is showing; kiri's own behaviour, on with 'lint' only.
- Screen tests in tests/screen.rs for the column, with and without 'number', with 'showmarks', and 'signcolumn=no'.
Other agents are building `:Git blame` and the diff view (#15) at the same time; both open windows of their own, which
your column must also be right in.""",
}

FOG_SETS = {"first": FOG_ITEMS, "builtins": BUILTIN_ITEMS, "builtins2": BUILTIN_ITEMS_2}

BATCH3_ITEMS = {
    "peerfog": BUILTINS_COMMON + """
Your item: issue #88: the deep fog for several Claude Code sessions started separately, editing one kiri (`--listen`) as
equals, with no parent to enter and clear the fog. Read src/deepfog.rs, src/server.rs (the Hub keeps the connections, #81),
src/rpc.rs (`fog`), plugin/kiri_mcp.py (`kiri_fog`) and plugin/skills/deep-fog/SKILL.md first.
- RPC `fog` gets `join` and `leave`, answered by the Hub (members are connections; who changed what is not recorded):
  `join`: no fog: bring one (as `enter`; the diff starts now) and join it; fog: join it. The answer has the number of members.
  `leave`: leave. Others still in: `{"last": false, "members": n}`. The last one: the fog clears, and the answer is what
  `clear` gives (the files and the diff) with `"last": true`.
- Only a fog brought by `join` clears by itself. A fog brought by `:set deepfog` or `enter` is cleared by whoever brought
  it: when all members have left, it stays, and the last `leave` answers `last: true` without clearing.
- A member whose connection goes without `leave` (closed, crashed) is no longer a member, but the fog does NOT clear even if
  it was the last (nobody would get the diff to do the work after). The fog stays; `[fog 0]` on the status line; the person
  clears it with `:set nodeepfog`, or the next session that joins carries on with it. The person can always clear it.
- A join right after the fog cleared brings a new fog (the diff starts then).
- `agents` says whether each connection is in the fog. The status line's `[fog]` gets the number of members: `[fog 3]`.
- The bridge: `kiri_fog` gets `join` and `leave`. `--fog peer` makes it offer only `join`, `leave` and `status` (no `enter`,
  no `clear`), for sessions working as equals. `kiri_commit` stays refused in the fog.
- The last session's work, in the deep-fog skill (a new section "Sessions as equals"): `join` when starting, `leave` when
  done; with `last: true`: save the files in the fog's diff, build and run the tests, fix what fails (the fog is gone, it is
  ordinary editing), then `git add` ONLY the files in the fog's diff and commit once with a message for the whole change (other
  changes in the working tree are not its own). If the tests cannot be made to pass, do not commit: leave the change in the
  working tree and tell the person what fails.
- Tests: in server.rs (join brings the fog, a second join only joins, a leave that is not last does not clear, only the last
  leave gets the diff, a connection that goes without leave does not clear, a fog brought by `:set deepfog` does not clear by
  itself), and in tools/kiri_mcp_test.py (two bridges on a kiri with a screen: join, edit, leave, leave; only the second gets
  the diff; `--fog peer` hides enter and clear). You may run `python3 tools/kiri_mcp_test.py target/release/kiri`.
Other agents are building IME switching (#57) and colour schemes (#62) at the same time.""",
    "ime": BUILTINS_COMMON + """
Your item: issue #57: switch the input method to the alphanumeric input source when returning to Normal mode (`imeauto`),
built in (Japanese users otherwise need im-select or a plugin). src/builtin/ime.rs.
- `silent! set imeauto` (kiri only, off): when Insert mode or the command line (`:`, `/`) is left for Normal mode, switch the
  input source to the alphanumeric one: 'imeabc' (default `com.apple.keylayout.ABC`). Also at start-up and when the terminal
  gets the focus back (in Normal mode): crossterm's focus events (EnableFocusChange) only when 'imeauto' is on.
- `imerestore` (off): when entering Insert mode, go back to the input source last used in Insert mode. Known to be unreliable
  for Japanese sources through the API: make it work as well as you can, and say so in README.
- macOS: the HIToolbox input source API (TISCopyCurrentKeyboardInputSource, TISCopyInputSourceForLanguage or
  TISCreateInputSourceList to find 'imeabc', TISSelectInputSource, and the property for the source id), called through
  `extern "C"`, no crates. Do NOT link the framework: load it with dlopen / dlsym the first time it is used, so that start-up
  (and `--embed`, #52) costs nothing. 'imecmd' (empty by default): an external command to run instead (e.g. `macism
  com.apple.keylayout.ABC`, or `im-select ...`), through the shell, on a thread so that it never slows typing.
- Not on `--embed` / `--headless` (no screen); on other systems than macOS without 'imecmd', nothing happens and no error.
- Do not switch the person's input source in tests (they may be typing on this machine right now): a test may load the
  framework and READ the current source; the switching itself is checked by the person in Ghostty and Terminal.app.
- Full-width letters typed in Normal mode (`ｊ` `ｋ` ...): decide whether to take them as the half-width keys, and say why in
  CLAUDE.md (Neovim does not).
- Check that start-up time does not change with 'imeauto' off (python3 tools/bench.py is not in your commands: compare
  `cargo build --release` binaries by reasoning about what runs at start-up; say what you checked).
Other agents are building the deep fog for peer sessions (#88) and colour schemes (#62) at the same time.""",
    "colors": BUILTINS_COMMON + """
Your item: issue #62: colour schemes, `:highlight` and `:colorscheme`. Today every colour is fixed in src/render.rs (syntax in
`tok_style`, line numbers, status line, search, selection, `list`, full-width spaces, signs, diff mode, the directory
listing, deep fog...).
- Move the colours into a table of named highlight groups, as Vim's (Normal, Comment, Constant, String, Identifier,
  Statement, Type, PreProc, Special, LineNr, CursorLineNr, CursorLine, StatusLine, StatusLineNC, TabLine, TabLineSel, Search,
  IncSearch, Visual, NonText, SpecialKey, ErrorMsg, WarningMsg, ModeMsg, MoreMsg, Directory, DiffAdd, DiffChange, DiffDelete,
  DiffText, SignColumn, VertSplit / WinSeparator, Folded later...; kiri's own: e.g. KiriFog for the deep fog, KiriIdeographicSpace,
  KiriMark, KiriSignError...). Every place that draws a colour asks the table. The default look stays as it is today (the
  screen tests must pass unchanged, or change only where you can say why).
- `:highlight {group} ctermfg= ctermbg= cterm= guifg= guibg= gui=` (bold, italic, underline, reverse, NONE), `:highlight
  {group}` shows it, `:highlight clear [group]`, `:highlight link {from} {to}` / `default link`, as in Neovim (find out with
  nvim; errors as Neovim's).
- `termguicolors`: true colour (24-bit `guifg`/`guibg`) when on, 256-colour numbers (`ctermfg`) when off. Its default comes
  from the environment (`COLORTERM=truecolor`/`24bit`: on; Terminal.app (`TERM_PROGRAM=Apple_Terminal`): off), never from
  asking the terminal and waiting. When only the gui colour of a group is set and termguicolors is off, use the nearest of the
  256 colours.
- `:colorscheme {name}`: built in, a few schemes, at least `default` (today's look) and `desert` (the person's Neovim uses
  `colorscheme desert`). Take desert's colours by running Neovim (`nvim --clean --headless -c "colorscheme desert" -c "hi
  Comment" ...`) and reading what it reports: do not copy Vim's or Neovim's colour scheme files (CLAUDE.md, #54). Unknown
  names: Neovim's error (E185). `:colorscheme` with no name shows the current one. No Vim script / Lua colour scheme files.
- The cost: nothing at start-up beyond what is there today (the table can be a static default with changes on top).
- Screen tests for groups changed by `:highlight`, `:colorscheme desert`, `termguicolors` on and off.
Other agents are building the deep fog for peer sessions (#88, it adds a count to `[fog]` on the status line) and IME
switching (#57) at the same time.""",
}

FOG_SETS["batch3"] = BATCH3_ITEMS

FOGS_COMMON = """
kiri's messages are English; where these issues give Japanese examples, write English ones in the same spirit. The release
binary has a budget of 3 MB and is at 2.89 MB now, with three features coming in at once: keep the code lean (no tables of
text you do not need, no copies of what is already there), and say in your reply how large `target/release/kiri` is when
you are done. There is no popup layer yet (#33): where an issue says popup, use a split window with a scratch buffer.
"""

FOGS_ITEMS = {
    "gaslight": BUILTINS_COMMON + FOGS_COMMON + """
Your item: issue #39, "gaslight": tell the person that an open file was changed outside (by an agent, `git checkout`,
another editor) and show what changed. src/builtin/gaslight.rs.
1. As Vim / Neovim (compatibility): note the file's modification time and size when it is read and written. Check them once
   (one stat) when the buffer is switched to, when the terminal gets the focus back, and on `:checktime`. Changed: with no
   unsaved changes and 'autoread' (on by default, as Neovim), read it again; otherwise Vim's W11 warning (the same text as
   Neovim). Writing over a file that changed on disk asks first, as Vim does (W12 / the "file has changed" question; find
   out what Neovim does). Focus events: src/main.rs turns crossterm's focus reporting on only while 'imeauto' (#57) is on;
   make it on while either needs it (the checks are on by default, so it will normally be on: that is one escape sequence).
2. `:Gaslight` (kiri's own): two diffs in splits, with the diff view of #15 (src/builtin/diffview.rs, `diffview::open`):
   what changed outside (the text when it was read or last checked, kept as a Rope copy, against the disk now), and the
   unsaved changes (the disk against the buffer, as Vim's :DiffOrig). Nothing changed: say so.
3. The 'humor' option (kiri only, on by default; `silent! set nohumor`): with it, messages of kiri's own fog features use
   playful words ("your memory and the file disagree (3 lines)"); without, plain ones ("the file changed on disk (3
   lines)"). Vim's own messages (W11 ...) stay exactly Vim's either way. Other agents use 'humor' for #40 and #41: build it
   first (a field in settings.rs and a small helper that picks one of two texts) so that they can use it.
Tests: write files under a temporary directory, change them behind the editor's back, check W11, 'autoread', :checktime.
Other agents are building brain-fog (#40) and fog / fog of war (#41) at the same time.""",
    "brainfog": BUILTINS_COMMON + FOGS_COMMON + """
Your item: issue #40, "brain-fog": help the person back into their work after a break. src/builtin/brainfog.rs.
1. The change list, as Neovim: `g;` / `g,` (with counts) and `:changes` (its listing as Neovim's). Where an entry is added or
   merged with the last one, the size limit, how entries follow inserted and deleted lines (as the marks and the jump list
   do: Change::shift_mark, see jumps.rs and CLAUDE.md), and the errors (E662, E663, E664): find out with nvim and add cases
   to tools/vim_compat.py.
2. `:BrainFog`: a split with a scratch buffer listing where things stand; `<CR>` on an item goes there. The last edited
   places (newest first: file, line, the line's text), the last search pattern and Ex command, the buffers with unsaved
   changes, a macro still being recorded, the TODO / FIXME lines added in this session, how long since the last edit, and
   files changed outside and not looked at yet (issue #39, built by another agent now: show them if its record is there
   when you finish, or leave a clear place for it).
3. Back where you were: when a file is closed (its buffer deleted, or kiri quits), note its last cursor position and the time
   of its last edit in `<state dir>/brainfog.json` (undo.rs has `state_dir()`; serde_json). When it is opened again, go there
   and say when it was ("you were here 3 days ago"). 'brainfog' (kiri only, on; `silent! set nobrainfog`). Like Neovim's
   ShaDa: with `--clean`, `--embed` or `--headless` it is neither read nor written (the differential test and agents must not
   meet the person's history), and tests use a directory of their own (pass it in; do not set environment variables in tests,
   they run in parallel). One read when a file is opened, one write when one is closed; keep the file small (prune old entries).
Messages follow 'humor' (being added by the gaslight agent for #39 now; if it is not there when you need it, build the rest
first and kiri_wait_changes): e.g. "3 things are waiting for you behind the fog" / "3 unfinished things".
Other agents are building gaslight (#39) and fog / fog of war (#41) at the same time.""",
    "fogofwar": BUILTINS_COMMON + FOGS_COMMON + """
Your item: issue #41, "fog" and "fog of war". src/builtin/fogofwar.rs.
1. Drawing: lines in fog are drawn in a pale colour (syntax colours too), through the highlight table of #62
   (src/builtin/highlight.rs; there is a group for the deep fog, KiriFog: use it or add one next to it). render.rs asks your
   module which lines are in fog; nothing is asked when neither feature is on.
2. `:Fog`: everything outside the current paragraph goes into fog; typed in Visual mode, outside the selection; it follows the
   cursor; typed again, it clears. `:Fog indent` (or another name you choose): the block of the same indentation (a function's
   body) instead of the paragraph.
3. `:FogOfWar`: from then on, lines not shown on the screen yet are in fog; lines that have been on screen clear. The share
   read (e.g. `62%`) shows on the status line. A line read before that changes later goes back into fog (an agent's change,
   #39). The record follows inserted and deleted lines (as marks do: Change::shift_mark, see jumps.rs and CLAUDE.md), and is
   kept as ranges, not per line (a million-line file stays small). Typed again: stop, and the fog clears.
Messages follow 'humor' (being added by the gaslight agent for #39 now; if it is not there when you need it, build the rest
first and kiri_wait_changes): e.g. "the fog lifts" / "still in fog: 38%".
Tests: screen snapshots of fog, unit tests that scrolling clears it and that changing a read line brings it back.
Other agents are building gaslight (#39) and brain-fog (#40) at the same time.""",
}

FOG_SETS["fogs"] = FOGS_ITEMS

GATES_COMMON = """
The task: make built-in features things a build can leave out, as Cargo features. Cargo.toml already declares them (read
its [features] section; do not change it): explorer, git (needs diff), diff, quickfix, gaslight (needs diff), brainfog,
fogofwar, ime, all in the default build. The default build must stay exactly as it is today (same behaviour, every test and
the differential test pass). With a feature left out:
- its module in src/builtin/ is not compiled (`#[cfg(feature = "...")]` on its `pub mod` in src/builtin/mod.rs), nor are its
  fields in Editor / Buffer / Window, its hooks in editor.rs, ex.rs, render.rs, main.rs, window.rs ..., nor its tests (unit
  tests, tests/screen.rs, cases in tools/vim_compat.py may stay: that test runs the default build only).
- its Vim commands (`:make`, `:copen`, `:diffthis`, `:changes`, `:checktime` ...) fail with Vim's
  "E319: Sorry, the command is not available in this version"; kiri's own commands (`:Explore`, `:Git`, `:Fog` ...) with a
  kiri message naming the feature ("... is not in this build of kiri (feature explorer)"). Keys of a left-out feature (`g;`,
  `]c`, `do`) fail as an unknown key does.
- its options are still accepted by `:set` (so one kirirc fits every build) and do nothing.
Keep the cfg lines few: prefer one guarded hook call per place over many small ones, and a guarded field over scattered
checks. Check what you touch with `cargo build`, `cargo test` and `cargo clippy --all-targets -- -D warnings`, both with the
default features and with `--no-default-features`, and with each of your features alone (`--no-default-features --features
X`); the commands must start as allowed, so put the flags after: `cargo clippy --all-targets --no-default-features -- -D
warnings`, `cargo build --release --no-default-features --features X`, `cargo test --no-default-features`. A failing build in
code another agent is gating: kiri_wait_changes and try again. Do not change the features of the
other agents. Keep README and CLAUDE.md short on this: one section in CLAUDE.md lists the features and the rule above (the
agent with "docs" in its item writes it; the others add a line for their features there).
"""

GATES_ITEMS = {
    "gate-a": BUILTINS_COMMON + GATES_COMMON + """
Your features: explorer (#14, src/builtin/explorer.rs), quickfix (#16, src/builtin/quickfix.rs: the quickfix list, `:make`,
'lint' and its thread and the Msg::Wake path in main.rs, the sign column 'signcolumn'), ime (#57, src/builtin/ime.rs and
its hooks in main.rs, focus events). The sign column shares the gutter with 'showmarks' (core, stays): without quickfix, the
column is there for marks only.
Other agents gate git / diff / gaslight and brainfog / fogofwar at the same time.""",
    "gate-b": BUILTINS_COMMON + GATES_COMMON + """
Your features: diff (#15 diff mode, src/builtin/diffview.rs, the 'diff' window option and its drawing, filler lines,
`]c` `[c` `do` `dp`, `:diff...` commands), git (#15, src/builtin/git.rs: `:Git` `:G` `:Gread` `:Gwrite`, blame, `:Gdiffsplit`;
git needs diff, Cargo.toml says so), gaslight (#39, src/builtin/gaslight.rs: the stat checks, W11/W12/W13, the write
question, `:checktime`, 'autoread', `:Gaslight`). 'scrollbind' and 'cursorbind' are core (window options): they stay.
'humor' is core too (kiri's messages use it): it stays. The focus events in main.rs are shared with ime (another agent):
turn them on when either built-in feature needs them.
Other agents gate explorer / quickfix / ime and brainfog / fogofwar at the same time.""",
    "gate-c": BUILTINS_COMMON + GATES_COMMON + """
Your features: brainfog (#40, src/builtin/brainfog.rs: the change list `g;` `g,` `:changes`, `:BrainFog`, 'brainfog' and
<state>/brainfog.json), fogofwar (#41, src/builtin/fogofwar.rs: `:Fog`, `:FogOfWar`, `Buffer::war`, `[read N%]`). The
drawing of fog (KiriFog, also used by the deep fog) is core: it stays. `:BrainFog` lists files changed outside through
gaslight (another agent's feature): without gaslight, that part is left out.
You also do "docs" and CI:
- CLAUDE.md: one short section on the build features (the list, what a left-out feature does, the rule for adding one: a new
  built-in feature is a Cargo feature in the default build) — the others add their lines; the binary budget in CLAUDE.md
  goes from 3 MB to 4 MB for the default build (the person decided this; leave the numbers of sizes to the person).
- README: a few lines on `--no-default-features` and `--features` in the build section.
- .github/workflows/ci.yml: one more step (or a small job) that runs `cargo clippy --no-default-features --all-targets -- -D
  warnings` and `cargo test --no-default-features` (the CI time matters: no second differential test, no extra release build).
Other agents gate explorer / quickfix / ime and git / diff / gaslight at the same time.""",
}

FOG_SETS["gates"] = GATES_ITEMS

PREVIEW_COMMON = """
Each feature is a Cargo feature already declared in Cargo.toml (preview, diagram; in the default build): gate the module,
its fields and hooks with `#[cfg(feature = "...")]` as CLAUDE.md's section on the build features says, add its commands to
`builtin::missing`, and check the default build, `--no-default-features` and the feature alone (`cargo clippy --all-targets
--no-default-features --features X -- -D warnings`, `cargo test --no-default-features --features X`). kiri is used from
Ghostty and Terminal.app; Terminal.app shows no images in the terminal, so images and diagrams open in an external
application (the person decides with an option). Install nothing (no npm, no brew): `mmdc` is not on this machine; test with a
small stand-in command (a shell line that writes a file).
"""

PREVIEW_ITEMS = {
    "preview": BUILTINS_COMMON + PREVIEW_COMMON + """
Your item: issue #35, the Markdown preview. src/builtin/preview.rs (feature preview).
- `<Plug>(kiri-preview)` / `:Preview`: a read-only window to the right of the current buffer showing it formatted; typed
  again, it closes. Rebuilt when `Buffer::version` changes (the whole document is fine at first; make sure typing in a
  10,000-line Markdown file is not slowed: measure with a unit test or `--headless`, and say what you found).
- Formatting, with what a terminal can draw: headings (bold, colours by level, the level visible), emphasis, inline code,
  links (the text, and the URL apart), lists (nested, numbered), quotes, horizontal rules, fenced code blocks coloured with
  src/syntax.rs, tables with columns aligned by display width (full-width characters included). Colours from the highlight
  table (src/builtin/highlight.rs): add groups as needed (e.g. KiriPreviewHeading1..). Wrapping as the windows wrap.
- Images: `![alt](path)` shows a line "image: path (W×H)" (read the width and height from the PNG / JPEG / GIF header
  yourself); `<CR>` on it opens the file in an external application. For that, build the option 'openprg' (kiri only; default
  `open` on macOS, `xdg-open` elsewhere; e.g. `qlmanage -p`, `code`) and a small function that opens a path with it without
  waiting (a thread, or spawn and forget), in the core (src/builtin/mod.rs or a small core module), not inside preview: issue
  #36 (another agent, now) opens diagrams with it too. Build it first.
- Mermaid blocks (```` ```mermaid ````): another agent builds diagrams (#36) now and will offer a function for the preview
  (check src/builtin/diagram.rs when you get there; kiri_wait_changes if it is not there yet). Without the diagram feature,
  show the block's source as code.
- Scrolling follows the source: the preview's top follows the edited window's top, through a map from source lines to
  preview rows kept when formatting.
- Screen tests: headings, lists, a table with full-width characters, a code block. Open README.md and CLAUDE.md of this
  repository in a test and check that nothing panics and the map is monotonic.
Other agents are building diagrams (#36) and the browser view (#71) at the same time.""",
    "diagram": BUILTINS_COMMON + PREVIEW_COMMON + """
Your item: issue #36, Mermaid diagrams. src/builtin/diagram.rs (feature diagram).
- `:Diagram`: draw the Mermaid source of the current buffer (a `.mmd` file, file type `mermaid`: add it to syntax.rs) or of
  the ```` ```mermaid ```` block under the cursor (in Markdown) to an image with 'diagramprg' (kiri only; default
  `mmdc -i %i -o %o`, `%i` the source file, `%o` the image), and open the image in an external application with 'openprg'
  and the function that opens a path. Another agent (the Markdown preview, #35) builds 'openprg' and that function now, in
  the core: use them (kiri_wait_changes if they are not there yet); do not build your own.
- Cache: the image's name is a hash of the source (and the program), under `$XDG_CACHE_HOME/kiri/diagrams` (else
  `~/.cache/kiri/diagrams`); a diagram drawn before is opened at once. Drawing runs on a thread; "drawing…" shows meanwhile,
  and the result comes back through `Editor::waker` / `take_background` (now in the core, see src/popup.rs). Writing a `.mmd`
  file that was drawn before draws it again (the same image file, so a viewer that reloads follows).
- No 'diagramprg' program: no error box; show the source and a message saying how to get mmdc (npm i -g
  @mermaid-js/mermaid-cli). Check this in a test with a 'diagramprg' that does not exist.
- Text: 'diagramtext' (kiri only, empty by default): a program that draws a diagram as text (e.g. mermaid-ascii) from its
  standard input. Offer the Markdown preview a function that gives the lines for a mermaid block: the text drawing when
  'diagramtext' is set and works (cached too), else None (the preview then shows the source and "<CR> opens the diagram").
- Tests with a stand-in 'diagramprg' (a shell line that copies the source to the output) and 'diagramtext' (e.g. `cat`).
Other agents are building the Markdown preview (#35) and the browser view (#71) at the same time.""",
    "view": BUILTINS_COMMON + """
Your item: issue #71, a window in the browser that shows the fog: tools/kiri_view.py, a program OUTSIDE kiri (as
plugin/kiri_mcp.py is), Python standard library only, nothing added to kiri itself. Read plugin/kiri_mcp.py (how it reaches a
session: --socket, the session files under <state>/kiri/sessions) and src/rpc.rs / src/server.rs (state, get_text with
path, subscribe and the `changed` / `agents_changed` notifications, `hello` with role viewer, `fog`).
- `python3 tools/kiri_view.py [--socket SOCK]` (without --socket: find the session for the working directory as the bridge
  does): an HTTP server on 127.0.0.1 (a free port, or --port), printing its URL; `--open` opens it in the browser. Every start
  makes a token that must be in the URL, and the Host header must be 127.0.0.1 / localhost (the page streams file contents).
  It says `hello` as a `viewer` (not counted as an agent).
- One HTML page (no build step, little JavaScript) and SSE (`text/event-stream`) from the server to the page.
- The fog map: the session's files, each a column of its lines, lines changed recently drawn denser, fading over 30 seconds
  (say why if you choose otherwise). Who changed them is not shown (#49). On `changed`, compare the buffers' versions and read
  again (get_text with path) only the ones that changed; diff in Python (difflib) to find the changed lines.
- The live diff: per file, since the view joined (or since the file was last saved, if you can tell), as `:Gaslight` does.
  The deep fog (`fog` status) and the agents connected (`agents`) shown at the top.
- Mermaid: diagrams in ```` ```mermaid ```` blocks of Markdown files and `.mmd` files drawn in the page with mermaid.js,
  loaded from a CDN with a pinned version only when there is a diagram to draw (`--mermaid PATH` to use a local copy instead).
- tools/kiri_view_test.py: start a kiri with a screen (a PTY; read its output all the time, CLAUDE.md says why) and
  `--listen`, the view on it; check the token and Host checks (403), the page, and over SSE that an edit through RPC arrives
  (fog map and diff). Fast (a few seconds). Add it to .github/workflows/ci.yml next to the MCP bridge test. README: a short
  section; CLAUDE.md: what a later developer must know.
- Check that the RPC round trip of the session does not get slower with the view connected (#52): measure as you can and say.
Other agents are building the Markdown preview (#35) and diagrams (#36) in kiri at the same time.""",
}

FOG_SETS["previews"] = PREVIEW_ITEMS


FOLD_ITEMS_COMMON = """
This is Vim's own behaviour, not a built-in feature of #10: it goes in the core (a new src/fold.rs, as vblock.rs is), with
no Cargo feature. Read CLAUDE.md first (the invariants, and how the views, wrapping and scrolling work). Everything a person
can type behaves as in Neovim 0.12: find out with nvim (`nvim --clean --headless`, always ending with `-c 'qa!'`; for the
screen, `python3 tools/nvim_rpc.py FILE KEYS [WIDTHxHEIGHT] [KIRIRC]` prints Neovim's screen and cursor). Add cases to the differential test
(tools/vim_compat.py; a case's 4th element is a kirirc both editors read, e.g. "set foldmethod=indent") and check them with
`-k`. Add the fold keys to the vocabulary of tests/fuzz.rs. Screen tests in tests/screen.rs. Cost when unused (#10, #52):
with the default 'foldmethod' (manual, no folds) nothing is computed per key or per frame. README.md: a short line;
CLAUDE.md: what a later developer must know. Never run git yourself.
"""

IMAGE_COMMON = """
#34 is one Cargo feature, `image`, already declared in Cargo.toml (in the default build): gate the modules, fields and hooks
with `#[cfg(feature = "image")]` as CLAUDE.md's section on the build features says, add kiri-only commands to
`builtin::missing`, and check the default build, `--no-default-features` and `--no-default-features --features image`
(clippy with -D warnings, and the tests). kiri is used from Ghostty (which can show images in the terminal) and Terminal.app
(which cannot: images open in an external application, 'openprg' and `builtin::open_external`, already in the core). Read
src/builtin/preview.rs's images (`image_size`, the "image: path (W×H)" lines, `<CR>` opening them) before you start.
Do not launch GUI applications (no `open`, no Ghostty) in your checks: use a stand-in 'openprg' that writes a file.
"""

IMAGE_ITEMS = {
    "fold": FOLD_ITEMS_COMMON + """
Your item: issue #61, stage 1: folding by indent.
- Options as in Neovim: 'foldmethod' (`manual` by default; build `indent`; the other values are accepted and make no folds
  yet), 'foldenable' (on), 'foldlevel' (0), 'foldignore' ("#"), 'foldminlines' (1), 'foldnestmax' (20). In Vim these are
  window options: kiri keeps per-window options in `window::WinOpts` (CLAUDE.md, "ウィンドウごとのオプション"); put them
  there, so that `:setlocal foldmethod=indent` (from a FileType autocommand for YAML, as the person's Neovim does) is right.
- The folds by indent as Vim computes them ('shiftwidth', blank lines, 'foldignore' lines, nesting), recomputed when the
  text changes (cache by buffer id and version; a 10,000-line file must not make typing slow: measure and say), keeping
  which folds are open as Vim does when lines are added or removed.
- Keys: `zi` (toggle 'foldenable'), `zo` `zO` `zc` `zC` `za` `zA` `zv` `zR` `zM` `zr` `zm` (these two change 'foldlevel',
  as in Vim), `zj` `zk` `[z` `]z`, with counts as in Neovim.
- A closed fold is one line: `j` / `k` / `gj` / `gk` go over it, `dd` `yy` `>>` `cc` and linewise operators and Visual line
  selections take the whole fold, `G` / `:N` / searches land in it as Neovim does ('foldopen': which commands open the fold
  they land in; Neovim's default list). Insert mode in a closed fold opens it. Find each rule in Neovim and put a case in the
  differential test for it.
- Drawn as Neovim 0.12 draws a closed fold with its default 'foldtext' and 'fillchars' (look at the screen of nvim; the
  `Folded` highlight group: add it to src/builtin/highlight.rs, with desert's value from nvim as CLAUDE.md says). Scrolling,
  `H` `M` `L`, `zz` `zt` `zb`, CTRL-E / CTRL-Y / CTRL-D / CTRL-F and wrapping count a closed fold as one row (wrap.rs and
  `View::scroll_wrapped`); the cursor inside a closed fold shows on the fold's row. Other windows on the same buffer have
  their own folds open or closed.
- Not now (later stages): `zf` / `zd` / manual folds, 'foldmethod' marker, expr, syntax, 'foldcolumn'.
Other agents are building images (#34) in src/builtin/ at the same time; you may meet them in src/render.rs.""",
    "image": BUILTINS_COMMON + IMAGE_COMMON + """
Your item: issue #34, parts 1 and 2: images opened in an external application, and the image buffer. src/builtin/image.rs.
- First, move `image_size` (PNG / JPEG / GIF headers) out of preview.rs into a place both can use with the image feature on
  and the preview feature off (and add WebP and BMP if cheap). Another agent (pictures in the terminal) needs it too.
- `gx`: in Neovim 0.10+ `gx` opens the path or URL under the cursor with the system's opener. Make it
  `<Plug>(kiri-open-external)` with `gx` as its default mapping (map.rs DEFAULTS), in Normal and Visual mode (the selection),
  opening with 'openprg': the path or URL under the cursor as Neovim finds it (find out with nvim how it chooses, and what it
  does with a path relative to the file; `nvim --clean --headless` with a stand-in opener, e.g. by setting `vim.ui.open`), in Markdown the target of `![...](path)` / `[...](path)` when the cursor is on
  it, in a directory listing (#14, feature explorer) the entry, in the image buffer the image. Without a target, fail as Neovim
  does. Without the image feature, `gx` is an unknown key.
- The image buffer: opening an image file (`:e a.png`, `kiri a.png`, `:Files`, a listing's `<CR>`; known by its first bytes,
  not only the extension) does not read it as text: a buffer that shows the name, the format, the width and height in
  pixels and the size of the file, and `<CR>` (and `gx`) opens it with 'openprg'. It can never be written over the image:
  `:w`, `:wq`, `:x`, `:wa`, `:sav`, RPC `save` and the deep fog must not write text into the file (a kiri message says so;
  `:wq` and `:x` then still quit? decide and say), it is not modifiable, is never "modified", has no undo file, and RPC
  reading it (get_text with path, the MCP bridge's kiri_read) gives the info lines, not the bytes. SVG is text: it stays a
  text file. Leave room for the picture under the info lines: another agent shows the picture there in Ghostty (it reads
  your code; agree through the code, kiri_wait_changes when you need its part).
- Tests: the sizes of tiny hand-made files of each format, the buffer, writing refused, gx targets (Markdown, a path under
  the cursor, a URL, nothing) with a stand-in 'openprg'.
Other agents are building pictures in the terminal (#34 part 3) and folding (#61) at the same time.""",
    "kitty": BUILTINS_COMMON + IMAGE_COMMON + """
Your item: issue #34, part 3: pictures in the terminal in Ghostty (and Kitty), with the Kitty graphics protocol and its
Unicode placeholders, in a new module under src/builtin/ (feature image). What the issue says is above; work from what you know
of the protocol (you cannot reach the web).
- 'imageprotocol' (kiri only): `auto` (default), `kitty`, `none`. `auto` is kitty when the environment says Ghostty or Kitty
  (TERM_PROGRAM, TERM, KITTY_WINDOW_ID), else none (Terminal.app, VS Code: images keep opening in the external application).
  Never ask the terminal and wait (CLAUDE.md: kiri does not wait on the terminal at start-up).
- The picture: send the file by its path (`t=f`), so kiri neither decodes nor base64-encodes the image; the Kitty protocol
  takes PNG files as they are (`f=100`); other formats would need decoding (crates: no): they keep the text line and the
  external opening. Make a virtual placement (`U=1`) and draw the image as placeholder characters (U+10EEEE with the row and
  column diacritics, the image id in the foreground colour) in render.rs's cells: to the diff renderer the image is just
  characters, so scrolling, splits, popups over it and redrawing need nothing more. The colour must reach the terminal exactly
  (with and without 'termguicolors'; choose ids that work with 256 colours too). Send the image to the terminal once
  before the first frame that uses it (again when its size in cells changes), delete it when no longer used and on quit.
  The size in cells: the image fitted to the window's width keeping its shape, at most a part of the window's height; the
  cell's size in pixels from the terminal's window size (crossterm window_size; no waiting), with a sensible fallback.
- Where: the image buffer (another agent builds it now, src/builtin/image.rs, with room under its info lines; read its code
  and kiri_wait_changes until it is there), and the image lines of the Markdown preview (src/builtin/preview.rs, feature
  preview: rows under the "image:" line, keeping the preview's line map right). Keep the API one that takes a PNG path, so
  that Mermaid diagrams (#36 stage 2) can use it later.
- Nothing at start-up, nothing without a screen (`--embed`, `--headless`), nothing when 'imageprotocol' resolves to none.
- Tests: the escape sequences (unit), the placeholder cells and their colour in render::build (tests/screen.rs), nothing
  sent with none. A person checks it in Ghostty: say in your answer exactly how (a kirirc line, a file to open).
Other agents are building the image buffer and `gx` (#34 parts 1 and 2) and folding (#61) at the same time.""",
}

FOG_SETS["images"] = IMAGE_ITEMS

# The folding again, alone: in the run of `images` the API stalled and the
# agent hit the time limit while still reading.
FOG_SETS["fold"] = {"fold": IMAGE_ITEMS["fold"].replace(
    "Other agents are building images (#34) in src/builtin/ at the same time; you may meet them in src/render.rs.",
    "A first try at this item ran out of time while reading the code; images (#34) are done and committed (src/render.rs draws\n"
    "pictures in blank lines; leave them working). Build in steps that each compile and pass, and save as you go.")}


FOLD2_COMMON = FOLD_ITEMS_COMMON + """
Stage 1 (folds by indent) is done: read src/fold.rs (its notes at the top), CLAUDE.md's bullet on folding and the cases of
#61 in tools/vim_compat.py first. Another agent builds the other stage now, in the same src/fold.rs: keep your part in
functions of its own, and `Folds::update` a small switch on 'foldmethod'.
"""

FOLDS2_ITEMS = {
    "manual": FOLD2_COMMON + """
Your item: issue #61, stage 2: manual folds ('foldmethod' manual, the default).
- `zf{motion}`, `zf` in Visual mode, `{count}zF`, `:{range}fo[ld]`, `zd`, `zD`, `zE`, `:{range}foldo[pen][!]`,
  `:{range}foldc[lose][!]`, as in Neovim; with 'foldmethod' indent (and marker), `zf` / `zd` / `zE` give Neovim's E350 / E351.
  A new fold is closed; folds nest; `zf` over folds puts them inside the new one, as Vim does.
- Manual folds are not made from the text: they are kept, per window, and follow the edits as Vim's `foldMarkAdjust` makes
  them (lines added above move them, lines deleted shrink or remove them, a fold whose lines are all deleted goes). kiri
  already moves marks and the jump list with `Change` (`Change::shift_mark`, `sync_other_views`, CLAUDE.md's bullet on marks):
  use that, for the active window and the others.
- Undo: in Vim manual folds are not undone with the text, but they follow the lines; check `u` after `dd` over a fold in
  Neovim and match it.
- Splitting a window copies its folds (as Vim does); `:e` of another buffer in the window starts without folds.
Another agent builds marker folds and 'foldcolumn' (#61 stage 3) and another the documents (#30, #66) at the same time.""",
    "marker": FOLD2_COMMON + """
Your item: issue #61, stage 3: marker folds, 'foldcolumn', and the fold commands still missing.
- 'foldmethod' marker with 'foldmarker' (`{{{,}}}`; per window as the other fold options): markers with a level (`{{{1`,
  `}}}1`) and without, in comments or not, as Vim makes the folds; recomputed when the text changes, as indent folds are
  (same cache), and the open / closed state carried over the same way. `zf` / `zd` with marker add and remove markers in Vim
  (with 'commentstring'): build that too if you can, else E350 as for indent (another agent builds `zf` / `zd` for manual
  folds now; agree in the code).
- 'foldcolumn' (0 by default; a number of cells, `auto` values optional): drawn as Neovim draws it (`-` / `+` / `|` and the
  depth, 'fillchars' foldopen / foldclose / foldsep defaults of Neovim 0.12: look at nvim's screen), in the `FoldColumn`
  highlight group, left of the sign column; window::gutter_width is the one place the width comes from (the cursor, scrolling
  and wrapping follow it). Screen tests.
- `zn`, `zN`, `zx`, `zX`, and `zo` / `zc` / `za` in Visual mode on the selected lines, as in Neovim.
Another agent builds manual folds (#61 stage 2) and another the documents (#30, #66) at the same time.""",
    "docs": """
Your items: issue #30 (documents with diagrams) and issue #66 (installing). Read both issues as they are quoted here, CLAUDE.md
and README.md first. Never run git yourself, except `git rev-parse` inside build.rs. Do not change other source files than
build.rs and src/main.rs (for the version).

#66, as the person decided in the issue's comments:
- Installing is `cargo build --release` and putting target/release/kiri on the PATH (no `cargo install`); write the steps for
  a usual environment (e.g. a symbolic link in ~/.local/bin, and how to add that directory to the PATH for zsh and bash),
  updating (git pull and build again), removing. Rust's version from mise.toml (or rustup).
- `kiri --version` shows the commit too: a build.rs (no crates) that runs `git rev-parse --short HEAD` and `git status
  --porcelain` (dirty) and passes them in an environment variable; without git (a tarball), the version alone. Make cargo
  run build.rs again when HEAD moves (rerun-if-changed on the right files under .git), and not on every build otherwise
  (CI time: check the build stays as fast). Test what you can (main.rs has tests of the arguments).
- README: a section "インストール" (above or in place of "ビルドと起動"); the Claude Code plugin (#80, plugin/ and
  .claude-plugin/marketplace.json: `/plugin`, user scope; it needs `kiri` on the PATH); short hints for coming from Neovim
  (EDITOR / VISUAL, an alias), and that as git's editor it needs `:cq`, issue #98 (not built yet). The MCP bridge is not put
  on the PATH.

#30: docs/README.md (the contents), docs/architecture.md (the structure and how it works, with the diagrams),
docs/history.md (as the issue says: the first motive, the two layers and why the Elixir layer is on hold (#7, #51), what the
performance work taught (move README's "わかったこと" there, and link to it from README), the built-in features of #10, the
deep fog runs in short). Mermaid diagrams, all six the issue asks for, drawn from the code AS IT IS NOW (grep every module and
function name you put in a diagram; mark planned parts as planned: Claude Code's connection #17 and language servers #19 are
not built, the browser view tools/kiri_view.py and the MCP bridge plugin/kiri_mcp.py are). Keep each diagram readable (a
dozen or two nodes; split rather than cram). Mermaid syntax that GitHub renders: no HTML, quote labels with punctuation,
`flowchart`, `stateDiagram-v2`, `sequenceDiagram`. Japanese prose in the same style as README.md and CLAUDE.md (short
sentences, plain words). README: a section "ドキュメント" linking docs/README.md. CLAUDE.md: in the verification steps, keep
the diagrams in step with the modules (the issue says how).
Issue #30's text: """ + "\n" + "## 目的\n\nkiri の構造と設計の判断を、コードを読まなくても追えるドキュメントにまとめる。**構成図を必ず付ける。**\n\n今のドキュメントは 2 つだけで、どちらも構造を説明するものではない。\n\n- `README.md`: 使う人向け\n- `CLAUDE.md`: 開発の引き継ぎのメモ（不変条件と検証の手順）\n\n組み込み機能（#13 から #19、#27、#28）を足していく前に、土台の構造を図で残しておく。\n\n## 作るもの\n\nvscode-extension-v の `docs/` と同じ形にする。\n\n| ファイル | 内容 |\n|---|---|\n| `docs/README.md` | ドキュメントの目次 |\n| `docs/architecture.md` | 構造と動作の仕組み（構成図はここに入れる） |\n| `docs/history.md` | 経緯。言語を置き換えた効果を見るという最初の動機、二層構成（Rust の本体と Elixir の協働層）に決めた理由と、#51 の結果を見て Elixir の層を保留にした経緯（#7）、性能の改善で分かったこと（README の「わかったこと」から移す）、#10 でプラグインを組み込みにした判断 |\n\nREADME には「ドキュメント」の節を足し、`docs/README.md` へリンクする。\n\n## 構成図（必須）\n\n図は Mermaid で描く。GitHub 上でそのまま表示され、テキストなので差分も追える。少なくとも次の図を入れる。\n\n1. **全体の構成図**: 次のものと、そのつながり方（標準入出力 / Unix ソケット / WebSocket）を描く\n   - 端末（TUI）\n   - エディタの本体\n   - RPC（`--embed` / `--listen`）と、それにつながるエージェント\n   - エディタの外側のプログラム: MCP のブリッジ（#50）、ブラウザで霧を見る窓（#71）\n   - Claude Code（#17）\n   - 言語サーバー（#19）\n\n   Cargo の feature で外せる部分（`claude`、`lsp`）は、点線などで既定のビルドに入っていないことが分かるようにする\n2. **モジュールの依存図**: `main.rs`、`editor.rs`、`parser.rs`、`motion.rs`、`ex.rs`、`search.rs`、`buffer.rs`、`window.rs`、`render.rs`、`rpc.rs`、`settings.rs`、`register.rs`、`syntax.rs`、`key.rs` の依存の向き。組み込み機能を入れる予定の `src/builtin/` と、そこへのフックの位置も描く\n3. **キー 1 打が処理される流れ**: 次の順に、キーが画面に反映されるまでを描く\n   - キーの入力\n   - マッピングの展開（#9。`<Plug>(kiri-…)` を含む）\n   - `parser.rs`（`Incomplete` / `Invalid` / `Done`）\n   - `editor.rs`（スナップショット、Undo の積み方、`.` の記録）\n   - `Buffer`（Rope）の変更\n   - `render.rs` の差分の出力\n4. **モードの状態遷移図**: ノーマル、挿入、ビジュアル（文字・行）、コマンド行、オペレータ待ち、検索の入力\n5. **Undo と `.` の仕組み**: `snapshot()`、`undo_snap`、`undo_suspend`、`dot_rec` / `dot` が、いつ作られ、いつ確定するか。CLAUDE.md の「守っている不変条件」を、図で補う\n6. **組み込み機能の分類**: #10 の種類 1 / 2 / 3 と、それぞれのオンオフの仕方（実行時のスイッチがない / `:set` / Cargo の feature）。キーは `<Plug>` の名前への既定のマッピングで、リマップで変えることも描く\n\n図は、いまのコードに合わせて描く（予定のものは「予定」と分かるように描く）。\n\n## 図をコードと合わせ続ける\n\n- モジュールを足したり、依存の向きを変えたりしたときは、同じ PR で構成図を直す\n- CLAUDE.md の「検証の手順」に、この確認を足す\n\n## 確かめ方\n\n- GitHub 上で、すべての Mermaid の図が表示されること\n- 図に出てくるモジュール名と関数名が、`src/` に実際にあること（`grep` で確かめる）\n- 図と本文だけで、キー 1 打の処理の流れと Undo のまとめ方を追えること\n\n## 関連\n\n#7、#9、#10、#17、#19\n\n" + """
Issue #66's text and the person's comment: """ + "\n" + "## 目的\n\n端末（Ghostty が前提。ターミナル.app でも使える）から `kiri file` だけで起動できるように、kiri を PATH の通った場所に入れる手順を決め、README に書く。今は `cargo build --release` の後に `./target/release/kiri` を直接呼んでいる。\n\nNeovim にない価値: なし（日常で使い始めるための準備）。\n\n## 現状\n\n- README の「ビルドと起動」は `cargo build --release` と `./target/release/kiri` だけで、インストールの手順はない\n- `kiri --version` は `kiri 0.1.0` を出す（`Cargo.toml` の版だけ）\n- 実行に要るファイルはバイナリだけ。設定は `~/.config/kiri/kirirc`、Undo ファイルは `$XDG_STATE_HOME/kiri/undo`（どちらも `XDG_*` があればそちらを使う）\n- 手元では `~/.cargo/bin` が PATH に入っている（rustup が入れたもの）\n- MCP のブリッジ（`tools/kiri_mcp.py`）はリポジトリの中にあり、`claude mcp add` には絶対パスで渡している\n- `:cq`（失敗の終了コードで終わる）はない\n\n## たたき台\n\n1. **入れ方は `cargo install --path . --locked`** にする。`~/.cargo/bin/kiri` に入り、`Cargo.toml` の `[profile.release]`（lto、strip）でビルドされる。`--locked` で `Cargo.lock` の版をそのまま使う\n   - 更新は、`git pull` の後に同じコマンドをもう一度打つ（パスから入れたものは毎回入れ直される）\n   - 消すときは `cargo uninstall kiri`\n   - Cargo の feature（#10 の種類 3）を入れるときは `--features claude` などを足す\n   - Rust の版は `mise.toml` の版を使う（`mise install` 済みなら、リポジトリの中で打てばその版になる）\n2. **入っている版が分かるようにする**。main から何度も入れ直すので、`kiri --version` にコミットのハッシュ（と変更が残っていたか）を出す。crate は足さず、`build.rs` で `git rev-parse` を呼んで環境変数に入れる。git がない場所でビルドしたときは版だけを出す\n3. **README に「インストール」の節を足す**。上の手順と、PATH に `~/.cargo/bin` がない場合の足し方を書く\n4. **Claude Code のプラグインを入れる**（#80 ができてから）。Claude が kiri を道具として使うためのもので、MCP のブリッジもプラグインに入っている\n   - Claude Code の `/plugin` で、このリポジトリを配布元として足し、kiri のプラグインを範囲「ユーザー」で入れる。以後、どのディレクトリで `claude` を起動しても読み込まれた状態で始まる\n   - プラグインは道具を呼んだときに初めて kiri を起動するので、1 の `kiri` が PATH にあることが前提\n   - 更新は、`git pull` の後に `/plugin` で配布元とプラグインを更新する。kiri 本体の更新（1）と合わせて行う\n   - プラグインを開発しているときは、入れずに `claude --plugin-dir ~/github/tools/kiri/plugin` で起動する（#80）\n\n## 決めたいこと\n\n- `mise run install` のような短い呼び方（mise のタスク）を足すか。足すなら中身は 1 のコマンドだけにする\n- Neovim から乗り換えるときの設定をどこまで書くか（`EDITOR` / `VISUAL`、`git config core.editor kiri`、`alias vi=kiri` など）。書くのは README の案内だけにし、kiri からは何も変えない\n  - git のエディタにするなら、コミットを取りやめる `:cq` が要る。この Issue で足すか、別の Issue にするか\n- （決めた）MCP のブリッジは PATH に入れず、Claude Code のプラグイン（#80）に入れて配る。`claude mcp add` の手作業もなくなる\n\n## やらないこと（今は）\n\n- Homebrew の tap、GitHub Releases でのバイナリの配布（リポジトリが非公開のため。公開するときに考える）\n- Windows / Linux 向けの手順（手元で確かめられるのは macOS だけ）\n\n## 確かめ方\n\n- 新しい Ghostty のウィンドウで `which kiri` が `~/.cargo/bin/kiri` を指し、`kiri --version` にハッシュが出ること\n- `kiri file` で起動し、`~/.config/kiri/kirirc` が読まれていること\n- `cargo test`、`cargo clippy --all-targets` が今の基準を保つこと（`build.rs` を足すため）\n- release バイナリの大きさが #10 の基準（3MB まで）に収まること\n- プラグインを入れた後、新しいディレクトリで `claude` を起動し、kiri の道具が使えること\n\n## 関連\n\n#9（Neovim の設定に合わせる）、#10（feature とビルドの決まり）、#30（ドキュメント）、#50（MCP のブリッジ）、#80（Claude Code のプラグイン）\n\n\n\n--- comment: cargo build だけで良い。ただし、一般の環境を想定した手順を書く。\n\nNeovim から乗り換えるときの設定をどこまで書くか（EDITOR / VISUAL、git config core.editor kiri、alias vi=kiri など）。書くのは README の案内だけにし、kiri からは何も変えない\n　git のエディタにするなら、コミットを取りやめる :cq が要る。別の Issue にしてください。\n\nMCP のブリッジはPATHに入れなくて良いと思っていますが、AIからの使用においてあった方がよければ入れてください。入れなければ、今と同じくリポジトリの中のパスを claude mcp add に渡す" + """
Other agents are building folds (#61) in src/ at the same time; they change README.md and CLAUDE.md too.""",
}

FOG_SETS["folds2"] = FOLDS2_ITEMS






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
    # Second run: the other six items of #46.
    "caret": """Your item: `^` on a line that holds only blanks.

On a line of only spaces, Neovim's `^` goes to the LAST blank (there is no non-blank), so `d^` deletes up to it, exclusive.
kiri treats it as the end of the line. Neovim, on "abc\\n   \\nxyz\\n" (line 2 is three spaces):
- `jd^`  -> line 2 is " " (one space), cursor 2:1, register " holds "  " (two spaces, characterwise)
- `jld^` -> line 2 is "  ", cursor 2:2, register " holds " "
- `j$d^` -> nothing changes, cursor 2:3, no register written
Commit message: "Go to the last blank with ^ on a line of blanks (#46)".""",
    "blankins": """Your item: leaving Insert mode on a line that holds only blanks.

kiri removes the indent that autoindent put on a line when you leave Insert mode without typing anything. It also does that to
blanks that were already there: on a line of only spaces, `A<Esc>` and `I<Esc>` empty the line. Neovim only removes indent it
inserted itself. Neovim, on "abc\\n   \\nxyz\\n" (line 2 is three spaces):
- `jA<Esc>`  -> nothing changes, cursor 2:3
- `jI<Esc>`  -> nothing changes, cursor 2:3
- `jA<Esc>x` -> line 2 is "  ", cursor 2:2, register " holds " "
- `jAx<Esc>`, `jix<Esc>`, `jo<Esc>`, `jcc<Esc>` already match Neovim (`o<Esc>` and `cc<Esc>` do remove the indent they made);
  keep them working.
Commit message: "Keep blanks that were there when leaving Insert mode (#46)".""",
    "brace": """Your item: `i{` / `a{` (and the other bracket objects) when the cursor is not inside a block.

When the cursor is not inside a `{...}` block, Neovim looks forward for the next `{`, also on later lines, and acts on that
block. kiri does nothing. Neovim, on TEXT = "The (quick) brown 12 fox.\\n\\nx\\n   \\n  two \\"words\\" {here}\\nlast 7\\n":
- `di{`, `jdi{`, `4Gdi{` -> line 5 is "  two \\"words\\" {}", cursor 5:16, register " holds "here"
- `ci{z<Esc>` -> line 5 is "  two \\"words\\" {z}", register " holds "here"
- `jyi{` -> nothing changes, cursor 5:16, register " holds "here"
- `4Gdi(` -> nothing changes (no `(` after the cursor), cursor 4:1
- `di(` on line 1 already works (the `(` is on the same line); keep it working.
Check with the differential test whether `di[`, `di<` and `a{` behave the same way in Neovim, and match it.
Commit message: "Look forward for the block of i{ and a{ (#46)".""",
    "blankword": """Your item: word motions over a line of only blanks, for `d` and `c`.

`w` in Vim stops at an empty line but not at a line of only blanks. kiri gets the delete wrong when `dw`, `d2w`, `c2w` go
over a line of blanks: it deletes whole lines. Neovim, on TEXT = "The (quick) brown 12 fox.\\n\\nx\\n   \\n  two \\"words\\" {here}\\nlast 7\\n"
(line 3 is "x", line 4 is three spaces):
- `jjdw`   -> line 3 is "" (only the x goes), cursor 3:1, register " holds "x" (characterwise)
- `jd2w`   -> lines 2 and 3 go: "The ...\\n   \\n  two ...", cursor 2:1, register " holds "\\nx\\n" (LINEWISE)
- `jjd2w`  -> "The ...\\n\\n\\"words\\" {here}\\nlast 7\\n", cursor 3:1, register " holds "x\\n   \\n  two " (characterwise)
- `3jd2w`  -> "...\\nx\\n\\"words\\" {here}\\n...", cursor 4:1, register " holds "   \\n  two "
- `3jd3w`  -> "...\\nx\\nwords\\" {here}\\n...", register " holds "   \\n  two \\""
- `jd5w`   -> "The ...\\n\\" {here}\\nlast 7\\n", cursor 2:1, register " holds "\\nx\\n   \\n  two \\"words" (characterwise)
- `jc2wz<Esc>` -> "The ...\\nz\\n   \\n  two ...", register " holds "\\nx"
Commit message: "Get dw and cw right over lines of blanks (#46)".""",
    "emptyaw": """Your item: `aw` / `aW` on an empty line.

On an empty line, Neovim's `aw` takes the line break and the next word (with the blanks before it); on an empty line followed
by empty lines, those lines. kiri's `aw` fails there. Neovim, on "one two\\n\\nthree four\\n\\n\\nfive\\n" (lines 2, 4 and 5 empty):
- `jdaw`  -> "one two\\n four\\n\\n\\nfive\\n", cursor 2:1, register " holds "\\nthree" (characterwise)
- `jvawd`, `jdaW` -> the same; `jyaw` -> nothing changes, register " holds "\\nthree"
- `jcawz<Esc>` -> "one two\\nz four\\n...", register " holds "\\nthree"
- `jdawx` -> "one two\\nfour\\n...", register " holds " "
- `jjjdaw` -> "one two\\n\\nthree four\\nfive\\n", cursor 4:1, register " holds "\\n\\n" (LINEWISE)
- `jjjjdaw` -> "one two\\n\\nthree four\\n\\n", cursor 4:1, register " holds "\\nfive\\n" (LINEWISE)
- `jdiw` and `jviwd` already match Neovim; keep them working.
Commit message: "Make aw work on an empty line (#46)".""",
    "xundo": """Your item: `u` after a command that changed nothing.

In Neovim, `x` on an empty line changes nothing but still starts an undo step, so a `u` right after it undoes nothing (the
change before it stays). kiri's `u` undoes the change before. Neovim, on "one two\\n\\nthree four\\n\\n\\nfive\\n":
- `ixx<Esc>jxu` -> line 1 is still "xxone two", cursor 2:1
- `ixx<Esc>jxuu` -> line 1 is "one two" (the second u undoes the insert), cursor 1:1
- `dwjxu` -> line 1 is still "two", cursor 2:1
- `jxu`, `jXu`, `jdlu`, `jx.u` already match Neovim; keep them working.
Find out with the differential test which other commands that change nothing behave like this (`X` in column 1, `dl` on an
empty line, `r` past the end, `J` on the last line, ...) and match what you find.
Commit message: "Start an undo step for a change that changed nothing (#46)".""",
}


def run_agent(name, prompt, mcp, out, model, log):
    allowed = [f"mcp__kiri__{t}" for t in KIRI_TOOLS] + [f"Bash({c}:*)" for c in COMMANDS]
    cmd = ["claude", "-p", prompt, "--model", model, "--output-format", "stream-json", "--verbose", "--no-session-persistence",
           "--strict-mcp-config", "--mcp-config", mcp, "--tools", "Bash", "--allowedTools", ",".join(allowed), "--max-budget-usd", "10"]
    t = time.time()
    with open(out, "w") as f, open(out + ".stderr", "w+") as err:
        # A process the agent left running (an nvim that was never told to
        # quit) keeps `claude` from exiting after its answer: once the
        # answer is in, give it a little while, then stop the lot.
        p = subprocess.Popen(cmd, cwd=ROOT, stdout=f, stderr=err, text=True, start_new_session=True)
        answered = None
        while p.poll() is None and time.time() - t < LIMIT_S:
            time.sleep(1)
            if answered is None and '"type":"result"' in open(out).read():
                answered = time.time()
            if answered and time.time() - answered > 15:
                log(f"{time.strftime('%H:%M:%S')} {name} answered but did not exit: stopping what it left running")
                os.killpg(p.pid, 9)
                break
        if p.poll() is None:
            os.killpg(p.pid, 9)
        p.wait()
        err.seek(0)
        stderr = err.read()
    wall = (answered or time.time()) - t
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
         "stderr": stderr[-400:] if p.returncode else ""}
    log(f"{time.strftime('%H:%M:%S')} {name} done: {r['wall_s']} s, {r['turns']} turns, ${r['cost_usd']}, {len(failed)} failed calls")
    return r


def rpc(sock, method, **params):
    """One call to the session's RPC."""
    import socket
    s = socket.socket(socket.AF_UNIX)
    s.connect(sock)
    f = s.makefile("rw", encoding="utf-8")
    f.write(json.dumps({"id": 1, "method": method, "params": params}) + "\n")
    f.flush()
    while True:
        msg = json.loads(f.readline())
        if msg.get("id") == 1:
            s.close()
            if "error" in msg:
                raise RuntimeError(f"{method}: {msg['error']}")
            return msg["result"]


def main():
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("results")
    ap.add_argument("--model", default="opus")
    ap.add_argument("--limit", type=int, default=3600, help="seconds one agent may run (default 3600)")
    ap.add_argument("--only", nargs="*", default=None, help="run only these items (default: the first run's three; with --fog, all of FOG_ITEMS)")
    ap.add_argument("--fog", action="store_true", help="work in deep fog: no commits by the agents, one diff at the end")
    ap.add_argument("--set", default="first", choices=list(FOG_SETS), help="with --fog: which items (default: first)")
    opts = ap.parse_args()
    global LIMIT_S
    LIMIT_S = opts.limit
    fog_items = FOG_SETS[opts.set]
    if opts.only is None:
        opts.only = list(fog_items) if opts.fog else ["dge", "count", "vp"]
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
    if opts.fog:
        rpc(sock, "fog", enter=True)

    lock = threading.Lock()
    def log(s):
        with lock:
            print(s, flush=True)
    items = {k: v for k, v in (fog_items if opts.fog else ITEMS).items() if k in opts.only}
    out = {}
    def go(name, text):
        mcp = os.path.join(results, f"mcp-{name}.json")
        only = ["--tools", ",".join(t for t in KIRI_TOOLS if t != "kiri_commit")] if opts.fog else []
        json.dump({"mcpServers": {"kiri": {"command": sys.executable, "args": [BRIDGE, "--socket", sock, *only, "--name", name, "--log", os.path.join(results, f"bridge-{name}.log")]}}}, open(mcp, "w"))
        if opts.fog:
            out[name] = run_agent(name, FOG_COMMON + "\n" + text, mcp, os.path.join(results, f"transcript-{name}.jsonl"), opts.model, log)
            return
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
    fog = None
    if opts.fog:
        # The fog clears: the diff for a person to look at, the files saved.
        fog = rpc(sock, "fog", clear=True)
        for f in fog["files"]:
            rpc(sock, "save", path=f["path"])
        open(os.path.join(results, "fog.diff"), "w").write(fog.get("diff") or "")
        log(f"{time.strftime('%H:%M:%S')} the fog cleared: " + ", ".join(f"{f['path']} +{f['added']} -{f['removed']}" for f in fog["files"]))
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
               "left_uncommitted": dirty.splitlines(), "fog_files": fog and fog["files"], "agents": out}
    json.dump(summary, open(os.path.join(results, "results.json"), "w"), ensure_ascii=False, indent=1)
    log(json.dumps({k: summary[k] for k in ("wall_s", "cost_usd", "commits", "left_uncommitted")}, ensure_ascii=False, indent=1))


if __name__ == "__main__":
    main()
