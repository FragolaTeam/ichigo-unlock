# 0001: The `run` command line is a stable contract, parsed by hand

Status: accepted.

## Context
Launchers call `ichigo-unlock run <game_id> <target_fps> [refresh_delay_ms] [init_delay_ms] [game_path]` and cannot be updated in step with this project. Argument parsing libraries such as `clap` add binary size, build time and a proc-macro supply chain, for a command line with five commands.

## Decision
- The positional layout of `run` and the game ids never change. New behaviour is added as options (`--flag`) or new subcommands.
- Arguments a game does not use are still accepted and ignored, because the layout is fixed. `GameId::run_inputs` states which game reads what, and `-v` logs what was ignored.
- Parsing is hand-written in `src/cli.rs`. Out-of-range delays are clamped, not rejected, so a launcher's stale value cannot stop a game from starting.

## Consequences
- Do not reorder, rename or remove positions, and do not add a parsing dependency to "clean this up".
- `HELP` is the user-facing description of the parser and is kept in step by a test.

## How it is enforced
`src/cli.rs` tests (parse table, `HELP` coverage), `src/doc_contracts.rs` (documented limits and the per-game table).
