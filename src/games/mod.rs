//! One module per game + dispatch.

// Private on purpose: the only public entry points of this layer are `run` and
// `revert`. Per-game modules are implementation details of the dispatch.
mod wuwa;
mod wuwa_data;

#[cfg(windows)]
mod genshin;
#[cfg(windows)]
mod honkai3;
#[cfg(windows)]
mod hoyo_registry;
#[cfg(windows)]
mod petitplanet;
#[cfg(windows)]
mod starrail;

use crate::cli::{Options, RevertArgs, RunArgs};
use crate::error::{Error, Result};
use crate::game_id::GameId;
use crate::{log_debug, log_info};

/// Arguments the caller supplied that this game does not read. The positional
/// layout of `run` is fixed for launcher compatibility, so they are accepted;
/// this makes the "silently ignored" part visible in `-v` logs.
pub fn ignored_inputs(options: &Options, args: &RunArgs) -> Vec<&'static str> {
    let reads = args.game.run_inputs();
    let mut ignored = Vec::new();
    if !reads.delays && args.refresh_delay_ms != 0 {
        ignored.push("refresh_delay_ms");
    }
    if !reads.delays && args.init_delay_ms != 0 {
        ignored.push("init_delay_ms");
    }
    if !reads.game_path && args.game_path.is_some() {
        ignored.push("game_path");
    }
    if options.disable_vsync && !args.game.reads_vsync_option() {
        ignored.push("--disable-vsync");
    }
    ignored
}

pub fn run(options: &Options, args: &RunArgs) -> Result<()> {
    let ignored = ignored_inputs(options, args);
    if !ignored.is_empty() {
        log_debug!("{} does not use: {}", args.game.id(), ignored.join(", "));
    }
    match args.game {
        GameId::GenshinGlobal => genshin_run(options, args),
        GameId::StarRailGlobal => starrail_run(args),
        GameId::Honkai3Global => honkai3_run(args),
        GameId::WutheringWavesGlobal => wuwa_run(args),
        GameId::PetitPlanetGlobal => petitplanet_run(options, args),
        GameId::ZenlessGlobal => {
            log_info!("Zenless Zone Zero has a built-in unlimited FPS option; nothing to do.");
            Ok(())
        }
    }
}

/// Wuthering Waves rewrites its settings when it exits, so patching while it
/// runs is lost. Warn only (never block): the game may legitimately be starting.
#[cfg(windows)]
fn wuwa_run(args: &RunArgs) -> Result<()> {
    use crate::log_warn;
    use crate::platform::process::find_pid_by_name;
    for exe in wuwa::GAME_PROCESSES {
        if let Some(pid) = find_pid_by_name(exe) {
            log_warn!("{exe} (pid {pid}) is running; close the game first or the new FPS may be overwritten on exit");
            break;
        }
    }
    wuwa::run(args)
}
#[cfg(not(windows))]
fn wuwa_run(args: &RunArgs) -> Result<()> {
    wuwa::run(args)
}

/// Undoes what `run` leaves behind. Only Wuthering Waves keeps persistent state
/// of its own (a database trigger); the other games just hold plain values.
pub fn revert(args: &RevertArgs) -> Result<()> {
    match args.game {
        GameId::WutheringWavesGlobal => wuwa::revert(&args.game_path),
        other => Err(Error::Usage(format!(
            "revert: nothing to revert for {} (only wuwa_global leaves a persistent hook)",
            other.id()
        ))),
    }
}

#[cfg(windows)]
fn genshin_run(options: &Options, args: &RunArgs) -> Result<()> {
    genshin::run(options, args)
}
#[cfg(not(windows))]
fn genshin_run(_: &Options, _: &RunArgs) -> Result<()> {
    Err(Error::Unsupported("hk4e_global needs Windows or Wine/Proton (process memory access)"))
}

#[cfg(windows)]
fn petitplanet_run(options: &Options, args: &RunArgs) -> Result<()> {
    petitplanet::run(options, args)
}
#[cfg(not(windows))]
fn petitplanet_run(_: &Options, _: &RunArgs) -> Result<()> {
    Err(Error::Unsupported("hyg_global needs Windows or Wine/Proton (process memory access)"))
}

#[cfg(windows)]
fn starrail_run(args: &RunArgs) -> Result<()> {
    starrail::run(args)
}
#[cfg(not(windows))]
fn starrail_run(_: &RunArgs) -> Result<()> {
    Err(Error::Unsupported("hkrpg_global needs Windows or Wine/Proton (registry access)"))
}

#[cfg(windows)]
fn honkai3_run(args: &RunArgs) -> Result<()> {
    honkai3::run(args)
}
#[cfg(not(windows))]
fn honkai3_run(_: &RunArgs) -> Result<()> {
    Err(Error::Unsupported("bh3_global needs Windows or Wine/Proton (registry access)"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn args(game: GameId, refresh: u64, init: u64, path: Option<&str>) -> RunArgs {
        RunArgs {
            game,
            target_fps: 60,
            refresh_delay_ms: refresh,
            init_delay_ms: init,
            game_path: path.map(PathBuf::from),
        }
    }

    #[test]
    fn reports_only_what_the_game_does_not_read() {
        let o = Options::default();
        assert!(ignored_inputs(&o, &args(GameId::GenshinGlobal, 200, 5000, None)).is_empty());
        assert_eq!(ignored_inputs(&o, &args(GameId::GenshinGlobal, 0, 0, Some("/p"))), ["game_path"]);
        assert_eq!(
            ignored_inputs(&o, &args(GameId::StarRailGlobal, 200, 5000, None)),
            ["refresh_delay_ms", "init_delay_ms"]
        );
        assert!(ignored_inputs(&o, &args(GameId::WutheringWavesGlobal, 0, 0, Some("/p"))).is_empty());
        assert!(ignored_inputs(&o, &args(GameId::ZenlessGlobal, 0, 0, None)).is_empty());
        assert!(ignored_inputs(&o, &args(GameId::PetitPlanetGlobal, 200, 5000, None)).is_empty());
        assert_eq!(ignored_inputs(&o, &args(GameId::PetitPlanetGlobal, 0, 0, Some("/p"))), ["game_path"]);
    }

    #[test]
    fn genshin_and_petit_planet_accept_the_same_command_line() {
        // One launcher template (`--disable-vsync run <id> <fps> 200 5000`) must fit both games.
        let o = Options { disable_vsync: true, ..Options::default() };
        let (genshin, petit) = (GameId::GenshinGlobal, GameId::PetitPlanetGlobal);
        assert_eq!(genshin.run_inputs(), petit.run_inputs());
        assert!(genshin.run_inputs().delays);
        assert!(ignored_inputs(&o, &args(petit, 200, 5000, None)).is_empty());
        // Genshin only ignores the VSync option, which is what makes the shared template safe.
        assert_eq!(ignored_inputs(&o, &args(genshin, 200, 5000, None)), ["--disable-vsync"]);
    }

    #[test]
    fn disable_vsync_is_reported_for_games_that_do_not_read_it() {
        let o = Options { disable_vsync: true, ..Options::default() };
        assert!(ignored_inputs(&o, &args(GameId::PetitPlanetGlobal, 0, 0, None)).is_empty());
        for game in GameId::ALL.into_iter().filter(|g| !g.reads_vsync_option()) {
            assert!(ignored_inputs(&o, &args(game, 0, 0, None)).contains(&"--disable-vsync"), "{}", game.id());
        }
        // Without the flag nothing is reported.
        assert!(ignored_inputs(&Options::default(), &args(GameId::StarRailGlobal, 0, 0, None)).is_empty());
    }
}
