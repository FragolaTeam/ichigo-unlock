# 0003: One error type, fixed exit codes

Status: accepted.

## Context
Launchers and scripts read the process exit code, and the GUI build has no console, so a failure may reach the user only as a dialog.

## Decision
- A single `Error` type (`src/error.rs`) is used everywhere. `Error::exit_code` is an exhaustive `match` (`0` success, `1` other failures, `2` usage, `3` not found or timeout, `4` pattern not found, `5` game exited early), so a new variant cannot silently become `1`.
- `Error::is_silent` marks outcomes that are not faults (the game exited before the work finished, exit `5`): they are logged but never shown in a dialog.
- `Error::user_message` is the text for a failed `run`. `revert` shows the plain error text, because "the game will start without an unlocked FPS" is untrue there.
- `app::report` is the only place an error becomes an exit code, a log line and a dialog.

## Consequences
- Choose the variant by the exit code it should produce.
- Changing an exit code changes the public contract: update `docs/GAME_SUPPORT.md#exit-codes` and say so in the change.
- A panic is outside this contract: release builds abort and the exit status is the platform's.

## How it is enforced
`contract_rows` and the exhaustive match in `src/error.rs`; `src/doc_contracts.rs` compares the documented table with the codes the errors return.
