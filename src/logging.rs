//! Minimal dependency-free logger: stderr + optional append-only log file.

use std::fmt;
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

const MAX_LOG_BYTES: u64 = 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Debug,
    Info,
    Warn,
    Error,
}

impl Level {
    fn as_str(self) -> &'static str {
        match self {
            Level::Debug => "DEBUG",
            Level::Info => "INFO",
            Level::Warn => "WARN",
            Level::Error => "ERROR",
        }
    }
}

struct Logger {
    start: Instant,
    verbose: bool,
    file: Mutex<Option<File>>,
}

static LOGGER: OnceLock<Logger> = OnceLock::new();

/// Opens the log file: append, or truncate first if it grew beyond 1 MiB.
fn open_log(p: &Path) -> std::io::Result<File> {
    let too_big = std::fs::metadata(p).map(|m| m.len() > MAX_LOG_BYTES).unwrap_or(false);
    let mut opts = OpenOptions::new();
    opts.create(true);
    if too_big {
        opts.write(true).truncate(true);
    } else {
        opts.append(true);
    }
    opts.open(p)
}

/// Initialise once (a second call is ignored). Until then every log call is
/// dropped. If the log file cannot be opened the run continues with stderr
/// only, and says so.
pub fn init(path: Option<&Path>, verbose: bool) {
    let mut open_error = None;
    let file = path.and_then(|p| match open_log(p) {
        Ok(f) => Some(f),
        Err(e) => {
            open_error = Some(format!("cannot open log file {}: {e}; logging to stderr only", p.display()));
            None
        }
    });
    let _ = LOGGER.set(Logger { start: Instant::now(), verbose, file: Mutex::new(file) });
    if let Some(msg) = open_error {
        log(Level::Warn, format_args!("{msg}"));
    }
}

pub fn log(level: Level, args: fmt::Arguments<'_>) {
    let Some(l) = LOGGER.get() else { return };
    if level == Level::Debug && !l.verbose {
        return;
    }
    let line = format!("[{:>9.3}s] {:<5} {}\n", l.start.elapsed().as_secs_f64(), level.as_str(), args);
    let _ = std::io::stderr().write_all(line.as_bytes());
    if let Ok(mut guard) = l.file.lock() {
        if let Some(f) = guard.as_mut() {
            let _ = f.write_all(line.as_bytes());
        }
    }
}

#[macro_export]
macro_rules! log_debug { ($($arg:tt)*) => { $crate::logging::log($crate::logging::Level::Debug, format_args!($($arg)*)) }; }
#[macro_export]
macro_rules! log_info { ($($arg:tt)*) => { $crate::logging::log($crate::logging::Level::Info, format_args!($($arg)*)) }; }
#[macro_export]
macro_rules! log_warn { ($($arg:tt)*) => { $crate::logging::log($crate::logging::Level::Warn, format_args!($($arg)*)) }; }
#[macro_export]
macro_rules! log_error { ($($arg:tt)*) => { $crate::logging::log($crate::logging::Level::Error, format_args!($($arg)*)) }; }

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("ichigo_log_{}_{}", std::process::id(), name))
    }

    #[test]
    fn small_log_is_appended_to() {
        let p = temp("small.log");
        std::fs::write(&p, "old\n").unwrap();
        writeln!(open_log(&p).unwrap(), "new").unwrap();
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "old\nnew\n");
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn oversized_log_is_truncated() {
        let p = temp("big.log");
        std::fs::write(&p, vec![b'x'; MAX_LOG_BYTES as usize + 1]).unwrap();
        drop(open_log(&p).unwrap());
        assert_eq!(std::fs::metadata(&p).unwrap().len(), 0);
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn unopenable_log_is_an_error_not_a_panic() {
        assert!(open_log(&std::env::temp_dir()).is_err()); // a directory
    }
}
