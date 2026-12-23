//! The Genshin Impact FPS session as an explicit state machine. The retry and refresh loops
//! are shared with Petit Planet's session (`engine::unity_session`).
//!
//! `games/genshin.rs` only does the Windows-specific attach; the phases, the
//! transitions and their error codes live here, tested against a fake process
//! (no Windows needed).
//!
//! ```text
//!  Attach ──process ready──▶ InitDelay ──(init_delay_ms elapsed)──▶ Locate
//!    │ timeout → Error::Timeout (3)         │ game exits → ProcessExited (5, silent)
//!    │                                      ▼
//!    │   Locate ──signature found──▶ Write ──refresh_delay_ms == 0──▶ Done   (one-shot)
//!    │     │  retried every `locate_step_ms` for `locate_window`       │
//!    │     │  window over → the last locate error (PatternNotFound, 4) │ refresh_delay_ms > 0
//!    │     │  game exits  → ProcessExited (5, silent)                  ▼
//!    │                                          Refresh ──game exits──▶ Done
//!    │                                             │ `max_failures` consecutive failed ticks
//!    └                                             ▼
//!                                       Error::LostAccess (1)
//! ```
//!
//! `InitDelay` is skipped when `init_delay_ms == 0`. Every entered phase is logged
//! as `phase: <name>` so a log file shows exactly where a session stopped.

use std::time::{Duration, Instant};

use super::fps_locator::locate_fps_variable;
use super::memory::MemoryReader;
use crate::error::{Error, Result};
use crate::{log_debug, log_info, log_warn};

/// A requested FPS at or above this value is written as 60 on the first write
/// (a stable behaviour launchers rely on; see docs/GAME_SUPPORT.md).
pub const SENTINEL_FPS: u32 = 500;

/// What the session needs from the game process. `RemoteProcess` implements it
/// on Windows; the tests use a fake.
pub trait GameProcess: MemoryReader {
    /// Waits up to `ms` for the process to exit. `true` means it exited (or the
    /// wait itself failed), `false` means the timeout elapsed. Doubles as an
    /// interruptible sleep.
    fn wait_exit(&self, ms: u32) -> bool;
    fn write_u32(&self, address: usize, value: u32) -> Result<()>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Attach,
    InitDelay,
    Locate,
    Write,
    Refresh,
}

impl Phase {
    pub const fn as_str(self) -> &'static str {
        match self {
            Phase::Attach => "attach",
            Phase::InitDelay => "init-delay",
            Phase::Locate => "locate",
            Phase::Write => "write",
            Phase::Refresh => "refresh",
        }
    }
}

/// Logs a phase transition (`phase: locate`).
pub fn enter(phase: Phase) {
    log_info!("phase: {}", phase.as_str());
}

/// What to do, independent of the process.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Plan {
    pub target_fps: u32,
    /// 0 = write once and return.
    pub refresh_delay_ms: u64,
    pub init_delay_ms: u64,
}

/// Time limits. `Default` holds the values the program has always used; tests
/// shrink them so no test sleeps for seconds.
#[derive(Debug, Clone, Copy)]
pub struct Timing {
    /// How long we keep re-scanning after `init_delay` (the code is only readable
    /// once the game has unpacked itself; Proton start-up times vary a lot).
    pub locate_window: Duration,
    pub locate_step_ms: u32,
    /// Consecutive failed refresh ticks tolerated before giving up.
    pub max_failures: u32,
}

impl Default for Timing {
    fn default() -> Self {
        Timing { locate_window: Duration::from_secs(20), locate_step_ms: 500, max_failures: 50 }
    }
}

/// Value of the first write: the sentinel means "no unlock", written as 60.
pub fn first_write_value(target: u32) -> u32 {
    if target >= SENTINEL_FPS {
        60
    } else {
        target
    }
}

/// Milliseconds as the `u32` the wait API takes. Saturates instead of wrapping around (the CLI already
/// limits both delays far below `u32::MAX`).
pub(super) fn millis(ms: u64) -> u32 {
    u32::try_from(ms).unwrap_or(u32::MAX)
}

pub(super) fn exited(exe: &str) -> Error {
    Error::ProcessExited(format!("{exe} exited"))
}

/// Runs `InitDelay -> Locate -> Write -> (Refresh)` on an already attached process.
pub fn run_attached<P: GameProcess>(
    process: &P,
    module_base: usize,
    exe: &str,
    plan: &Plan,
    timing: &Timing,
) -> Result<()> {
    wait_init_delay(process, plan, exe)?;

    enter(Phase::Locate);
    let var = locate_retrying(process, exe, timing, || locate_fps_variable(process, module_base))?;
    log_info!("FPS variable at 0x{var:X} (current value: {:?})", process.read_u32_at(var));

    enter(Phase::Write);
    process.write_u32(var, first_write_value(plan.target_fps))?;

    if plan.refresh_delay_ms == 0 {
        log_info!("one-shot mode: done");
        return Ok(());
    }

    enter(Phase::Refresh);
    refresh_until_exit(process, var, plan.target_fps, millis(plan.refresh_delay_ms), exe, timing.max_failures)
}

/// `InitDelay` phase (skipped when the delay is 0): an interruptible sleep; the game exiting ends the session.
pub(super) fn wait_init_delay<P: GameProcess>(process: &P, plan: &Plan, exe: &str) -> Result<()> {
    if plan.init_delay_ms == 0 {
        return Ok(());
    }
    enter(Phase::InitDelay);
    log_info!("waiting {} ms before scanning", plan.init_delay_ms);
    if process.wait_exit(millis(plan.init_delay_ms)) {
        return Err(exited(exe));
    }
    Ok(())
}

/// Runs `locate` until it succeeds, the retry window closes (the last error is returned) or the
/// game exits. Shared by every game that attaches to a running process.
pub(super) fn locate_retrying<P: GameProcess, T>(
    process: &P,
    exe: &str,
    timing: &Timing,
    mut locate: impl FnMut() -> Result<T>,
) -> Result<T> {
    let deadline = Instant::now() + timing.locate_window;
    let mut attempt = 0u32;
    loop {
        attempt += 1;
        match locate() {
            Ok(found) => return Ok(found),
            Err(e) if Instant::now() >= deadline => return Err(e),
            Err(e) => {
                log_debug!("scan attempt {attempt} failed: {e}");
                if attempt == 1 {
                    log_warn!("FPS variable not found yet; retrying for up to {}s", timing.locate_window.as_secs());
                }
                if process.wait_exit(timing.locate_step_ms) {
                    return Err(exited(exe));
                }
            }
        }
    }
}

/// Consecutive-failure counter of the refresh loop. A success resets it.
#[derive(Debug)]
pub struct FailureBudget {
    consecutive: u32,
    max: u32,
}

impl FailureBudget {
    pub fn new(max: u32) -> Self {
        FailureBudget { consecutive: 0, max }
    }

    /// Records one tick. Returns `true` when the budget is exhausted.
    pub fn record(&mut self, ok: bool) -> bool {
        if ok {
            self.consecutive = 0;
            false
        } else {
            self.consecutive += 1;
            self.consecutive >= self.max
        }
    }

    pub fn consecutive(&self) -> u32 {
        self.consecutive
    }
}

/// One refresh tick: read, and write only if the value drifted.
/// `true` = the variable holds the target now; `false` = could not read or write.
fn tick<P: GameProcess>(process: &P, var: usize, target: u32) -> bool {
    match process.read_u32_at(var) {
        Some(cur) if cur == target => true,
        Some(_) => process.write_u32(var, target).is_ok(),
        None => false,
    }
}

/// `Refresh` phase: returns `Ok` when the game exits, `LostAccess` when the
/// failure budget runs out.
pub fn refresh_until_exit<P: GameProcess>(
    process: &P,
    var: usize,
    target: u32,
    delay_ms: u32,
    exe: &str,
    max_failures: u32,
) -> Result<()> {
    hold_until_exit(process, delay_ms, exe, max_failures, || tick(process, var, target))
}

/// The refresh loop itself: every `delay_ms` run `tick` (`true` = everything it holds is in
/// place) and spend the failure budget on the ticks that return `false`.
pub(super) fn hold_until_exit<P: GameProcess>(
    process: &P,
    delay_ms: u32,
    exe: &str,
    max_failures: u32,
    mut tick: impl FnMut() -> bool,
) -> Result<()> {
    let mut budget = FailureBudget::new(max_failures);
    loop {
        // Doubles as the sleep: returns immediately when the game exits.
        if process.wait_exit(delay_ms) {
            log_info!("{exe} exited; stopping");
            return Ok(());
        }
        if budget.record(tick()) {
            return Err(Error::LostAccess(format!(
                "lost access to the game's memory after {max_failures} consecutive failures"
            )));
        }
        if budget.consecutive() > 0 {
            log_debug!("refresh failed ({}/{max_failures})", budget.consecutive());
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};
    use std::collections::VecDeque;

    use super::*;

    #[test]
    fn millis_saturates_instead_of_wrapping() {
        assert_eq!((millis(0), millis(250), millis(u64::from(u32::MAX))), (0, 250, u32::MAX));
        assert_eq!(millis(u64::from(u32::MAX) + 1), u32::MAX);
    }
    use crate::engine::fps_locator::fixture::{valid_image, BASE, VAR_RVA};
    use crate::engine::memory::mock::MockMemory;

    const EXE: &str = "Game.exe";
    const VAR: usize = BASE + VAR_RVA;

    /// One scripted change applied at the start of a `wait_exit` call.
    #[derive(Clone, Copy, Default)]
    struct Step {
        set_value: Option<u32>,
        reads_fail: bool,
        writes_fail: bool,
    }

    struct Fake {
        mem: MockMemory,
        value: Cell<u32>,
        waits: Cell<u32>,
        /// `wait_exit` reports an exit on this call (1-based).
        exits_on_wait: u32,
        /// Module memory is unreadable until this many waits happened (game still unpacking).
        ready_after: u32,
        script: RefCell<VecDeque<Step>>,
        reads_fail: Cell<bool>,
        writes_fail: Cell<bool>,
        writes: RefCell<Vec<u32>>,
    }

    impl Fake {
        fn new() -> Self {
            Fake {
                mem: valid_image(),
                value: Cell::new(60),
                waits: Cell::new(0),
                exits_on_wait: u32::MAX,
                ready_after: 0,
                script: RefCell::new(VecDeque::new()),
                reads_fail: Cell::new(false),
                writes_fail: Cell::new(false),
                writes: RefCell::new(Vec::new()),
            }
        }
        fn script(self, steps: &[Step]) -> Self {
            *self.script.borrow_mut() = steps.iter().copied().collect();
            self
        }
    }

    impl MemoryReader for Fake {
        fn read_memory(&self, address: usize, buf: &mut [u8]) -> usize {
            if address == VAR && buf.len() == 4 {
                if self.reads_fail.get() {
                    return 0;
                }
                buf.copy_from_slice(&self.value.get().to_le_bytes());
                return 4;
            }
            if self.waits.get() < self.ready_after {
                return 0;
            }
            self.mem.read_memory(address, buf)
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
                if let Some(v) = step.set_value {
                    self.value.set(v);
                }
                self.reads_fail.set(step.reads_fail);
                self.writes_fail.set(step.writes_fail);
            }
            std::thread::sleep(Duration::from_millis(u64::from(ms.min(2))));
            false
        }

        fn write_u32(&self, address: usize, value: u32) -> Result<()> {
            assert_eq!(address, VAR, "only the located FPS variable may be written");
            if self.writes_fail.get() {
                return Err(Error::Os { context: "WriteProcessMemory", code: 299 });
            }
            self.value.set(value);
            self.writes.borrow_mut().push(value);
            Ok(())
        }
    }

    fn fast(max_failures: u32) -> Timing {
        Timing { locate_window: Duration::from_millis(60), locate_step_ms: 1, max_failures }
    }

    fn plan(target: u32, refresh: u64, init: u64) -> Plan {
        Plan { target_fps: target, refresh_delay_ms: refresh, init_delay_ms: init }
    }

    #[test]
    fn first_write_maps_the_sentinel_to_60() {
        assert_eq!(first_write_value(144), 144);
        assert_eq!(first_write_value(499), 499);
        assert_eq!(first_write_value(500), 60);
        assert_eq!(first_write_value(u32::MAX), 60);
    }

    #[test]
    fn phase_names_are_stable() {
        let all = [Phase::Attach, Phase::InitDelay, Phase::Locate, Phase::Write, Phase::Refresh];
        let names: Vec<_> = all.iter().map(|p| p.as_str()).collect();
        assert_eq!(names, ["attach", "init-delay", "locate", "write", "refresh"]);
    }

    #[test]
    fn one_shot_writes_once_and_returns() {
        let p = Fake::new();
        run_attached(&p, BASE, EXE, &plan(144, 0, 0), &fast(3)).unwrap();
        assert_eq!(*p.writes.borrow(), [144]);
        assert_eq!(p.waits.get(), 0, "no delay, no refresh: it must not wait at all");
    }

    #[test]
    fn sentinel_is_written_as_60_in_one_shot_mode() {
        let p = Fake::new();
        run_attached(&p, BASE, EXE, &plan(500, 0, 0), &fast(3)).unwrap();
        assert_eq!(*p.writes.borrow(), [60]);
    }

    #[test]
    fn refresh_applies_the_real_target_after_a_sentinel_first_write() {
        let mut p = Fake::new();
        p.exits_on_wait = 3;
        run_attached(&p, BASE, EXE, &plan(500, 1, 0), &fast(3)).unwrap();
        assert_eq!(*p.writes.borrow(), [60, 500]);
    }

    #[test]
    fn refresh_writes_only_when_the_value_drifts() {
        let mut p = Fake::new().script(&[
            Step { set_value: Some(30), ..Step::default() }, // game resets it
            Step::default(),
            Step { set_value: Some(60), ..Step::default() }, // and again
        ]);
        p.exits_on_wait = 5;
        run_attached(&p, BASE, EXE, &plan(144, 1, 0), &fast(3)).unwrap();
        assert_eq!(*p.writes.borrow(), [144, 144, 144]);
    }

    #[test]
    fn refresh_gives_up_after_the_failure_budget() {
        let p = Fake::new();
        p.reads_fail.set(true);
        let e = refresh_until_exit(&p, VAR, 144, 1, EXE, 3).unwrap_err();
        assert!(matches!(e, Error::LostAccess(_)), "{e:?}");
        assert_eq!(e.exit_code(), 1);
        assert_eq!(p.waits.get(), 3, "exactly `max_failures` ticks");
        assert!(e.to_string().contains("after 3 consecutive failures"));
    }

    #[test]
    fn failed_writes_count_as_failures_too() {
        let p = Fake::new();
        p.writes_fail.set(true); // value is 60, target 144: every tick must write and fails
        let e = refresh_until_exit(&p, VAR, 144, 1, EXE, 2).unwrap_err();
        assert!(matches!(e, Error::LostAccess(_)));
    }

    #[test]
    fn a_success_resets_the_failure_budget() {
        let fail = Step { reads_fail: true, ..Step::default() };
        let ok = Step { set_value: Some(144), ..Step::default() };
        // 2 failures, 1 success, 2 failures, 1 success: never 3 in a row.
        let mut p = Fake::new().script(&[fail, fail, ok, fail, fail, ok]);
        p.exits_on_wait = 8;
        refresh_until_exit(&p, VAR, 144, 1, EXE, 3).unwrap();
    }

    #[test]
    fn game_exit_ends_the_refresh_phase_cleanly() {
        let mut p = Fake::new();
        p.exits_on_wait = 1;
        refresh_until_exit(&p, VAR, 144, 1, EXE, 3).unwrap();
        assert!(p.writes.borrow().is_empty());
    }

    #[test]
    fn locate_retries_while_the_game_unpacks() {
        let mut p = Fake::new();
        p.ready_after = 4;
        run_attached(&p, BASE, EXE, &plan(144, 0, 0), &fast(3)).unwrap();
        assert!(p.waits.get() >= 4);
        assert_eq!(*p.writes.borrow(), [144]);
    }

    #[test]
    fn locate_gives_up_with_the_scan_error_when_the_window_closes() {
        let mut p = Fake::new();
        p.ready_after = u32::MAX;
        let e = run_attached(&p, BASE, EXE, &plan(144, 0, 0), &fast(3)).unwrap_err();
        assert!(matches!(e, Error::PatternNotFound(_)), "{e:?}");
        assert_eq!(e.exit_code(), 4);
        assert!(p.writes.borrow().is_empty(), "nothing may be written without a located variable");
    }

    #[test]
    fn game_exit_while_locating_is_silent_exit_5() {
        let mut p = Fake::new();
        p.ready_after = u32::MAX;
        p.exits_on_wait = 2;
        let e = run_attached(&p, BASE, EXE, &plan(144, 0, 0), &Timing::default()).unwrap_err();
        assert!(matches!(e, Error::ProcessExited(_)));
        assert!(e.is_silent());
        assert_eq!(e.exit_code(), 5);
    }

    #[test]
    fn init_delay_is_one_wait_before_the_single_scan() {
        let p = Fake::new();
        run_attached(&p, BASE, EXE, &plan(144, 0, 5000), &fast(3)).unwrap();
        assert_eq!(p.waits.get(), 1, "the delay is one wait; no second scan follows it");
        assert_eq!(*p.writes.borrow(), [144]);
    }

    #[test]
    fn game_exit_during_the_init_delay_is_silent_exit_5() {
        let mut p = Fake::new();
        p.exits_on_wait = 1;
        let e = run_attached(&p, BASE, EXE, &plan(144, 0, 5000), &fast(3)).unwrap_err();
        assert_eq!(e.exit_code(), 5);
        assert!(p.writes.borrow().is_empty());
    }

    #[test]
    fn failure_budget_counts_consecutive_failures_only() {
        let mut b = FailureBudget::new(3);
        assert!(!b.record(false));
        assert!(!b.record(false));
        assert_eq!(b.consecutive(), 2);
        assert!(!b.record(true));
        assert_eq!(b.consecutive(), 0);
        assert!(!b.record(false));
        assert!(!b.record(false));
        assert!(b.record(false));
    }
}
