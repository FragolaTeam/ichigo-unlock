# 0005: A synchronous single-process program with no shared state

Status: accepted.

## Context
The program is started by a launcher, does one job and exits or follows one game process. Launchers and Wine may kill it at any moment.

## Decision
- No async runtime, no background threads, no network, no cache and no event subscriptions. Waiting is a blocking call on the game's process handle, which doubles as the sleep, so the game exiting ends the loop at once.
- The logger is the only global state.
- Every resource is owned by a value that closes it on `Drop`, and there is no signal handling: stopping the process is safe because each write is atomic or transactional.

## Consequences
- Do not add a thread or a runtime to make waiting "more responsive"; there is nothing to cancel.
- New state belongs in function arguments or values returned to `app::run`, not in a `static`.

## How it is enforced
`src/layering.rs` fails on threads, sockets, `static` state outside `src/logging.rs`, and on file writes or printing outside their owners. The inventory is in `docs/ARCHITECTURE.md#side-effects-and-lifecycle`.
