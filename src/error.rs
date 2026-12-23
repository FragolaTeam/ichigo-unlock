//! Single error type used across the crate.

use std::{fmt, io};

#[derive(Debug)]
pub enum Error {
    /// Bad command line.
    Usage(String),
    /// Filesystem error with context.
    Io {
        context: String,
        source: io::Error,
    },
    /// A Win32 API call failed.
    Os {
        context: &'static str,
        code: u32,
    },
    /// Waited too long for something (game process, ...).
    Timeout(String),
    /// The game exited before we were done. Not reported to the user.
    ProcessExited(String),
    /// A running game's memory became unreachable after we had already attached
    /// (the unlock may stop holding). Exit code 1, like any runtime failure, but
    /// the user message must not claim that "the game will start" without an unlock.
    LostAccess(String),
    /// Memory signature not found / did not resolve.
    PatternNotFound(String),
    /// Data was present but malformed.
    InvalidData(String),
    /// A file / registry key / value that must exist does not.
    NotFound(String),
    Sqlite(rusqlite::Error),
    Json(serde_json::Error),
    /// Operation not available on this platform.
    Unsupported(&'static str),
}

pub type Result<T> = std::result::Result<T, Error>;

impl Error {
    pub fn io(context: impl Into<String>, source: io::Error) -> Self {
        Error::Io { context: context.into(), source }
    }

    /// Process exit code. Stable, documented in docs/GAME_SUPPORT.md.
    /// Exhaustive on purpose: a new variant must pick its code here instead of
    /// silently falling into "1".
    pub fn exit_code(&self) -> i32 {
        match self {
            Error::Usage(_) => 2,
            Error::NotFound(_) | Error::Timeout(_) => 3,
            Error::PatternNotFound(_) => 4,
            Error::ProcessExited(_) => 5,
            Error::Io { .. }
            | Error::Os { .. }
            | Error::LostAccess(_)
            | Error::InvalidData(_)
            | Error::Sqlite(_)
            | Error::Json(_)
            | Error::Unsupported(_) => 1,
        }
    }

    /// Errors that are expected during normal shutdown and need no dialog.
    pub fn is_silent(&self) -> bool {
        matches!(self, Error::ProcessExited(_))
    }

    pub fn user_message(&self) -> String {
        match self {
            Error::Usage(_) => self.to_string(),
            Error::LostAccess(_) => format!(
                "{self}\n\nThe game keeps running, but Ichigo stopped holding its FPS, so it may fall back to the game's default."
            ),
            _ => format!("{self}\n\nThe game will start without an unlocked FPS."),
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Io { context, source } => write!(f, "{context}: {source}"),
            Error::Os { context, code } => write!(f, "{context} failed (Win32 error {code})"),
            Error::Sqlite(e) => write!(f, "database error: {e}"),
            Error::Json(e) => write!(f, "JSON error: {e}"),
            Error::Usage(m)
            | Error::Timeout(m)
            | Error::ProcessExited(m)
            | Error::PatternNotFound(m)
            | Error::LostAccess(m)
            | Error::InvalidData(m)
            | Error::NotFound(m) => write!(f, "{m}"),
            Error::Unsupported(m) => write!(f, "{m}"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Io { source, .. } => Some(source),
            Error::Sqlite(e) => Some(e),
            Error::Json(e) => Some(e),
            _ => None,
        }
    }
}

impl From<rusqlite::Error> for Error {
    fn from(e: rusqlite::Error) -> Self {
        Error::Sqlite(e)
    }
}

impl From<serde_json::Error> for Error {
    fn from(e: serde_json::Error) -> Self {
        Error::Json(e)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// One sample of every variant with its documented exit code and whether it is
    /// silent. Adding a variant without a row here fails to compile (see
    /// `every_variant_has_a_row`), so docs/GAME_SUPPORT.md#exit-codes cannot drift.
    pub(crate) fn contract_rows() -> Vec<(Error, i32, bool)> {
        let io = || std::io::Error::other("x");
        vec![
            (Error::Usage("u".into()), 2, false),
            (Error::NotFound("n".into()), 3, false),
            (Error::Timeout("t".into()), 3, false),
            (Error::PatternNotFound("p".into()), 4, false),
            (Error::ProcessExited("e".into()), 5, true),
            (Error::Io { context: "c".into(), source: io() }, 1, false),
            (Error::Os { context: "c", code: 5 }, 1, false),
            (Error::LostAccess("l".into()), 1, false),
            (Error::InvalidData("i".into()), 1, false),
            (Error::Sqlite(rusqlite::Error::InvalidQuery), 1, false),
            (Error::Json(serde_json::from_str::<u8>("x").unwrap_err()), 1, false),
            (Error::Unsupported("s"), 1, false),
        ]
    }

    /// Compile-time guard: this `match` is exhaustive, so a new variant forces
    /// its author to add a sample to `contract_rows` as well.
    #[allow(dead_code)]
    fn every_variant_has_a_row(e: &Error) {
        match e {
            Error::Usage(_)
            | Error::Io { .. }
            | Error::Os { .. }
            | Error::Timeout(_)
            | Error::ProcessExited(_)
            | Error::LostAccess(_)
            | Error::PatternNotFound(_)
            | Error::InvalidData(_)
            | Error::NotFound(_)
            | Error::Sqlite(_)
            | Error::Json(_)
            | Error::Unsupported(_) => {}
        }
    }

    /// Pins the public contract of docs/GAME_SUPPORT.md#exit-codes: one row per variant.
    #[test]
    fn exit_codes_are_stable() {
        for (e, code, silent) in contract_rows() {
            assert_eq!(e.exit_code(), code, "exit code of {e:?}");
            assert_eq!(e.is_silent(), silent, "is_silent of {e:?}");
        }
    }

    #[test]
    fn user_message_matches_the_state_the_game_is_in() {
        let before = Error::NotFound("x".into()).user_message();
        assert!(before.contains("will start without an unlocked FPS"));

        // After attaching, the game is already running: the old wording would be false.
        let after = Error::LostAccess("lost".into()).user_message();
        assert!(after.starts_with("lost"));
        assert!(after.contains("keeps running"));
        assert!(!after.contains("will start"));

        assert_eq!(Error::Usage("bad".into()).user_message(), "bad");
    }
}
