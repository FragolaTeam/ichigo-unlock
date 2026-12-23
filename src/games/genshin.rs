//! Genshin Impact: attaches to `GenshinImpact.exe` and holds its in-memory FPS variable.
//!
//! The session logic (phases, retries, failure budget) lives in
//! `engine::fps_session`, where it is documented and unit-tested against a fake
//! process. This file only does the Windows-specific attach.

use crate::cli::{Options, RunArgs};
use crate::engine::fps_session::{self, Phase, Plan, Timing};
use crate::error::Result;
use crate::platform::process::wait_for_module;

const TARGET_EXE: &str = "GenshinImpact.exe";

pub fn run(options: &Options, args: &RunArgs) -> Result<()> {
    fps_session::enter(Phase::Attach);
    let (process, module_base) = wait_for_module(TARGET_EXE, options.wait_timeout)?;
    let plan = Plan {
        target_fps: args.target_fps,
        refresh_delay_ms: args.refresh_delay_ms,
        init_delay_ms: args.init_delay_ms,
    };
    fps_session::run_attached(&process, module_base, TARGET_EXE, &plan, &Timing::default())
}
