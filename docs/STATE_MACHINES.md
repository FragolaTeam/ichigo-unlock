# State machines

Ichigo has no `State` type for most of its flows, but it contains several state machines: sequences of phases with rules about transitions and failures. This page lists all of them, says where each one lives and how explicit it is in code. Read it before changing control flow.

Rules of thumb for every entry: behaviour and exit codes are as documented; a state is named only when naming it makes a transition testable or a message more accurate.

## Summary

| # | Machine | Where | Status |
|---|---|---|---|
| 1 | Genshin session (`Attach → InitDelay → Locate → Write → Refresh`) | `engine/fps_session.rs` | Explicit, tested with a fake process |
| 2 | Waiting for the game process (`Probe`) | `engine/attach.rs`, `platform/process.rs` | Explicit, timeout message names the stage |
| 3 | Refresh failure budget | `FailureBudget` in `engine/fps_session.rs` | Explicit, tested |
| 4 | Wuthering Waves patch pipeline | `games/wuwa.rs` | Reads first, writes last |
| 5 | Registry JSON pipeline (Star Rail, Honkai 3rd) | `games/hoyo_registry.rs`, `engine/json_patch.rs` | Documented (already fail-closed) |
| 6 | Command-line parsing | `cli.rs`, `app.rs` | `dialogs_requested` mirrors `parse`, with an agreement test |
| 7 | Informational output sink | `ui.rs` | Decision table named and tested |
| 8 | Error → exit code / dialog | `error.rs` | Exhaustive `match`, pinned by a table test |
| 9 | Logger lifecycle | `logging.rs` | Unopenable log file is reported |
| 10 | Game lifecycle contract (when to run) | `games/mod.rs`, `docs/GAME_SUPPORT.md` | Wuthering Waves: warning when the game is running |
| 11 | Persistent state left in the game's files | `games/wuwa.rs` | `revert` command removes the trigger |
| 12 | Petit Planet session (`InitDelay → Locate → Write → Refresh`) | `engine/unity_session.rs`, `engine/unity_locator.rs` | Explicit, tested with a fake process and a synthetic `UnityPlayer.dll` |

## 1. Genshin session

```text
Attach ──ready──▶ InitDelay ──elapsed──▶ Locate ──found──▶ Write ──refresh_delay_ms = 0──▶ Done
  │                  │ exit → 5            │ window over → 4       │ > 0
  │ timeout → 3      ▼                     │ exit → 5              ▼
  ▼               (silent)                 ▼                    Refresh ──exit──▶ Done
Error::Timeout                          (retry every 500 ms,       │ 50 failed ticks in a row
                                         for 20 s)                 ▼
                                                              Error::LostAccess → 1
```

- `InitDelay` is skipped when `init_delay_ms = 0`. It is a single `wait_exit(init_delay_ms)` before the first scan, not an extra scan; machine 12 does the same, so both games can use the same timing ([ADR 0008](adr/0008-one-timing-profile-and-vsync-scope.md)).
- Every entered phase is logged as `phase: <name>` (`attach`, `init-delay`, `locate`, `write`, `refresh`), so a `--log` file shows where a session stopped.
- The first write uses `first_write_value`: targets `>= 500` are written as `60`. The refresh loop then writes the real target. This is a stable behaviour that launchers rely on.
- `wait_exit` returns `true` both when the game exited and when the wait itself failed. The session treats both as "stop". Do not rely on the difference.
- **Losing access** is `Error::LostAccess` (exit code `1`), not a generic error: its dialog says the game keeps running and may fall back to its default FPS, because "the game will start without an unlocked FPS" would be false once the game is already running.

Machine 12 reuses this one: the same phases, the same locate retry (`locate_retrying`) and the same refresh loop and failure budget (`hold_until_exit`). Only what is located and what a tick writes differ.

## 2. Waiting for the game process

`NotRunning → OpenFailed | ModuleNotReady → ready`, with a deadline that applies in every state. `Probe` is ordered by progress and the furthest one reached is reported when the deadline hits:

| Furthest stage | Timeout text adds |
|---|---|
| `NotRunning` | "The process never appeared." |
| `OpenFailed` | nothing, only the historical ` Last error: …` suffix (usually a different Wine prefix) |
| `ModuleNotReady` | "The process was running but its module list never became available." |

The text still starts with `<exe> did not become ready within <n> s.` and the exit code is still `3`.

## 3. Refresh failure budget

Shared by Genshin Impact (machine 1) and Petit Planet (machine 12). One tick = read the variable; write only if it differs. A tick succeeds if the value already equals the target or the write succeeded. A success resets the counter, `max_failures` consecutive failures end the session with `LostAccess`. At the default 200 ms delay that is about 10 s; with the maximum 60 s delay it is 50 minutes.

## 4. Wuthering Waves pipeline

```text
Validate args → Require files → Backup (best effort) → Plan INI (read only)
              → Patch database (one transaction) → Write INI (atomic rename) → Done
```

- Everything that can fail while merely reading (the INI) happens before the first write, so an unreadable INI (permissions, not UTF-8) never leaves a patched database behind. The only step that can fail after the commit is the final atomic write.
- Still true: the two files cannot be changed atomically together. A failure in the final rename leaves only the database patched, which is harmless (the trigger keeps `CustomFrameRate` at the target).
- "The game must be closed" is a precondition that is **not checked** (see "Not changed").

## 5. Registry JSON pipeline

`Open key → List values → Match name → Read raw → Parse (3 tiers) → Set fields → Encode → Write`.

- Parse tiers: as-is without trailing NULs; all NULs removed; all control characters removed. `Setting.sanitized` and `Setting.trailing_nul` are the two hidden flags; the first only produces a warning, the second restores the NUL terminator.
- The registry is written last, so every earlier failure leaves it untouched (fail closed).
- Read, modify, write is not atomic. It is safe because the game is expected not to be running (see 10).

## 6. Command-line parsing

State: a `literal` flag (after `--`), pending option values (`--log`, `--wait-timeout` take the next token whatever it is), a positional cursor for `run <game> <fps> [refresh] [init] [path]`, and the precedence `help > version > command`.

`app::run` needs `--no-dialog` even when parsing fails, so `cli::dialogs_requested` scans the raw arguments. It follows the same tokenisation as `parse` (`--` ends options; `--log` and `--wait-timeout` consume the next token, even one named `--no-dialog`), and a test asserts the two agree on a table of inputs.

## 7. Informational output

`games`, `--help` and `--version` go to: stdout (console build, or any non-Windows host), a message box (GUI build with dialogs), or nowhere (GUI build with `--no-dialog`). The last case is intentional, because there is no console to print to. Use the `console` feature to read help from a script.

## 8. Error classification

`Error::exit_code` and `is_silent` are the only places that decide the exit code and whether a dialog appears. `exit_code` is an exhaustive `match`, so a new variant cannot silently become `1`. `error::tests::exit_codes_are_stable` pins every variant against [GAME_SUPPORT.md](GAME_SUPPORT.md#exit-codes).

## 9. Logger

`Uninitialised → Ready`. Log calls before `logging::init` are dropped, and a second `init` is ignored. Messages produced while parsing arguments therefore never reach the log file. If `--log` points to a file that cannot be opened, the run continues on stderr and says so once.

## 10. Game lifecycle (when to run)

Genshin attaches to a running game; Star Rail and Honkai 3rd must run before launch; Wuthering Waves must run with the game closed. The Wuthering Waves rule is checked on Windows/Wine: if `Client-Win64-Shipping.exe` or `Wuthering Waves.exe` is running, a warning is logged. It never blocks, because the game may be starting legitimately and the launcher decides. The check only knows the process names in `wuwa::GAME_PROCESSES`; update them if the game renames its executable.

## 11. Persistent state left in the game's files

The Wuthering Waves trigger `prevent_custom_frame_rate_update` stays in the game's database after Ichigo exits and keeps forcing the last FPS. `ichigo-unlock revert wuwa_global <game_path>` drops it. It changes nothing else: stored values stay, and no backup is restored, because the first-run backup (`*.berry.bak`, never refreshed) can predate a game update. Running `revert` twice is harmless. The registry games hold plain values and need no revert; the command answers with a usage error (exit `2`) for them. A failing `revert` shows the plain error text; it does not reuse the run-time sentence "the game will start without an unlocked FPS".

## 12. Petit Planet session

```text
Attach ──ready──▶ InitDelay ──elapsed──▶ Locate ──found──▶ Write ──refresh_delay_ms = 0──▶ Done
  │ timeout → 3      │ exit → 5            │ window over → 3 or 4   │ > 0
  ▼                  ▼                     │ exit → 5               ▼
Error::Timeout    (silent)                 ▼                    Refresh ──exit──▶ Done
                                      (retry every 500 ms,         │ 50 failed ticks in a row
                                       for 20 s)                   ▼
                                                              Error::LostAccess → 1
```

- Phase names and logging are the same as in machine 1 (`phase: locate`, ...). `Attach` is the shared `wait_for_module` for `PetitPlanet.exe`; the session then looks up `UnityPlayer.dll` itself, on **every** locate attempt, because that module can load after the process appears.
- `Locate` ends with `Error::NotFound` (exit `3`) if `UnityPlayer.dll` never loaded, and with `Error::PatternNotFound` (exit `4`) if it loaded but the `targetFrameRate` signature did not resolve. The VSync signatures are optional: missing ones only log a warning.
- There is no "first write is 60" rule. The value is `GameId::effective_fps` (10 to 1000).
- A tick (and the first write) brings `targetFrameRate` to the target and, with `--disable-vsync`, every reachable VSync value to 0, writing only what differs. The VSync values sit behind pointers into objects the game rebuilds (quality settings, graphics device), so the chain is walked again on every tick. A link that is missing or implausible (null, level index out of range, a value above 4) means "skip", not "failure": it must not spend the failure budget while the game loads or switches the graphics device.
- A failed write, or an unreadable `targetFrameRate` that cannot be written either, is a failed tick.
- Nothing is restored on exit.

## Checking a change

`cargo test --lib` covers machines 1 to 3, 6 to 9, 12 and the `revert` parser with no Windows needed. `cargo check --target x86_64-pc-windows-gnu` (already in CI) checks the glue in `games/genshin.rs`, `games/petitplanet.rs` and `platform/process.rs`.
