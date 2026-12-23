//! Hand-written argument parser (no `clap`: smaller binary, faster build, no
//! proc-macro supply chain). The positional layout of `run` is a stable contract:
//! launchers call it, so new options are flags and never new positions.

use std::path::PathBuf;
use std::str::FromStr;
use std::time::Duration;

use crate::error::{Error, Result};
use crate::game_id::GameId;

pub const DEFAULT_WAIT_TIMEOUT_SECS: u64 = 300;
pub const MIN_REFRESH_MS: u64 = 10;
pub const MAX_REFRESH_MS: u64 = 60_000;
pub const MAX_INIT_DELAY_MS: u64 = 600_000;

pub const HELP: &str = "\
Ichigo - FPS unlocker for anime-style games (Wine/Proton friendly)

USAGE:
    ichigo-unlock [OPTIONS] games
    ichigo-unlock [OPTIONS] run <game_id> <target_fps> [refresh_delay_ms] [init_delay_ms] [game_path]
    ichigo-unlock [OPTIONS] revert <game_id> <game_path>

ARGUMENTS:
    game_id            see `games`
    target_fps         FPS to apply (must be > 0)
    refresh_delay_ms   Genshin, Petit Planet: re-apply every N ms while the game runs (0 = once, default 0)
    init_delay_ms      Genshin, Petit Planet: wait N ms after the process appears before scanning (default 0)
    game_path          Wuthering Waves only: game install directory
    revert             Wuthering Waves only: remove the FPS-lock trigger Ichigo left in the
                       game's database, so the game can change its frame rate again

OPTIONS:
        --log <file>          append log output to <file>
    -v, --verbose             enable debug logging
        --no-dialog           never show message boxes (headless / launcher use)
        --wait-timeout <s>    seconds to wait for the game process (default 300, 0 = forever)
        --disable-vsync       Petit Planet only: also hold VSync off, so the frame rate can go above
                              the monitor's refresh rate
    -h, --help                show this help
    -V, --version             show version
";

#[derive(Debug, Clone)]
pub struct Options {
    pub log_file: Option<PathBuf>,
    pub verbose: bool,
    pub dialogs: bool,
    pub wait_timeout: Option<Duration>,
    /// `--disable-vsync`. Only games where `GameId::reads_vsync_option` is true use it; for the rest it
    /// is accepted and ignored (logged with `-v`).
    pub disable_vsync: bool,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            log_file: None,
            verbose: false,
            dialogs: true,
            wait_timeout: Some(Duration::from_secs(DEFAULT_WAIT_TIMEOUT_SECS)),
            disable_vsync: false,
        }
    }
}

#[derive(Debug, Clone)]
pub struct RunArgs {
    pub game: GameId,
    pub target_fps: u32,
    pub refresh_delay_ms: u64,
    pub init_delay_ms: u64,
    /// `None` when the argument is absent or an empty string (launchers pass
    /// `""` for games that do not need it). Whether a game *requires* it is
    /// `GameId::run_inputs`; the game module reports the missing value.
    pub game_path: Option<PathBuf>,
}

#[derive(Debug, Clone)]
pub struct RevertArgs {
    pub game: GameId,
    pub game_path: PathBuf,
}

#[derive(Debug)]
pub enum Command {
    Games,
    Help,
    Version,
    Run(RunArgs),
    Revert(RevertArgs),
}

#[derive(Debug)]
pub struct Cli {
    pub options: Options,
    pub command: Command,
}

fn usage(msg: impl Into<String>) -> Error {
    Error::Usage(format!("{}\nTry `ichigo-unlock --help`.", msg.into()))
}

fn parse_num<T: FromStr>(name: &str, raw: &str) -> Result<T> {
    raw.trim().parse::<T>().map_err(|_| usage(format!("invalid value for {name}: '{raw}'")))
}

/// Whether message boxes are allowed, decided *without* needing a successful
/// parse: a usage error must still honour `--no-dialog`. It follows `parse`'s
/// tokenisation: `--` ends option parsing and `--log` / `--wait-timeout`
/// consume the next token as their value. A test keeps the two in agreement.
pub fn dialogs_requested(args: &[String]) -> bool {
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--" => return true,
            "--no-dialog" => return false,
            "--log" | "--wait-timeout" => {
                it.next();
            }
            _ => {}
        }
    }
    true
}

pub fn parse<I, S>(args: I) -> Result<Cli>
where
    I: IntoIterator<Item = S>,
    S: Into<String>,
{
    let mut it = args.into_iter().map(|s| -> String { s.into() });
    let mut options = Options::default();
    let mut positional: Vec<String> = Vec::new();
    let (mut help, mut version, mut literal) = (false, false, false);

    while let Some(arg) = it.next() {
        if literal || !arg.starts_with('-') || arg == "-" {
            positional.push(arg);
            continue;
        }
        match arg.as_str() {
            "--" => literal = true,
            "-h" | "--help" => help = true,
            "-V" | "--version" => version = true,
            "-v" | "--verbose" => options.verbose = true,
            "--no-dialog" => options.dialogs = false,
            "--disable-vsync" => options.disable_vsync = true,
            "--log" => {
                let v = it.next().ok_or_else(|| usage("--log requires a file path"))?;
                options.log_file = Some(PathBuf::from(v));
            }
            "--wait-timeout" => {
                let v = it.next().ok_or_else(|| usage("--wait-timeout requires a number of seconds"))?;
                let secs: u64 = parse_num("--wait-timeout", &v)?;
                options.wait_timeout = if secs == 0 { None } else { Some(Duration::from_secs(secs)) };
            }
            other => return Err(usage(format!("unknown option '{other}'"))),
        }
    }

    if help {
        return Ok(Cli { options, command: Command::Help });
    }
    if version {
        return Ok(Cli { options, command: Command::Version });
    }

    let mut pos = positional.into_iter();
    let command = match pos.next().as_deref() {
        None => return Err(usage("no subcommand specified")),
        Some("games") => Command::Games,
        Some("help") => Command::Help,
        Some("version") => Command::Version,
        Some("run") => {
            let game_raw = pos.next().ok_or_else(|| usage("run: missing <game_id>"))?;
            let game = GameId::parse(&game_raw)
                .ok_or_else(|| usage(format!("run: unknown game id '{game_raw}' (see `games`)")))?;
            let fps_raw = pos.next().ok_or_else(|| usage("run: missing <target_fps>"))?;
            let target_fps: u32 = parse_num("target_fps", &fps_raw)?;
            if target_fps == 0 {
                return Err(usage("run: target_fps must be greater than 0"));
            }
            let refresh_delay_ms = match pos.next() {
                Some(s) => parse_num::<u64>("refresh_delay_ms", &s)?,
                None => 0,
            };
            let init_delay_ms = match pos.next() {
                Some(s) => parse_num::<u64>("init_delay_ms", &s)?,
                None => 0,
            };
            let game_path = pos.next().filter(|p| !p.is_empty()).map(PathBuf::from);
            if pos.next().is_some() {
                return Err(usage("run: too many arguments"));
            }
            Command::Run(RunArgs {
                game,
                target_fps,
                refresh_delay_ms: if refresh_delay_ms == 0 {
                    0
                } else {
                    refresh_delay_ms.clamp(MIN_REFRESH_MS, MAX_REFRESH_MS)
                },
                init_delay_ms: init_delay_ms.min(MAX_INIT_DELAY_MS),
                game_path,
            })
        }
        Some("revert") => {
            let game_raw = pos.next().ok_or_else(|| usage("revert: missing <game_id>"))?;
            let game = GameId::parse(&game_raw)
                .ok_or_else(|| usage(format!("revert: unknown game id '{game_raw}' (see `games`)")))?;
            let game_path = pos.next().ok_or_else(|| usage("revert: missing <game_path>"))?;
            if pos.next().is_some() {
                return Err(usage("revert: too many arguments"));
            }
            Command::Revert(RevertArgs { game, game_path: PathBuf::from(game_path) })
        }
        Some(other) => return Err(usage(format!("unknown subcommand '{other}'"))),
    };
    Ok(Cli { options, command })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(args: &[&str]) -> Result<Cli> {
        parse(args.iter().map(|s| s.to_string()))
    }

    #[test]
    fn parses_full_run_command() {
        let cli = p(&["run", "hk4e_global", "144", "200", "5000", "/games/x"]).unwrap();
        match cli.command {
            Command::Run(r) => {
                assert_eq!(r.game, GameId::GenshinGlobal);
                assert_eq!(r.target_fps, 144);
                assert_eq!(r.refresh_delay_ms, 200);
                assert_eq!(r.init_delay_ms, 5000);
                assert_eq!(r.game_path, Some(PathBuf::from("/games/x")));
            }
            _ => panic!("expected run"),
        }
    }

    #[test]
    fn optional_trailing_arguments_default() {
        let cli = p(&["run", "hkrpg_global", "120"]).unwrap();
        match cli.command {
            Command::Run(r) => {
                assert_eq!((r.refresh_delay_ms, r.init_delay_ms), (0, 0));
                assert_eq!(r.game_path, None);
            }
            _ => panic!(),
        }
    }

    #[test]
    fn empty_game_path_means_absent() {
        match p(&["run", "hk4e_global", "60", "100", "0", ""]).unwrap().command {
            Command::Run(r) => assert_eq!(r.game_path, None),
            _ => panic!("expected run"),
        }
    }

    #[test]
    fn refresh_delay_is_clamped() {
        let cli = p(&["run", "hk4e_global", "60", "1", "0"]).unwrap();
        if let Command::Run(r) = cli.command {
            assert_eq!(r.refresh_delay_ms, MIN_REFRESH_MS);
        }
        let cli = p(&["run", "hk4e_global", "60", "999999999", "0"]).unwrap();
        if let Command::Run(r) = cli.command {
            assert_eq!(r.refresh_delay_ms, MAX_REFRESH_MS);
        }
    }

    #[test]
    fn rejects_bad_input() {
        assert!(p(&[]).is_err());
        assert!(p(&["run"]).is_err());
        assert!(p(&["run", "bogus", "60"]).is_err());
        assert!(p(&["run", "hk4e_global", "0"]).is_err());
        assert!(p(&["run", "hk4e_global", "abc"]).is_err());
        assert!(p(&["run", "hk4e_global", "60", "0", "0", "p", "extra"]).is_err());
        assert!(p(&["--nope", "games"]).is_err());
        assert!(p(&["--log"]).is_err());
    }

    #[test]
    fn options_can_appear_anywhere() {
        let cli = p(&["--no-dialog", "run", "wuwa_global", "120", "--log", "x.log", "-v", "0", "0", "/p"]).unwrap();
        assert!(!cli.options.dialogs);
        assert!(cli.options.verbose);
        assert_eq!(cli.options.log_file, Some(PathBuf::from("x.log")));
    }

    #[test]
    fn disable_vsync_is_a_flag_that_can_appear_anywhere() {
        assert!(!p(&["run", "hyg_global", "144"]).unwrap().options.disable_vsync);
        for args in [
            &["--disable-vsync", "run", "hyg_global", "144"][..],
            &["run", "hyg_global", "144", "200", "--disable-vsync", "0"][..],
        ] {
            let cli = p(args).unwrap();
            assert!(cli.options.disable_vsync, "{args:?}");
            assert!(matches!(cli.command, Command::Run(_)));
        }
        // It is a flag, not an option with a value: the next token stays positional.
        match p(&["--disable-vsync", "games"]).unwrap().command {
            Command::Games => {}
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn wait_timeout_zero_means_forever() {
        let cli = p(&["--wait-timeout", "0", "games"]).unwrap();
        assert_eq!(cli.options.wait_timeout, None);
    }

    #[test]
    fn dialogs_requested_agrees_with_parse() {
        let cases: &[&[&str]] = &[
            &["games"],
            &["--no-dialog", "games"],
            &["games", "--no-dialog"],
            &["--log", "x.log", "run", "hk4e_global", "60"],
            &["--wait-timeout", "5", "--no-dialog", "run", "hk4e_global", "60"],
            &["run", "wuwa_global", "60", "0", "0", "--no-dialog", "/p"],
            &["--log", "--no-dialog", "games"], // the file is *named* --no-dialog
            &["games", "--", "--no-dialog"],
            &["--disable-vsync", "--no-dialog", "run", "hyg_global", "144"],
        ];
        for case in cases {
            let owned: Vec<String> = case.iter().map(|s| s.to_string()).collect();
            if let Ok(cli) = parse(owned.clone()) {
                assert_eq!(dialogs_requested(&owned), cli.options.dialogs, "{case:?}");
            }
        }
    }

    #[test]
    fn dialogs_requested_survives_usage_errors() {
        let a = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        // Parse fails (unknown game) but the user asked for silence.
        assert!(!dialogs_requested(&a(&["--no-dialog", "run", "bogus", "60"])));
        // After `--` the token is a positional argument, not the flag.
        assert!(dialogs_requested(&a(&["--", "--no-dialog"])));
        // A value of --log is a file name, not the flag.
        assert!(dialogs_requested(&a(&["--log", "--no-dialog"])));
    }

    #[test]
    fn parses_revert() {
        match p(&["revert", "wuwa_global", "/games/w"]).unwrap().command {
            Command::Revert(r) => {
                assert_eq!(r.game, GameId::WutheringWavesGlobal);
                assert_eq!(r.game_path, PathBuf::from("/games/w"));
            }
            _ => panic!("expected revert"),
        }
        assert!(p(&["revert"]).is_err());
        assert!(p(&["revert", "wuwa_global"]).is_err());
        assert!(p(&["revert", "bogus", "/p"]).is_err());
        assert!(p(&["revert", "wuwa_global", "/p", "extra"]).is_err());
    }

    /// HELP is the user-facing contract of the parser: every option and subcommand
    /// `parse` accepts must be described, and the documented default must be the real one.
    #[test]
    fn help_describes_what_the_parser_accepts() {
        for token in [
            "--log",
            "-v",
            "--verbose",
            "--no-dialog",
            "--wait-timeout",
            "--disable-vsync",
            "-h",
            "--help",
            "-V",
            "--version",
        ] {
            assert!(HELP.contains(token), "HELP does not mention {token}");
        }
        for sub in ["games", "run <game_id>", "revert <game_id>"] {
            assert!(HELP.contains(sub), "HELP does not mention `{sub}`");
        }
        assert!(HELP.contains(&format!("default {DEFAULT_WAIT_TIMEOUT_SECS}")), "HELP states another default timeout");
        assert_eq!(Options::default().wait_timeout, Some(Duration::from_secs(DEFAULT_WAIT_TIMEOUT_SECS)));
        for g in GameId::ALL {
            assert!(parse(["run", g.id(), "60"]).is_ok(), "{} is listed by `games` but `run` rejects it", g.id());
        }
    }

    #[test]
    fn help_and_version() {
        assert!(matches!(p(&["--help"]).unwrap().command, Command::Help));
        assert!(matches!(p(&["-V"]).unwrap().command, Command::Version));
        assert!(matches!(p(&["games"]).unwrap().command, Command::Games));
    }
}
