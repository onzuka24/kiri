# Ghostty splits

Programs you talk to (a shell, a REPL, `ssh`, `top`, Claude Code) run in a Ghostty split above kiri. The split only shows them: the focus stays in kiri, you write in kiri's input line and kiri sends it with Ghostty's AppleScript. Scroll the split with the mouse, or with the scrolling keys of the input line. Only in Ghostty (`TERM_PROGRAM`); elsewhere these commands just say so. The first time, macOS asks whether kiri's terminal may control Ghostty (System Settings > Privacy & Security > Automation).

To put them on keys, in the kirirc:

```vim
nmap <leader>t <Plug>(kiri-ghostty-open)
nmap <leader>r <Plug>(kiri-ghostty-run)
xmap <leader>r <Plug>(kiri-ghostty-run)
```

## `:Ghostty` `<Plug>(kiri-ghostty-open)`

Opens a Ghostty split above kiri's terminal (your shell runs in it) and kiri's input line across the top of kiri. When they are open, goes to the input line. Closing the input line's window (`:q`, `<C-w>c`, `:only`, ...) closes the split too, without asking even if a program runs in it; so does quitting kiri. A split opened by `:GhosttyRun` alone (no input line) stays until kiri quits.

## `:Agent` `:Claude`

`:Agent {command}` opens a new split, starts the AI agent `{command}` in its shell (`:Agent agy`), and goes to the input line. Without a command, the first of `'gridagents'`. The agent is told its kind in `KIRI_AGENT`: the file name of its program (`agy`, `claude`). Claude Code starts with `CLAUDE_CODE_DISABLE_ALTERNATE_SCREEN=1`, drawing as before its fullscreen renderer (the conversation stays in the terminal's history, for the input line's scrolling and `:GhosttyLog` to read). A command that sets variables of its own (`:Agent CLAUDE_CODE_NO_FLICKER=1 claude`) is typed as it is, with nothing added. `:Claude` is `:Agent claude`; while `:ClaudeCode` runs, Claude Code also gets its port ([ide.md](ide.md)). kiri listens first if it does not yet (`:Listen`); the split gets its socket in `KIRI_SOCKET`, and the agent's kiri tools use this session ([ai.md](ai.md)).

`:Agent {cell} {command}` puts the agent in that agent's cell of the grid instead (`:Agent 3 claude --model sonnet`), told the cell as the grid's agents are, and goes to the cell's input line. What runs there is stopped first: kiri sends TERM to the program in the foreground of the cell's shell (KILL after 3 seconds), and types the new line in the same shell, so the splits stay as they are. A Claude Code conversation stopped this way is kept back: `:Agents` offers it, to go on with in any cell. Ghostty cannot move a running terminal to another split, so nothing waits running behind. An agent that cannot go on with a conversation (`agy`, ...) is only stopped.

## `:Agents` `<Plug>(kiri-agents)`

The AI to start, in a popup, as the hub's desk's `+ AI` offers them: Claude Code (`claude`), Antigravity (`agy`), Codex CLI (`codex`), the other commands of `'gridagents'`, and the conversations kept back (`back  claude of cell 3, 5 min ago`). Each service comes with the arguments `:Agent` gave it last. Typing narrows the list as in `:Files`; `<CR>` takes one. With the grid open, a second popup asks for the cell, saying what runs in each and whether its conversation would be kept back (`(kept back)`). Then the command line holds `:Agent {cell} {command}` (without the grid, `:Agent {command}`) to change, the arguments for instance, and run with `<CR>`. No default key: map it in the kirirc (`nmap <Space>a <Plug>(kiri-agents)`).

## `:GhosttyRun` `<Plug>(kiri-ghostty-run)`

Sends the cursor line (`:{range}GhosttyRun`: those lines; in Visual mode: the selection) to the split and runs it, from any buffer. Opens the split when there is none.

## `:GhosttyLog`

Has Ghostty write the split's scrollback and opens it in a buffer with no file (`[ghostty log]`), the cursor on the newest line, to search and yank. The clipboard is put back afterwards.

## The input line

### Sending

`<CR>` in the input line, in Normal or Insert mode, sends everything in the input line (several lines as one paste) and empties it; Insert mode goes on. Before the text, `Ctrl-U` clears what is half typed in the program; after it, Enter is sent as a key (a shell does not run the line breaks of a paste). `u` brings back what was sent. Tab completion of the shell does not come back to kiri: use the pass-through mode for it.

### History

`<C-p>` and `<C-n>` in the input line go back and forward through what was sent (100 entries). `<C-n>` after the newest brings back what you were writing.

## The pass-through mode

### `<Plug>(kiri-ghostty-passthrough)`

Every key you type goes to the program as it is (Tab, `Ctrl-C`, arrows, `top`, `less`, passwords): text as text, the rest as keys. The last row says `-- PASS-THROUGH --`. Esc goes to the program too. Type passwords here: the input line would show them and keep them in its history.

### Leaving it

`<C-\><C-n>` leaves the pass-through mode. It is not sent to the program.

### `<Plug>(kiri-ghostty-interrupt)`

Sends `Ctrl-C` to the split without the pass-through mode.

## Scrolling the split

In Normal mode in the input line, these keys scroll the split above it instead of the input line (the focus stays in kiri; the input line is a few rows high, scrolling it is of no use). A count (`3<C-e>`) multiplies the amount. The same in a cell's input line (`--input-for`). In other buffers every key is what it always is.

These keys are mappings of the input line's buffer only (`:nnoremap <buffer>`, listed by `:nmap <buffer>`), so they come before global mappings of the same keys. The input line's file type is `kiriinput`, and `FileType` runs when it is made: the kirirc can change its keys. Neovim has no `kiriinput` buffer, so the same kirirc does nothing there.

```vim
" In the input line only: j / k scroll the split above; <C-e> is the input line's again
autocmd FileType kiriinput nmap <buffer> j <Plug>(kiri-ghostty-scroll-line-down)
autocmd FileType kiriinput nmap <buffer> k <Plug>(kiri-ghostty-scroll-line-up)
autocmd FileType kiriinput nunmap <buffer> <C-e>
```

| Key | In the split above |
|---|---|
| `<C-u>` `<C-d>` | half a page up, down |
| `<C-b>` `<C-f>` | a page up, down |
| `<C-y>` `<C-e>` | 3 lines up, down (with a count, that many) |
| `gg` `G` | to the top, to the bottom |

Ghostty stays where it was scrolled to while output comes, and goes back to the bottom when a key reaches it (Ghostty's default `scroll-to-bottom`): sending with `<CR>` from the input line does that. Keys held down are sent together while the last ones are on their way. A program that draws on the alternate screen (full screen) leaves Ghostty no scrollback to go back through.

### `<Plug>(kiri-ghostty-scroll-half-up)` `<Plug>(kiri-ghostty-scroll-half-down)`

Scrolls the split half a page up, down (`<C-u>` `<C-d>` in the input line), from any buffer. A count multiplies it.

### `<Plug>(kiri-ghostty-scroll-page-up)` `<Plug>(kiri-ghostty-scroll-page-down)`

Scrolls the split a page up, down (`<C-b>` `<C-f>` in the input line).

### `<Plug>(kiri-ghostty-scroll-line-up)` `<Plug>(kiri-ghostty-scroll-line-down)`

Scrolls the split 3 lines (with a count, that many) up, down (`<C-y>` `<C-e>` in the input line).

### `<Plug>(kiri-ghostty-scroll-top)` `<Plug>(kiri-ghostty-scroll-bottom)`

Scrolls the split to the top, to the bottom (`gg` `G` in the input line).

## Tab pages

In the default build, the Ghostty split and the grid's cells stay as they are in every tab page. Only in a build with `cargo build --release --features tabzoom` they work as follows.

The Ghostty split and the grid's cells belong to the tab page they were opened in. In any other tab page (`:tabnew`, `gt`, `gT`, ...) kiri's terminal is zoomed to the whole Ghostty window and the splits are hidden (Ghostty's `toggle_split_zoom`); back in theirs, they are shown again as they were. The programs in them go on running while hidden. So a new tab page has the whole screen for editing, and `gt` / `gT` go between it and the place where you talk to the agents. This happens when a key or an Ex command is done, not for going there and back inside `:normal`.

- While they are hidden, `<C-w>h` `<C-w>j` `<C-w>k` `<C-w>l` at the edge of the windows do not go to the cells
- `:Ghostty`, `:Agent`, `:Claude` or `<Plug>(kiri-grid-agents)` in another tab page make the splits that tab page's, shown
- When the tab page that owns them closes, the tab page you are in owns them (when the input line's window is gone, the split closes as ever)
- Before they close (the input line's window closed, `:GhosttyGridClose`, quitting kiri), they are shown again
- If you zoom or unzoom with Ghostty's own key, it is the other way from what kiri thinks: after each toggle kiri looks at the size its terminal gets, and when it went the other way, toggles once more

## The grid of cells

One key lays a Ghostty window out in cells (`'ghosttygrid'`): AI agents (`'gridagents'`, Claude Code if not set) or shells across the top, each with its own input line under it, kiri's editing area, the status cell and the lookout's cell. The input lines are small kiris of their own; the focus only goes to kiris, never to a program. kiri listens first if it does not yet (`:Listen`): the cells' kiris talk to it. In the kirirc:

```vim
nmap <leader>fc <Plug>(kiri-grid-agents)
nmap <leader>ft <Plug>(kiri-grid-shell)
```

### `'ghosttygrid'`

String, global, `cccc/kksl`. kiri only. The cells, row by row, the rows split by `/`: `c` an agent (`'gridagents'`, or a shell), numbered 1, 2, ... in reading order; `k` this kiri's terminal (required); `s` the status cell (`kiri --status`); `l` the lookout (a read-only Claude Code, `kiri:kiri-lookout`; `g`, its letter before it was renamed from the ghost, still works). `k`, `s` and `l` may span several letters that make one rectangle; `s` and `l` at most once. Ghostty makes cells by halving a split, so every cut must halve a part of the grid through no cell: `cccc/kksl` and `cc/kk` can be made, `ccc/kkk` cannot, and is refused when set. The default: four agents above; below, kiri on the left half, then the status cell and the lookout's.

### `'gridagents'`

String, global, `claude`. kiri only. The commands of the agents' cells (`c`), split by `,`: the first in cell 1, the second in cell 2, and so on, the last again in the cells after it. Each is a line for the shell, arguments too (no `,`). `set gridagents=claude,agy` puts Claude Code in cell 1 and Antigravity in the others. The lookout's cell is Claude Code's in any case. An empty command is refused when set. The first is also `:Agent`'s without a command.

### `'gridresume'`

Boolean, global, on. kiri only. When the grid is made again, its agents go on with the conversations they had. Quitting kiri closes the cells; the next `<Plug>(kiri-grid-agents)` starts each cell's Claude Code in the same conversation as before (`claude --resume {session}`; the lookout's cell too). Which cell had which conversation is what Claude Code's hooks (the kiri plugin's) told kiri, written in `.kiri/grid.json` of kiri's working directory. Off: the agents start anew (the record is written again with their new conversations).

- Only Claude Code goes on. Other agents (`agy`, ...) start anew
- `/exit` in a cell, or closing it (`:q` in its input line), takes its conversation out of the record (`/clear` puts the new one in its place)
- A cell's shell knows its cell (`KIRI_CELL`). When Claude Code no longer has the conversation before, and the cell is back at its shell, a `claude` started there by hand goes in the record, and the next grid goes on with it. In the lookout's cell (`L`), only a conversation started as a lookout (`KIRI_ROLE=lookout claude --agent kiri:kiri-lookout`) goes in the record
- `:GhosttyGridClose` removes the whole record, the conversations kept back by `:Agent {cell}` too: the next grid starts anew. Quitting kiri keeps it
- The conversations kept back (`:Agent {cell}`) are in the same file, under `back`: the newest 20. One gone on with from `:Agents` leaves it
- A grid of shells (`<Plug>(kiri-grid-shell)`) neither reads nor writes the record
- The panels of the hub's desk have conversations of their own, even with the cells' numbers, which the hub records in `.kiri/desk.json`. The desk of a kiri the hub started (a project opened in the shared hub) begins with the grid's agents' and lookout's panels, and they go on with those conversations (this option is not looked at). A desk opened with `:Hub` from a kiri started in a terminal begins with an editor and the status only, so there is nothing to go on with. A panel added on the page starts anew on either

### `<Plug>(kiri-grid-agents)` `<Plug>(kiri-grid-shell)` `<Plug>(kiri-grid-claude)`

Makes every cell at once in kiri's Ghostty window, kiri's terminal where `k` is; the focus stays in kiri. Each agent's cell and the lookout's are a split for the program and, under it, a small split (about 5 rows) for its input line. An agent starts as `KIRI_CELL={n} KIRI_AGENT={kind} {command}` (`KIRI_CELL=1 KIRI_AGENT=claude CLAUDE_CODE_DISABLE_ALTERNATE_SCREEN=1 claude`; Claude Code draws as with `:Agent`), so that its hooks and its kiri tools tell kiri which cell it is in. `<Plug>(kiri-grid-claude)` is the old name of `<Plug>(kiri-grid-agents)`, and does the same. In the lookout's cell, Claude Code starts as the kiri plugin's lookout (`KIRI_CELL=L KIRI_ROLE=lookout CLAUDE_CODE_DISABLE_ALTERNATE_SCREEN=1 claude --agent kiri:kiri-lookout`; kiri refuses its writes), which works in any project that has the plugin. The lookout does nothing until asked: tell it what to look at in its input line. What it finds shows in the status cell. `<Plug>(kiri-grid-shell)` leaves shells in the agents' and the lookout's cells. When the grid is open, goes to the input line you were in last. No default keys.

### `:GhosttyGridClose`

Closes every cell of the grid (kiri's terminal stays), and removes the record of the agents' conversations (`'gridresume'`): the next grid starts anew. Quitting kiri closes the cells too, but keeps the record, and the next grid goes on with the conversations. A cell closed by itself (`:q` in its input line closes its program too) leaves its place empty; it is not made again.

### Moving between cells

`<C-w>h` `<C-w>j` `<C-w>k` `<C-w>l` (and what you map to them) at the edge of kiri's windows go on to the next cell: from the editing area up to the input line above the cursor, from an input line down to the editing area or the next input line, one cell at a time. The programs' splits are passed over (a cell is reached at its input line), and so is the status cell; when nothing is left that way, nothing happens.

### `--input-for`

`kiri --input-for {id} --socket {path}` is the kiri of a cell's input line: its one window is the input line (the same keys, history and pass-through mode as above, and your kirirc), what it sends goes to Ghostty's split `{id}`, and `<C-w>` at its edge asks the kiri at `{path}` where to go. The commands of tab pages (`:tabnew`, `:tabnext`, every Ex command starting with `tab`, and `gt` `gT`) are done by the kiri at `{path}`, which then takes the focus; splitting the input line (`:split`, `<C-w>v`, ...) is refused. Quitting it closes the cell. The grid starts it; you do not need to.

### `rpc-grid`

The RPC `grid` gives the grid: `{"open": true, "agents": ["claude", …], "cells": [{"cell": "1", "kind": "agent", "split": id, "input": id}, …]}` (`agents` the commands of the agents' cells, `[]` for shells; `kind` is `agent`, `kiri`, `status` or `lookout`; the ids are Ghostty's), or `{"open": false, "cells": []}`. With `move` (`h` `j` `k` `l`), `from` (the id of a cell's split) and `x` `y` (where the cursor is, as parts of the terminal's width and height), it gives Ghostty's focus to the next cell and answers `{"to": "2"}`, or `{"to": null}` at the edge. With `ex` (an Ex command) and `from`, it runs the command in this kiri, gives Ghostty's focus to this kiri's terminal, makes that cell's input line the one `<Plug>(kiri-grid-agents)` goes back to, and answers `{}` (an error if the command fails).

## The status cell

### `--status`

`kiri --status` is not an editor: it shows, as text, what goes on in a kiri started with `--listen`, and redraws when it changes. The grid of Ghostty splits starts it in its status cell (`s`); you can run it in any terminal too. It reads no kirirc, has no buffer, and only reads: it joins the session as a `viewer`, which the agents' count leaves out. `q` or `Ctrl-C` ends it; it also ends when the session does.

It shows:

- each agent (by its cell in the grid, then the others): its name, its state from Claude Code's hooks (working, waiting for a permission, waiting for your reply), the last file it worked on and how long it has been quiet. The ones waiting for you are in the error colour, and the first line counts them (`!2`)
- the deep fog: `[fog]`, or `[fog 3]` once sessions have joined it, and the files changed in it with the lines added and removed
- each lookout's problems now, with where they are

What does not fit the cell ends in `… N more`.

### `--socket`

`kiri --status --socket {path}` reads the session listening on `{path}`. Without it, the session in `KIRI_SOCKET` (a kiri gives it to its Ghostty splits); else the session working in this directory or the closest one above it is used (the newest of those), as Claude Code's kiri plugin finds it.

