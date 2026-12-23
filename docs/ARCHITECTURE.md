# Architecture

This page explains how Ichigo's code is organised and why. It is written for contributors. It covers the design principles, the module contracts, the Genshin Impact and Petit Planet control flows and the main design decisions.

## Design principles

1. **Portable core, thin platform shell.** Everything that can be pure is pure. It works on `&[u8]`, `&str` or the `MemoryReader` abstraction. The Windows layer only adapts operating-system calls to those abstractions. As a result, `cargo test --lib` exercises the scanner, the PE parser (PE is the Windows executable format), the FPS locator (against a fake process image), the JSON and INI patchers and the SQLite logic on a plain Linux host.
2. **Unsafe code is quarantined.** The crate sets `#![deny(unsafe_code)]`. Only `platform/` re-allows it, with one FFI call (a call into the operating system's C interface) per block. Each call sits behind an RAII wrapper (a type that releases its resource automatically when it goes out of scope): `Snapshot`, `RemoteProcess` and `RegistryKey`. Handles therefore cannot leak.
3. **Addresses in other processes are integers**, never Rust pointers. Relative offsets use wrapping arithmetic, and results are range-checked.
4. **Fail closed.** Any parse or lookup failure aborts that game's operation without writing anything, and the game simply starts with its normal FPS. Errors carry context and map to stable exit codes (see [GAME_SUPPORT.md](GAME_SUPPORT.md#exit-codes)).
5. **Few dependencies.** `memchr`, `serde_json`, `rusqlite` (with bundled SQLite) and `windows-sys` (raw Windows bindings). Anything else (argument parsing, registry access, INI editing) is written by hand to keep the binary small and the supply chain short.

## Module contracts

Each module has one job and may only depend on the modules listed here. `src/layering.rs` fails `cargo test --lib` when a `use crate::...` breaks the table, so keep the table and that file's `ALLOWED` list identical.

| Module | Responsibility | May depend on |
|---|---|---|
| `error`, `logging`, `game_id` | Leaves: the error type and its exit codes, the logger, the game registry (`GameId`, `run_inputs`) | nothing in the crate |
| `engine` | Portable logic: PE parsing, pattern scan, FPS locators and sessions (Genshin, Unity/Petit Planet), JSON/INI/registry-name matching, file helpers. No Win32 | `error`, `logging` |
| `platform` | Win32/Wine bindings. The only `unsafe`. Implements the engine's traits (`MemoryReader`, `GameProcess`) | `engine`, `error`, `logging` |
| `cli` | Parsing and the data contract (`Options`, `RunArgs`, `RevertArgs`, `Command`) | `error`, `game_id` |
| `games` | One module per game plus dispatch (`run`, `revert`) | `cli`, `engine`, `platform`, `error`, `game_id`, `logging` |
| `ui` | Dialogs and informational output | `platform`, `logging` |
| `app` | Orchestration: parse, init logging, dispatch, map errors to exit codes | `cli`, `error`, `game_id`, `games`, `logging`, `ui` |

### Who validates what

| Rule | Owner | Failure |
|---|---|---|
| Syntax, `target_fps > 0`, numbers parse, unknown game/option | `cli::parse` | `Error::Usage`, exit 2 |
| Clamping of delays (`refresh_delay_ms` 10 to 60000 or 0, `init_delay_ms` at most 600000); an empty `game_path` becomes `None` | `cli::parse` | none (silent, documented in GAME_SUPPORT.md) |
| Which optional arguments a game reads | `GameId::run_inputs`; ignored ones are logged at `-v` by `games::ignored_inputs` | none |
| A required argument is present, the files exist, per-game FPS caps | the game module in `games/` | `Usage` or `NotFound` |
| Bytes are what we expect (PE header, JSON blob, INI, database) | `engine` | `InvalidData`, `NotFound`, `PatternNotFound` |
| The operating system call worked | `platform` | `Error::Os` |

### Error contract

- `Error::exit_code` and `Error::is_silent` are the only mapping from a failure to the process outcome; `app::report` is the only caller. They are pinned by `error::tests::exit_codes_are_stable`, and the table in [GAME_SUPPORT.md](GAME_SUPPORT.md#exit-codes) is checked against them by `doc_contracts.rs`.
- `Error::user_message` describes a failed `run` ("the game will start without an unlocked FPS"). `revert` shows `Display` text instead, because that sentence would be wrong there.

### Contracts that tests enforce

| Test file | Keeps in agreement |
|---|---|
| `layering.rs` | the dependency table above and that it has no cycles; no import loops between files inside `engine/`, `games/`, `platform/`; no `unsafe` / `windows_sys` outside `platform` and a `// SAFETY:` on every `unsafe`; the side-effect rules below; every `engine/` file has tests; the dependency list is the approved one |
| `doc_contracts.rs` | the table above vs `layering::ALLOWED`; GAME_SUPPORT.md summary table vs `GameId::run_inputs` and `effective_fps` (FPS cap column); exit-code table vs `Error`; documented delay limits vs the constants; every path and link in the docs exists |
| `Cargo.toml` `[lints.clippy]` + `clippy.toml` | production code never calls `unwrap`, `expect`, `panic!`, `todo!`, `unimplemented!` or `dbg!` (release builds abort on panic); tests may |
| `cli.rs` tests | `HELP` mentions every option and subcommand and the real default timeout |

### Adding a game

1. Add the variant in `game_id.rs` (`ALL`, `id`, `display_name`, `run_inputs`); the compiler points at every `match` that needs it.
2. Add `games/<name>.rs` and a dispatch arm in `games/mod.rs` (a `cfg(not(windows))` stub returning `Error::Unsupported` if it needs Windows).
3. Add the row to the GAME_SUPPORT.md summary table. `doc_contracts.rs` fails until it matches `run_inputs`.

## Side effects and lifecycle

Ichigo is one synchronous, single-threaded command. There is no async runtime, no background thread, no network access, no cache and no event subscription, so there is nothing to cancel and no shared state to race on inside the process. `layering.rs` fails the tests if that changes (threads, sockets, `static` state outside `logging.rs`, or file writes outside `engine::fsutil`).

What the process does to the outside world, and what happens if it is stopped:

| Effect | Where | Scope and ordering | If interrupted or failing |
|---|---|---|---|
| Log file (append, truncated above 1 MiB) and stderr | `logging` | One global logger, set once; calls before `init` are dropped; one `write` per line | A failed write is ignored; logging never changes the exit code |
| Process handle, toolhelp snapshots, registry key | `platform` | Owned by values that close them on `Drop`; the process is opened before its modules are listed, so the PID cannot be reused in between | Closed on every return path; the OS reclaims them on a kill |
| Wait for the game | `platform::wait_for_module` | Polls every 200 ms until `--wait-timeout` | Timeout names the stage reached (exit `3`) |
| Memory write (Genshin, Petit Planet) | `engine::fps_session`, `engine::unity_session` | Only while the game process exists; writes only when the value drifted; the wait on the process handle doubles as the sleep, so game exit ends the loop at once | Value lives in the game's memory and disappears with it; 50 consecutive failed ticks end the session with `LostAccess` |
| Registry write (Star Rail, Honkai 3rd) | `games::hoyo_registry` | Read, change, write once; the write is last, so any earlier failure leaves the registry untouched | Single `RegSetValueExW`, no partial value |
| SQLite write (Wuthering Waves) | `games::wuwa` | One transaction with a 10 s busy timeout; opened without `CREATE` | Rolled back on any error or kill |
| File backup | `engine::fsutil::backup_once` | Once per file, from the pristine version; copied to a scratch file and renamed, so `.berry.bak` is always complete | A killed or failed copy leaves no `.berry.bak`; the next run takes it again |
| File replace | `engine::fsutil::atomic_write` | Scratch file (named with the process id), `fsync`, rename | Readers see the old or the new file; a leftover scratch file is never read and may be deleted |
| Dialogs | `ui` | Modal (blocks until dismissed) on Windows and Wine unless `--no-dialog`; launchers should always pass it | Only shown on error or for informational output |
| Panic | `app` | A hook logs `internal error: ...`; release builds use `panic = "abort"` | The process ends with the platform's abort status, which is not in the exit-code table; no dialog |

Rules that follow from this:

- **No signal handling.** Stopping the process (launcher shutdown, `Ctrl+C`, killing the Wine prefix) is safe because every write above is atomic, transactional or in memory that dies with the game.
- **One Ichigo per game directory at a time.** Backup and replace are crash-safe but not safe against two processes racing on the same file (the second could back up an already patched file). Launchers start one per game; run commands sequentially when scripting.
- **The game must not be writing the same files.** Wuthering Waves rewrites its settings on exit, so patch it while closed (a running game only produces a warning in the log). Star Rail and Honkai 3rd read the registry at start-up, so run before launching.
- **Stale data.** Nothing is cached between runs. The module base and FPS address are valid for exactly the process handle that produced them, and the session ends when that process exits.

## Genshin Impact flow

```text
wait_for_module(GenshinImpact.exe, timeout)     200 ms poll, RAII handle (VM r/w/op + SYNCHRONIZE)
  -> wait_exit(init_delay)                      interruptible sleep
  -> locate_fps_variable() with 20 s retry      PE parse -> scan executable sections ->
                                                resolve each hit -> range + readability check
  -> write initial value
  -> loop { wait_exit(refresh) ; read ; write only if different }   exits with the game
```

In the first line, "VM r/w/op" stands for the process rights *virtual-memory read, write and operation*. `SYNCHRONIZE` lets the program wait for the process to exit.

## Petit Planet flow

```text
wait_for_module(PetitPlanet.exe, timeout)       same attach as Genshin
  -> wait_exit(init_delay)                      interruptible sleep
  -> locate_unity_targets() with 20 s retry     module_base("UnityPlayer.dll") each attempt -> PE parse ->
                                                signatures in executable sections -> each global must be in a
                                                writable data section
  -> apply(): targetFrameRate [+ VSync slots]   write only what differs
  -> loop { wait_exit(refresh) ; apply() }      exits with the game; VSync pointers re-walked every tick
```

It differs from Genshin in where the code is (a second module, `UnityPlayer.dll`) and in what the signatures give: Genshin resolves the destination of a setter reached through calls, Petit Planet resolves a RIP-relative operand of the instruction that *reads* `targetFrameRate`, plus offsets for the VSync pointer chains. The retry loop, the refresh loop, the failure budget and the error codes are the Genshin ones, shared in `engine::fps_session`. Why this is an external write and not the DLL injection of the tool it comes from: [ADR 0007](adr/0007-petit-planet-external-write.md).

## Design decisions

| Area | How Ichigo does it |
|---|---|
| Process rights | VM read/write/operation, query-limited and synchronize (never `PROCESS_ALL_ACCESS`) |
| Waiting for the game | Polls every 200 ms; `--wait-timeout` (default 300 s, `0` = forever); the timeout message names the stage reached |
| Refresh loop | Waits on the process handle, writes only when the value drifted, tolerates 50 consecutive failed ticks, then reports `LostAccess` |
| Pattern scan | Masked matcher that re-examines the byte that broke a partial match, `memchr` anchor search, 1 MiB chunks with exact overlap |
| Candidate handling | Every hit is tried; the resolved address must lie inside the module image and be readable. Petit Planet additionally requires a writable data section, and only touches VSync values that look like sync intervals (0 to 4) |
| PE parsing | Bounds-checked, honours `SizeOfOptionalHeader`, no struct casts |
| Registry (Star Rail, Honkai 3rd) | Direct bindings, key opened once, three-tier JSON parse, NUL terminator and key order preserved, registry written last |
| INI (Wuthering Waves) | In-place edit of one key, atomic write, one-time backup |
| SQLite (Wuthering Waves) | Opened without CREATE, one transaction, one-time backup, errors propagated |
| Errors | One `Error` type with stable exit codes, optional dialogs, optional log file |
| CLI | Hand-written parser; stable positional layout for `run`, extra behaviour through options |
| Release profile | `opt-level = 3`, fat LTO, one codegen unit, `panic = "abort"`, static CRT (the C runtime library) |

For the safety measures that follow from these principles, see [SECURITY.md](SECURITY.md).
