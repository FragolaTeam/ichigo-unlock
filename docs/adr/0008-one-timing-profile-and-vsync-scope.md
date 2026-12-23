# 0008: Genshin Impact and Petit Planet share one timing profile; VSync control is per game

Status: accepted. The timing was not run against the real games by the author of this record; the reasoning rests on the code and its tests.

## Context
Launchers used two command lines: `run hk4e_global 144 200 5000` and `run hyg_global 240 200`. The `5000` looked like an extra scan. It is `init_delay_ms`: one wait before the first scan. Both games already run the same phases, retry loop (500 ms for 20 s), refresh loop and failure budget ([ADR 0007](0007-petit-planet-external-write.md)), so the only difference was this number.

## Decision
- One profile for both games: `refresh_delay_ms` 200 and `init_delay_ms` 5000. No code path changes.
- Rejected: dropping Genshin's delay. The refresh loop does not depend on it, but removing it shortens Genshin's detection window from 25 s to 20 s after the process appears (Proton start-up varies) and changes a setup that works today.
- Adding 5 s to Petit Planet costs nothing the user can see: the refresh re-applies every value (VSync included) every 200 ms, and the window gets longer.
- `--disable-vsync` stays an option accepted by every game and used only where `GameId::reads_vsync_option` is true. Other games get VSync control when their method is checked against the real game, not before.

## Consequences
- Launchers can build both commands from one template. Defaults of the positional arguments are unchanged ([ADR 0001](0001-stable-cli-contract.md)).
- Do not "unify" by changing defaults: one-shot (`0`) is what registry-based callers rely on.

## How it is enforced
`src/games/mod.rs` test `genshin_and_petit_planet_accept_the_same_command_line`; `src/engine/fps_session.rs` and `src/engine/unity_session.rs` tests `init_delay_is_one_wait_before_the_single_scan`.
