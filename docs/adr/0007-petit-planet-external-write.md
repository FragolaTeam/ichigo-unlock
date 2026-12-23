# 0007: Petit Planet is unlocked by an external memory write, not by injecting a DLL

Status: accepted. Verified on the real game (see `docs/GAME_SUPPORT.md`).

## Context
petit-fps-unlocker, where the technique comes from, loads a DLL into `PetitPlanet.exe` through a window hook. The DLL scans `UnityPlayer.dll` for Unity's frame-pacing variables and writes them from a thread of its own every 62 ms. Ichigo already unlocks Genshin Impact from outside the game: `ReadProcessMemory` to scan, `WriteProcessMemory` to write, one thread ([ADR 0005](0005-synchronous-single-process.md)).

The two methods are not the same. Genshin's signature resolves the destination of a setter function; Petit Planet's resolves a RIP-relative operand of the code that reads `targetFrameRate`, in a different module, and VSync adds pointer chains that must be followed again on every use.

## Decision
- Petit Planet uses the Genshin transport: an external process handle, the shared retry and refresh loops of `src/engine/fps_session.rs`, and the same exit codes. Only the locator (`src/engine/unity_locator.rs`) and what a tick writes (`src/engine/unity_session.rs`) are new.
- No DLL injection, no hook, no second binary, no thread in the game.
- VSync handling is opt-in through `--disable-vsync` (a flag, as [ADR 0001](0001-stable-cli-contract.md) requires), because it changes a setting the user may want to keep; the frame-rate write alone already works up to the monitor's refresh rate.
- Nothing is restored on exit, and there is no background frame-rate limit: both belong to the other tool's interactive UI, not to a launcher-driven command.

## Consequences
- The attack surface stays what [SECURITY.md](../SECURITY.md) describes for Genshin: one process handle, writes to validated addresses. Injection would add a DLL written to disk and loaded into the game.
- Reading the VSync pointers from outside costs a few extra `ReadProcessMemory` calls per tick; a tick is milliseconds, so the cost is irrelevant at the 10 ms minimum refresh.
- A game update can break the signatures; the failure is safe (nothing written, exit `4`) and the fix is in the constants at the top of `src/engine/unity_locator.rs`.
- Anything that needs code to run inside the game (for example hooking a function) is out of reach with this transport. If that is ever needed, it needs a new ADR.

## How it is enforced
`src/layering.rs` (no threads, `unsafe` only in `platform`), `src/engine/unity_session.rs` and `src/engine/unity_locator.rs` tests (fake process, synthetic module; writes only to validated addresses).
