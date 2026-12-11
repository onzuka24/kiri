# Built-in features

What Neovim leaves to plugins is built into kiri: no plugin to install, and
nothing runs until you use it. A build can leave each feature out (Cargo
features); its commands then say so. Their keys are `<Plug>` names with
default mappings: move them with `:nmap`, remove them with `:nunmap`.

## Comments

### `o_gc` `<Plug>(kiri-comment-object)`

After an operator, `gc` is the block of comment lines around the cursor:
`dgc` deletes it. The comment marks come from `'commentstring'`. (`gc`,
`gcc` and `v_gc` are in [keys.md](keys.md).)

## Git

### `:Git` `:G`

`:Git {args}` runs git with those arguments in the file's directory and
shows what it prints. git gets no terminal: `:Git commit` needs `-m`.
`:Git blame` shows the commit, author and date of each line in a narrow
window on the left, scrolling with the buffer (the buffer as it is, saved or
not); `<CR>` on a line shows its commit.

### `:Gread`

Puts the file as it is in the index into the buffer (one undo step).

### `:Gwrite`

Writes the buffer and adds the file to the index.

### `:Gdiffsplit` `:Gvdiffsplit`

The buffer against the file in the index (or `:Gdiffsplit {rev}`), in diff
mode, split above or beside.

## Listings of directories

### `:Ex[plore]` `:Lex[plore]` `<Plug>(kiri-explore-here)` `'explorerdotfiles'`

`:Explore` (or `:e {directory}`, `kiri {directory}`) lists a directory in the
window, directories first. `:Lexplore` keeps a tree in a narrow window on the
left; files opened from it go to the window you came from.
`<Plug>(kiri-explore-here)` opens it on the file being edited (no default
key).

In a listing: `<CR>` or `o` opens (`O` in a split), `-` goes up, `R` reads
the directory again, `a` makes a file (`A` a directory), `r` renames, `d`
deletes (after asking). `c` marks an entry, `x` clears the marks, `J` / `K`
spread the marks down / up, `y` takes the marked entries (or the one under
the cursor) and `p` copies them here. In a tree, `<BS>` closes the folder the
entry under the cursor is in and goes back to it. `gx` opens the entry under
the cursor in another app (`'openprg'`), and `gX` shows it selected in
Finder (for a video and other files kiri does not open). The file system is
read only when a listing is made.

Names that start with `.` (dot files) are not listed by default. `gh` in a
listing shows or hides them (in every open listing). Its value is
`'explorerdotfiles'` (on/off, off by default, kiri only), which `gh` flips; to
always see them, put `silent! set explorerdotfiles` in your kirirc.

## Finding files and buffers

### `:Files` `:Buffers` `<Plug>(kiri-find-files)` `<Plug>(kiri-find-buffers)`

A list in a popup to narrow down by typing: the files under the working
directory, or the buffers. Letters narrow it (in order, not next to each
other), `<C-n>` and `<C-p>` choose, `<CR>` opens, `<Esc>` closes. No default
keys: map them in the kirirc (`nmap <Space>f <Plug>(kiri-find-files)`).

## Switches

### `:Toggles` `<Plug>(kiri-toggles)`

What can be turned on and off, in a popup with a check mark on the ones that
are on: the fog (`:Fog`, `:FogOfWar`, `'deepfog'`), the Markdown preview of
the window, the server of Claude Code's IDE integration (`:ClaudeCode`; only
in a build with the feature `claude`), the language servers (`'lsp'`; only in
a build with the feature `lsp`; turning it off stops the running servers),
and boolean options (`'number'`,
`'list'`, `'wrap'`,
`'hlsearch'`, `'lint'`, `'humor'`, ...). Typing narrows the list as in
`:Files`; `<CR>` turns the chosen one over as typing its command does, and the
list stays open; `<Esc>` closes it. No default key: map it in the kirirc
(`nmap <Space>o <Plug>(kiri-toggles)`). Programs read and turn the same
switches through the RPC (`rpc-toggles`).

What is waiting for you comes first in the list, on lines marked `!` (only
while there is any): the buffers with changes not written (`unsaved`), and
the files kiri found changed outside and has not read again (`outside`, as
`'gaslight'` looks: when the terminal gets the focus back, when a buffer is
shown, on `:checktime`). `<CR>` on one opens `:BrainFog` and closes the list
(in a build without `brainfog`, `:ls` for `unsaved` and `:Gaslight` of the
current buffer for `outside`).

## Quickfix and lint

### `'lint'`

kiri's own: after each write, runs `'makeprg'` in the background and puts
what it finds in the quickfix list and in the sign column (`'signcolumn'`).
The message of the cursor's line is shown. Off by default; only with a
screen. The quickfix commands (`:make`, `:cnext`, `:copen`, ...) are in
[ex.md](ex.md).

## Markdown preview

### `:Preview` `<Plug>(kiri-preview)`

Opens, on the right, the current Markdown buffer drawn: headings, lists,
tables, code, links, images and diagrams. It follows the buffer as you type
and scroll. `:Preview` again (in either window) closes it. No default key.
In an HTML page, an image or a PDF, `:Preview` opens the file with
`'openprg'` instead (by default `open`: the browser, the viewer), as
written on the disk, as the hub's editor opens them in a new tab.

## Diagrams

### `:Diagram`

Draws the Mermaid diagram of the buffer (a `.mmd` file, or the ```` ```mermaid ````
block at the cursor in Markdown) with `'diagramprg'` (by default
`mmdc`), and opens the picture: in a window of kiri on the right where the
terminal shows pictures (Ghostty, `'imageprotocol'`), else with `'openprg'`.
Writing the file draws it again. The preview shows a block drawn before as
its picture, and writing a Markdown file that has a preview draws its blocks
not drawn yet. Else, with `'diagramtext'`, the preview draws diagrams as text.

## Images

### `gx` `v_gx` `<Plug>(kiri-open-external)`

Opens the path or URL under the cursor (or selected; a Markdown link's
target) with `'openprg'`. A relative path is looked for beside the file
first. In a directory listing it opens the entry under the cursor, in an
image buffer the image.

### `gX` `v_gX` `<Plug>(kiri-reveal)`

Finds the file as `gx` does, and shows it selected in Finder (`open -R`).
Only on macOS for now: elsewhere it says so and fails. Not for a URL. A key
of kiri's own.

### `'imageprotocol'` `'openprg'`

An image file opens as a buffer that says what it is (format, size); in a
terminal that can show pictures (Ghostty, Kitty: `'imageprotocol'` `auto`
or `kitty`), the picture is drawn under it, and in the preview. `<CR>` or
`gx` opens it with `'openprg'` (`open` on macOS). The buffer cannot be
changed, and `:w` leaves the file alone. A PDF opens the same way (its
bytes are not text to edit), and so does `:Preview` open it.

## The input source

### `'imeauto'` `'imeabc'` `'imecmd'`

On macOS, going back to Normal mode from Insert mode or the command line
switches the input source to `'imeabc'` (ABC), so that the keys you type are
commands, not Japanese. Entering Insert mode switches to ABC too, so Insert
mode always starts alphanumeric (switch to Japanese once in it). `'imecmd'` is a command to switch with instead (`%s` is
the source). Off by default.
