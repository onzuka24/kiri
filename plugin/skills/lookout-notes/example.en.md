# To the lookout (this project)

The lookout (`kiri:kiri-lookout`) looks at what is written here, besides what it always looks at (callers, tests, the README and docs still saying the old thing, a pair changed on one side only). Where the two differ, this comes first. It is read before every look: keep it short.

<!--
How to write it:
- One item, one line: what to compare with what, by path (globs are fine), and when it matters
- Nothing a build, a test, a linter or a formatter already checks
- What stays true for this project, not what only today's task needs
- Take away the examples below that do not fit the project
-->

## Pairs to change together

- When the arguments of an exported function of `src/api/*.ts` change: its section in `docs/api.md` and its calls in `examples/`
- When a key of `config/default.toml` is added or renamed: the settings table of `README.md` and the defaults in `src/config.rs`
- `locales/ja.json` and `locales/en.json`: the same set of keys (none added in one language only)
- When a migration is added under `migrations/`: `schema.sql` and the model types in `src/models/`
- When an option of `src/cli.rs` changes: the `--help` text, `docs/usage.md`, and the shell completions in `completions/`

## This project's rules

- Error messages are shown to users, so they come from the table in `src/errors.rs` (no strings written in place)
- Times are kept in UTC and turned local only to show them (no local time stored or compared)

## Leave alone

- What is under `vendor/` and `generated/` (fetched or generated)
- The sections of past versions in `CHANGELOG.md` (they keep the names of their time)
