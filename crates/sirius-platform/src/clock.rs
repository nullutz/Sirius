use crate::sampling::luid;
mod deadline;
use sirius_core::Monitor;
use std::{
    sync::{Arc, Condvar, Mutex},
    thread,
    time::{Duration, Instant},
};
use windows::Win32::{
    Foundation::{HWND, LPARAM, WPARAM},
    Graphics::DirectComposition::*,
    System::Performance::QueryPerformanceFrequency,
    UI::WindowsAndMessaging::{PostMessageW, SendNotifyMessageW},
};

#[derive(Clone, Copy, Debug, PartialEq)]
struct Target {
    adapter: i64,
    output: u32,
    hz: f64,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct FrameStats {
    pub frame: u64,
    pub hz: f64,
    pub adapter: i64,
    pub output: u32,
    pub refresh_count: u32,
    pub present_qpc: u64,
}

#[derive(Default)]
enum Delivery {
    #[default]
    Idle,
    Queued(Target),
    // One notification is still in the Win32 queue. Drain it without
    // applying its stale clock data to a later gesture or another display.
    Obsolete,
}

#[derive(Default)]
struct State {
    pending: Option<Target>,
    delivery: Delivery,
    phase: Phase,
    stop: bool,
    stats: FrameStats,
}

impl State {
    fn request(&mut self, target: Target) {
        if let Delivery::Queued(issued) = self.delivery {
            if issued == target {
                return;
            }
            self.delivery = Delivery::Obsolete;
            self.phase = Phase::default();
        }
        self.pending = Some(target);
    }

    fn ready_target(&self) -> Option<Target> {
        if matches!(self.delivery, Delivery::Idle) {
            self.pending
        } else {
            None
        }
    }

    fn cancel(&mut self) {
        self.pending = None;
        self.phase = Phase::default();
        if !matches!(self.delivery, Delivery::Idle) {
            self.delivery = Delivery::Obsolete;
        }
    }

    fn queue(&mut self, target: Target, stats: FrameStats) {
        self.pending = None;
        self.delivery = Delivery::Queued(target);
        self.stats = stats;
    }

    fn ack(&mut self) -> bool {
        matches!(std::mem::take(&mut self.delivery), Delivery::Queued(_))
    }
}

type Shared = Arc<(Mutex<State>, Condvar, deadline::Signal)>;

/// Coalesces pointer updates and allows at most one queued UI notification.
/// Only notify the HWND when work is pending. No continuous rendering while idle.
pub struct FrameClock {
    state: Shared,
    handle: Option<thread::JoinHandle<()>>,
    hwnd: isize,
    message: u32,
}

impl FrameClock {
    pub fn new(hwnd: isize, message: u32) -> Self {
        let state = Shared::default();
        let worker = state.clone();
        let handle = thread::Builder::new()
            .name("sirius-clock".into())
            .spawn(move || run(worker, hwnd, message))
            .ok();
        Self {
            state,
            handle,
            hwnd,
            message,
        }
    }

    pub fn request(&self, monitor: &Monitor) {
        let mut s = self.state.0.lock().unwrap_or_else(|e| e.into_inner());
        let pending = s.ready_target();
        s.request(Target {
            adapter: monitor.adapter,
            output: monitor.output,
            hz: if monitor.hz.is_finite() && monitor.hz > 0.0 {
                monitor.hz
            } else {
                60.0
            },
        });
        if pending.is_some() && pending != s.ready_target() {
            // The old output may be much slower than the one we just entered.
            self.state.2.interrupt();
        }
        self.wake(s);
    }

    fn wake(&self, mut state: std::sync::MutexGuard<'_, State>) {
        let Some(target) = state.ready_target() else {
            return;
        };
        if self.handle.is_some() {
            self.state.1.notify_one();
            return;
        }
        // The worker could not be started. If the posted-message quota is
        // exhausted, reserve delivery first and release the lock before a
        // same-thread notification can re-enter the window procedure.
        state.queue(target, FrameStats::configured(target));
        if !notify(self.hwnd, self.message) {
            drop(state);
            if unsafe {
                SendNotifyMessageW(
                    HWND(self.hwnd as *mut _),
                    self.message,
                    WPARAM(0),
                    LPARAM(0),
                )
            }
            .is_err()
            {
                let mut state = self.state.0.lock().unwrap_or_else(|e| e.into_inner());
                if state.ack() {
                    state.request(target);
                }
            }
        }
    }

    /// Consume exactly one UI notification. An obsolete notification cannot
    /// move a panel. Wake the worker for the newest target instead.
    pub fn ack(&self) -> bool {
        let mut state = self.state.0.lock().unwrap_or_else(|e| e.into_inner());
        let valid = state.ack();
        self.wake(state);
        valid
    }
    pub fn stats(&self) -> FrameStats {
        self.state.0.lock().unwrap_or_else(|e| e.into_inner()).stats
    }

    pub fn cancel(&self) {
        let mut state = self.state.0.lock().unwrap_or_else(|e| e.into_inner());
        if state.ready_target().is_some() {
            self.state.2.interrupt();
        }
        state.cancel();
    }
}

impl Drop for FrameClock {
    fn drop(&mut self) {
        self.state.0.lock().unwrap_or_else(|e| e.into_inner()).stop = true;
        self.state.2.interrupt();
        self.state.1.notify_one();
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn notify(hwnd: isize, message: u32) -> bool {
    unsafe { PostMessageW(Some(HWND(hwnd as *mut _)), message, WPARAM(0), LPARAM(0)) }.is_ok()
}

#[derive(Default)]
struct Phase {
    previous: Option<Target>,
    slot: Option<Instant>,
    independent: Option<Duration>,
}

impl Phase {
    fn deadline(&self, target: Target, now: Instant) -> Option<Instant> {
        let interval = self.independent?;
        let slot = self.slot?;
        // Do not inherit a deadline from a different display or a previous
        // burst. Restart on a real compositor signal after a pause.
        (self.previous == Some(target) && now < slot + interval * 2).then_some(slot + interval)
    }

    fn ready(&mut self, now: Instant, target: Target, period: Duration) -> bool {
        // Preserve the fractional phase for non-integer refresh ratios (144 vs 60).
        // A new target takes effect on the very next compositor tick.
        // Derive the next slot from the *current* measured output period.
        // Storing a deadline based on the previous period can lose several
        // high-refresh ticks when the same panel enters a faster DRR mode.
        let next = self.slot.map(|last| last + period).unwrap_or(now);
        // With a deadline we need not round a slow output down to a
        // convenient global compositor tick.
        let early = if self.independent.is_some() {
            Duration::ZERO
        } else {
            period / 5
        };
        let late = if self.independent.is_some() {
            period / 4
        } else {
            period - early
        };
        let slot = if self.previous != Some(target) || now >= next + late {
            // A delayed wake already consumes the newest due opportunity.
            // Do not catch up with a second move on the next fast-clock tick.
            now
        } else if now + early < next {
            return false;
        } else {
            next
        };
        self.previous = Some(target);
        self.slot = Some(slot);
        true
    }
}

fn run(shared: Shared, hwnd: isize, message: u32) {
    let mut frequency = 0;
    let _ = unsafe { QueryPerformanceFrequency(&mut frequency) };
    let (mutex, wake, signal) = &*shared;
    let mut timer = deadline::Timer::default();
    loop {
        let mut state = mutex.lock().unwrap_or_else(|e| e.into_inner());
        while !state.stop && state.ready_target().is_none() {
            state = wake.wait(state).unwrap_or_else(|e| e.into_inner());
        }
        if state.stop {
            return;
        }
        let input = state.ready_target().unwrap();
        let deadline = state.phase.deadline(input, Instant::now());
        drop(state);
        timer.wait(signal, deadline, period(input.hz));
        // The wait is for the compositor, not bound to the monitor that
        // requested it. Sample the latest target after the wait, so crossing
        // between monitors need not consume an extra refresh.
        let Some(sampled) = mutex
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .ready_target()
        else {
            continue;
        };
        let (stats, independent) = statistics(sampled, frequency as f64);
        let mut state = mutex.lock().unwrap_or_else(|e| e.into_inner());
        if state.stop {
            return;
        }
        let Some(latest) = state.ready_target() else {
            continue;
        };
        if sampled != latest {
            continue;
        }
        state.phase.independent = (independent && timer.available()).then(|| period(stats.hz));
        if state.phase.ready(Instant::now(), latest, period(stats.hz)) && notify(hwnd, message) {
            state.queue(latest, stats);
            drop(state);
            tracing::trace!(target:"sirius::frame",output=stats.output,hz=stats.hz,frame=stats.frame,
                refresh_count=stats.refresh_count,present_qpc=stats.present_qpc,"drag_tick");
        }
    }
}

fn period(hz: f64) -> Duration {
    let hz = if hz.is_finite() {
        hz.clamp(1.0, 4000.0)
    } else {
        60.0
    };
    Duration::from_secs_f64(1.0 / hz)
}

impl FrameStats {
    fn configured(target: Target) -> Self {
        Self {
            adapter: target.adapter,
            hz: target.hz,
            output: target.output,
            ..Default::default()
        }
    }
}

fn different_periods(frame: u64, output: u64) -> bool {
    // Ignore quantization and small deviations such as 60 vs 59.94 Hz.
    frame > 0 && output > 0 && frame.abs_diff(output) > output / 20
}

fn statistics(target: Target, frequency: f64) -> (FrameStats, bool) {
    let mut stats = FrameStats::configured(target);
    let mut targets = [COMPOSITION_TARGET_ID::default(); COMPOSITION_STATS_MAX_TARGETS as usize];
    let mut frame = COMPOSITION_FRAME_STATS::default();
    let mut n = 0;
    unsafe {
        let Ok(id) = DCompositionGetFrameId(COMPOSITION_FRAME_ID_COMPLETED) else {
            return (stats, false);
        };
        if DCompositionGetStatistics(
            id,
            &mut frame,
            targets.len() as u32,
            Some(targets.as_mut_ptr()),
            Some(&mut n),
        )
        .is_err()
        {
            return (stats, false);
        }
        if let Some(t) = targets.iter().take(n as usize).find(|t| {
            luid(t.displayAdapterLuid) == target.adapter && t.vidPnTargetId == target.output
        }) && let Ok(s) = DCompositionGetTargetStatistics(id, t)
        {
            stats.frame = id;
            stats.refresh_count = s.completedStats.refreshCount;
            stats.present_qpc = s.completedStats.time;
            let measured = frequency / s.vblankDuration as f64;
            if (10.0..=2000.0).contains(&measured) {
                stats.hz = measured;
                return (
                    stats,
                    different_periods(frame.framePeriod, s.vblankDuration),
                );
            }
        }
    }
    (stats, false)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn deadlines_follow_the_target_without_rounding_to_primary_ticks() {
        assert!(different_periods(55_556, 133_380));
        assert!(different_periods(166_667, 69_444));
        assert!(!different_periods(166_667, 166_833));
        assert!(!different_periods(0, 69_444));
        assert!(!different_periods(166_667, 0));
        for (global, hz) in [(180., 75.), (144., 60.), (60., 144.), (60., 240.)] {
            let target = Target {
                adapter: 0,
                output: 3,
                hz,
            };
            let other = Target {
                output: 4,
                ..target
            };
            let step = period(hz);
            let start = Instant::now();
            let mut phase = Phase {
                independent: Some(step),
                ..Phase::default()
            };
            assert_eq!(phase.deadline(target, start), None);
            assert!(phase.ready(start, target, step));
            let mut tick = start + period(global);
            for i in 1..=240 {
                let due = start + step * i;
                while tick < due {
                    assert!(!phase.ready(tick, target, step));
                    tick += period(global);
                }
                assert_eq!(phase.deadline(target, due), Some(due));
                assert!(phase.ready(due, target, step));
                assert!(!phase.ready(due, target, step));
                assert_eq!(phase.deadline(other, due), None);
            }
            let end = start + step * 240;
            assert_eq!(phase.deadline(target, end + step * 3), None);
            let late = end + step + step * 3 / 4;
            assert!(phase.ready(late, target, step));
            assert!(!phase.ready(end + step * 2, target, step));
            assert!(phase.ready(late, other, period(global)));
        }
    }

    #[test]
    fn mixed_cadence_and_immediate_switch() {
        let mut phase = Phase::default();
        let now = Instant::now();
        let slow = Target {
            adapter: 1,
            output: 1,
            hz: 60.0,
        };
        let fast = Target {
            adapter: 1,
            output: 2,
            hz: 144.0,
        };
        let times = (0..144)
            .filter(|i| phase.ready(now + period(144.0) * (*i), slow, period(60.0)))
            .count();
        assert_eq!(times, 60);
        for i in 144..288 {
            assert!(phase.ready(now + period(144.0) * i, fast, period(144.0)));
        }
        assert!(phase.ready(now + period(144.0) * 288, slow, period(60.0)));
    }

    #[test]
    fn new_period_applies_to_the_next_slot_even_without_a_topology_change() {
        let target = Target {
            adapter: 1,
            output: 3,
            hz: 60.0,
        };
        for (old, new) in [(60., 144.), (60., 240.), (144., 60.), (240., 60.)] {
            let now = Instant::now();
            let mut phase = Phase::default();
            assert!(phase.ready(now, target, period(old)));
            if old > new {
                assert!(
                    !phase.ready(now + period(old), target, period(new)),
                    "early slot at {old} -> {new}"
                );
            }
            assert!(
                phase.ready(now + period(new), target, period(new)),
                "missed slot at {old} -> {new}"
            );
        }
    }

    #[test]
    fn late_wake_does_not_allow_back_to_back_slow_output_submissions() {
        let slow = Target {
            adapter: 1,
            output: 3,
            hz: 60.0,
        };
        let mut phase = Phase::default();
        let now = Instant::now();
        assert!(phase.ready(now, slow, period(60.)));
        assert!(phase.ready(now + Duration::from_millis(33), slow, period(60.)));
        assert!(!phase.ready(now + Duration::from_millis(37), slow, period(60.)));
        assert!(phase.ready(now + Duration::from_millis(50), slow, period(60.)));
    }

    #[test]
    fn queued_tick_never_transfers_between_gestures_or_adapters() {
        let a = Target {
            adapter: 1,
            output: 1,
            hz: 60.0,
        };
        let b = Target {
            adapter: 2,
            output: 1,
            hz: 60.0,
        };
        let c = Target {
            adapter: 2,
            output: 2,
            hz: 144.0,
        };
        let mut state = State::default();
        assert!(!state.ack());
        state.request(a);
        assert_eq!(state.ready_target(), Some(a));
        state.queue(a, FrameStats::configured(a));
        state.request(a);
        assert!(state.ack());
        assert!(state.ready_target().is_none());

        state.request(a);
        state.queue(a, FrameStats::configured(a));
        state.request(b);
        assert!(state.ready_target().is_none());
        assert!(!state.ack());
        assert_eq!(state.ready_target(), Some(b));
        state.queue(b, FrameStats::configured(b));
        state.cancel();
        state.request(b); // same output after cancellation is still a new gesture
        assert!(!state.ack());
        assert_eq!(state.ready_target(), Some(b));
        state.queue(b, FrameStats::configured(b));
        state.request(a);
        state.request(c);
        assert!(!state.ack());
        assert_eq!(state.ready_target(), Some(c));
        state.queue(c, FrameStats::configured(c));
        assert!(state.ack());
        assert_eq!(state.stats.adapter, 2);
        assert_eq!(state.stats.output, 2);
        assert_eq!(state.stats.hz, 144.);
        assert!(state.ready_target().is_none());
    }

    #[test]
    #[ignore = "fills only the test thread's queue for a private message-only HWND"]
    fn saturated_queue_without_a_worker_still_delivers_the_frame() {
        use std::sync::atomic::{AtomicU32, Ordering};
        use windows::{
            Win32::{Foundation::LRESULT, UI::WindowsAndMessaging::*},
            core::w,
        };
        const FRAME: u32 = WM_APP + 61;
        static CALLS: AtomicU32 = AtomicU32::new(0);
        unsafe extern "system" fn receive(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
            if m == FRAME {
                CALLS.fetch_add(1, Ordering::Relaxed);
                LRESULT(0)
            } else {
                unsafe { DefWindowProcW(h, m, w, l) }
            }
        }
        let class = WNDCLASSW {
            lpszClassName: w!("Sirius.ClockSaturation.Test"),
            lpfnWndProc: Some(receive),
            ..Default::default()
        };
        unsafe {
            assert_ne!(RegisterClassW(&class), 0);
            let window = CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                class.lpszClassName,
                None,
                WS_POPUP,
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE),
                None,
                None,
                None,
            )
            .unwrap();
            let clock = FrameClock {
                state: Shared::default(),
                handle: None,
                hwnd: window.0 as isize,
                message: FRAME,
            };
            let mut posted = 0;
            while notify(clock.hwnd, WM_NULL) {
                posted += 1;
                assert!(posted <= 100_000);
            }
            assert!(posted > 0);
            let display = Monitor {
                output: 1,
                hz: 75.,
                ..Default::default()
            };
            clock.request(&display);
            clock.request(&display);
            let calls = CALLS.load(Ordering::Relaxed);
            let accepted = clock.ack();
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, Some(window), 0, 0, PM_REMOVE).as_bool() {}
            drop(clock);
            DestroyWindow(window).unwrap();
            UnregisterClassW(class.lpszClassName, None).unwrap();
            assert_eq!(calls, 1);
            assert!(accepted);
        }
    }

    #[test]
    #[ignore = "real compositor clock and message-only HWND, no display changes"]
    fn queued_native_message_cannot_advance_a_different_display() {
        use windows::{Win32::UI::WindowsAndMessaging::*, core::w};
        const FRAME: u32 = WM_APP + 60;
        let window = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("STATIC"),
                None,
                WS_POPUP,
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE),
                None,
                None,
                None,
            )
            .unwrap()
        };
        let clock = FrameClock::new(window.0 as isize, FRAME);
        assert!(clock.handle.is_some());
        let pop = || {
            let mut msg = MSG::default();
            let end = Instant::now() + Duration::from_secs(2);
            while !unsafe { PeekMessageW(&mut msg, Some(window), FRAME, FRAME, PM_REMOVE) }
                .as_bool()
            {
                assert!(Instant::now() < end, "missing clock notification");
                unsafe {
                    MsgWaitForMultipleObjectsEx(None, 100, QS_POSTMESSAGE, MWMO_INPUTAVAILABLE);
                }
            }
        };
        // Artificial LUIDs deliberately miss DWM statistics. We still wait
        // for real ticks, test the configured fallback, and use the Win32
        // message queue. This does not measure a second physical monitor.
        let mut from = Monitor {
            adapter: -10,
            output: 5,
            hz: 60.,
            ..Default::default()
        };
        let mut to = Monitor {
            adapter: -11,
            output: 5,
            hz: 144.,
            ..Default::default()
        };
        for _ in 0..8 {
            clock.request(&from);
            pop();
            clock.request(&to);
            assert!(!clock.ack());
            pop();
            assert!(clock.ack());
            let stats = clock.stats();
            assert_eq!(
                (stats.adapter, stats.output, stats.hz),
                (to.adapter, to.output, to.hz)
            );
            clock.request(&to);
            pop();
            clock.cancel();
            clock.request(&to);
            assert!(!clock.ack());
            pop();
            assert!(clock.ack());
            std::mem::swap(&mut from, &mut to);
        }
        drop(clock);
        let mut msg = MSG::default();
        assert!(
            !unsafe { PeekMessageW(&mut msg, Some(window), FRAME, FRAME, PM_REMOVE) }.as_bool()
        );
        unsafe {
            DestroyWindow(window).unwrap();
        }
    }

    #[test]
    fn fractional_mixed_clocks_retain_the_expected_slot_count() {
        for source_hz in [60., 120., 144., 165., 180., 240.] {
            for hz in [59.94, 60., 75., 120., 144., 165., 240.] {
                if hz > source_hz {
                    continue;
                }
                let mut phase = Phase::default();
                let start = Instant::now();
                let target = Target {
                    adapter: 3,
                    output: 0,
                    hz,
                };
                let count = (0..source_hz as u32 * 30)
                    .filter(|n| {
                        let now = start + Duration::from_secs_f64(*n as f64 / source_hz);
                        phase.ready(now, target, period(hz))
                    })
                    .count();
                assert!(
                    (count as f64 - 30. * hz).abs() <= 1.,
                    "{source_hz} -> {hz} got {count}"
                );
            }
        }
    }
}
