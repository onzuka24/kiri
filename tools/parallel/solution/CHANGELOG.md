# Changelog

## Unreleased

- Added due dates: `add --due`, `due`, `list --overdue`.
- Added tags: `+tag` in `add`, `tag`, `untag`, `tags`, `list --tag`.
- Added priorities: `add --priority`, `prio`; `list` shows the high tasks first.
- Added repeating tasks: `add --every`, `every`.
- Added notes: `add --note`, `note`, `notes`.
- Added search: `list --search`, `find`.

## 0.3.0

- Added `reopen`.
- `list` says "nothing to do" when there is nothing to list.

## 0.2.0

- The list is written to a temporary file first, then renamed, so that it is
  never left half written.
