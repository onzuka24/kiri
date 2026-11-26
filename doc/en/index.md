# kiri help

kiri is an editor of its own that you use with Vim's keys. This help covers
every key, Ex command and option kiri takes, and the features only kiri has.
The same help is in Japanese (`:help @ja`).

## Files

- [keys.md](keys.md): the keys of Normal, Visual and Insert mode and of the command line
- [ex.md](ex.md): the Ex commands (`:w`, `:s`, ...)
- [options.md](options.md): the options of `:set`
- [fog.md](fog.md): deep fog, `:Fog`, `:FogOfWar`, gaslight, brain fog
- [builtins.md](builtins.md): the built-in features (`:Git`, quickfix, the listing, the preview, diagrams, images, the input source)
- [ai.md](ai.md): kiri for programs and AI agents (`--embed`, `--listen`, the RPC, the MCP tools)
- [ghostty.md](ghostty.md): working with a Ghostty split
- [ide.md](ide.md): Claude Code's IDE integration (`:ClaudeCode`; only in a build with the feature `claude`)
- [lsp.md](lsp.md): language servers: diagnostics, definitions, references (`:lsp`; only in a build with the feature `lsp`)

## Settings: the kirirc

kiri reads `~/.config/kiri/kirirc` when it starts (`$XDG_CONFIG_HOME/kiri/kirirc`
when that is set; `--clean` skips it, `-u {file}` reads another file). It holds
one Ex command a line, as in Vim: `"` starts a comment line, `\` at the start of
a line continues the one before. A line with an error does not stop the rest;
the first error is shown.

The same file can be Neovim's (`nvim -u`): set the options only kiri has with
`silent! set …`, which Neovim reads past. The built-in features have no keys of
their own but for a few (`gc`): map their `<Plug>(kiri-…)` names or commands to
keys you choose.

The repository has a sample to start from, with every section commented:
`doc/en/kirirc.example` (in Japanese, `doc/ja/kirirc.example`). Copy it to
`~/.config/kiri/kirirc` and keep what you want.

## Using the help

### `:h[elp]`

`:help {topic}` opens the topic in a window above the current one; `:q`
closes it. Without a topic it opens these contents. The window is used again
while it is open. The help cannot be changed.

Write a topic as you would type it: a key (`:help gc`, `:help <C-w>s`), an Ex
command with its colon (`:help :s`), an option in quotes (`:help 'ts'`). Keys
of other modes start with `v_` (Visual), `i_` (Insert), `c_` (command line)
and `o_` (after an operator): `:help i_<C-r>`. `CTRL-W` works for `<C-w>` too.

If no topic is that name, kiri looks for topics that start with it, then
for topics whose name or heading has it (`:help fog`). When several match, a
list opens: type to narrow it, `<CR>` to open.

`@ja` or `@en` after the topic picks the language: `:help gc@ja`.

Unlike Vim, the help is Markdown in the binary (no runtime files), and a topic
is a heading, not a `*tag*`.

### `'helplang'` `'hlg'`

The languages of the help, the first first: `ja,en` or `en,ja`. A language
missing a topic gives way to the next. The default is `ja,en` when `LC_ALL`,
`LC_MESSAGES` or `LANG` (the first that is set) starts with `ja`, otherwise
`en,ja`. Agents (the RPC and the MCP tools) read English unless they ask.

### `<C-]>` `<Plug>(kiri-help-follow)`

In the help, opens the topic named by the code span (or the word) under the
cursor. `<C-o>` goes back. Outside the help it fails (kiri has no tags), but
with the language servers on (`'lsp'`), it goes to the definition ([lsp.md](lsp.md)).
`<C-]>` is a default mapping to `<Plug>(kiri-help-follow)`.

## Writing the help

The files are in `doc/en` and `doc/ja` of the repository, the same files and
the same topics in both. A topic is a `##` or `###` heading whose code spans
name it; kiri's tests check that every key, Ex command, option and `<Plug>`
name has one in both languages, and that each names something kiri takes.
Besides those, a heading may name a command-line argument (`--listen`), an MCP
tool (`kiri_fog`) or an RPC method (`rpc-edit`). Other headings have no code
spans. Write in your own words: never copy Vim's or Neovim's help.
