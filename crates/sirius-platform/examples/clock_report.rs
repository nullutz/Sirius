//! Diagnostic only. A message-only window measures scheduling opportunities,
//! not panel presentation or successful scan-out. No real windows are moved.
use sirius_core::Layouts;
use sirius_platform::{FrameClock, sample};
use std::time::{Duration, Instant};
use windows::{
    Win32::UI::{HiDpi::*, WindowsAndMessaging::*},
    core::w,
};
const FRAME: u32 = WM_APP + 12;
fn main() -> Result<(), String> {
    unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) }
        .map_err(|e| e.to_string())?;
    let t = sample(&Layouts::default())?;
    let h = unsafe {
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
    }
    .map_err(|e| e.to_string())?;
    let clock = FrameClock::new(h.0 as isize, FRAME);
    for target in t.monitors.iter().chain(t.monitors.first()) {
        let mut times = Vec::new();
        let mut hits = 0;
        let mut previous = Instant::now();
        let mut msg = MSG::default();
        for i in 0..=120 {
            clock.request(target);
            let wait = Instant::now();
            while !unsafe { PeekMessageW(&mut msg, Some(h), FRAME, FRAME, PM_REMOVE) }.as_bool() {
                if wait.elapsed() > Duration::from_millis(500) {
                    return Err("clock timeout".into());
                }
                unsafe {
                    MsgWaitForMultipleObjectsEx(None, 500, QS_POSTMESSAGE, MWMO_INPUTAVAILABLE);
                }
            }
            let now = Instant::now();
            let stats = clock.stats();
            clock.ack();
            if stats.output != target.output {
                return Err("wrong target".into());
            }
            if i > 0 {
                times.push((now - previous).as_secs_f64() * 1000.0);
                hits += u32::from(stats.frame > 0);
            }
            previous = now;
        }
        times.sort_by(f64::total_cmp);
        println!(
            "configured={:.2}Hz clock={:.2}Hz average={:.2}ms p50={:.2}ms p95={:.2}ms target_statistics={hits}/120",
            target.hz,
            clock.stats().hz,
            times.iter().sum::<f64>() / 120.0,
            times[60],
            times[113]
        );
    }
    drop(clock);
    unsafe { DestroyWindow(h) }.map_err(|e| e.to_string())
}
