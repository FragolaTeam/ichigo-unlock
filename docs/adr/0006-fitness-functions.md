# 0006: Architectural rules are tests and lints, not conventions

Status: accepted.

## Context
The project is changed by people and by AI agents that start with little context. Rules that live only in prose get broken quietly, and the code cannot run on the platform it targets, so mistakes in Windows-only code are expensive to find.

## Decision
Every architectural rule that can be decided from the source text or by the compiler is checked automatically, in the existing `cargo test --lib` run and the existing clippy run, with no extra tools:

- **Structure** (`src/layering.rs`): the layer table, cycles, `unsafe` and `// SAFETY:`, side effects, file writes, printing, test presence in `engine/`, the approved dependency list.
- **Contracts** (`src/doc_contracts.rs`, `src/cli.rs`, `src/error.rs`): documentation tables equal the code; every doc path exists; `HELP` covers the parser; every error variant has an exit code.
- **Code quality** (`Cargo.toml` `[lints.clippy]`): production code never panics.

Each check fails with the rule, the places that break it and a `Fix:` line. `make arch` runs the structural and documentation checks in about a second; CI runs them first, as a named step.

Checks are text scans, not a parser, so they stay simple and deterministic. They are deliberately narrow: each one guards a rule already stated in an ADR or in `docs/ARCHITECTURE.md`, so a failure is rarely a false alarm. Where a rule has a legitimate exception, the exception is written next to the rule with its reason (`UNTESTED_ON_PURPOSE`, with a comment).

## Consequences
- Changing a rule means changing the check and the document in the same commit; two of the checks compare the two and fail if they differ.
- Do not weaken a check to make a change pass. If the rule is wrong, change the rule and its ADR.
- No coverage percentage, mutation testing or complexity metric is enforced: they need extra tooling and produce noise on a code base this size.

## How it is enforced
By the checks themselves, in CI: `make arch`, `cargo test --lib`, `cargo clippy --lib --all-targets -- -D warnings`.
