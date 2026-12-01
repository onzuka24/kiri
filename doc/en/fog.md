# Fog

kiri (霧, "fog") has a few features named after fog: for agents working
together, for reading, for files changed behind your back, and for getting
back into the work. With `'humor'` off, their messages are plain.

## Deep fog

### `'deepfog'`

While several agents change the same files, the order of their changes and
their half-done states may mix: in deep fog nobody minds that, and nobody
commits on their own. When all are done, the fog clears and you get one diff
of everything since it came, to check (run the tests) and commit once.

`:set deepfog` brings the fog: kiri remembers every buffer as it is then
(and each file opened later as it was opened). The status line shows
`[fog]`, or `[fog N]` with the sessions in it. Agents' edits through the RPC
look foggy on the screen. `:set nodeepfog` clears it: with a screen, the diff
opens in a new tab page (`[deep fog]`, nothing to save). Edits are still
refused when their text changed, and `u` still undoes. Agents use
`kiri_fog` ([ai.md](ai.md)). Off by default.

## Fog for reading

### `:Fog`

Puts everything but the cursor's line and 5 lines above and below it in
fog, following the cursor. At the ends of the file fewer lines are clear.
It counts the lines of the buffer, not the rows of the screen (closed folds,
wrapped lines). `:Fog 3` keeps 3 lines above and below clear instead;
`:Fog paragraph` the paragraph around the cursor (lines between blank
ones); `:Fog indent` the block of the cursor's indentation. `'fogfocus'`
picks what `:Fog` without an argument keeps clear. `:'<,'>Fog` keeps the
lines selected. `:Fog` again lifts it.
Only the lines in the window are looked at, so a large file costs nothing
more.

### `:FogOfWar`

Puts in fog the lines you have not seen yet. As the fog of war in a game,
only what the cursor comes near clears: after something you did (a key, a
scroll), the lines on the screen around the cursor of the active window
come out (what `:Fog` keeps clear: `'fogfocus'`, 5 lines above and below
it by default). A line that only scrolled into the window stays in fog
until the cursor comes near; a line an agent changes goes back into the
fog until the cursor comes near it again. `:FogOfWar` again lifts
it and says how much was left unread. Without a screen, nothing is ever
seen.

## How the fog looks

### `'fogstyle'` `'fogdrift'`

`'fogstyle'` picks how the fogs (deep fog, `:Fog`, `:FogOfWar`) are drawn.

- `image`: the text keeps its colours, under a translucent picture of fog
  (Kitty's graphics protocol: Ghostty shows it). The fog is thicker away
  from the clear lines, uneven, and with `'fogdrift'` on it drifts slowly,
  about ten times a second. The cursor, the selection, search matches and
  popups are not fogged. It does not drift while the terminal has not the
  focus (when focus events are asked for)
- `cells`: the text in fog takes the fog's colour, and where the fog is
  thick, the fog's background shows here and there. Any terminal draws it
  (Terminal.app's 256 colours too). It does not drift
- `flat`: the text in fog takes the fog's colour, nothing more (the
  lightest)
- `auto` (the default): `image` where the terminal shows pictures
  (`'imageprotocol'`), else `cells`

Each fog has its colours: `:Fog` `KiriFog` (grey), `:FogOfWar`
`KiriFogOfWar` (a dark shroud), the deep fog `KiriDeepFog` (white). A
group's foreground is the fog's colour (the text in it for `flat` and
`cells`, the picture for `image`), its background the spots of `cells`;
`:highlight` changes them. A line in two fogs shows the deep fog first,
then `:FogOfWar`, then `:Fog`.

## Gaslight

### `:Gaslight` `'gaslight'`

kiri notices when a file open in it was changed outside (by an agent,
`git checkout`, another editor): when you go to its buffer, when the
terminal gets the focus back, and on `:checktime`. A buffer with no changes
is read again with `'autoread'`, and kiri says so; otherwise it warns, as
Neovim does (W11, W12, W13), and writing over the file asks first. A file
touched but not changed is left alone (Neovim warns).

`:Gaslight` shows what changed: on disk since you read it (the text then
against the file now) and what you have not saved (the file against the
buffer), each in diff mode in a tab page of its own. `:set nogaslight` stops
the checks on going to a buffer.

## Brain fog

### `:BrainFog` `'brainfog'`

Getting back into the work after a break. `:BrainFog` opens, above, where
things stand: the places you changed last (newest first), the buffers not
saved, the TODO and FIXME lines you added, and where you were (the last
search, the last command, a macro being recorded). `<CR>` on a line goes
there.

With `'brainfog'` (on by default), kiri remembers where you left each file
and goes back there when you open it again, also in a later session (in
`brainfog.json` in the state directory; not with `--clean`). The change list
(`g;`, `g,`, `:changes`) is described in [keys.md](keys.md) and
[ex.md](ex.md).

## Messages

### `'humor'`

The messages of kiri's own features, playful (on, the default) or plain.
Messages that are Neovim's stay as they are.
