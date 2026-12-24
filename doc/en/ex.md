# Ex commands

The commands typed after `:`. The part of a name in `[]` may be left out (`:s[ubstitute]` is `:s` or `:substitute`). kiri's own commands are short here; their feature's page says more.

## Ranges

### Writing a range

A range of lines goes before the command: `%` (all), `.` (this line), `$` (the last line), `N` (line N), `'x` (a mark), `'<,'>` (the last selection), `/pat/` `?pat?` (the next or previous matching line), with `+N` `-N` added. `a,b` is a range; `a;b` moves the cursor to `a` before reading `b`. A range alone (`:42`) goes to that line (not a jump).

## Files

### `:e[dit]` `:e[dit]!`

`:e {file}` opens a file; a directory opens a listing ([builtins.md](builtins.md)). `:e` without a name reads the file again, refused if there are changes. `:e!` drops the changes and reads it again (undo brings them back). `:e #` goes to the alternate file.

### `:ene[w]`

Shows a new buffer without a name in this window.

### `:w[rite]`

Writes the buffer to its file. `:w {file}` writes to another file (`:w!` if it exists); `:{range}w {file}` writes only those lines. `:w !{cmd}` gives the lines to the command's standard input and shows its output. Writing over a file changed outside asks `(y/n)` first (gaslight, [fog.md](fog.md)).

### `:sav[eas]`

`:sav {file}` writes under another name and gives the buffer that name.

### `:up[date]`

Writes only when there are changes.

### `:wa[ll]`

Writes every buffer that has changes.

### `:f[ile]`

Shows the file's name, line count and so on. `:f {name}` renames the buffer (nothing is written).

### `:r[ead]`

`:r {file}` puts a file's text, `:r !{cmd}` a command's output, below the cursor line. kiri's `:read` takes no range.

### `:cd` `:pw[d]`

`:cd {dir}` changes the working directory (home without an argument). `:pwd` shows it.

## Quitting

### `:q[uit]` `:q[uit]!`

Closes this window; the last one quits kiri. Refused when there are changes; `:q!` drops them.

### `:wq` `:x[it]` `:exi[t]`

Writes, then closes the window. `:x` writes only when there are changes.

### `:qa[ll]` `:quita[ll]`

Quits kiri. Refused when a buffer has changes; `:qa!` drops them.

### `:wqa[ll]` `:xa[ll]`

Writes every changed buffer, then quits.

## Buffers

### `:ls` `:buffers` `:files`

Lists the buffers: number, `%a` for this one, `+` when changed, name, cursor line.

### `:b[uffer]`

`:b N` goes to buffer N, `:b #` to the alternate one. `:b {name}` picks a buffer by a part of its name (`:b main` for `src/main.rs`): anywhere in the name shown or in the full path. When several match, the one matching at the start, then at the end, then the whole name is picked, wherever only one does; else `E93`, and `E94` when none matches. `*` (any characters) and `?` (one) are wildcards; any other character is itself (`:b input` or `:b [ghostty` for `[ghostty input]`). Case does not count on macOS (as in Neovim).

### `:bn[ext]` `:bp[revious]` `:bN[ext]`

Goes to the next or previous buffer, wrapping around.

### `:bd[elete]` `:bw[ipeout]`

Deletes this buffer; refused when it has changes, `:bd!` drops them. In kiri the two are the same and take no number or name.

## Windows

### `:sp[lit]` `:vs[plit]`

Splits this window in two, one above the other (`:vs` side by side). `:sp {file}` opens the file in the new window.

### `:new` `:vne[w]`

Makes a window with an empty buffer above (`:vnew` left), or with a file if one is named.

### `:clo[se]`

Closes this window; the buffer stays.

### `:on[ly]`

Closes every other window.

### `:res[ize]`

`:res N` makes this window N lines high, `:res +N` `:res -N` adds or takes lines, no argument makes it as high as it can be. `:vert res N` sets the width.

### `:vert[ical]`

`:vert {cmd}` makes the command split side by side (`:vert new`, `:vert res 40`).

### `:winc[md]`

`:winc {char}` is `Ctrl-W {char}` (`:wincmd w`).

## Tab pages

The number before a tab page command is a tab page, not a line (`:-tabnew` left of this one, `:0tabnew` first, `:$tabnew` last).

### `:tabnew` `:tabe[dit]`

Opens a new tab page, with a file if one is named.

### `:tabc[lose]`

Closes this tab page (or the one numbered); then the one on its right is shown.

### `:tabo[nly]`

Closes every other tab page.

### `:tabn[ext]` `:tabp[revious]` `:tabN[ext]`

Goes to the next or previous tab page. `:tabn N` goes to tab page N, `:tabp N` N back.

### `:tabfir[st]` `:tabr[ewind]` `:tabl[ast]`

Goes to the first or last tab page.

### `:tabm[ove]`

Moves this tab page: `:tabm N` after tab page N, `:tabm +N` `:tabm -N` that many places right or left.

### `:tabs`

Lists the tab pages; `>` marks this one.

### `:tab`

`:tab {cmd}` puts the window the command opens in a new tab page (`:tab split`).

## Editing lines

### `:d[elete]`

Deletes the lines; `:d x` into register `x`. A jump.

### `:y[ank]`

Yanks the lines; `:y x` into register `x`.

### `:j[oin]` `:j[oin]!`

Joins the lines (one line: with the next). `:j!` puts no blank between them. The cursor goes to the first non-blank.

### `:>` `:<`

Shifts the lines right or left by 'shiftwidth'; `:>>` shifts twice, and so on.

### `:co[py]` `:t`

`:{range}t {line}` copies the lines below `{line}` (`0`: at the top).

### `:m[ove]`

`:{range}m {line}` moves the lines below `{line}`.

### `:sor[t]` `:sor[t]!`

Sorts the lines (all without a range). `n` by the first number in the line, `i` ignoring case, `u` keeping one of equal lines; `:sort!` in reverse. kiri's `:sort` takes no `/pattern/` and no `x` `o` `b` `f` `r`.

### `:norm[al]` `:norm[al]!`

`:{range}norm {keys}` runs Normal mode keys on each line, and leaves Insert mode and the like at the end. `:normal!` uses no mappings.

## Search and replace

### `:s[ubstitute]`

`:{range}s/{pattern}/{string}/{flags}` replaces. Flags: `g` (every match in the line), `i` `I` (ignore case or not), `e` (no error when nothing matches). The pattern is Vim's magic syntax; after `\v` it is a Rust regex. The string may use `&`, `\1` and `\r`. kiri has no `c` (confirm) flag and no `\=`.

### `:&`

Repeats the last `:s` on this range; `:&&` keeps its flags (Normal mode `&` is `:&&`).

### `:g[lobal]` `:v[global]` `:g[lobal]!`

`:g/{pattern}/{cmd}` runs an Ex command on each matching line (all lines by default); `:v` and `:g!` on the lines that do not match. Without a command it shows the lines. The whole is one undo step.

### `:noh[lsearch]`

Stops highlighting the matches until the next search.

## Undo

### `:u[ndo]`

Undoes one change, like `u`. `:undo N` goes to state N of the undo tree (`0`: the original).

### `:red[o]`

Redoes one change, like `Ctrl-R`.

### `:ea[rlier]` `:lat[er]`

Moves back or forward through the undo tree in time order: `:earlier 3` (changes), `10s` `5m` `2h` `1d` (time), `1f` (writes).

## Marks, jumps, registers

### `:marks`

Lists the marks; `:marks aB` only those.

### `:delm[arks]` `:delm[arks]!`

`:delm a b-d` deletes marks; `:delm!` deletes `a` to `z`.

### `:ju[mps]`

Lists the jump list.

### `:cle[arjumps]`

Clears this window's jump list.

### `:changes`

Lists the change list (what `g;` and `g,` go through). See also brain fog in [fog.md](fog.md).

### `:reg[isters]` `:di[splay]`

Lists the registers. kiri takes no argument to pick some.

## Folds

### `:fo[ld]`

`:{range}fold` makes a fold of the lines: a closed fold with 'foldmethod' `manual`, markers with `marker`.

### `:foldo[pen]` `:foldc[lose]`

Opens or closes the folds in the range; with `!`, the nested ones too.

## Settings and mappings

### `:se[t]` `:setl[ocal]` `:setg[lobal]`

Changes options ([options.md](options.md)): `{name}` (on), `no{name}` (off), `{name}!` `inv{name}` (toggle), `{name}={value}`, `{name}?` (show). No argument or `all` shows them all. Write a blank in a value as `\ `. `:set` changes this buffer's or window's value and the global one, `:setlocal` only this buffer's or window's, `:setglobal` only the global one (what new buffers and windows start with).

### `:let`

Takes only `:let mapleader = " "` and `:let maplocalleader = …`. kiri has no Vim script variables.

### `:map` `:no[remap]` `:unm[ap]` `:mapc[lear]`

Maps keys. `:map {lhs} {rhs}` maps the right-hand side again, `:noremap` does not; `:unmap` removes one, `:mapclear` all. These four work in Normal, Visual and Operator-pending modes; with `!`, in Insert mode and on the command line. Without a right-hand side they list. `<leader>` `<Cmd>` `<Plug>` `<Nop>` `<silent>` `<nowait>` `<buffer>` work; `<expr>` and `<buffer=N>` do not.

With `<buffer>` a mapping is the current buffer's only. It comes before a global one of the same keys, and the listing shows it first, marked `@`. `:unmap` and `:mapclear` remove the buffer's mappings only with `<buffer>`; without it, only the global ones. A buffer's mappings go with the buffer. Keys for a file type are written `:autocmd FileType … nmap <buffer> …` (Ghostty's input line is `kiriinput`). `<nowait>` uses the mapping without waiting for keys that would make a longer one (when the keys after it are there already, as in `:normal` or a macro, the longer one is used; typed keys come one at a time, so unlike Neovim typing fast does not make the longer one). The keys of agents (RPC `keys`) go through no buffer mappings, as through no global ones of yours.

### `:nm[ap]` `:nn[oremap]` `:nun[map]` `:nmapc[lear]`

Mappings for Normal mode only.

### `:vm[ap]` `:vn[oremap]` `:vu[nmap]` `:vmapc[lear]` `:xm[ap]` `:xn[oremap]` `:xu[nmap]` `:xmapc[lear]`

Mappings for Visual mode only. kiri has no Select mode, so `v` and `x` are the same.

### `:om[ap]` `:ono[remap]` `:ou[nmap]` `:omapc[lear]`

Mappings for Operator-pending mode only (after `d` and the like).

### `:im[ap]` `:ino[remap]` `:iu[nmap]` `:imapc[lear]`

Mappings for Insert mode only.

### `:cm[ap]` `:cno[remap]` `:cu[nmap]` `:cmapc[lear]`

Mappings for the command line only.

### `:au[tocmd]` `:au[tocmd]!`

`:au {event} {pattern} {cmd}` runs the command on the event. Events: `BufNewFile`, `BufRead` (`BufReadPost`), `FileType`; the pattern is a file name (`*.yaml,*.yml`, `*.{c,h}`) or a file type. `++once` runs it once. `:au!` removes.

### `:aug[roup]`

The autocommands between `:aug {name}` and `:aug END` form a group; `:au!` inside it removes the group's.

### `:hi[ghlight]`

Shows or changes the colours of a highlight group: `:hi {group} ctermfg= ctermbg= cterm= guifg= guibg= gui=`, `:hi clear [group]`, `:hi[!] [default] link {group} {to}`. No argument lists them. kiri refuses `ctermfg=256` and above (`E421`).

### `:colo[rscheme]`

`:colo {name}` switches to a built-in scheme (`default` or `desert`); no argument shows the name. Scheme files are not read.

### `:sy[ntax]`

`:syntax on` and `off` turn the syntax colours on and off (the same as the 'syntax' option).

### `:filet[ype]`

Taken and ignored, for a kirirc shared with Neovim. The file type always comes from the file name.

### `:so[urce]`

`:so {file}` runs each line of the file as an Ex command (written like the kirirc).

### `:sil[ent]` `:sil[ent]!`

`:silent {cmd}` runs without messages; `:silent!` without errors too. `silent! set …` in a kirirc is how to set kiri's own options in a file Neovim reads as well.

## Shell

### `:!`

`:!{cmd}` runs a shell command and shows its output. `:{range}!{cmd}` filters the lines through it (`:%!terraform fmt -`).

## Quickfix

See quickfix in [builtins.md](builtins.md). A number before the name is a count (`:3cn`).

### `:mak[e]` `:mak[e]!`

Runs 'makeprg', reads its output with 'errorformat' into the quickfix list, and goes to the first entry (`:make!` stays). Standard error is read too (`2>&1`), so in `a; b` the output of `a` is in it (not in Neovim).

### `:cc`

`:cc N` goes to entry N, `:cc` to the current one.

### `:cn[ext]` `:cp[revious]` `:cN[ext]`

Goes to the next or previous entry.

### `:cfir[st]` `:cr[ewind]` `:cla[st]`

Goes to the first or last entry.

### `:cl[ist]` `:cl[ist]!`

Shows the list; with `!`, the lines without a place too.

### `:cope[n]` `:ccl[ose]`

Opens or closes the list's window at the bottom; `:copen N` makes it N lines. `<CR>` on a line goes to that entry.

## Diff mode

See diff mode in [builtins.md](builtins.md).

### `:difft[his]`

Puts this window in diff mode; two such windows of the tab page are compared. Sets 'scrollbind' and 'cursorbind' too.

### `:diffo[ff]` `:diffo[ff]!`

Takes this window (all with `!`) out of diff mode.

### `:dif[fupdate]`

Compares again.

### `:diffg[et]` `:diffpu[t]`

Takes a change from the other window, or gives it there (`do` `dp`); with a range, the changes in those lines.

## Help and files changed outside

### `:h[elp]`

Opens this help in a split above. `:help {name}` goes to that topic (`:help :s`, `:help 'ts'`, `:help gc`); when several match, pick one from a list. `@ja` or `@en` after the name (`:help gc@en`) looks in that language first ('helplang' otherwise). In the help, `Ctrl-]` goes to the topic named under the cursor and `Ctrl-O` comes back. The help's buffers cannot be changed.

### `:checkt[ime]`

Looks whether the open files were changed outside (`:checktime N`: buffer N only; a name picks it as `:b` does). A changed file is read again when its buffer has no changes and 'autoread' is on; otherwise Vim's W11, W12 or W13 warning is shown. Nothing is said when the text is the same (only `touch`ed; Neovim gives W11). Gaslight in [fog.md](fog.md).

## kiri's features

Commands only kiri has; their feature's page says more. The commands for programs in a Ghostty split (`:Ghostty`, `:Agent`, `:Claude`, `:GhosttyRun`, `:GhosttyLog`, `:GhosttyGridClose`) are in [ghostty.md](ghostty.md).

### `:Git` `:G`

`:Git {args}` runs `git {args}` at the top of this file's repository. Output of two lines or more opens in a split above. `%` in the arguments is this file. `:Git blame` lists, in a narrow window on the left, the commit that last changed each line. git asks for no editor and no password, so give `:Git commit` a `-m`. [builtins.md](builtins.md)

### `:Gread` `:Gwrite`

`:Gread` replaces the buffer with the file as it is in the index (undo brings it back). `:Gwrite` writes the buffer and runs `git add`. [builtins.md](builtins.md)

### `:Gdiffsplit` `:Gvdiffsplit`

Opens the file as it is in the index (or in a commit: `:Gdiffsplit HEAD`) above (`:Gvdiffsplit`: on the left), and compares it with this buffer in diff mode. [builtins.md](builtins.md)

### `:Ex[plore]` `:Lex[plore]` `<Plug>(kiri-explore-here)`

`:Explore` opens a listing of this file's directory (as `:e {dir}` does). `:Lexplore` opens it in a narrow window on the far left, and closes it when typed again. `<Plug>(kiri-explore-here)` opens that left window with the cursor on this file (no default key). The keys of a listing: [builtins.md](builtins.md)

### `:Files` `:Buffers` `<Plug>(kiri-find-files)` `<Plug>(kiri-find-buffers)`

Opens a list over the middle of the screen; type part of a name to narrow it. `:Files` lists the files under the working directory (reading `.gitignore`), `:Buffers` the open buffers. `Ctrl-N` `Ctrl-P` choose, `<CR>` opens, `<Esc>` closes. No default keys. [builtins.md](builtins.md)

### `:Preview` `<Plug>(kiri-preview)`

Shows a Markdown buffer laid out, read only, in a window on the right. It is made again as you type and scrolls with the source window; typed again, it closes. No default key. An HTML page, an image or a PDF is opened with 'openprg' instead (the file as written). [builtins.md](builtins.md)

### `:Diagram`

Draws a `.mmd` file, or the ```` ```mermaid ```` block under the cursor in Markdown, as an image with 'diagramprg', and opens it: in a window of kiri where the terminal shows pictures, else with 'openprg'. The drawing is done in the background. [builtins.md](builtins.md)

### `:Hub`

Opens the window of the hub (kiri's pages in the browser) for this kiri, starting the hub if it is not running: runs 'hubprg' (`kiri-hub`, installed with kiri). kiri listens first (`:Listen`). When the hub of every kiri runs (`kiri-hub` started outside kiri), it opens this kiri's desk there instead. It runs in the background in any terminal, and the window's URL is shown as a message. The hub ends with this kiri; its log is kept in the `.log` next to the hub's socket (to watch it in a Ghostty split, `:GhosttyRun kiri-hub`). The hub needs Erlang and Elixir, and `mix setup` in the `hub/` of kiri's repository.

### `:Draw`

Starts a program to draw by hand ('drawprg': by default `kiri-draw`, a macOS app that makes the trackpad a pen tablet), given `.kiri/sketch/` of the working directory (made first) as its last argument. The pictures drawn and saved go there, and the MCP tool `kiri_sketch` gives the latest to the AI (`kiri-draw` saves with `Cmd-S` and copies the picture to the clipboard too, to paste in Claude Code with `Ctrl-V`). Any program that saves pictures in the directory it is given will do. kiri does not wait for it. A key of macOS's Shortcuts on `kiri-hub draw` runs `:Draw` in the kiri of the project of the window in front. `kiri-draw` is installed with `draw/build.sh --install` in kiri's repository. [ai.md](ai.md)

### `:Fog` `:FogOfWar`

`:Fog` sinks in fog everything but the cursor's line and 5 lines above and below it (`:Fog 3`: 3 lines; `:Fog paragraph`: the cursor's paragraph; `:Fog indent`: the block of the same indent; `:'<,'>Fog`: the selected lines; what it keeps without an argument is `'fogfocus'`); typed again, the fog lifts. `:FogOfWar` sinks the lines not seen yet and clears those the cursor comes near (as far as `'fogfocus'` says). [fog.md](fog.md)

### `:Gaslight`

For files changed outside, shows the change from what was read to the file now, and from the file to the unsaved buffer, each in diff mode in a new tab page. [fog.md](fog.md)

### `:BrainFog`

Sums up in a split above: the last places edited, unsaved buffers, TODOs added, the last search and more. `<CR>` on an entry goes there. [fog.md](fog.md)
