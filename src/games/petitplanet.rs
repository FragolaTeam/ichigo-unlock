//! Petit Planet: attaches to `PetitPlanet.exe` and holds the frame rate (and, on request, VSync)
//! of its Unity player.
//!
//! The session logic (phases, retries, what is written and when) lives in
//! `engine::unity_session`, where it is documented and unit-tested against a fake process. This
//! file only does the Windows-specific attach and turns the command line into a plan.

use crate::cli::{Options, RunArgs};
use crate::engine::fps_session::{self, Phase, Plan, Timing};
use crate::engine::unity_session;
use crate::error::Result;
use crate::platform::process::wait_for_module;

const TARGET_EXE: &str = "PetitPlanet.exe";
/// The module holding Unity's frame limiter. Not the game's own executable.
const UNITY_MODULE: &str = "UnityPlayer.dll";

pub fn run(options: &Options, args: &RunArgs) -> Result<()> {
    fps_session::enter(Phase::Attach);
    // The executable's base address is not needed: the code to scan is in UnityPlayer.dll, which
    // the session looks up itself once it is loaded.
    let (process, _exe_base) = wait_for_module(TARGET_EXE, options.wait_timeout)?;
    let plan = Plan {
        target_fps: args.game.effective_fps(args.target_fps),
        refresh_delay_ms: args.refresh_delay_ms,
        init_delay_ms: args.init_delay_ms,
    };
    unity_session::run_attached(&process, TARGET_EXE, UNITY_MODULE, &plan, options.disable_vsync, &Timing::default())
}
