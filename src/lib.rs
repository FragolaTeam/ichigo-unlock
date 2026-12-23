//! Ichigo core library.
//!
//! Layout (who depends on whom is enforced by `layering.rs`, see
//! docs/ARCHITECTURE.md#module-contracts):
//!
//! * `error`, `logging`, `game_id` - leaves; depend on nothing in the crate.
//! * `engine` - portable logic (PE parsing, pattern scanning, JSON/INI patching,
//!   the Genshin and Petit Planet sessions). No Win32; may use `error` and `logging`. Compiles and
//!   is unit-tested on any host.
//! * `platform` - Win32 / Wine bindings. **The only place `unsafe` is allowed.**
//! * `cli` - the command line: parsing and the `Options` / `RunArgs` / `RevertArgs` data contract.
//! * `games` - one module per supported game, plus dispatch.
//! * `ui`, `app` - user-visible output and top-level orchestration.

#![deny(unsafe_code)]

pub mod app;
pub mod cli;
pub mod engine;
pub mod error;
pub mod game_id;
pub mod games;
pub mod logging;
pub mod ui;

#[cfg(test)]
mod doc_contracts;
#[cfg(test)]
mod layering;

#[cfg(windows)]
pub mod platform;
