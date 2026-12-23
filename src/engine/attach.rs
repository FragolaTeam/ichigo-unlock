//! Vocabulary for "waiting for the game process to be ready".
//!
//! Waiting for a game is a small state machine driven by the Windows polling
//! loop in `platform/process.rs`. Naming the states lets the timeout message say
//! *where* it got stuck instead of only "did not become ready".
//!
//! ```text
//! NotRunning --process appears--> OpenFailed      (OpenProcess denied: wrong prefix, rights)
//!      |                      \--> ModuleNotReady (process open, module list still empty)
//!      |                                   \--module list ready--> ready (loop returns)
//!      \--- deadline in any state ---> Err(Error::Timeout)         exit code 3
//! ```

use crate::error::Error;

/// How far the most advanced poll got. Ordered: later variants are further along,
/// so `max` keeps the best progress seen (a game that is restarting flickers
/// between states and the *furthest* one is the useful diagnosis).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Probe {
    /// No process with that executable name was seen.
    NotRunning,
    /// The process exists but `OpenProcess` failed.
    OpenFailed,
    /// The process was opened but its module list was not available yet.
    ModuleNotReady,
}

/// Text of the timeout error. Keeps the historical prefix
/// (`<exe> did not become ready within <n> s.`) and the ` Last error: ...` suffix.
pub fn timeout_message(exe: &str, secs: u64, furthest: Probe, last_error: Option<&Error>) -> String {
    let progress = match furthest {
        Probe::NotRunning => " The process never appeared.",
        Probe::OpenFailed => "",
        Probe::ModuleNotReady => " The process was running but its module list never became available.",
    };
    let error = last_error.map(|e| format!(" Last error: {e}.")).unwrap_or_default();
    format!("{exe} did not become ready within {secs} s.{progress}{error}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn probes_are_ordered_by_progress() {
        assert!(Probe::NotRunning < Probe::OpenFailed);
        assert!(Probe::OpenFailed < Probe::ModuleNotReady);
        assert_eq!(Probe::OpenFailed.max(Probe::NotRunning), Probe::OpenFailed);
    }

    #[test]
    fn message_names_the_stage_that_was_reached() {
        let never = timeout_message("G.exe", 300, Probe::NotRunning, None);
        assert_eq!(never, "G.exe did not become ready within 300 s. The process never appeared.");

        let stuck = timeout_message("G.exe", 5, Probe::ModuleNotReady, None);
        assert!(stuck.starts_with("G.exe did not become ready within 5 s."));
        assert!(stuck.contains("module list never became available"));
    }

    #[test]
    fn open_failure_keeps_the_historical_text() {
        let e = Error::Os { context: "OpenProcess", code: 5 };
        let msg = timeout_message("G.exe", 10, Probe::OpenFailed, Some(&e));
        assert_eq!(msg, "G.exe did not become ready within 10 s. Last error: OpenProcess failed (Win32 error 5).");
    }
}
