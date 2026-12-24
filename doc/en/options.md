# Options

The values `:set` changes (how to write it: `:set` in [ex.md](ex.md)). A heading gives the long and the short name. The first line of an entry says the kind (on/off, number, string), where the value lives (global, per buffer, per window) and the default.

- **Global**: one value for all buffers and windows. Options Vim and Neovim keep per window (`number`, `wrap`, ...) are global in kiri for now
- **Per buffer**: each buffer has its own value. `:set` changes this buffer's and the global one (what new buffers start with), `:setlocal` only this buffer's, `:setglobal` only the global one
- **Per window**: the same, kept by the window. A window split from one showing the same buffer copies its values; a window on another buffer starts with the global ones
- **kiri's own** options: in a kirirc shared with Neovim, write `silent! set …` (Neovim then gives no error)

## Display

### `'number'` `'nu'`

On/off, global, on (off in Neovim). Shows line numbers on the left.

### `'relativenumber'` `'rnu'`

On/off, global, off. Numbers the lines by their distance from the cursor line. The cursor line keeps its real number (Neovim shows 0 there with `nonumber`).

### `'wrap'`

On/off, global, on. Long lines wrap at the window's width; off, the window scrolls sideways.

### `'scrolloff'` `'so'`

Number, global, 3 (0 in Neovim). At least this many lines stay in view above and below the cursor.

### `'cursorline'` `'cul'`

On/off, global, off. Colours the cursor line (`CursorLine`).

### `'list'`

On/off, global, off. Shows tabs, trailing blanks, line ends and so on with the characters of 'listchars'.

### `'listchars'` `'lcs'`

String, global, `tab:> ,trail:-,nbsp:+` (as Neovim). What 'list' draws. kiri draws `eol` `tab` `space` `lead` `trail` `nbsp`, and only accepts `extends` `precedes` `conceal` `multispace` `leadmultispace`.

### `'syntax'` `'syn'`

On/off, global, on. Syntax colours. In Vim and Neovim it is a string naming the syntax; in kiri it is only on or off, and the language comes from 'filetype'.

### `'hlsearch'` `'hls'`

On/off, global, on. Highlights every match of the last search; `:noh` hides them until the next search.

### `'termguicolors'` `'tgc'`

On/off, global. On, the highlight groups' `gui` colours are drawn in 24-bit colour; off, their `cterm` colours (256 colours). The default comes from the environment: on when `COLORTERM` is `truecolor` or `24bit`, off in Terminal.app. The terminal is not asked.

### `'signcolumn'` `'scl'`

String, global, `auto`. The two cells left of the line numbers show the signs of quickfix entries (`E>` `W>` `I>`): `auto` for buffers that have signs, `yes` always, `no` never. Neovim's `number`, `auto:N` and the like are not there.

### `'ideographicspace'` `'ids'`

On/off, global, on. kiri only. Shows full-width spaces (U+3000) with a coloured background (`KiriIdeographicSpace`).

### `'showmarks'`

On/off, global, off. kiri only. Shows the names of the marks (`a`-`z`, `A`-`Z`) in the two cells left of the line numbers, where the signs go; a sign wins on the same line.

### `'showagents'`

On/off, global, on. kiri only. Shows on the status line how many agents are connected to `--listen` (`霧 3`), and beside it, in yellow, how many Claude Code sessions wait for you to allow a tool or to give the next prompt (`!2`, from the plugin's hooks). [ai.md](ai.md)

## Search

### `'ignorecase'` `'ic'`

On/off, global, on (off in Neovim). Searches ignore case.

### `'smartcase'` `'scs'`

On/off, global, on (off in Neovim). With 'ignorecase', a pattern with a capital letter does not ignore case.

### `'incsearch'` `'is'`

On/off, global, on. Shows the match while a `/` or `?` pattern is typed.

### `'wrapscan'` `'ws'`

On/off, global, on. Searches go on from the other end of the file.

## Indent and formatting

### `'tabstop'` `'ts'`

Number, per buffer, 8. How wide a tab looks.

### `'shiftwidth'` `'sw'`

Number, per buffer, 4 (8 in Neovim). The width of one level for `>>` and automatic indent.

### `'softtabstop'` `'sts'`

Number, per buffer, 0. When not 0, `<Tab>` and `<BS>` in Insert mode work in units of this width.

### `'expandtab'` `'et'`

On/off, per buffer, on (off in Neovim). `<Tab>` in Insert mode and indenting put blanks instead of tabs.

### `'smarttab'` `'sta'`

On/off, global, on. In the indent at the start of a line, `<Tab>` and `<BS>` work by 'shiftwidth'.

### `'autoindent'` `'ai'`

On/off, per buffer, on. A new line starts with the indent of the line before.

### `'smartindent'` `'si'`

On/off, per buffer, on (off in Neovim). The line after `{` gets one more level; typing `}` takes one away.

### `'textwidth'` `'tw'`

Number, per buffer, 0. The width `gq` and `gw` fill lines to; 0 means the window's width minus one, at most 79.

### `'commentstring'` `'cms'`

String, per buffer. How `gc` writes a comment, `%s` for the line (`// %s`; with `:set`, `cms=//\ %s`). The default comes from the file type, as in Neovim.

## Files

### `'filetype'` `'ft'`

String, per buffer. Set from the file's name when it is opened (names as in Neovim: `rust`, `typescript`, ...). Changing it changes the syntax colours and 'commentstring', and runs the `FileType` autocommands.

### Line ends `'fileformat'` `'ff'`

String, per buffer: `unix` (LF) or `dos` (CRLF). A file is written with the line ends it was read with; changing this marks the buffer changed.

### `'autoread'` `'ar'`

On/off, global, on. A file changed outside is read again when the buffer has no changes (undo brings the old text back). Unlike Neovim, one global value. Gaslight in [fog.md](fog.md).

### `'undofile'` `'udf'`

On/off, global, off. Each write saves the undo history in 'undodir', read when the file is opened again. The format is kiri's own; Neovim's undo files are never written over (`E828`).

### `'undodir'` `'udir'`

String, global, `~/.local/state/kiri/undo`. The directory for undo files. Unlike Neovim, one directory, not a list. Do not share it with Neovim.

### `'clipboard'` `'cb'`

String, global, empty. With `unnamed` or `unnamedplus`, yank, delete and put without a register use the system clipboard (the two are the same in kiri).

## Movement

### `'startofline'` `'sol'`

On/off, global, off. On, `G` `gg` `dd` `>>` and the like put the cursor on the first non-blank of the line; off, they keep the column.

### `'splitbelow'` `'sb'`

On/off, global, off. `:sp` and `:new` put the new window below.

### `'splitright'` `'spr'`

On/off, global, off. `:vs` and `:vnew` put the new window on the right.

### `'timeout'` `'to'`

On/off, global, on. After part of a mapping, wait 'timeoutlen' for the rest; off, wait until it is typed.

### `'timeoutlen'` `'tm'`

Number, global, 1000. How many milliseconds to wait for the rest of a mapping.

### `'scrollbind'` `'scb'`

On/off, per window, off. Scrolls together with the other 'scrollbind' windows of the tab page.

### `'cursorbind'` `'crb'`

On/off, per window, off. Moves the cursor to the same line in the other 'cursorbind' windows of the tab page.

### `'winfixheight'` `'wfh'`

On/off, per window, off. The window keeps its height when the windows are made equal: after a split, after a window is closed, and with `CTRL-W =`. The input line of `:Ghostty` and the quickfix window have it. Closing a window evens out the windows only in the direction it was in (closing one beside the others leaves the heights as they are).

### `'winfixwidth'` `'wfw'`

On/off, per window, off. As 'winfixheight', for the width.

### `'diff'`

On/off, per window, off. Diff mode; `:diffthis` sets it. [builtins.md](builtins.md)

### `'belloff'` `'bo'`

String, global, `all`. Only accepted: kiri never rings the bell.

### `'mouse'`

String, global, empty (`nvi` in Neovim). Only accepted: kiri does not use the mouse.

## Help

### `'helplang'` `'hlg'`

String, global. The languages `:help` looks in, in order: `ja` and `en` with a comma between. The default is `ja,en` when the first of `LC_ALL`, `LC_MESSAGES` and `LANG` that has a value starts with `ja`, else `en,ja`. A language left out is looked in last.

## Folds

All per window.

### `'foldmethod'` `'fdm'`

String, `manual`. How folds are made: `manual` (with `zf`), `indent` (from the indent), `marker` (from `{{{` `}}}` markers). `expr`, `syntax` and `diff` are accepted but make no folds yet.

### `'foldenable'` `'fen'`

On/off, on. Off, every fold is shown open (`zi` toggles it).

### `'foldlevel'` `'fdl'`

Number, 0. Folds deeper than this are closed. `zr` `zm` `zR` `zM` change it.

### `'foldignore'` `'fdi'`

String, `#`. With `indent`, lines starting with this character take the level of the lines around them.

### `'foldminlines'` `'fml'`

Number, 1. A fold of this many lines or fewer does not close into one line.

### `'foldnestmax'` `'fdn'`

Number, 20. The deepest `indent` folds go.

### `'foldmarker'` `'fmr'`

String, `{{{,}}}`. The start and end markers of `marker`.

### `'foldcolumn'` `'fdc'`

String, `0`. How many cells of fold column to show on the left: `0` to `9`, `auto`, or `auto:N` (as many as the deepest fold needs, at most N).

## Quickfix and lint

### `'makeprg'` `'mp'`

String, global and per buffer, `make`. The command `:make` runs; `%` is this file, `$*` the arguments of `:make`. `:setlocal` gives a buffer its own value; `:set` changes the global one and clears the buffer's (as in Neovim).

### `'errorformat'` `'efm'`

String, global and per buffer, the same default as Neovim. How to read the file, line, column and text from the output of `:make` (`%f` `%l` `%c` `%m`, ...). Kept like 'makeprg'.

### `'lint'`

On/off, global, off. kiri only. After a file is written, runs its 'makeprg' in the background and replaces the quickfix list. [builtins.md](builtins.md)

## kiri's features

### `'deepfog'`

On/off, global, off. kiri only. Deep fog: the agents' edits are not minded on the way, and looked at as one diff when it clears. [fog.md](fog.md)

### `'humor'`

On/off, global, on. kiri only. Playful words in the messages of the fog features; off, plain ones. Messages worded as in Vim do not change. [fog.md](fog.md)

### `'fogfocus'`

Text, global, `5`. kiri only. What `:Fog` without an argument keeps clear, and how near the cursor `:FogOfWar` counts a line as seen: a number N, the cursor's line and N lines above and below it; `paragraph`, the paragraph around the cursor; `indent`, the block of the cursor's indentation. A number below 1 or any other word is `E474`. [fog.md](fog.md)

### `'fogstyle'`

Text, global, `auto`. kiri only. How the fogs are drawn: `image` (a translucent picture of fog over the text, Kitty's graphics protocol), `cells` (the text in the fog's colour, and the fog's background here and there), `flat` (the text in the fog's colour only), `auto` (`image` where the terminal shows pictures, else `cells`). Any other word is `E474`. [fog.md](fog.md)

### `'fogdrift'`

Boolean, global, on. kiri only. With `'fogstyle'` `image`, the fog drifts slowly. [fog.md](fog.md)

### `'gaslight'`

On/off, global, on. kiri only. Looks for files changed outside when a buffer is shown and when the terminal gets the focus back. `:checktime` works either way. [fog.md](fog.md)

### `'brainfog'`

On/off, global, on. kiri only. Opening a file goes back to where the cursor was when it was last closed. [fog.md](fog.md)

### `'claudelog'`

On/off, global, off. kiri only. The kiri plugin's hooks write each Claude Code conversation as Markdown into `.kiri/claude/` under kiri's working directory: when an answer is done, when a tool waits to be allowed, and when the session ends. A session in a cell of the Ghostty grid goes to `<when the grid was laid>/cell-<cell>.md`, any other to `<date>/session-<id>.md`; Claude started again in the same cell goes on in the same file. The person's words and Claude's are written as they are, a tool call as its name and input on one line, tool results not at all. A log open in kiri with no changes is read again, and a cursor on its last line stays on the last line. Whether it goes into git is yours to decide (kiri does not touch `.gitignore`). Antigravity's conversations (`agy` with the kiri plugin) are written the same way, under `# Antigravity` and `## Antigravity`, when an answer is done. Codex CLI's are not: its record is not a stable interface, its documentation says. [ai.md](ai.md)

### `'explorerdotfiles'`

On/off, global, off. kiri only. Directory listings and the tree list the names that start with `.` too. `gh` in a listing flips it. Changing it reads the open listings again. [builtins.md](builtins.md)

### `'imeauto'`

On/off, global, off. kiri only. Switches the input source to the alphanumeric one ('imeabc') when Insert mode or the command line is left, when Insert mode is entered, and at a few other times. [builtins.md](builtins.md)

### `'imeabc'`

String, global, `com.apple.keylayout.ABC`. kiri only. The alphanumeric input source 'imeauto' picks (`com.apple.keylayout.US` for "U.S."). [builtins.md](builtins.md)

### `'imecmd'`

String, global, empty. kiri only. A shell command run to switch the input source instead of the macOS API (`%s` is the source to switch to). [builtins.md](builtins.md)

### `'openprg'`

String, global, `open` on macOS, `xdg-open` elsewhere. kiri only. The command that opens images and diagrams in another application, the path added after it (`qlmanage -p`, `code`). [builtins.md](builtins.md)

### `'diagramprg'`

String, global, `mmdc -i %i -o %o`. kiri only. The command `:Diagram` draws a Mermaid diagram with (`%i` the source, `%o` the image). [builtins.md](builtins.md)

### `'diagramtext'`

String, global, empty. kiri only. A command that draws a Mermaid diagram as text (`mermaid-ascii`), for the Markdown preview. [builtins.md](builtins.md)

### `'hubprg'`

String, global, `kiri-hub`. kiri only. The program `:Hub` runs to start the hub and open its window (given `--background`). [ex.md](ex.md)

### `'drawprg'`

String, global, `kiri-draw`. kiri only. The program to draw by hand that `:Draw` runs: its words, split at spaces, then the sketch directory (`.kiri/sketch/` of the working directory) as the last argument. The program saves its pictures there. [ex.md](ex.md)

### `'imageprotocol'`

String, global, `auto`. kiri only. Whether to draw pictures in the terminal: `kitty` (the Kitty graphics protocol), `none`, or `auto` (only when the environment says Ghostty or Kitty). [ghostty.md](ghostty.md)
