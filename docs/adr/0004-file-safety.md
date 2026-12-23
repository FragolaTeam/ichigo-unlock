# 0004: First-version backups, atomic replacement, no restore on revert

Status: accepted.

## Context
Ichigo edits files that belong to the game (Wuthering Waves' database and INI). A half-written file or a lost original is worse than the unlocked frame rate is good.

## Decision
- `fsutil::backup_once` keeps `<file>.berry.bak` from the very first run only, so it is the pristine version. It appears complete or not at all (copy to a scratch file, then rename).
- `fsutil::atomic_write` replaces a file by writing a scratch file and renaming it; the database is changed in one SQLite transaction.
- Everything that can fail while only reading happens before the first write.
- `revert` removes Ichigo's trigger from the database and does not restore the backup, because a first-run backup can predate a game update and restoring it would downgrade the player's settings.

## Consequences
- All writes go through `src/engine/fsutil.rs` (or SQLite for the database); do not call `std::fs` write functions elsewhere.
- Two Ichigo processes on the same game directory are not supported.

## How it is enforced
`src/layering.rs` (writes only through `fsutil`), `src/engine/fsutil.rs` tests, `src/games/wuwa.rs` tests (unreadable INI leaves the database untouched).
