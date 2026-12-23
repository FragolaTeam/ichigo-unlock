//! User-visible output. Message boxes are only used on Windows/Wine and can be
//! disabled with `--no-dialog`.

use crate::log_warn;

#[cfg(windows)]
fn show(title: &str, text: &str, informational: bool) {
    crate::platform::dialog::message_box(title, text, informational);
}

#[cfg(not(windows))]
fn show(title: &str, text: &str, _informational: bool) {
    eprintln!("[{title}] {text}");
}

/// Warning/error notice. Always logged; shown as a dialog unless disabled.
pub fn notice(dialogs: bool, title: &str, text: &str) {
    log_warn!("{title}: {text}");
    if dialogs {
        show(title, text, false);
    }
}

/// Where informational output (`games`, `--help`, `--version`) goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum InfoSink {
    Stdout,
    Dialog,
    /// GUI build with `--no-dialog`: there is no console to print to, so nothing
    /// is shown. Use the `console` build to read help from a script.
    Silent,
}

fn info_sink(console_build: bool, windows: bool, dialogs: bool) -> InfoSink {
    if console_build || !windows {
        InfoSink::Stdout
    } else if dialogs {
        InfoSink::Dialog
    } else {
        InfoSink::Silent
    }
}

/// Output of `games` / `--help` / `--version`.
/// Console builds print to stdout; the default GUI build uses a message box.
pub fn print_info(dialogs: bool, text: &str) {
    match info_sink(cfg!(feature = "console"), cfg!(windows), dialogs) {
        InfoSink::Stdout => println!("{text}"),
        InfoSink::Dialog => show("Ichigo", text, true),
        InfoSink::Silent => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn info_sink_decision_table() {
        // (console build, windows, dialogs) -> sink
        for dialogs in [true, false] {
            assert_eq!(info_sink(true, true, dialogs), InfoSink::Stdout);
            assert_eq!(info_sink(true, false, dialogs), InfoSink::Stdout);
            assert_eq!(info_sink(false, false, dialogs), InfoSink::Stdout);
        }
        assert_eq!(info_sink(false, true, true), InfoSink::Dialog);
        assert_eq!(info_sink(false, true, false), InfoSink::Silent);
    }
}
