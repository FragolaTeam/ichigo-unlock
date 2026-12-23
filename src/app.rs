//! Top-level orchestration: parse -> init logging -> dispatch -> report.

use crate::cli::{self, Command, HELP};
use crate::error::Error;
use crate::game_id::GameId;
use crate::{games, log_error, log_info, logging, ui};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const NOTICE_TITLE: &str = "Ichigo notice";

fn games_text() -> String {
    let mut s = String::from("Available game IDs:\n");
    for g in GameId::ALL {
        s.push_str(&format!(" - {} = {}\n", g.display_name(), g.id()));
    }
    s
}

/// Runs the program and returns the process exit code.
pub fn run<I, S>(args: I) -> i32
where
    I: IntoIterator<Item = S>,
    S: Into<String>,
{
    let args: Vec<String> = args.into_iter().map(Into::into).collect();
    let dialogs = cli::dialogs_requested(&args);

    let cli = match cli::parse(args) {
        Ok(c) => c,
        Err(e) => {
            ui::notice(dialogs, NOTICE_TITLE, &e.to_string());
            return e.exit_code();
        }
    };

    logging::init(cli.options.log_file.as_deref(), cli.options.verbose);
    std::panic::set_hook(Box::new(|info| {
        log_error!("internal error: {info}");
    }));

    match cli.command {
        Command::Help => {
            ui::print_info(cli.options.dialogs, HELP);
            0
        }
        Command::Version => {
            ui::print_info(cli.options.dialogs, &format!("ichigo-unlock {VERSION}"));
            0
        }
        Command::Games => {
            ui::print_info(cli.options.dialogs, &games_text());
            0
        }
        Command::Revert(args) => {
            log_info!("Ichigo {VERSION}: revert game={}", args.game.id());
            match games::revert(&args) {
                Ok(()) => 0,
                // `user_message` describes a failed *run* ("the game will start
                // without an unlocked FPS"), which is untrue for `revert`.
                Err(e) => report(&cli.options, &e, e.to_string()),
            }
        }
        Command::Run(args) => {
            log_info!(
                "Ichigo {VERSION}: game={} fps={} refresh={}ms init={}ms",
                args.game.id(),
                args.target_fps,
                args.refresh_delay_ms,
                args.init_delay_ms
            );
            match games::run(&cli.options, &args) {
                Ok(()) => 0,
                Err(e) => report(&cli.options, &e, e.user_message()),
            }
        }
    }
}

/// Logs the error, shows `user_text` unless the error is silent, and returns
/// the exit code (the only place that maps an error to the process outcome).
fn report(options: &cli::Options, e: &Error, user_text: String) -> i32 {
    log_error!("{e}");
    if !e.is_silent() {
        ui::notice(options.dialogs, NOTICE_TITLE, &user_text);
    }
    e.exit_code()
}
