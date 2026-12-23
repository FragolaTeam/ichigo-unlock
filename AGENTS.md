# AGENTS.md

Ichigo is a Rust command-line tool (library `ichigo_core`, binary `ichigo-unlock`) that raises the frame-rate cap of Genshin Impact, Honkai: Star Rail, Honkai Impact 3rd, Wuthering Waves and Petit Planet. It runs on Windows and under Wine/Proton on Linux. Launchers call it, so its command line and exit codes are a public contract.

Read this file first. It should be enough for most changes; the sections below say where to look next.

## Validate every change

```sh
make check        # tests + rustfmt check + clippy (host and Windows target, warnings denied) + cargo check for Windows
make arch         # only the architectural rules below, about a second; run it after every edit
```

- Tests run natively on Linux: `cargo test --lib`. Everything marked `cfg(windows)` (`src/platform/`, `src/games/genshin.rs`, `petitplanet.rs`, `starrail.rs`, `honkai3.rs`, `hoyo_registry.rs`, the Wuthering Waves running-game warning, message boxes in `src/ui.rs`) has **no runtime test**. For those files the only automatic validation is `cargo check --target x86_64-pc-windows-gnu`, so run it after touching them, and keep their logic thin: put decisions in `src/engine/` where the fake-process and fake-memory tests can reach them.
- `make build && make verify` produces `dist/ichigo-unlock.exe` and checks it imports only system DLLs. Needed only when `Cargo.toml`, `.cargo/config.toml` or dependencies change.

## Where to change what

| Task | Start at | Also update |
|---|---|---|
| Add a game | `src/game_id.rs` (the compiler lists every `match` to extend) | `src/games/mod.rs` dispatch, a `src/games/<name>.rs`, the summary table in `docs/GAME_SUPPORT.md` |
| Change an option, argument or its limits | `src/cli.rs` (`parse`, `HELP`, the `MIN_*`/`MAX_*`/`DEFAULT_*` constants) | `README.md` usage, `docs/GAME_SUPPORT.md` (limits are quoted there) |
| Which arguments a game reads | `GameId::run_inputs` in `src/game_id.rs` | the summary table in `docs/GAME_SUPPORT.md` |
| Genshin attach/refresh behaviour | `src/engine/fps_session.rs` (phases, retries; the retry and refresh loops are shared with Petit Planet) | `docs/STATE_MACHINES.md` |
| Find the Genshin FPS variable after a game update | `src/engine/fps_locator.rs` (`SETTER_SIGNATURES`) | validation table in `docs/GAME_SUPPORT.md` |
| Petit Planet attach/refresh behaviour, what a tick writes | `src/engine/unity_session.rs` | `docs/STATE_MACHINES.md` (machine 12) |
| Find Petit Planet's FPS / VSync variables after a game update | `src/engine/unity_locator.rs` (signature constants at the top, read by `Pattern::parse`) | `docs/GAME_SUPPORT.md` |
| Star Rail / Honkai 3rd registry fields | the `Spec` in `src/games/starrail.rs` or `honkai3.rs`; shared flow in `src/games/hoyo_registry.rs` | `docs/GAME_SUPPORT.md` |
| Wuthering Waves database / INI | `src/games/wuwa.rs`; menu presets in `src/games/wuwa_data.rs` | `docs/GAME_SUPPORT.md` |
| Exit codes or error text | `src/error.rs` (`exit_code`, `user_message`, `contract_rows`) | the exit-code table in `docs/GAME_SUPPORT.md` |
| Anything that touches files | `src/engine/fsutil.rs` only | `docs/ARCHITECTURE.md#side-effects-and-lifecycle` |
| A new Win32 call | `src/platform/` | one FFI call per `unsafe` block with a `// SAFETY:` comment |

## Rules the tests enforce

You do not need to remember these; breaking one fails `cargo test --lib` with a message that names the file.

| Rule | Test |
|---|---|
| Module dependency directions (`engine` never imports `cli`, `games`, `platform`, ...), no cycles between layers or between files of one module, and the table in `docs/ARCHITECTURE.md` equals the rule | `src/layering.rs`, `src/doc_contracts.rs` |
| Production code does not panic (`unwrap`, `expect`, `panic!`, `todo!`, `dbg!` are denied; tests may) | clippy lints in `Cargo.toml`, `clippy.toml` |
| Every `engine/` file has tests (exceptions are listed with a reason); the dependency list is the approved one | `src/layering.rs` |
| The per-game FPS caps in `docs/GAME_SUPPORT.md` equal `GameId::effective_fps` | `src/doc_contracts.rs` |
| No `unsafe` outside `src/platform/`; every `unsafe` has a `// SAFETY:` comment | `src/layering.rs`, `#![deny(unsafe_code)]` |
| No threads, sockets or `static` state (except the logger); files written only through `engine::fsutil`; output only through `ui` and `logging` | `src/layering.rs` |
| `docs/GAME_SUPPORT.md` summary table, exit-code table and limits match the code | `src/doc_contracts.rs` |
| Every repository path written in backticks, and every relative link, in the documentation exists | `src/doc_contracts.rs` |
| `HELP` mentions every option and the real default timeout | `src/cli.rs` tests |
| Every `Error` variant has a documented exit code | `src/error.rs` (`contract_rows`, exhaustive `match`) |

## Rules nobody enforces (use judgement)

- **Public contract.** The positional layout of `run`, the game ids and the exit codes must not change; add options, never positions ([ADR 0001](docs/adr/0001-stable-cli-contract.md), [ADR 0003](docs/adr/0003-error-and-exit-code-contract.md)).
- **Behaviour changes need the docs in the same change.** Control-flow changes (phases, retries, error codes) update `docs/STATE_MACHINES.md`; user-visible behaviour updates `docs/GAME_SUPPORT.md`.
- **Keep the table format in `docs/GAME_SUPPORT.md`.** `src/doc_contracts.rs` parses the "Summary" and "Exit codes" tables by position.
- **Choose the `Error` variant by the exit code it should produce**, not by where the failure happened.
- **Revert never restores backups** ([ADR 0004](docs/adr/0004-file-safety.md)).
- **New dependencies** need a reason in a new ADR; `dependencies_are_the_approved_ones` in `src/layering.rs` fails until you add it there too.
- **Decisions go in `src/engine/` or `src/game_id.rs`**, not in `cfg(windows)` files: per-game FPS rules are `GameId::effective_fps`, so they are tested on any host.
- **Tests** that need files use `std::env::temp_dir()` with the process id in the name and clean up after themselves. Windows behaviour is tested through fakes (`MemoryReader`, `GameProcess`), never through the real API.

## Documentation map

| File | Read it when |
|---|---|
| `docs/ARCHITECTURE.md` | you need the layer table, who validates what, the error contract or the side-effect inventory |
| `docs/STATE_MACHINES.md` | you change anything with phases, retries or timeouts |
| `docs/GAME_SUPPORT.md` | you change what a game does or what a user can observe |
| `docs/adr/` | you are about to "improve" something that looks odd (the reason is probably there) |
| `docs/SECURITY.md` | you change process access, file writes or add a dependency |
| `docs/BUILDING.md` | the toolchain or release profile changes |
