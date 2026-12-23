# 0002: Logic lives in a portable engine; Win32 sits behind two traits

Status: accepted.

## Context
The target is Windows (and Wine), but development and CI run on Linux. Code that talks to a live game process cannot be run there, and a mistake in it either corrupts a game's memory or silently does nothing.

## Decision
- `src/engine/` holds everything that can be decided without the operating system: PE parsing, pattern search, the Genshin session (phases, retries, failure budget), JSON/INI editing, file helpers. It reaches a process only through `MemoryReader` (`src/engine/memory.rs`) and `GameProcess` (`src/engine/fps_session.rs`).
- `src/platform/` implements those traits with `windows-sys`. It is the only place `unsafe` is allowed, one FFI call per block, each with a `// SAFETY:` comment.
- Engine tests use in-memory fakes (a fake image, a scripted fake process), so the retry and failure logic runs on any host.

## Consequences
- Put new decisions in the engine; keep `platform/` and the `cfg(windows)` game files thin. A branch in Windows-only code has no test.
- The Windows-only files are validated by `cargo check --target x86_64-pc-windows-gnu`, which type-checks but does not run them.

## How it is enforced
`src/layering.rs` (dependency table, `unsafe` and `windows_sys` confined to `platform`, `// SAFETY:` comments), `#![deny(unsafe_code)]` in `src/lib.rs`.
