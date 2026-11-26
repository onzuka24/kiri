# Language servers (LSP)

kiri talks to language servers (rust-analyzer and others): their problems (the diagnostics) show in the sign column, and keys go to a definition or list the references. A server sees the buffers as they are now, changes not written included.

The Cargo feature `lsp` brings it, and the default build leaves it out: build with `cargo install --path . --locked --features lsp`. Even then nothing runs while `'lsp'` is off (the default): no thread, no child process. In a build without it, `:lsp` fails with `E319`, the keys of this page are not there, and `'lsp'` and `'lspservers'` are taken and do nothing (so that one kirirc fits every build).

With this in the kirirc, opening a Rust file starts rust-analyzer:

```vim
silent! set lsp
```

Not yet: completion as you type, formatting, signature help, code lenses.

## For agents

AI agents can ask the same servers: the MCP tools `kiri_diagnostics` (the diagnostics now, waiting for the servers to be done with the latest text) and `kiri_lsp` (the definition, the type's definition, the implementations, the references or the hover of a name given by its line), and the RPC's `lsp_diagnostics`, `lsp_request` and `lsp_result` ([ai.md](ai.md)). All answer for the text with its unsaved changes, so an agent learns what its edit broke without waiting for a build. The `getDiagnostics` of Claude Code's IDE integration ([ide.md](ide.md)) gives these diagnostics too, with the quickfix list's. In a shared kiri with `'lsp'` off, agents do not turn it on: they fail until the person does (`:lsp enable`). A kiri an agent started for itself gets it turned on. Renaming a symbol (`grn`) is for the person's keys only: it is not an agent's tool.

## Starting and settings

### `'lsp'`

Use the language servers. kiri only (`silent! set lsp`); off. On, a buffer of a file type that has a server in `'lspservers'` starts that server when it is shown, and the server gets the buffer (without a screen, `--embed` and `--headless`, nothing starts by itself: only the keys below start one). One server runs for each command and project root (the nearest directory up from the file with `.git`, else the file's directory). Off, every server stops. The `lsp` row of `:Toggles` turns it too.

### `'lspservers'`

The server of each file type, `{filetype}:{command}`, separated by `,`. kiri only; `rust:rust-analyzer`. The command runs without a shell, split at blanks. In `:set`, write a blank as `\ ` and a comma of a command as `\\,`.

```vim
silent! set lspservers=rust:rust-analyzer,python:pyright-langserver\ --stdio
```

A server's name is the file name of the command's first word (`rust-analyzer`): the name `:lsp` takes.

### `:lsp`

Alone, `:lsp` shows the servers running, their roots, how many files they have and what they are busy with (how far they have read the project).

`:lsp enable [{name} ...]` turns `'lsp'` on and gives the current buffer to its server at once. With names, a server `:lsp disable` stopped is used again.

`:lsp disable [{name} ...]`: without names, turns `'lsp'` off and stops everything; with names, stops those servers, which do not start again before `:lsp enable`.

`:lsp stop [{name} ...]` stops servers (without names, the current buffer's). Its buffers stay as they are; opening another file starts it again.

`:lsp restart [{name} ...]` stops and starts again. A server that would not start, or stopped by itself, does not start again before this.

The subcommands are Neovim 0.12's `:lsp`'s; the names are the commands' names, not Neovim's configurations'.

## Going places

Each asks the server at the cursor. One answer: the cursor goes there (a jump, so `<C-o>` comes back). Several: they go into the quickfix list and its window opens. With a screen, typing goes on while the server thinks; when the answer comes, the cursor goes if kiri is in Normal mode.

### `<Plug>(kiri-lsp-definition)`

To the definition. Its key is `<C-]>`: in the help, it opens a topic; outside it, with `'lsp'` on, it goes to the definition (as in Neovim with a server). In a build without the help feature, `<C-]>` is a default mapping to `<Plug>(kiri-lsp-definition)`.

### `grt` `<Plug>(kiri-lsp-type-definition)`

To the definition of the type. `grt` is a default mapping (as in Neovim 0.12).

### `gri` `<Plug>(kiri-lsp-implementation)`

To the implementations. `gri` is a default mapping.

### `grr` `<Plug>(kiri-lsp-references)`

The references (the declaration too) into the quickfix list, its window opened, even for one. `grr` is a default mapping.

## Looking and changing

### `K` `<Plug>(kiri-lsp-hover)`

What the server says of the name under the cursor (its type, its documentation), in a popup: the fences of the code blocks left out, long lines wrapped. `<C-n>`, `<C-p>` and the arrows up and down move in it; any other key closes it and does what it does (`j` closes it and goes down). `K` is a default mapping. Neovim maps `K` so in a buffer a server is attached to, and runs `'keywordprg'` in the others; kiri has no `'keywordprg'`, so it is this in every buffer.

### `grn` `<Plug>(kiri-lsp-rename)`

Renames the symbol under the cursor (a variable, a function, a type, ...) everywhere it is used (not a file: files keep their names). The server finds the places, so unlike replacing text, another thing with the same name is left alone. The command line asks `New Name: `, the name as it is to start from (`<Esc>` gives up). The changes the server gives go in as one undo step of each file. Files not open are opened in the background and changed, not written (`:wa` writes them). A change that would create, rename or delete a file is refused. `grn` is a default mapping (as in Neovim 0.12).

### `gra` `v_gra` `<Plug>(kiri-lsp-code-action)`

The code actions (fixes, rewrites) at the cursor, or for the range selected in Visual mode, in a popup. The diagnostics of those lines go to the server too, so their fixes are there. `<CR>` makes the chosen one: also one the server fills in only then (`codeAction/resolve`), and one that runs a command of the server (which then asks kiri for the change). `gra` is a default mapping, in Normal and Visual mode.

### `gO` `<Plug>(kiri-lsp-symbols)`

The symbols of the current file (functions, types, what is in them, the nested ones indented) in a popup, each as `name  kind  line`. Type to narrow it down; `<CR>` goes there (a jump). `gO` is a default mapping. Neovim puts them in the location list; kiri in a popup.

## Diagnostics

The problems a server finds show in the sign column on their lines: `E` (an error), `W` (a warning), `I` (information), `H` (a hint). On a line with a quickfix entry too, the more severe shows. In Normal mode, the cursor on such a line shows the most severe on the message line (when no other message is there). The diagnostics do not follow edits until the server sends them again; rust-analyzer sends the results of `cargo check` when a file is written.

### `]d` `[d` `<Plug>(kiri-lsp-diagnostic-next)` `<Plug>(kiri-lsp-diagnostic-prev)`

To the next (the previous) diagnostic of the current buffer, its message shown; past the end, round to the other end. A count goes that many. A jump. `]d` and `[d` are default mappings (as in Neovim 0.12).

### `]D` `[D` `<Plug>(kiri-lsp-diagnostic-last)` `<Plug>(kiri-lsp-diagnostic-first)`

To the last (the first) diagnostic of the current buffer. `]D` and `[D` are default mappings.

### `<Plug>(kiri-lsp-diagnostics)`

The diagnostics of every file a server told of (files not open too) into the quickfix list, its window opened. No default key.
