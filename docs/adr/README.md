# Architecture decision records

An ADR records a decision whose reason is not visible in the code, so that nobody undoes it by accident. Write one when you choose between real alternatives, add a dependency, or change a contract; do not write one for routine changes.

Records 0001 to 0006 were written from the code and documentation as they stand, so they describe the decisions and their consequences rather than the original discussion.

| ADR | Decision |
|---|---|
| [0001](0001-stable-cli-contract.md) | The `run` command line is a stable contract, parsed by hand |
| [0002](0002-engine-platform-split.md) | Logic lives in a portable engine; Win32 sits behind two traits |
| [0003](0003-error-and-exit-code-contract.md) | One error type, fixed exit codes |
| [0004](0004-file-safety.md) | First-version backups, atomic replacement, no restore on revert |
| [0005](0005-synchronous-single-process.md) | A synchronous single-process program with no shared state |
| [0006](0006-fitness-functions.md) | Architectural rules are tests and lints, not conventions |
| [0007](0007-petit-planet-external-write.md) | Petit Planet is unlocked by an external memory write, not by injecting a DLL |
| [0008](0008-one-timing-profile-and-vsync-scope.md) | Genshin Impact and Petit Planet share one timing profile; VSync control is per game |

Format: Status, Context, Decision, Consequences, and "How it is enforced". Keep each under one screen.
