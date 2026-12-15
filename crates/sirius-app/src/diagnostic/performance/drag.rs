//! A synthetic 30-second drag on the test desktop. Client coordinates are
//! constructed for this HWND only. Never move the physical pointer or activate
//! the input desktop. Window submissions and DWM observations are separate.
use super::*;
use sirius_render::{Hit, header_height};
fn point(x: i32, y: i32) -> isize {
    (x as u16 as u32 | ((y as u16 as u32) << 16)) as isize
}

pub(super) fn measure_motion(app: &mut App, hardware: bool) -> Result<(), String> {
    let panel = &app.panels[&PANEL_ID];
    let h = panel.h;
    let origin = panel.rect;
    let y = header_height(panel.dpi) / 2;
    let layout = panel.layout();
    let x = (0..origin.w)
        .rev()
        .find(|&x| matches!(layout.hit(x, y), Hit::Title | Hit::TitleText))
        .ok_or("找不到标题栏拖动区域")?;
    let screen = app.topo.primary().clone();
    let work = screen.work;
    let span = work.w - origin.w - 32;
    check(
        span > 32 && panel.reachable() && app.diagnostic && !app.guard.frozen(),
        "独立桌面没有可用拖动空间",
    )?;
    let gpu = panel.renderer.hardware();
    let hz = screen.hz.clamp(1., 4000.);
    let before = app.session.live.clone();
    let mut intervals = Vec::new();
    let mut trace = Vec::new();
    let mut inputs = 0;
    let mut last = None;
    let mut prev = origin;
    let mut frames = std::collections::HashSet::new();
    app.input(PANEL_ID, WM_LBUTTONDOWN, 0, point(x, y));
    let start = Instant::now();
    let speed = (hz * 4.).max(500.);
    let offset = (origin.x - work.x - 16).clamp(0, span);
    let mut input = origin.x;
    let mut input_us = 0u64;
    let mut msg = MSG::default();
    while start.elapsed() < Duration::from_secs(30) {
        unsafe {
            while PeekMessageW(&mut msg, NONE, 0, 0, PM_REMOVE) != 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        while let Some(event) = pop() {
            app.event(event);
        }
        check(
            app.drag.is_some() && !app.guard.frozen(),
            "测量期间拖动被中断",
        )?;
        let current = app.panels[&PANEL_ID].rect;
        if current != prev {
            let elapsed = start.elapsed();
            let mut pos = RECT::default();
            check(
                unsafe { GetWindowRect(h, &mut pos) } != 0
                    && pos.left == current.x
                    && pos.top == current.y
                    && current.x == input
                    && current.y == origin.y
                    && origin.w == current.w
                    && origin.h == current.h,
                "提交的位置、真实窗口或抓取点不一致",
            )?;
            if let Some(time) = last {
                intervals.push(ms(elapsed - time));
            }
            let s = app.clock.stats();
            check(
                s.adapter == screen.adapter && s.output == screen.output,
                "窗口移动使用了错误的适配器或屏幕时钟",
            )?;
            if s.present_qpc != 0 {
                frames.insert(s.present_qpc);
            }
            trace.push((
                elapsed.as_micros() as u64,
                current.x,
                s.hz,
                s.output,
                s.frame,
                s.present_qpc,
                s.refresh_count,
                input_us,
                s.adapter,
                0u64, // This probe stays on one output throughout the drag.
            ));
            last = Some(elapsed);
            prev = current;
        }
        let phase =
            (span - offset + (start.elapsed().as_secs_f64() * speed).round() as i32) % (2 * span);
        let next = work.x + 16 + (span - phase).abs();
        if next != input {
            input = next;
            inputs += 1;
            input_us = start.elapsed().as_micros() as u64;
            app.input(PANEL_ID, WM_MOUSEMOVE, 0, point(x + input - current.x, y));
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    let elapsed = start.elapsed().as_secs_f64();
    check(intervals.len() > 16, "未收到足够的原生窗口移动样本")?;
    let live = app.panels[&PANEL_ID].rect;
    let target = sirius_core::Rect {
        x: work.x + 16 + span / 2,
        ..origin
    };
    let peers = app
        .panels
        .iter()
        .filter(|(id, p)| **id != PANEL_ID && p.shown)
        .map(|(_, p)| p.rect)
        .collect::<Vec<_>>();
    let dropped = target.snapped(work, &peers, crate::input::snap_distance(screen.dpi));
    app.input(PANEL_ID, WM_LBUTTONUP, 0, point(x + target.x - live.x, y));
    check(
        app.drag.is_none()
            && app.panels[&PANEL_ID].rect == dropped
            && app.state().placement(&app.topo, PANEL_ID).0 == dropped,
        "松手后未保存预期落点",
    )?;
    let count = trace.len();
    let idle = Instant::now();
    pump(app, WAIT, |_| idle.elapsed() >= Duration::from_millis(300))?;
    check(
        app.panels[&PANEL_ID].rect == dropped,
        "松手后有延迟帧覆盖位置",
    )?;
    app.command(6);
    pump(app, WAIT, |a| !a.guard.frozen() && a.ready)?;
    check(
        app.state() == &*before && app.panels[&PANEL_ID].rect == origin,
        "撤销拖动未恢复原始布局",
    )?;
    let summary = json!({"requested_gpu":hardware,"actual_gpu":gpu,"configured_hz":hz,"elapsed_s":elapsed,
        "input_count":inputs,"input_hz":inputs as f64/elapsed,"position_updates":count,
        "updates_per_second":count as f64/elapsed,"interval_ms":stats(&intervals,1500./hz),
        "distinct_dwm_qpc_observations":frames.len(),"drop_and_undo":true,
        "scope":"Synthetic client messages on a non-input desktop, five panels, 500 entries. HWND movement only. DWM samples describe prior completions and do not prove scan-out."});
    eprintln!("SIRIUS_MOTION {summary}");
    save_report(
        "drag",
        hardware,
        &json!({"summary":summary,
        "fields":["elapsed_us","window_x","clock_hz","output","completed_frame","completed_qpc","refresh_count","input_us","adapter","target_since_us"],
        "samples":trace}),
    )
}
