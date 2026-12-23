//! The Petit Planet FPS session: the Unity counterpart of `fps_session`'s Genshin flow.
//!
//! ```text
//!  Attach ──▶ InitDelay ──▶ Locate ──found──▶ Write ──refresh_delay_ms == 0──▶ Done   (one-shot)
//!  (games/)      │ exit → 5    │ UnityPlayer.dll not loaded / signature not found:     │ > 0
//!                ▼             │ retried every `locate_step_ms` for `locate_window`    ▼
//!             (silent)         │ window over → NotFound (3) or PatternNotFound (4)  Refresh ──exit──▶ Done
//!                              │ exit → 5 (silent)                                     │ `max_failures` bad ticks
//!                                                                                       ▼
//!                                                                              Error::LostAccess (1)
//! ```
//!
//! Same phases, retry window, failure budget and error codes as Genshin (see
//! `engine::fps_session`, whose loops are reused as they are). What differs:
//!
//! * the code to scan lives in `UnityPlayer.dll`, not in the game's own executable, and that
//!   module may not be loaded yet when the process first appears, so it is looked up again on
//!   every locate attempt ([`ModuleLookup`]);
//! * there is no "first write is 60" rule: the value written is the one the caller passes;
//! * optionally (`disable_vsync`) the VSync values are held at 0 too. They sit
//!   behind pointers that the game rebuilds, so every tick walks them again and skips what is
//!   not there at that moment.

use super::fps_session::{
    enter, hold_until_exit, locate_retrying, millis, wait_init_delay, GameProcess, Phase, Plan, Timing,
};
use super::unity_locator::{locate_unity_targets, UnityTargets};
use crate::error::{Error, Result};
use crate::{log_info, log_warn};

/// Finds a module of the game process by name. Implemented by `platform::process::RemoteProcess`.
pub trait ModuleLookup {
    /// Base address of the loaded module `name`, or `None` if it is not (yet) loaded.
    fn module_base(&self, name: &str) -> Option<usize>;
}

/// What a tick holds: `Plan::target_fps` (already limited to what the game accepts, see
/// `GameId::effective_fps`) and, if asked, VSync at 0 so the frame rate can go above the
/// monitor's refresh rate.
#[derive(Debug, Clone, Copy)]
struct Request {
    fps: u32,
    disable_vsync: bool,
}

fn locate<P: GameProcess + ModuleLookup>(process: &P, unity_module: &str) -> Result<UnityTargets> {
    let base = process
        .module_base(unity_module)
        .ok_or_else(|| Error::NotFound(format!("{unity_module} is not loaded in the game process")))?;
    locate_unity_targets(process, base)
}

/// Brings every value we hold to the wanted one, writing only what differs. Optional parts
/// that cannot be reached at the moment are skipped, not counted as failures.
fn apply<P: GameProcess>(process: &P, targets: &UnityTargets, request: &Request) -> Result<()> {
    let fps = targets.target_frame_rate;
    if process.read_u32_at(fps) != Some(request.fps) {
        process.write_u32(fps, request.fps)?;
    }
    if request.disable_vsync {
        for slot in targets.vsync_slots(process) {
            if process.read_u32_at(slot) != Some(0) {
                process.write_u32(slot, 0)?;
            }
        }
    }
    Ok(())
}

/// Runs `InitDelay -> Locate -> Write -> (Refresh)` on an already attached Unity game process.
pub fn run_attached<P: GameProcess + ModuleLookup>(
    process: &P,
    exe: &str,
    unity_module: &str,
    plan: &Plan,
    disable_vsync: bool,
    timing: &Timing,
) -> Result<()> {
    let request = Request { fps: plan.target_fps, disable_vsync };
    wait_init_delay(process, plan, exe)?;

    enter(Phase::Locate);
    let targets = locate_retrying(process, exe, timing, || locate(process, unity_module))?;
    log_info!(
        "targetFrameRate at 0x{:X} (current value: {:?})",
        targets.target_frame_rate,
        process.read_u32_at(targets.target_frame_rate)
    );
    if request.disable_vsync && !targets.has_vsync_control() {
        log_warn!("VSync signatures not found: the frame rate is applied, but VSync is left as the game set it");
    }

    enter(Phase::Write);
    apply(process, &targets, &request)?;

    if plan.refresh_delay_ms == 0 {
        log_info!("one-shot mode: done");
        return Ok(());
    }

    enter(Phase::Refresh);
    hold_until_exit(process, millis(plan.refresh_delay_ms), exe, timing.max_failures, || {
        apply(process, &targets, &request).is_ok()
    })
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};
    use std::collections::VecDeque;
    use std::time::Duration;

    use super::*;
    use crate::engine::memory::mock::MockMemory;
    use crate::engine::memory::MemoryReader;
    use crate::engine::unity_locator::fixture::*;

    const EXE: &str = "Game.exe";
    const MODULE: &str = "UnityPlayer.dll";

    /// A change the fake game makes at the start of a `wait_exit` call.
    type Step = Box<dyn Fn(&MockMemory)>;

    struct Fake {
        mem: MockMemory,
        waits: Cell<u32>,
        /// `wait_exit` reports an exit on this call (1-based).
        exits_on_wait: u32,
        /// `module_base` answers `None` until this many lookups happened (module still loading).
        module_after: u32,
        lookups: Cell<u32>,
        script: RefCell<VecDeque<Step>>,
        writes_fail: Cell<bool>,
        writes: RefCell<Vec<(usize, u32)>>,
    }

    impl Fake {
        fn new() -> Self {
            Fake::with(image(Parts::ALL))
        }
        fn with(mem: MockMemory) -> Self {
            Fake {
                mem,
                waits: Cell::new(0),
                exits_on_wait: u32::MAX,
                module_after: 0,
                lookups: Cell::new(0),
                script: RefCell::new(VecDeque::new()),
                writes_fail: Cell::new(false),
                writes: RefCell::new(Vec::new()),
            }
        }
        fn script(self, steps: Vec<Step>) -> Self {
            *self.script.borrow_mut() = steps.into();
            self
        }
        fn value(&self, address: usize) -> u32 {
            self.mem.read_u32_at(address).unwrap()
        }
        fn written(&self) -> Vec<(usize, u32)> {
            self.writes.borrow().clone()
        }
    }

    impl MemoryReader for Fake {
        fn read_memory(&self, address: usize, buf: &mut [u8]) -> usize {
            self.mem.read_memory(address, buf)
        }
    }

    impl ModuleLookup for Fake {
        fn module_base(&self, name: &str) -> Option<usize> {
            assert_eq!(name, MODULE);
            let n = self.lookups.get() + 1;
            self.lookups.set(n);
            (n > self.module_after).then_some(BASE)
        }
    }

    impl GameProcess for Fake {
        fn wait_exit(&self, ms: u32) -> bool {
            let n = self.waits.get() + 1;
            self.waits.set(n);
            if n >= self.exits_on_wait {
                return true;
            }
            if let Some(step) = self.script.borrow_mut().pop_front() {
                step(&self.mem);
            }
            std::thread::sleep(Duration::from_millis(u64::from(ms.min(2))));
            false
        }

        fn write_u32(&self, address: usize, value: u32) -> Result<()> {
            let allowed = [TARGET_FPS, ACTIVE_VSYNC_COUNT, DEVICE_SYNC_INTERVAL];
            assert!(allowed.contains(&address), "stray write to 0x{address:X}");
            if self.writes_fail.get() {
                return Err(Error::Os { context: "WriteProcessMemory", code: 299 });
            }
            assert!(self.mem.write(address, &value.to_le_bytes()));
            self.writes.borrow_mut().push((address, value));
            Ok(())
        }
    }

    fn fast(max_failures: u32) -> Timing {
        Timing { locate_window: Duration::from_millis(60), locate_step_ms: 1, max_failures }
    }

    fn plan(fps: u32, refresh: u64, init: u64) -> Plan {
        Plan { target_fps: fps, refresh_delay_ms: refresh, init_delay_ms: init }
    }

    fn request(fps: u32, disable_vsync: bool) -> Request {
        Request { fps, disable_vsync }
    }

    fn run(p: &Fake, refresh: u64, init: u64, req: Request, max_failures: u32) -> Result<()> {
        run_attached(p, EXE, MODULE, &plan(req.fps, refresh, init), req.disable_vsync, &fast(max_failures))
    }

    #[test]
    fn one_shot_writes_the_frame_rate_and_leaves_vsync_alone_by_default() {
        let p = Fake::new();
        run(&p, 0, 0, request(144, false), 3).unwrap();
        assert_eq!(p.written(), [(TARGET_FPS, 144)]);
        assert_eq!((p.value(ACTIVE_VSYNC_COUNT), p.value(DEVICE_SYNC_INTERVAL)), (1, 1));
        assert_eq!(p.waits.get(), 0, "no delay, no refresh: it must not wait at all");
    }

    #[test]
    fn one_shot_with_vsync_off_zeroes_both_copies() {
        let p = Fake::new();
        run(&p, 0, 0, request(240, true), 3).unwrap();
        assert_eq!(p.value(TARGET_FPS), 240);
        assert_eq!((p.value(ACTIVE_VSYNC_COUNT), p.value(DEVICE_SYNC_INTERVAL)), (0, 0));
    }

    #[test]
    fn a_value_already_in_place_is_not_written_again() {
        let p = Fake::new();
        p.mem.write(TARGET_FPS, &144u32.to_le_bytes());
        p.mem.write(ACTIVE_VSYNC_COUNT, &0u32.to_le_bytes());
        p.mem.write(DEVICE_SYNC_INTERVAL, &0u32.to_le_bytes());
        run(&p, 0, 0, request(144, true), 3).unwrap();
        assert!(p.written().is_empty());
    }

    #[test]
    fn refresh_puts_back_what_the_game_resets() {
        let reset_fps: Step = Box::new(|m| {
            m.write(TARGET_FPS, &30u32.to_le_bytes());
        });
        // Loading into the world: the game turns VSync on again in both places.
        let reset_vsync: Step = Box::new(|m| {
            m.write(ACTIVE_VSYNC_COUNT, &1u32.to_le_bytes());
            m.write(DEVICE_SYNC_INTERVAL, &2u32.to_le_bytes());
        });
        let mut p = Fake::new().script(vec![reset_fps, Box::new(|_| {}), reset_vsync]);
        p.exits_on_wait = 5;
        run(&p, 1, 0, request(144, true), 3).unwrap();
        assert_eq!(
            p.written(),
            [
                (TARGET_FPS, 144),
                (ACTIVE_VSYNC_COUNT, 0),
                (DEVICE_SYNC_INTERVAL, 0),
                (TARGET_FPS, 144),
                (ACTIVE_VSYNC_COUNT, 0),
                (DEVICE_SYNC_INTERVAL, 0),
            ]
        );
    }

    #[test]
    fn refresh_never_touches_vsync_unless_asked() {
        let turn_vsync_on: Step = Box::new(|m| {
            m.write(ACTIVE_VSYNC_COUNT, &1u32.to_le_bytes());
        });
        let mut p = Fake::new().script(vec![turn_vsync_on]);
        p.exits_on_wait = 4;
        run(&p, 1, 0, request(144, false), 3).unwrap();
        assert!(p.written().iter().all(|(address, _)| *address == TARGET_FPS));
    }

    #[test]
    fn a_missing_graphics_device_is_not_a_failure() {
        // The device goes away (null state pointer) and the quality settings are being rebuilt
        // (null levels array): nothing to hold at that moment, and no budget spent.
        let gone: Step = Box::new(|m| {
            m.write(DEVICE_STATE_GLOBAL, &0u64.to_le_bytes());
            m.write(SETTINGS + LEVELS_AT, &0u64.to_le_bytes());
        });
        let mut p = Fake::new().script(vec![gone]);
        p.exits_on_wait = 12;
        run(&p, 1, 0, request(144, true), 2).unwrap();
    }

    #[test]
    fn vsync_request_without_signatures_still_applies_the_frame_rate() {
        let p = Fake::with(image(Parts { vsync: false, device: false, ..Parts::ALL }));
        run(&p, 0, 0, request(120, true), 3).unwrap();
        assert_eq!(p.written(), [(TARGET_FPS, 120)]);
    }

    #[test]
    fn locate_waits_for_the_unity_module_to_load() {
        let mut p = Fake::new();
        p.module_after = 3;
        run(&p, 0, 0, request(144, false), 3).unwrap();
        assert_eq!(p.lookups.get(), 4);
        assert!(p.waits.get() >= 3);
        assert_eq!(p.written(), [(TARGET_FPS, 144)]);
    }

    #[test]
    fn a_module_that_never_loads_is_not_found_exit_3_and_nothing_is_written() {
        let mut p = Fake::new();
        p.module_after = u32::MAX;
        let e = run(&p, 0, 0, request(144, true), 3).unwrap_err();
        assert!(matches!(e, Error::NotFound(_)), "{e:?}");
        assert_eq!(e.exit_code(), 3);
        assert!(p.written().is_empty());
    }

    #[test]
    fn an_outdated_signature_is_pattern_not_found_exit_4_and_nothing_is_written() {
        let p = Fake::with(image(Parts { reader_a: false, ..Parts::ALL }));
        let e = run(&p, 0, 0, request(144, true), 3).unwrap_err();
        assert!(matches!(e, Error::PatternNotFound(_)), "{e:?}");
        assert_eq!(e.exit_code(), 4);
        assert!(p.written().is_empty());
    }

    #[test]
    fn game_exit_while_locating_is_silent_exit_5() {
        let mut p = Fake::new();
        p.module_after = u32::MAX;
        p.exits_on_wait = 2;
        let e = run_attached(&p, EXE, MODULE, &plan(144, 0, 0), false, &Timing::default()).unwrap_err();
        assert!(e.is_silent());
        assert_eq!(e.exit_code(), 5);
    }

    #[test]
    fn init_delay_is_one_wait_before_the_single_scan() {
        let p = Fake::new();
        run(&p, 0, 5000, request(144, false), 3).unwrap();
        assert_eq!(p.waits.get(), 1, "the delay is one wait; no second scan follows it");
        assert_eq!(p.lookups.get(), 1);
        assert_eq!(p.written(), [(TARGET_FPS, 144)]);
    }

    #[test]
    fn game_exit_during_the_init_delay_is_silent_exit_5() {
        let mut p = Fake::new();
        p.exits_on_wait = 1;
        let e = run(&p, 0, 5000, request(144, false), 3).unwrap_err();
        assert_eq!(e.exit_code(), 5);
        assert_eq!(p.lookups.get(), 0, "nothing is looked up before the delay is over");
        assert!(p.written().is_empty());
    }

    #[test]
    fn game_exit_ends_the_refresh_phase_cleanly() {
        let mut p = Fake::new();
        p.exits_on_wait = 1;
        run(&p, 1, 0, request(144, false), 3).unwrap();
        assert_eq!(p.written(), [(TARGET_FPS, 144)], "only the first write happened");
    }

    #[test]
    fn failed_writes_spend_the_failure_budget() {
        let p = Fake::new();
        run(&p, 0, 0, request(144, true), 3).unwrap(); // locate + first write succeed
        p.writes_fail.set(true);
        p.mem.write(TARGET_FPS, &30u32.to_le_bytes()); // the game resets it: every tick must write, and fails
        let targets = locate_unity_targets(&p, BASE).unwrap();
        let e = hold_until_exit(&p, 1, EXE, 3, || apply(&p, &targets, &request(144, true)).is_ok()).unwrap_err();
        assert!(matches!(e, Error::LostAccess(_)), "{e:?}");
        assert_eq!(p.waits.get(), 3, "exactly `max_failures` ticks");
    }

    #[test]
    fn a_failed_first_write_is_reported() {
        let p = Fake::new();
        p.writes_fail.set(true);
        let e = run(&p, 0, 0, request(144, false), 3).unwrap_err();
        assert!(matches!(e, Error::Os { context: "WriteProcessMemory", .. }), "{e:?}");
    }
}
