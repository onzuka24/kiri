# Claude Code's IDE integration

kiri as the IDE of Claude Code (the CLI). Claude Code, run in another terminal, connects to kiri: it gets the lines and files you pick in kiri, knows which files kiri has open, and shows its proposed changes in kiri's diff mode. A proposal goes into the file only when you accept it.

This is the Cargo feature `claude`, not in the default build: build with it, as in `cargo install --path . --locked --features claude`. Even then nothing runs until you type `:ClaudeCode` (no thread, no socket before). In a build without it, the commands of this page fail with `… is not in this build of kiri (feature claude)`, and `<Plug>(kiri-claude-send)` fails as a name kiri does not know.

Two things look alike. Claude Code's kiri plugin (the MCP bridge, [ai.md](ai.md)) works the other way round: Claude uses kiri as a tool and reads and writes the buffers you edit, through the socket of `--listen`. `:Claude` ([ghostty.md](ghostty.md)) only starts Claude Code in a Ghostty split; when the server runs, that Claude Code is connected through this integration from the start. All three can be used at once.

To put it on keys, in the kirirc (there is no default key):

```vim
nmap <leader>e <Plug>(kiri-claude-send)
xmap <leader>e <Plug>(kiri-claude-send)
```

## Connecting

### `:ClaudeCode`

Starts the server: it listens for a WebSocket on a free port of `127.0.0.1` and writes the lock file by which Claude Code finds it, `~/.claude/ide/{port}.lock` (`$CLAUDE_CONFIG_DIR/ide/{port}.lock` when `CLAUDE_CONFIG_DIR` is set). When the server runs, stops it and removes the lock file (proposals not yet answered count as rejected). Quitting kiri stops it too.

`:ClaudeCode on` only starts it and `:ClaudeCode off` only stops it (the same whether it runs or not). The row `claudecode` of `:Toggles` switches it too. While the server is stopped, `:Claude` only starts Claude Code in a Ghostty split, not connected through this integration.

Start Claude Code in another terminal and pick kiri with `/ide`. Started with the port in `CLAUDE_CODE_SSE_PORT` and with `ENABLE_IDE_INTEGRATION=true`, it connects by itself. With the ghostty feature, `:Claude` passes both to the split while the server runs. Telling Claude about code before Claude Code is connected fails and says what to do next (`:ClaudeCode` or `/ide`).

## Telling Claude about code

What Claude gets is not the text but a reference to a file and its lines (like `@src/editor.rs#L512-540`), put in Claude Code's prompt. Claude reads the file when it needs to, so editing after sending does not make them disagree; but it reads the file on disk, and does not see changes you have not written. Nothing is sent from a buffer with no file (kiri says so), and nothing for blank lines only.

### `:ClaudeCodeAdd`

`:ClaudeCodeAdd {file} [{start} [{end}]]` tells Claude about a file (`%` is the current one) or lines of it (from 1; without `{end}`, one line). A directory works too.

### `:ClaudeCodeSend`

`:[range]ClaudeCodeSend` tells Claude about lines of the current file (without a range, the cursor line). Typing `:` in Visual mode gives `:'<,'>ClaudeCodeSend`, the selected lines.

### `<Plug>(kiri-claude-send)`

In Normal mode tells Claude about the cursor line, in Visual mode about the selected lines, as `:ClaudeCodeSend` does.

## What Claude can ask kiri for

- To open a file (`openFile`): in the current window, with the text Claude points at selected in Visual mode; or in the background, without showing it
- The current selection (the cursor's place outside Visual mode), the last selection, the list of open files and whether each has changes not written, and kiri's working directory
- The quickfix list (the results of `:make` or `'lint'`) and the language servers' diagnostics ([lsp.md](lsp.md); only in a build with the feature `lsp` too), as the problems of each file
- To write an open file
- To propose a change (`openDiff`): see "Looking at a proposal" below

kiri tells Claude whenever the selection or the cursor moves (`selection_changed`), so that Claude knows where you look without asking.

## Looking at a proposal

When Claude proposes a change, kiri opens a new tab page with the file and the proposal side by side in diff mode (`]c` and `[c` go through the changes). You may edit the proposal; accepting it gives Claude the edited text. For a new file, the left side is an empty buffer (`[new] {path}`). In a build without the diff feature, the two are only side by side, not in diff mode. When Claude proposes again under the same name, or closes its proposal itself, the earlier proposal counts as rejected.

### `:ClaudeCodeDiffAccept` `:ClaudeCodeDiffDeny`

`:ClaudeCodeDiffAccept` accepts the proposal of the current tab page (with your edits, if any), and Claude writes the file. `:ClaudeCodeDiffDeny` rejects it. Both close the tab page. Closing the tab page with neither rejects it. In a tab page with no proposal they fail.

After you accept, when the file's buffer has no changes of its own, kiri reads the file again once Claude has written it (it waits up to 10 seconds; it is one undo step, so `u` takes it back). When you answer in Claude Code instead, Claude Code closes the tab page, and after a yes kiri reads the file again the same way.

## Safety

- The server binds to `127.0.0.1` only: other machines cannot connect
- The lock file holds kiri's pid, its working directory and a token made anew whenever the server starts; a connection must bring that token or is refused
- The lock file is readable by you only (mode `0600`) and is removed when the server stops
