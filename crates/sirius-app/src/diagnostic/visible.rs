//! These runs display normal native windows only on a fresh, non-input
//! desktop. A separate STA is essential: the caller has initialized OLE.
use super::*;
use crate::isolated::IsolatedDesktop;
use sirius_render::{Hit, header_height};

pub fn run(flag: &str, started: Instant) -> Result<(), String> {
    let (empty, hardware) = match flag {
        "" => (false, true),
        "-cpu" => (false, false),
        "-empty" => (true, true),
        "-empty-cpu" => (true, false),
        _ => return Err("无效的可见窗口测量场景".into()),
    };
    let desktop = IsolatedDesktop::create()?;
    desktop.run(move || measure(empty, hardware, started))
}

// Match the normal app's blocking wait. Wake only on real messages or the
// measurement deadline, including broadcasts sent directly to the window proc.
pub(super) fn wait_idle(app: &mut App, start: Instant, length: Duration) -> Result<u64, String> {
    let mut wakeups = 0;
    let mut msg = MSG::default();
    while let Some(left) = length.checked_sub(start.elapsed()) {
        let timeout = left.as_nanos().div_ceil(1_000_000).max(1) as u32;
        let result = unsafe {
            MsgWaitForMultipleObjectsEx(
                0,
                std::ptr::null(),
                timeout,
                QS_ALLINPUT,
                MWMO_INPUTAVAILABLE,
            )
        };
        if result == WAIT_FAILED {
            return Err(std::io::Error::last_os_error().to_string());
        }
        if result != WAIT_TIMEOUT {
            wakeups += 1
        }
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
            app.running && !app.save_error && app.panels.values().all(|p| !p.failed),
            "空闲测试期间程序退出、保存或绘制失败",
        )?;
    }
    Ok(wakeups)
}

fn measure(empty: bool, hardware: bool, started: Instant) -> Result<(), String> {
    let err = |e: std::io::Error| e.to_string();
    let temp = tempfile::tempdir().map_err(err)?;
    let root = temp.path().join("profile");
    let desktop = temp.path().join("Desktop");
    fs::create_dir(&desktop).map_err(err)?;
    let count = if empty { 0 } else { 500 };
    for i in 0..count {
        let ext = ["txt", "rs", "zip", "dat", "png"][i % 5];
        fs::write(desktop.join(format!("测量-{i:03}.{ext}")), b"Sirius").map_err(err)?;
    }
    let fixture = started.elapsed();
    let launch = Instant::now();
    let mut app = make_app(root, &desktop)?;
    check(
        app.diagnostic && app.tray.is_none() && !app.hotkey && app.takeover.is_none(),
        "隔离桌面测试禁止连接系统入口",
    )?;
    Arc::make_mut(&mut app.session.live)
        .render
        .hardware_acceleration = hardware;
    app.hidden = true;
    app.sync();
    for p in app.panels.values_mut() {
        p.isolated_display(true)
    }
    app.hidden = false;
    app.scan();
    app.sync();
    let wait = Duration::from_secs(15);
    pump(&mut app, wait, |a| {
        a.ready
            && a.panels
                .values()
                .filter(|p| p.shown)
                .all(|p| p.reachable() && p.paints != 0)
    })?;
    let visible = app.panels.values().filter(|p| p.shown).count();
    let gpu = app
        .panels
        .values()
        .filter(|p| p.shown && p.renderer.hardware())
        .count();
    check(
        visible == if empty { 1 } else { 5 }
            && app.panels.values().map(Canvas::len).sum::<usize>() == count,
        "基准面板或条目数量不正确",
    )?;
    let first = launch.elapsed();
    let id = *app
        .panels
        .iter()
        .find(|(_, p)| p.shown)
        .ok_or("没有可见面板")?
        .0;
    // A posted click must reach the actual deferred dispatcher. Require both
    // the visible state change and a subsequent paint before timing readiness.
    for expected in [true, false] {
        let p = &app.panels[&id];
        let y = header_height(p.dpi) / 2;
        let layout = p.layout();
        let x = (0..p.rect.w)
            .find(|&x| layout.hit(x, y) == Hit::Search)
            .ok_or("找不到搜索按钮")?;
        let pos = (x as u16 as u32 | ((y as u16 as u32) << 16)) as isize;
        let paints = p.paints;
        for m in [WM_LBUTTONDOWN, WM_LBUTTONUP] {
            check(unsafe { PostMessageW(p.h, m, 0, pos) } != 0, "不能投递点击")?;
        }
        pump(&mut app, wait, |a| {
            let p = &a.panels[&id];
            p.reachable() && p.searching == expected && p.paints > paints
        })?;
    }
    let interactive = launch.elapsed();
    let total = started.elapsed();
    idle_measure(&mut app)?;
    check(
        app.ready
            && app.panels.values().filter(|p| p.reachable()).count() == visible
            && app.panels.values().map(Canvas::len).sum::<usize>() == count
            && app.revision == 0,
        "测试期间出现意外变更",
    )?;
    app.shutdown()?;
    temp.close().map_err(err)?;
    let ms = |t: Duration| t.as_secs_f64() * 1000.;
    println!(
        "{}",
        serde_json::json!({"status":"pass","isolated_desktop":true,"panels":visible,
        "items":count,"requested_gpu":hardware,"gpu_panels":gpu,"fixture_ms":ms(fixture),
        "first_visible_ms":ms(first),"interactive_ms":ms(interactive),"including_fixture_ms":ms(total)})
    );
    Ok(())
}
