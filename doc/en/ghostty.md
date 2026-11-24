# Ghostty splits

Programs you talk to (a shell, a REPL, `ssh`, `top`, Claude Code) run in a Ghostty split above kiri. The split only shows them: the focus stays in kiri, you write in kiri's input line and kiri sends it with Ghostty's AppleScript. Scroll the split with the mouse. Only in Ghostty (`TERM_PROGRAM`); elsewhere these commands just say so. The first time, macOS asks whether kiri's terminal may control Ghostty (System Settings > Privacy & Security > Automation).

To put them on keys, in the kirirc:

```vim
nmap <leader>t <Plug>(kiri-ghostty-open)
nmap <leader>r <Plug>(kiri-ghostty-run)
xmap <leader>r <Plug>(kiri-ghostty-run)
```

## `:Ghostty` `<Plug>(kiri-ghostty-open)`

Opens a Ghostty split above kiri's terminal (your shell runs in it) and kiri's input line across the top of kiri. When they are open, goes to the input line. Closing the input line's window (`:q`, `<C-w>c`, `:only`, ...) closes the split too, without asking even if a program runs in it; so does quitting kiri. A split opened by `:GhosttyRun` alone (no input line) stays until kiri quits.

## `:Claude`

Opens a new split, starts `claude` in its shell, and goes to the input line. Claude Code's kiri plugin finds this session when kiri was started with `--listen` ([ai.md](ai.md)).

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
