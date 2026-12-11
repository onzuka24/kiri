# Keys

The keys kiri takes, by mode. A key works as in Neovim unless its topic says
otherwise. `{count}` is a number typed first (`3j`), `{motion}` any key from
"Moving" or "Searching", `{char}` one typed character, `{a-z}` a letter.
Ex commands are in [ex.md](ex.md), options in [options.md](options.md), and the
keys of kiri's own windows (the listing, the quickfix list, the finder) in
[builtins.md](builtins.md).

Most keys take a count, and every command can start with a register (`"a`).
You can map keys to others with `:map` (see [ex.md](ex.md)). The built-in
features are `<Plug>` names, and their default keys (`gc`, `gx`) are mappings
you can remove with `:nunmap`.

Full-width letters typed in Normal mode (`ｊ`) are not read as `j`, as in
Neovim. Map them if you want them (`nnoremap ｊ j`), or let `'imeauto'` switch
the input source back.

## Moving

### `h` `<Left>` `<BS>` `<C-h>`

One character left, not past the start of the line.

### `l` `<Right>` `<Space>`

One character right, not past the end of the line.

### `j` `<Down>` `<C-n>` `<C-j>`

One line down, in the same column as far as it goes. A closed fold counts as
one line.

### `k` `<Up>` `<C-p>`

One line up.

### `gj` `g<Down>`

One screen row down: with `'wrap'`, a long line is several rows.

### `gk` `g<Up>`

One screen row up.

### `0` `<Home>`

To the first character of the line.

### `^`

To the first character of the line that is not a blank.

### `$` `<End>`

To the end of the line. With a count, to the end of the line `{count} - 1`
below. After `$`, `j` and `k` stay at the end of each line.

### `g0` `g<Home>`

To the first character of the screen row.

### `g$` `g<End>`

To the last character of the screen row.

### `w`

To the start of the next word. A word is letters, digits and `_`, or a run of
other non-blank characters. In Japanese text a word also ends where hiragana,
katakana and kanji meet.

### `W`

To the start of the next WORD: anything up to a blank.

### `b`

Back to the start of the word.

### `B`

Back to the start of the WORD.

### `e`

To the end of the word.

### `E`

To the end of the WORD.

### `ge`

Back to the end of the previous word.

### `gE`

Back to the end of the previous WORD.

### `+` `<CR>`

To the first non-blank of the next line.

### `-`

To the first non-blank of the line above.

### `_`

To the first non-blank of this line, or of the line `{count} - 1` below.
Operators take it by lines (`d2_` deletes two lines).

### `gg`

To the first line, or to line `{count}`. The column stays (`'nostartofline'`).

### `G`

To the last line, or to line `{count}`.

### `H` `M` `L`

To the top, middle or bottom line of the window. `H` and `L` keep
`'scrolloff'` lines away from the edge.

### `f{char}` `F{char}`

To the next (`f`) or previous (`F`) `{char}` on the line.

### `t{char}` `T{char}`

Like `f` and `F`, but stops one character before `{char}`.

### `;` `,`

Repeat the last `f`, `F`, `t` or `T`, in the same direction (`;`) or the other
(`,`).

### `%`

From the next bracket on the line (`(` `)` `[` `]` `{` `}`) to the one that
matches it.

kiri: `{count}%` does not go to a percentage of the file. When there is no
bracket, `%` does nothing but is not a failure (as Neovim with matchit).

### `{` `}`

Back or forward to the next empty line (the paragraph boundary).

## Scrolling

### `<C-e>` `<C-y>`

Scroll the window one line (`{count}` lines) down or up. The cursor stays on
its line while it can.

### `<C-d>` `<C-u>`

Scroll half a window down or up, and move the cursor as far. A count gives the
number of lines for this time only (Neovim keeps it in `'scroll'`).

### `<C-f>` `<PageDown>` `<C-b>` `<PageUp>`

Scroll a window forward or back, keeping two lines.

### `zz` `z.`

Put the cursor line in the middle of the window.

### `zt` `z<CR>`

Put the cursor line at the top of the window (`'scrolloff'` lines from it).

### `zb` `z-`

Put the cursor line at the bottom of the window.

kiri: `z.`, `z<CR>` and `z-` keep the column like `zz`, `zt` and `zb` (Neovim
moves to the first non-blank), and a count before them is not a line number.

## Searching

### `/` `?`

Search forward (`/`) or backward (`?`) for a pattern typed on the command
line. The match shows as you type (`'incsearch'`). Patterns are Vim's magic
syntax; `\v` makes the rest a Rust regular expression. After an operator,
`d/foo<CR>` deletes up to the match. Wrapping around the end is a warning,
not an error, so a macro goes on.

### `n` `N`

Repeat the last search in the same direction (`n`) or the other (`N`).

### `*` `#`

Search forward (`*`) or backward (`#`) for the whole word under the cursor.

### `&`

Repeat the last `:s` on this line with the same flags (`:&&`). A default
mapping.

### `<C-l>`

Clear the search highlight (`:nohlsearch`). A default mapping.

## Inserting

### `i` `a`

Start Insert mode before (`i`) or after (`a`) the cursor. With a count, the
typed text is put in that many times (`3ihi<Esc>`).

### `I` `A`

Insert before the first non-blank (`I`) or at the end of the line (`A`).

### `gI`

Insert in column 0.

### `o` `O`

Open a new line below (`o`) or above (`O`) and insert there, with the indent
of `'autoindent'` and `'smartindent'`.

### `R`

Start Replace mode: typed characters replace those under the cursor. `<BS>`
puts the old characters back.

## Changing

### `x` `<Del>`

Delete the character under the cursor (`dl`). On an empty line it does
nothing and is not a failure.

### `X`

Delete the character before the cursor (`dh`).

### `s`

Delete the character under the cursor and insert (`cl`).

### `S`

Change whole lines (`cc`).

### `D`

Delete to the end of the line (`d$`).

### `C`

Change to the end of the line (`c$`).

### `Y`

Yank to the end of the line. A default mapping to `y$`: after `:nunmap Y`,
`Y` yanks whole lines (`yy`).

### `r{char}`

Replace the character under the cursor (`{count}` characters) with `{char}`.
`r<CR>` breaks the line.

### `~`

Switch the case of the character under the cursor and move right.

### `J`

Join `{count}` lines (at least two), with one space between them. Leading
blanks of the joined lines go; no space is put before `)`. kiri never puts two
spaces after a period (`'nojoinspaces'`, as Neovim).

### `gJ`

Join lines without adding or removing spaces.

### `p` `P`

Put the register after (`p`) or before (`P`) the cursor; lines go below or
above the line, a block goes as a block. A `\r` in the register becomes a line
break.

### `<C-a>` `<C-x>`

Add `{count}` to (or subtract it from) the number at or after the cursor.

kiri: only decimal numbers. Neovim also reads `0x1f` and `0b101`
(`'nrformats'`).

### `.`

Repeat the last change, with a new count if you give one. A change made in
Visual mode repeats on an area of the same size.

## Operators

An operator takes a motion or a text object: `d2w`, `ci(`. Typed twice
(`dd`, `>>`, `gUU` or `gUgU`), it works on `{count}` whole lines.

### `d`

Delete. The text goes into the registers (`"`, `1`-`9` for lines and long
deletes, `-` for small ones).

### `dd`

Delete `{count}` lines.

### `c`

Delete and start Insert mode.

### `cc`

Change `{count}` lines, keeping the indent.

### `y`

Yank (copy) into the register and register `0`.

### `yy`

Yank `{count}` lines.

### `>` `<`

Shift lines right or left by `'shiftwidth'`.

### `>>` `<<`

Shift `{count}` lines.

### `gu` `gU` `g~`

Make lowercase, uppercase, or switch the case. `guu`, `gUU`, `g~~` work on
lines.

### `gq`

Format the lines: fill paragraphs to `'textwidth'` (or the window width − 1,
at most 79), keeping indent, comment leaders and list items. Japanese text
without spaces is not broken. The cursor goes to the last formatted line.

### `gw`

Format like `gq`, but the cursor stays on the same text.

### `gc` `gcc` `<Plug>(kiri-comment)` `<Plug>(kiri-comment-line)`

Comment or uncomment lines with `'commentstring'`: if all lines in the range
are comments, remove the markers, else add them at the smallest indent.
`gcc` does `{count}` lines. Empty lines get no marker and do not count. Same
as Neovim's built-in `gc`; these are default mappings to the `<Plug>` names,
so `:nmap <leader>/ gc` adds a key and `:nunmap gcc` removes one.

## Text objects

After an operator or in Visual mode. `i` is "inner" (without the
surroundings), `a` takes them too.

### `iw` `aw`

A word; `aw` also takes the blanks after it (or before it, at the end).

### `iW` `aW`

A WORD (up to blanks).

### `i"` `a"` `i'` `a'` `` i` `` `` a` ``

A quoted string on the line. `a"` takes the quotes and the blanks after them.

### `i(` `a(` `i)` `a)` `ib` `ab`

A `( )` block. With a count, the block that many levels out.

### `i{` `a{` `i}` `a}` `iB` `aB`

A `{ }` block.

### `i[` `a[` `i]` `a]`

A `[ ]` block.

### `i<` `a<` `i>` `a>`

A `< >` block.

### `ip` `ap`

A paragraph: lines up to an empty line or a line of blanks. `ap` also takes
the empty lines after it.

### `o_gc` `<Plug>(kiri-comment-object)`

`gc` after an operator: the comment lines around the cursor (`dgc`, `gcgc`).

kiri: there are no sentence (`is`, `as`) or tag (`it`, `at`) objects.

## Visual mode

Block mode (`<C-v>`) treats tabs and wide characters cut by the block edge as
Neovim does, and leaves lines too short to reach the block alone. `$` makes a
block run to the end of every line.

### `v` `V` `<C-v>`

Start Visual mode by characters (`v`), lines (`V`) or block (`<C-v>`).
Motions and text objects extend the area.

### `v_v` `v_V` `v_<C-v>`

In Visual mode, switch to characters, lines or block; the key of the mode you
are in leaves Visual mode.

### `gv`

Select the previous Visual area again.

### `v_gv`

In Visual mode, swap the area with the previous one.

### `v_<Esc>` `v_<C-c>`

Leave Visual mode.

### `v_o`

Go to the other end of the area.

### `v_O`

In a block, go to the other corner on the same line; otherwise like `o`.

### `v_d` `v_x` `v_<Del>`

Delete the area.

### `v_X` `v_D`

Delete whole lines. In a block, `X` deletes the block and `D` deletes to the
end of each line.

### `v_y`

Yank the area.

### `v_Y`

Yank whole lines; in a block, the block.

### `v_c` `v_s`

Change the area. In a block, the text typed on the first line goes into every
line at `<Esc>`.

### `v_C`

Change whole lines; in a block, to the end of each line.

### `v_S` `v_R`

Change whole lines.

### `v_r{char}`

Replace every character of the area with `{char}`.

### `v_>` `v_<`

Shift the lines (`{count}` times).

### `v_~` `v_u` `v_U` `v_g~` `v_gu` `v_gU`

Switch case, lowercase, uppercase.

### `v_J` `v_gJ`

Join the lines of the area (with or without spaces).

### `v_p` `v_P`

Replace the area with the register. `p` puts the replaced text into the
registers; `P` leaves them as they are.

### `v_:`

Start an Ex command for the lines: `:'<,'>`.

### `v_gq` `v_gw`

Format the lines.

### `v_gc`

Comment or uncomment the lines.

### `v_I` `v_A`

In a block: insert before (`I`) or append after (`A`) the block on every line.
`A` after `$` appends at the end of each line; short lines are padded with
spaces.

kiri: in character and line Visual mode, `I` and `A` do nothing (Neovim
inserts).

## Insert mode

Typed text goes in. `{` then `<CR>` adds an indent with `'smartindent'`, and
`}` typed on a blank line goes back one.

### `i_<Esc>` `i_<C-c>`

Leave Insert mode; the cursor goes back one character. A count given to the
insert command repeats the text now.

### `i_<CR>` `i_<C-j>` `i_<C-m>`

Break the line, with `'autoindent'`.

### `i_<Tab>` `i_<C-i>`

Insert a tab, or spaces with `'expandtab'`. In the indent with `'smarttab'`
the step is `'shiftwidth'`, else `'softtabstop'`.

### `i_<BS>` `i_<C-h>`

Delete the character before the cursor. Over blanks it goes back to the
previous stop of `'shiftwidth'` / `'softtabstop'`, like `<Tab>`. At the start
of a line it joins with the line above.

### `i_<Del>`

Delete the character under the cursor.

### `i_<C-w>`

Delete the word before the cursor.

### `i_<C-u>`

Delete the text before the cursor back to the indent; at the indent, back to
column 0.

### `i_<C-t>` `i_<C-d>`

Add or remove one `'shiftwidth'` of indent on this line.

### `i_<C-r>`

`<C-r>{register}` puts the register's text in. A `\r` becomes a line break.

kiri: `<C-r><C-w>`, `<C-r>=` and the other forms are not there.

### `i_<Left>` `i_<Right>` `i_<Up>` `i_<Down>` `i_<Home>` `i_<End>`

Move the cursor without leaving Insert mode.

kiri: `i_<C-o>`, `i_<C-v>`, completion (`i_<C-n>`, `i_<C-p>`) and digraphs
are not there.

## Command line

### `:`

Start an Ex command. In Visual mode it starts with `'<,'>`.

### `c_<Esc>` `c_<C-c>`

Leave the command line without running it. A search puts the cursor back.

### `c_<CR>` `c_<C-j>` `c_<C-m>`

Run the command or the search.

### `c_<BS>` `c_<C-h>`

Delete the last character; on an empty line, leave.

### `c_<C-u>`

Delete everything typed.

### `c_<C-w>`

Delete the word before the end.

### `c_<Up>` `c_<Down>`

Go back and forth in the history of Ex commands or of searches.

kiri: the history is not filtered by what you typed first.

### `c_<Tab>`

Complete the file name after the last space, as far as all names agree, and
list them.

kiri: only file names (not commands, options or buffers).

### `c_<C-r>`

`<C-r>{register}` puts the register's first line in.

## Undo and redo

### `u`

Undo `{count}` changes. The cursor goes to the first line that changed.
`u` also undoes changes made by agents, in time order (one undo history per
buffer).

### `<C-r>`

Redo `{count}` changes.

### `g-` `g+`

Go to the older or newer text state, in time. Unlike `u`, this also moves
between the branches of the undo tree.

## Marks and jumps

### `m{mark}`

Set a mark: `m{a-z}` or `m{A-Z}`. `a`-`z` are per buffer; `A`-`Z` remember the file too. `m'` and
``m` `` set the previous-context mark.

### `'{mark}` `` `{mark} ``

Go to a mark: `'` to its line (first non-blank), `` ` `` to its line and
column. Marks are `a`-`z`, `A`-`Z` (opens the file if needed), `'` or `` ` ``
(before the last jump), `<` and `>` (the last Visual area). Marks follow lines
added and deleted.

kiri: the marks `.`, `^`, `[`, `]` and `"` are not there.

### `<C-o>`

Back in the jump list, also into other files.

### `<C-i>` `<Tab>`

Forward in the jump list.

### `g;` `g,`

Back (`g;`) or forward (`g,`) in the change list.

kiri: the position in the list is per buffer (Neovim: per window).

### `<C-^>`

Edit the alternate file (`:e #`).

## Registers and macros

### `"{reg}`

Use this register for the next yank, delete or put: `a`-`z` (`A`-`Z`
appends), `0`-`9`, `-`, `_` (discard), `+` and `*` (system clipboard), and the
read-only `.` `:` `/`.

### `q{reg}`

Record typed keys into a register (`a`-`z`, `0`-`9`, `"`); `q` again stops.

kiri: `q:` and `q/` (the command-line window) are not there.

### `@{reg}`

Run the register as keys, `{count}` times. `@@` runs the last one again; `@:`
repeats the last Ex command. A command that fails stops the macro. Macros
may call macros up to 100 levels.

## Windows

`<C-w>` takes a count before it or after it (`3<C-w>+`, `<C-w>3+`). The
second key may also be typed with Ctrl (`<C-w><C-v>`), and arrows go with
`h` `j` `k` `l`.

### `<C-w>s` `<C-w>S` `<C-w>v`

Split the window above and below (`s`), or side by side (`v`). A count is the
new window's height or width.

### `<C-w>n`

Split and edit a new empty buffer.

### `<C-w>c`

Close the window (not the last one).

### `<C-w>q`

Quit the window, like `:q`.

### `<C-w>o`

Close all other windows.

### `<C-w>w` `<C-w>W`

To the next (`w`) or previous (`W`) window. `{count}<C-w>w` goes to window
`{count}`.

### `<C-w>h` `<C-w>j` `<C-w>k` `<C-w>l`

To the window on the left, below, above or on the right.

### `<C-w>t` `<C-w>b` `<C-w>p`

To the top-left window, the bottom-right window, or the previous one.

### `<C-w>T`

Move the window to a new tab page.

### `<C-w>=`

Make all windows the same size. A window with 'winfixheight' or 'winfixwidth' (the input line of `:Ghostty`, the quickfix window) keeps its height or width.

### `<C-w>+` `<C-w>-`

Make the window `{count}` lines taller or shorter.

### `<C-w>>` `<C-w><`

Make the window `{count}` columns wider or narrower.

### `<C-w>_` `<C-w>|`

Set the height (`_`) or width (`|`) to `{count}`, or to the most it can be.

kiri: there is no `<C-w>x`, `<C-w>r` or `<C-w>H` `J` `K` `L` (moving windows
around).

## Tab pages

### `gt`

To the next tab page; `{count}gt` to tab page `{count}`.

### `gT`

Back `{count}` tab pages.

## Folds

Folds are per window. `'foldmethod'` decides how they are made: `manual`
(`zf`), `indent` or `marker`. A closed fold moves as one line, and an
operator takes it whole.

### `zf` `zF`

`zf{motion}` makes a fold of the lines (`zF`: of `{count}` lines). With `manual` it is a closed
fold; with `marker` the markers go into the text, wrapped in
`'commentstring'`. With other methods this is an error (E350).

### `zd` `zD` `zE`

Delete the fold at the cursor (`zD`: with the folds in it), or all folds in
the window (`zE`). With `marker`, the markers are taken out of the text.

### `zo` `zO`

Open the fold at the cursor (`{count}` levels; `zO`: all levels). In Visual
mode, the folds on the selected lines.

### `zc` `zC`

Close the fold at the cursor (`zC`: all levels). In Visual mode, the folds on
the selected lines.

### `za` `zA`

Open a closed fold, close an open one (`zA`: all levels).

### `zv`

Open just enough folds to see the cursor line.

### `zx` `zX`

Go back to `'foldlevel'` (`zx` then opens the folds at the cursor).

### `zm` `zM`

Close more: `'foldlevel'` minus `{count}`, or 0 (`zM`).

### `zr` `zR`

Open more: `'foldlevel'` plus `{count}`, or all (`zR`).

### `zn` `zN` `zi`

No folds (`'nofoldenable'`), folds again, or switch.

### `zj` `zk`

To the start of the next fold, or the end of the previous one.

### `[z` `]z`

To the start or end of the open fold the cursor is in.

### `v_zf` `v_zF`

In Visual mode, make a fold of the selected lines.

### `v_zd` `v_zD`

In Visual mode, delete the folds on the selected lines (`zD`: with the folds
in them).

## Diff mode

### `]c` `[c`

To the start of the next or previous change (`{count}` changes).

### `do` `dp`

Get the change at the cursor from the other window (`:diffget`), or put it
there (`:diffput`).

## Other keys

### `gx` `v_gx` `<Plug>(kiri-open-external)`

Open the path or URL under the cursor with `'openprg'`: in Markdown the target
of a link, in Visual mode the selected text. A default mapping.

### `gX` `v_gX` `<Plug>(kiri-reveal)`

Show the file `gx` would open selected in Finder (`open -R`; only on macOS
for now). In a directory listing, the entry under the cursor. A default
mapping of kiri's own.

### `ZZ`

Write the file if it changed, and quit the window (`:x`).

### `ZQ`

Quit the window without writing (`:q!`).

### `<C-g>`

Show the file name, its line count and where the cursor is.

### `<C-c>`

In Normal mode, says how to quit without saving. `<Esc>` drops a half-typed
command.
