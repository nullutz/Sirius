//! Preserve every input and every adjacent interval. Never block for a
//! compositor fence or use a present count as proof of visible scrolling.
use super::*;
use serde::Serialize;
use windows::Win32::{
    Graphics::DirectComposition::*,
    System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency},
};

mod conflicts;
mod stream;

const FRAMES: usize = 180;
const BUDGET: f64 = 16.7;

// Restore the precision of Instant after subtracting two relative timestamps.
// Exactly 16_700_000 ns must not turn into 16.700000000000045 ms.
fn elapsed(later: f64, earlier: f64) -> f64 {
    ((later - earlier) * 1_000_000.).round() / 1_000_000.
}

#[derive(Serialize)]
struct Completed {
    frame: u64,
    refresh_count: u32,
    qpc: u64,
}

fn completed(monitor: &sirius_core::Monitor) -> Option<Completed> {
    let mut targets = [COMPOSITION_TARGET_ID::default(); COMPOSITION_STATS_MAX_TARGETS as usize];
    let mut info = COMPOSITION_FRAME_STATS::default();
    let mut count = 0;
    unsafe {
        let frame = DCompositionGetFrameId(COMPOSITION_FRAME_ID_COMPLETED).ok()?;
        DCompositionGetStatistics(
            frame,
            &mut info,
            targets.len() as u32,
            Some(targets.as_mut_ptr()),
            Some(&mut count),
        )
        .ok()?;
        let output = targets.iter().take(count as usize).find(|t| {
            let luid = t.displayAdapterLuid;
            (i64::from(luid.HighPart) << 32 | i64::from(luid.LowPart)) == monitor.adapter
                && t.vidPnTargetId == monitor.output
        })?;
        let stats = DCompositionGetTargetStatistics(frame, output)
            .ok()?
            .completedStats;
        Some(Completed {
            frame,
            refresh_count: stats.refreshCount,
            qpc: stats.time,
        })
    }
}

#[derive(Serialize)]
struct SwapChain {
    last_present: Option<u32>,
    error: Option<i32>,
    present_count: Option<u32>,
    present_refresh_count: Option<u32>,
    sync_qpc: Option<i64>,
}

fn presentation(p: &Canvas) -> Option<SwapChain> {
    let (submitted, stats) = p.renderer.presentation_stats()?;
    Some(SwapChain {
        last_present: submitted.ok(),
        error: stats.as_ref().err().map(|e| e.code().0),
        present_count: stats.as_ref().ok().map(|s| s.PresentCount),
        present_refresh_count: stats.as_ref().ok().map(|s| s.PresentRefreshCount),
        sync_qpc: stats.ok().map(|s| s.SyncQPCTime),
    })
}

#[derive(Serialize)]
struct Sample {
    deadline: f64,
    post: f64,
    handler: f64,
    paint_start: f64,
    paint_end: f64,
    done: f64,
    scroll_px: i32,
    observed_qpc: i64,
    completed: Option<Completed>,
    swap: Option<SwapChain>,
}

pub(super) struct Series {
    samples: Vec<Sample>,
    qpc_hz: i64,
}

impl Series {
    pub(super) fn service(&self) -> Vec<f64> {
        self.samples
            .iter()
            .map(|s| elapsed(s.done, s.post))
            .collect()
    }
    pub(super) fn gaps(&self) -> Vec<f64> {
        self.samples
            .windows(2)
            .map(|w| elapsed(w[1].done, w[0].done))
            .collect()
    }
    fn summary(&self) -> Value {
        let intervals: Vec<_> = self
            .samples
            .windows(2)
            .map(|w| elapsed(w[1].post, w[0].post))
            .collect();
        let gaps = self.gaps();
        let both = gaps
            .iter()
            .zip(&intervals)
            .filter(|(g, i)| **g > BUDGET && **i > BUDGET)
            .count();
        let stage =
            |f: fn(&Sample) -> f64| stats(&self.samples.iter().map(f).collect::<Vec<_>>(), BUDGET);
        let mut unavailable = 0;
        let mut repeated = 0;
        let mut skipped = 0;
        let mut observed = Vec::new();
        for w in self.samples.windows(2) {
            match (&w[0].completed, &w[1].completed) {
                (Some(a), Some(b)) if a.qpc > 0 && b.qpc >= a.qpc => {
                    repeated += usize::from(a.qpc == b.qpc);
                    skipped += usize::from(b.refresh_count.wrapping_sub(a.refresh_count) > 1);
                    observed.push((b.qpc - a.qpc) as f64 * 1000. / self.qpc_hz as f64);
                }
                _ => unavailable += 1,
            }
        }
        // Match only against observations in the same trial at or after
        // submission. Keep unmatched tails and failed statistics visible.
        let mut observed_counts = std::collections::HashSet::new();
        let mut submitted = 0;
        let mut matched = 0;
        let mut errors = 0;
        let mut available = 0;
        for s in self.samples.iter().rev().filter_map(|s| s.swap.as_ref()) {
            available += 1;
            errors += usize::from(s.error.is_some());
            if let Some(n) = s.present_count.filter(|n| *n != 0) {
                observed_counts.insert(n);
            }
            if let Some(n) = s.last_present {
                submitted += 1;
                matched += usize::from(observed_counts.contains(&n));
            }
        }
        json!({
            "post_late_ms":stage(|s|s.post-s.deadline),
            "post_interval":stats(&intervals,BUDGET),
            "post_to_handler":stage(|s|s.handler-s.post),
            "handler_to_paint":stage(|s|s.paint_start-s.handler),
            "paint":stage(|s|s.paint_end-s.paint_start),
            "wheel_to_paint":stats(&self.service(),BUDGET),
            "completion_interval":stats(&gaps,BUDGET),
            "both_intervals_over_budget":both,
            "target_intervals":{"total":gaps.len(),"unavailable":unavailable,"same_qpc":repeated,
                "refresh_jump":skipped,"observed":(unavailable==0).then(||stats(&observed,BUDGET))},
            "dxgi":{"samples":available,"errors":errors,"last_present_available":submitted,
                "matched_in_trial":matched,"unmatched":submitted-matched},
        })
    }
    pub(super) fn report(&self) -> Value {
        json!({"summary":self.summary(),"samples":self.samples,"qpc_hz":self.qpc_hz,
            "scope":"Times in ms since pacing start except QPC ticks. Target counters are previous compositor observations for the output. No proof this panel reached scan-out."})
    }
}

// Four unequal WM_MOUSEWHEEL packets per update. Keep the reference position
// in thirds of a physical pixel, independent of Canvas's 1/120 accumulator.
const PACKETS: [i32; 4] = [7, 8, 11, 14];
struct Touch {
    client: (i32, i32),
    screen: isize,
    thirds: i64,
}

impl Touch {
    fn new(p: &Canvas) -> Result<Self, String> {
        let layout = p.layout();
        let [left, top, ..] = layout.viewport();
        let client = (left + 12, top + layout.row_height / 2);
        let mut xy = POINT {
            x: client.0,
            y: client.1,
        };
        check(
            unsafe { ClientToScreen(p.h, &mut xy) } != 0,
            "触控板测试坐标转换失败",
        )?;
        let screen = (u32::from(xy.x as u16) | (u32::from(xy.y as u16) << 16)) as isize;
        Ok(Self {
            client,
            screen,
            thirds: i64::from(layout.scroll) * 3,
        })
    }
}

/// Mirror diagnostic::pump, adding timestamps around the real deferred handlers.
/// Ignore unrelated paints when identifying the paint for this wheel event.
fn roll(
    app: &mut App,
    down: &mut bool,
    pace: Instant,
    deadline: Instant,
    mut touch: Option<&mut Touch>,
) -> Result<Sample, String> {
    let p = &app.panels[&PANEL_ID];
    let h = p.h;
    let layout = p.layout();
    if p.scroll >= layout.max_scroll {
        *down = false;
    }
    if p.scroll == 0 {
        *down = true;
    }
    let sign = if *down { 1 } else { -1 };
    let target = if let Some(t) = &mut touch {
        t.thirds = (t.thirds + i64::from(sign * layout.row_height))
            .clamp(0, i64::from(layout.max_scroll) * 3);
        ((t.thirds + 1) / 3) as i32
    } else {
        (layout.scroll + sign * layout.row_height).clamp(0, layout.max_scroll)
    };
    check(target != layout.scroll, "滚动性能测试缺少可滚动内容")?;
    let mut handler = None;
    let mut paint = None;
    let mut packets = 0;
    let post = Instant::now();
    if let Some(t) = &touch {
        for delta in PACKETS {
            enqueue(
                h,
                WM_MOUSEWHEEL,
                ((-delta * sign) as u16 as usize) << 16,
                t.screen,
            )?;
        }
    } else {
        enqueue(h, WM_MOUSEWHEEL, ((-120 * sign) as u16 as usize) << 16, 0)?;
    }
    let mut msg = MSG::default();
    loop {
        unsafe {
            while PeekMessageW(&mut msg, NONE, 0, 0, PM_REMOVE) != 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        while let Some(e) = pop() {
            if e.0 == h && e.1 == WM_MOUSEWHEEL {
                handler.get_or_insert_with(Instant::now);
                packets += 1;
            }
            let before = app.panels[&PANEL_ID].paints;
            let start = Instant::now();
            app.event(e);
            let p = &app.panels[&PANEL_ID];
            if handler.is_some() && paint.is_none() && p.paints != before && p.scroll == target {
                paint = Some((start, Instant::now()));
            }
        }
        let panel = &app.panels[&PANEL_ID];
        if let (Some(handled), Some((begin, end))) = (handler, paint)
            && panel.scroll == target
            && painted(panel)
        {
            let done = Instant::now();
            let mut qpc = 0;
            unsafe { QueryPerformanceCounter(&mut qpc) }.map_err(|e| e.to_string())?;
            check(
                packets == if touch.is_some() { PACKETS.len() } else { 1 },
                "滚动消息数量不符",
            )?;
            if let Some(t) = touch {
                let (x, y) = t.client;
                let hit = panel.hit(x, y);
                check(
                    panel.hover == Some(hit) && panel.current_target(x, y, hit),
                    "触控板连续滚动期间悬停和点击位置不符",
                )?;
            }
            return Ok(Sample {
                deadline: ms(deadline - pace),
                post: ms(post - pace),
                handler: ms(handled - pace),
                paint_start: ms(begin - pace),
                paint_end: ms(end - pace),
                done: ms(done - pace),
                scroll_px: target,
                observed_qpc: qpc,
                completed: completed(app.topo.primary()),
                swap: presentation(panel),
            });
        }
        check(post.elapsed() < WAIT, "等待滚动帧绘制超时")?;
        unsafe {
            MsgWaitForMultipleObjects(0, std::ptr::null(), 0, 100, QS_ALLINPUT);
        }
    }
}

pub(super) fn run(app: &mut App) -> Result<Series, String> {
    series(app, None)
}

fn series(app: &mut App, mut touch: Option<Touch>) -> Result<Series, String> {
    let mut qpc_hz = 0;
    unsafe { QueryPerformanceFrequency(&mut qpc_hz) }.map_err(|e| e.to_string())?;
    let mut samples = Vec::with_capacity(FRAMES);
    let mut down = true;
    let pace = Instant::now();
    for n in 0..FRAMES {
        let deadline = pace + Duration::from_secs_f64(n as f64 / 60.);
        std::thread::sleep(deadline.saturating_duration_since(Instant::now()));
        samples.push(roll(app, &mut down, pace, deadline, touch.as_mut())?);
    }
    Ok(Series { samples, qpc_hz })
}

/// This fixture is only called from IsolatedDesktop, after all timed trials.
/// A point on the negative side of both axes exercises signed message packing
/// and the actual HWND coordinate conversion without polling the user's mouse.
fn precision_gestures(app: &mut App) -> Result<Value, String> {
    use sirius_render::Hit;
    use windows::Win32::System::SystemServices::MK_RBUTTON;
    let other = app
        .panels
        .iter()
        .find(|(key, p)| **key != PANEL_ID && p.shown)
        .map(|(&id, _)| id)
        .ok_or("缺少第二个面板")?;
    let p = app.panels.get_mut(&PANEL_ID).unwrap();
    let (h, origin, dpi) = (p.h, p.rect, p.dpi);
    p.scroll = 0;
    p.cancel_wheel();
    p.selected.clear();
    p.focus = None;
    let layout = p.layout();
    let [left, top, ..] = layout.viewport();
    let x = left + 12;
    let y = top + layout.row_height / 2;
    // Keep part of the panel inside the virtual screen so Windows still
    // generates normal invalidation-based paint messages.
    let offset = sirius_core::Rect {
        x: -x - 12,
        y: -y - 12,
        ..origin
    };
    p.position(offset, dpi, false);
    let mut screen = POINT { x, y };
    check(
        unsafe { ClientToScreen(h, &mut screen) } != 0
            && screen.x < 0
            && screen.y < 0
            && p.hit(x, y) == Hit::Item(0),
        "负坐标下第一项的位置",
    )?;
    let pack = |a: i32, b: i32| (u32::from(a as u16) | (u32::from(b as u16) << 16)) as isize;
    let point = pack(screen.x, screen.y);
    let mouse = pack(x, y);
    let wheel = |delta: i16| enqueue(h, WM_MOUSEWHEEL, (i32::from(delta) << 16) as usize, point);
    app.paint_panel(PANEL_ID);
    pump(app, WAIT, |a| painted(&a.panels[&PANEL_ID])).map_err(|e| format!("预备滚动：{e}"))?;
    let before = app.panels[&PANEL_ID].paints;
    for _ in 0..120 {
        wheel(-1)?;
    }
    pump(app, WAIT, |a| {
        let p = &a.panels[&PANEL_ID];
        p.paints > before && painted(p)
    })
    .map_err(|e| {
        format!(
            "微量滚动未触发绘制，位置 {}，绘制次数 {}，{e}",
            app.panels[&PANEL_ID].scroll,
            app.panels[&PANEL_ID].paints - before
        )
    })?;
    let p = &app.panels[&PANEL_ID];
    let burst = p.paints - before;
    let row = layout.columns;
    check(
        burst == 1
            && p.scroll == layout.row_height
            && p.hover == Some(Hit::Item(row))
            && p.hit(x, y) == Hit::Item(row),
        &format!(
            "120 次微量滚动应合并为一帧，悬停和点击应同列换行，实测 {burst} 帧，偏移 {}，悬停 {:?}",
            p.scroll, p.hover
        ),
    )?;

    // Post a click before the new position is painted, followed by another
    // wheel event during capture. Neither may swap the pressed document.
    let path = p.row(row).ok_or("缺少第二行文件")?.entry.path.clone();
    wheel(-120)?;
    enqueue(h, WM_LBUTTONDOWN, 0, mouse)?;
    wheel(-120)?;
    enqueue(h, WM_LBUTTONUP, 0, mouse)?;
    pump(app, WAIT, |a| {
        a.drag.is_none() && painted(&a.panels[&PANEL_ID])
    })
    .map_err(|e| format!("滚动期间点击：{e}"))?;
    let p = &app.panels[&PANEL_ID];
    check(
        p.scroll == layout.row_height && p.focus == Some(row) && p.selected.contains(&path),
        "重绘前点击或按下期间的滚轮不能导致误选",
    )?;
    for _ in 0..4 {
        wheel(30)?;
    }
    pump(app, WAIT, |a| {
        a.panels[&PANEL_ID].scroll == 0 && painted(&a.panels[&PANEL_ID])
    })
    .map_err(|e| format!("反向滚动，位置 {}，{e}", app.panels[&PANEL_ID].scroll))?;
    check(
        app.panels[&PANEL_ID].hover == Some(Hit::Item(0)),
        "反向滚动后悬停位置错误",
    )?;

    // Keep right-click hit testing on the painted row, then emulate cancellation
    // and an outside release without displaying a real Shell context menu.
    let right = MK_RBUTTON.0 as usize;
    wheel(-120)?;
    enqueue(h, WM_RBUTTONDOWN, right, mouse)?;
    enqueue(h, WM_MOUSEWHEEL, ((-120i32 << 16) as usize) | right, point)?;
    pump(app, WAIT, |a| painted(&a.panels[&PANEL_ID]))?;
    check(
        app.panels[&PANEL_ID].scroll == 0,
        "右键按下期间不能改动命中项",
    )?;
    enqueue(h, WM_CANCELMODE, 0, 0)?;
    enqueue(h, WM_CAPTURECHANGED, 0, 0)?;
    wheel(-120)?;
    pump(app, WAIT, |a| {
        a.panels[&PANEL_ID].scroll == layout.row_height && painted(&a.panels[&PANEL_ID])
    })?;
    wheel(120)?;
    pump(app, WAIT, |a| {
        a.panels[&PANEL_ID].scroll == 0 && painted(&a.panels[&PANEL_ID])
    })?;

    let pixels = |d: i32| (d * layout.row_height + 60) / 120;
    let packet = (1..=60)
        .find(|&d| pixels(d) * 2 != pixels(d * 2))
        .unwrap_or(1);
    let small = ((-(packet as i16)) as u16 as usize) << 16;
    app.input(PANEL_ID, WM_MOUSEWHEEL, small, point);
    app.input(other, WM_MOUSEWHEEL, 120 << 16, point);
    app.input(PANEL_ID, WM_MOUSEWHEEL, small, point);
    app.paint_panel(PANEL_ID);
    let settled = app.panels[&PANEL_ID].scroll;
    check(
        settled == 2 * pixels(packet),
        "面板切换后不应带入旧的小数位移",
    )?;
    app.input(PANEL_ID, WM_MOUSEWHEEL, (-120i32 << 16) as usize, point);
    let p = app.panels.get_mut(&PANEL_ID).unwrap();
    p.position(offset, dpi + 24, false);
    p.position(origin, dpi, false);
    app.paint_panel(PANEL_ID);
    let p = &app.panels[&PANEL_ID];
    check(
        p.scroll == settled && p.hover.is_none() && p.reachable(),
        "缩放切换后残留滚轮状态",
    )?;
    Ok(
        json!({"packets":120,"delta":-1,"paints":burst,"row_px":layout.row_height,
        "negative_screen":true,"hover_and_press":true,"reverse_packets":4,"right_cancel":true,
        "cross_panel_reset":true,"dpi_reset":true}),
    )
}

/// Queue keyboard, scrollbar and button messages together, so no paint
/// separates a logical position change from the next pointer action.
fn navigation_and_marquee(app: &mut App) -> Result<Value, String> {
    use sirius_render::Hit;
    let p = app.panels.get_mut(&PANEL_ID).unwrap();
    let (h, origin, dpi) = (p.h, p.rect, p.dpi);
    let fixed = sirius_core::Rect {
        w: 330,
        h: 274,
        ..origin
    };
    p.position(fixed, 96, false);
    p.scroll = 0;
    p.selected.clear();
    p.focus = None;
    let first = p.row(0).ok_or("缺少文件")?.entry.path.clone();
    check(
        p.len() == 100 && p.hit(20, 80) == Hit::Item(0) && p.hit(324, 240) == Hit::Scroll,
        "首项与滚动条位置不符",
    )?;
    app.paint_panel(PANEL_ID);
    pump(app, WAIT, |a| painted(&a.panels[&PANEL_ID]))?;
    let mouse = |message, x: i32, y: i32| enqueue(h, message, 0, ((y << 16) | x) as isize);
    let key = |vk: u16| enqueue(h, WM_KEYDOWN, vk as usize, 0);
    for keyboard in [true, false] {
        if keyboard {
            key(VK_END)?;
        } else {
            mouse(WM_LBUTTONDOWN, 324, 240)?;
            mouse(WM_LBUTTONUP, 324, 240)?;
        }
        mouse(WM_LBUTTONDOWN, 20, 80)?;
        mouse(WM_LBUTTONUP, 20, 80)?;
        pump(app, WAIT, |a| {
            a.drag.is_none() && painted(&a.panels[&PANEL_ID])
        })?;
        let p = &app.panels[&PANEL_ID];
        check(
            p.scroll == 0
                && p.focus == Some(0)
                && p.selected.len() == 1
                && p.selected.contains(&first),
            "重绘前的点击应仍选中原位置文件",
        )?;
    }
    key(VK_END)?;
    pump(app, WAIT, |a| {
        let p = &a.panels[&PANEL_ID];
        p.scroll == p.layout().max_scroll && painted(p)
    })?;
    check(
        app.panels[&PANEL_ID].hit(20, 80) == Hit::Item(93),
        "提交后应使用新的滚动位置",
    )?;
    key(VK_HOME)?;
    pump(app, WAIT, |a| {
        a.panels[&PANEL_ID].scroll == 0 && painted(&a.panels[&PANEL_ID])
    })?;

    for hold in [false, true] {
        let p = app.panels.get_mut(&PANEL_ID).unwrap();
        p.position(sirius_core::Rect { w: 350, ..fixed }, 96, false);
        p.selected.clear();
        p.focus = None;
        app.paint_panel(PANEL_ID);
        let p = app.panels.get_mut(&PANEL_ID).unwrap();
        p.begin_resize();
        p.position(sirius_core::Rect { w: 351, ..fixed }, 96, true);
        // Start on exactly the first transition frame, without sleeping or
        // relying on the timing of the composition clock in the test runner.
        p.finish_resize(true);
        app.paint_panel(PANEL_ID);
        let p = &app.panels[&PANEL_ID];
        check(
            p.animating && p.hit(280, 139) == Hit::Item(5),
            "未显示预期的首帧",
        )?;
        let expected: std::collections::HashSet<_> = (3..=5)
            .map(|i| p.row(i).unwrap().entry.path.clone())
            .collect();
        mouse(WM_LBUTTONDOWN, 4, 120)?;
        mouse(WM_MOUSEMOVE, 280, 149)?;
        if hold {
            key(VK_END)?;
            pump(app, WAIT, |a| {
                a.drag.is_some() && painted(&a.panels[&PANEL_ID])
            })?;
            let p = &app.panels[&PANEL_ID];
            check(
                p.hit(280, 139) == Hit::Item(5) && p.selected == expected && p.scroll == 0,
                "框选中途重绘不能换行或切换到下一帧",
            )?;
        }
        mouse(WM_LBUTTONUP, 280, 149)?;
        pump(app, WAIT, |a| {
            a.drag.is_none() && painted(&a.panels[&PANEL_ID])
        })?;
        let p = &app.panels[&PANEL_ID];
        check(
            p.selected == expected && p.marquee.is_none() && p.hit(280, 139) == Hit::Item(7),
            "重排结束后需保留用户框选的三个文件",
        )?;
    }
    let p = app.panels.get_mut(&PANEL_ID).unwrap();
    p.position(origin, dpi, false);
    p.selected.clear();
    p.focus = None;
    app.paint_panel(PANEL_ID);
    Ok(
        json!({"unpainted_key":0,"unpainted_thumb":0,"painted_end":93,
        "fast_marquee":[3,4,5],"held_marquee":[3,4,5]}),
    )
}

/// Keep a posted message ahead of generated WM_PAINT. A backlog of other
/// windows' notifications must not starve a queued wheel movement indefinitely.
/// Only our own fixture receives messages. No physical pointer is involved.
fn busy_queue(app: &mut App) -> Result<Value, String> {
    let p = app.panels.get_mut(&PANEL_ID).unwrap();
    p.cancel_wheel();
    p.scroll = 0;
    let h = p.h;
    let touch = Touch::new(p)?;
    let row = p.layout().row_height;
    app.paint_panel(PANEL_ID);
    pump(app, WAIT, |a| painted(&a.panels[&PANEL_ID]))?;
    let mut waits = Vec::new();
    for step in 1..=2 {
        let expected = step * row;
        let start = Instant::now();
        enqueue(h, WM_MOUSEWHEEL, (-120i32 << 16) as usize, touch.screen)?;
        enqueue(h, WM_NULL, 0, 0)?;
        // Replenish the small queue at the same rate as dispatch.
        let mut msg = MSG::default();
        while app.panels[&PANEL_ID].scroll != expected {
            check(
                start.elapsed() < Duration::from_millis(250),
                "消息队列持续有通知时滚动停滞",
            )?;
            if unsafe { PeekMessageW(&mut msg, NONE, 0, 0, PM_REMOVE) } != 0 {
                if msg.hwnd == h && msg.message == WM_NULL {
                    enqueue(h, WM_NULL, 0, 0)?;
                }
                unsafe {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
            while let Some(event) = pop() {
                app.event(event);
            }
            std::thread::yield_now();
        }
        waits.push(ms(start.elapsed()));
        let p = &app.panels[&PANEL_ID];
        let (x, y) = touch.client;
        check(
            p.current_target(x, y, p.hit(x, y)),
            "队列繁忙时滚动命中与画面不一致",
        )?;
    }
    let paints = app.panels[&PANEL_ID].paints;
    pump(app, WAIT, |a| painted(&a.panels[&PANEL_ID]))?;
    check(
        app.panels[&PANEL_ID].paints == paints,
        "滚动结束后有重复绘制",
    )?;
    Ok(json!({"input_to_paint_ms":waits, "final_scroll":2*row}))
}

fn exercise() -> Result<(), String> {
    let err = |e: std::io::Error| e.to_string();
    let temp = tempfile::tempdir().map_err(err)?;
    let desktop = temp.path().join("Desktop");
    fs::create_dir(&desktop).map_err(err)?;
    for i in 0..500 {
        let ext = ["txt", "rs", "zip", "dat", "png"][i % 5];
        fs::write(desktop.join(format!("报告-{i:03}.{ext}")), b"Sirius").map_err(err)?;
    }
    let mut app = make_app(temp.path().join("profile"), &desktop)?;
    app.hidden = true;
    app.sync();
    for p in app.panels.values_mut() {
        p.isolated_display(true);
    }
    app.scan();
    pump(&mut app, WAIT, |a| a.ready)?;
    let mut sequence = None;
    let mut touch_sequence = None;
    for hardware in [true, false] {
        Arc::make_mut(&mut app.session.live)
            .render
            .hardware_acceleration = hardware;
        app.command(1);
        pump(&mut app, WAIT, |a| {
            a.panels.values().filter(|p| p.shown).all(painted)
        })?;
        let shown: Vec<_> = app.panels.values().filter(|p| p.shown).collect();
        check(
            shown.len() == 5
                && shown.iter().map(|p| p.len()).sum::<usize>() == 500
                && shown
                    .iter()
                    .all(|p| p.reachable() && p.renderer.hardware() == hardware),
            "需要五个可见面板、500项和指定绘制后端",
        )?;
        let mut trials = Vec::new();
        for trial in 1..=3 {
            let p = app.panels.get_mut(&PANEL_ID).unwrap();
            p.scroll = 0;
            p.selected.clear();
            p.focus = None;
            app.paint_panel(PANEL_ID);
            click(&mut app, 1)?;
            let before = resources(&app);
            let cpu = cpu_ticks()?;
            let trace = run(&mut app)?;
            let cpu_ms = (cpu_ticks()? - cpu) as f64 / 10000.;
            let offsets: Vec<_> = trace.samples.iter().map(|s| s.scroll_px).collect();
            check(
                *sequence.get_or_insert_with(|| offsets.clone()) == offsets,
                "测试滚动轨迹不一致",
            )?;
            check(
                app.panels
                    .values()
                    .filter(|p| p.shown && p.renderer.hardware() == hardware)
                    .count()
                    == 5,
                "测试时绘制后端改变",
            )?;
            let summary = trace.summary();
            eprintln!("SIRIUS_SCROLL gpu={hardware} trial={trial} {summary}");
            trials.push(
                json!({"run":trial,"cpu_ms":cpu_ms,"start":before,"end":resources(&app),
                "private_bytes":private_working_set()?,"trace":trace.report()}),
            );
        }
        // Keep the original three whole-row trials intact. This separate
        // fourth trial exercises the real in-panel hover and fractional path.
        let p = app.panels.get_mut(&PANEL_ID).unwrap();
        p.scroll = 0;
        p.cancel_wheel();
        app.paint_panel(PANEL_ID);
        let touch = Touch::new(&app.panels[&PANEL_ID])?;
        let touch_start = app.panels[&PANEL_ID].paints;
        let cpu = cpu_ticks()?;
        let track = series(&mut app, Some(touch))?;
        let touch_cpu_ms = (cpu_ticks()? - cpu) as f64 / 10000.;
        let touch_paints = app.panels[&PANEL_ID].paints - touch_start;
        let offsets: Vec<_> = track.samples.iter().map(|s| s.scroll_px).collect();
        check(
            *touch_sequence.get_or_insert_with(|| offsets.clone()) == offsets,
            "两个后端的触控板滚动轨迹不一致",
        )?;
        check(
            app.panels
                .values()
                .filter(|p| p.shown && p.renderer.hardware() == hardware)
                .count()
                == 5,
            "触控板测试时绘制后端改变",
        )?;
        eprintln!("SIRIUS_TOUCH gpu={hardware} {}", track.summary());
        // Observe the actual return to a blocking message wait, outside all
        // timed intervals. Count late icon paints as well as input redraws.
        let paints = |a: &App| a.panels.values().map(|p| p.paints).sum::<u64>();
        let before = paints(&app);
        let ticks = cpu_ticks()?;
        let start = Instant::now();
        let wakes = visible::wait_idle(&mut app, start, Duration::from_millis(500))?;
        let quiet = json!({"elapsed_ms":ms(start.elapsed()),"wakeups":wakes,
            "paints":paints(&app)-before,"process_cpu_100ns":cpu_ticks()?-ticks});
        eprintln!("SIRIUS_AFTER_SCROLL gpu={hardware} {quiet}");
        let precision = precision_gestures(&mut app)?;
        eprintln!("SIRIUS_PRECISION gpu={hardware} {precision}");
        let navigation = navigation_and_marquee(&mut app)?;
        eprintln!("SIRIUS_NAVIGATION gpu={hardware} {navigation}");
        let busy = busy_queue(&mut app)?;
        eprintln!("SIRIUS_BUSY_SCROLL gpu={hardware} {busy}");
        let stream = stream::run(&mut app, hardware, false)?;
        let moving = stream::run(&mut app, hardware, true)?;
        let p = &app.panels[&PANEL_ID];
        check(
            app.icons.stats().0 > 0,
            "需将本次构建的 sirius-shell.exe 放在测试程序旁，测量实际图标",
        )?;
        let report = json!({"hardware":hardware,"debug":cfg!(debug_assertions),
            "dpi":p.dpi,"panel_px":[p.rect.w,p.rect.h],"panels":5,"items":500,
            "after_scroll":quiet,"stream":stream,"moving_wheel":moving,"busy_queue":busy,
            "touch":{"packets":PACKETS,"messages":track.samples.len()*PACKETS.len(),
                "paints":touch_paints,"cpu_ms":touch_cpu_ms,"trace":track.report()},
            "hz":app.topo.primary().hz,"trials":trials,"precision":precision,"navigation":navigation});
        if std::env::var_os("SIRIUS_SCROLL_LOCAL").is_some() {
            // Independent A/B worktrees and target dirs must not overwrite the
            // release evidence in target/previews.
            let name = if hardware {
                "scroll-gpu.json"
            } else {
                "scroll-cpu.json"
            };
            let path = std::env::current_exe().map_err(err)?.with_file_name(name);
            fs::write(path, report.to_string()).map_err(err)?;
        } else {
            save_report("scroll", hardware, &report)?;
        }
        app.command(1);
    }
    app.shutdown()?;
    temp.close().map_err(err)
}

#[test]
fn missing_observations_never_shortcut_the_rolling_budget() {
    let samples = (0..3)
        .map(|i| {
            let post = 1024. + i as f64 * BUDGET;
            Sample {
                deadline: post,
                post,
                handler: post,
                paint_start: post,
                paint_end: post + 1.,
                done: post + 1. + f64::from(i == 2) * 0.000_001,
                scroll_px: i,
                observed_qpc: 0,
                completed: None,
                swap: None,
            }
        })
        .collect();
    let summary = Series {
        samples,
        qpc_hz: 10_000_000,
    }
    .summary();
    assert_eq!(summary["post_interval"]["above_budget"], 0);
    assert_eq!(summary["completion_interval"]["n"], 2);
    assert_eq!(summary["completion_interval"]["above_budget"], 1);
    assert_eq!(summary["target_intervals"]["unavailable"], 2);
    assert!(summary["target_intervals"]["observed"].is_null());
}

#[test]
#[ignore = "Isolated 60 Hz Windows scroll experiment, 180 updates × 4 × 2"]
fn scroll_60hz() {
    const CHILD: &str = "SIRIUS_SCROLL_CHILD";
    if std::env::var_os(CHILD).is_some() {
        crate::capture::IsolatedDesktop::new()
            .run(exercise)
            .unwrap();
    } else {
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--ignored",
                "--exact",
                "diagnostic::performance::scroll::scroll_60hz",
                "--test-threads=1",
                "--nocapture",
            ])
            .env(CHILD, "1")
            .status()
            .unwrap();
        assert!(status.success(), "独立滚动测试失败");
    }
}
