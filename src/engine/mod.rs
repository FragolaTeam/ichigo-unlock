//! Portable engine: no Win32 and no knowledge of the CLI or of any one game's
//! launch flow. Almost everything is pure logic over byte slices, strings and the
//! `MemoryReader` / `GameProcess` traits; `fsutil` is the one exception and uses
//! plain `std::fs` (backups, atomic writes). It may use `error` and `logging` only
//! (enforced by `layering.rs`), so it can be unit-tested on any host.

pub mod attach;
pub mod fps_locator;
pub mod fps_session;
pub mod fsutil;
pub mod ini_edit;
pub mod json_patch;
pub mod memory;
pub mod pattern;
pub mod pe;
pub mod reg_match;
pub mod unity_locator;
pub mod unity_session;

#[cfg(windows)]
pub mod wide;
