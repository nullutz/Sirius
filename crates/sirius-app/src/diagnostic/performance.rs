//! Runs exclusively inside the private desktop fixture. Measure the actual
//! window procedure, deferred dispatcher and paint completion. Neither Present
//! nor a returned layered-window update measures physical scan-out.
use super::*;
use serde_json::{Value, json};
use windows_sys::Win32::System::Threading::{
    GR_GDIOBJECTS, GR_USEROBJECTS, GetCurrentProcess, GetGuiResources, GetProcessHandleCount,
};

mod drag;
mod scroll;
const PANEL_ID: Id = 2;
const WAIT: Duration = Duration::from_secs(12);

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.
}

fn stats(values: &[f64], budget: f64) -> Value {
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    let rank = |percent: usize| sorted[(percent * sorted.len()).div_ceil(100) - 1];
    json!({"n":sorted.len(),"median_ms":rank(50),"p95_ms":rank(95),"max_ms":rank(100),
           "budget_ms":budget,"above_budget":values.iter().filter(|v| **v>budget).count()})
}

fn resources(app: &App) -> Value {
    let (bytes, previews, pending) = app.icons.stats();
    unsafe {
        let process = GetCurrentProcess();
        let mut handles = 0;
        let ok = GetProcessHandleCount(process, &mut handles);
        json!({"handles":(ok!=0).then_some(handles),
            "gdi":GetGuiResources(process,GR_GDIOBJECTS),"user":GetGuiResources(process,GR_USEROBJECTS),
            "icon_bytes":bytes,"previews":previews,"icons_pending":pending,
            "gpu_panels":app.panels.values().filter(|p|p.shown && p.renderer.hardware()).count()})
    }
}

fn painted(p: &Canvas) -> bool {
    !p.failed && unsafe { GetUpdateRect(p.h, std::ptr::null_mut(), 0) == 0 }
}

fn enqueue(h: HWND, message: u32, w: usize, l: isize) -> Result<(), String> {
    check(
        unsafe { PostMessageW(h, message, w, l) } != 0,
        "无法投递隔离窗口消息",
    )
}

fn click(app: &mut App, index: usize) -> Result<f64, String> {
    let panel = &app.panels[&PANEL_ID];
    let layout = panel.layout();
    let [left, top, right, _] = layout.viewport();
    let x = left + (right - left) * (index as i32 * 2 + 1) / (2 * layout.columns as i32);
    let y = top + layout.row_height / 2;
    check(
        layout.hit(x, y) == sirius_render::Hit::Item(index),
        "性能测试点击落点",
    )?;
    let point = (x as u16 as u32 | ((y as u16 as u32) << 16)) as isize;
    let started = Instant::now();
    enqueue(panel.h, WM_LBUTTONDOWN, 0, point)?;
    enqueue(panel.h, WM_LBUTTONUP, 0, point)?;
    pump(app, WAIT, |a| {
        let panel = &a.panels[&PANEL_ID];
        a.drag.is_none() && panel.focus == Some(index) && painted(panel)
    })?;
    Ok(ms(started.elapsed()))
}

/// Shrink only the in-memory work rectangle, then resample the unchanged
/// local displays through the real 800+200 ms topology guard. No display
/// settings are changed. The last WAKE includes the stable sample callback.
fn restore_work_area(app: &mut App) -> Result<(f64, f64), String> {
    let original = app.panels[&PANEL_ID].rect;
    let mut primary = app.topo.primary().clone();
    primary.work.w -= (primary.work.w / 8).max(1);
    app.topo = Topology {
        monitors: vec![primary],
    };
    app.sync_panels(true);
    pump(app, WAIT, |a| {
        a.panels.values().filter(|p| p.shown).all(painted)
    })?;
    check(
        app.panels[&PANEL_ID].rect != original,
        "模拟工作区没有改变面板位置",
    )?;
    let start = Instant::now();
    enqueue(app.owner, WM_DISPLAYCHANGE, 0, 0)?;
    let mut stable = None;
    let mut msg = MSG::default();
    loop {
        unsafe {
            while PeekMessageW(&mut msg, NONE, 0, 0, PM_REMOVE) != 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        while let Some(e) = pop() {
            let sampling = app.guard.frozen();
            let before = Instant::now();
            app.event(e);
            if sampling && !app.guard.frozen() {
                stable = Some(before);
            }
        }
        if let Some(then) = stable
            && !app.guard.frozen()
            && app.panels.values().filter(|p| p.shown).all(painted)
        {
            check(
                app.panels[&PANEL_ID].rect == original,
                "拓扑稳定后未恢复原布局",
            )?;
            for p in app.panels.values().filter(|p| p.shown) {
                let mut actual = RECT::default();
                check(
                    unsafe { GetWindowRect(p.h, &mut actual) } != 0
                        && (actual.left, actual.top, actual.right, actual.bottom)
                            == (p.rect.x, p.rect.y, p.rect.right(), p.rect.bottom()),
                    "拓扑恢复后的原生位置不一致",
                )?;
            }
            let end = Instant::now();
            return Ok((ms(end - start), ms(end - then)));
        }
        check(start.elapsed() < WAIT, "等待性能测试拓扑恢复超时")?;
        unsafe {
            MsgWaitForMultipleObjects(0, std::ptr::null(), 0, 100, QS_ALLINPUT);
        }
    }
}

fn measure(app: &mut App, hardware: bool) -> Result<(), String> {
    let shown: Vec<_> = app.panels.values().filter(|p| p.shown).collect();
    let screen = app.topo.primary();
    check(
        shown.len() == 5
            && shown.iter().map(|p| p.len()).sum::<usize>() == 500
            && shown
                .iter()
                .all(|p| p.reachable() && p.rect == p.rect.clamped(screen.work)),
        "性能样本需要 5 个主屏面板和 500 个合成文件",
    )?;
    let gpu = shown.iter().filter(|p| p.renderer.hardware()).count();
    let backend = match gpu {
        0 => "CPU",
        5 => "GPU",
        _ => "mixed",
    };
    let revision = app.revision;
    let panel = app.panels.get_mut(&PANEL_ID).unwrap();
    panel.scroll = 0;
    panel.focus = None;
    panel.selected.clear();
    app.paint_panel(PANEL_ID);
    for i in 0..10 {
        click(app, i % 2)?;
    }
    let start = resources(app);
    let cpu = cpu_ticks()?;
    let clicks = (0..120)
        .map(|i| click(app, i % 2))
        .collect::<Result<Vec<_>, _>>()?;
    let series = scroll::run(app)?;
    let scroll = series.service();
    let gaps = series.gaps();
    let mut recovery = Vec::new();
    let mut apply = Vec::new();
    for _ in 0..3 {
        let (all, after) = restore_work_area(app)?;
        recovery.push(all);
        apply.push(after);
    }
    check(app.revision == revision, "性能测试意外改变持久化布局")?;
    check(
        app.panels
            .values()
            .filter(|p| p.shown && p.renderer.hardware())
            .count()
            == gpu,
        "测量过程中绘制后端变化",
    )?;
    let panel = &app.panels[&PANEL_ID];
    let summary = json!({
        "requested_gpu":hardware,"backend":backend,"debug":cfg!(debug_assertions),
        "physical_monitors":app.topo.monitors.len(),"primary_hz":app.topo.primary().hz,
        "dpi":panel.dpi,"panel_px":[panel.rect.w,panel.rect.h],"panels":5,"items":500,
        "click_to_paint":stats(&clicks,50.),"wheel_to_paint":stats(&scroll,16.7),
        "completion_interval":stats(&gaps,16.7),"stable_to_paint":stats(&apply,2000.),
        "display_change_to_paint":stats(&recovery,2000.),"cpu_ms":(cpu_ticks()?-cpu) as f64/10000.,
        "start":start,"end":resources(app),
        "scope":"Private desktop, UI-thread return after painting, synthetic 60 Hz input on primary, no scan-out or physical mode change. Helper memory and GPU allocations not sampled."
    });
    eprintln!("SIRIUS_PERF {summary}");
    let report = json!({"summary":summary,"click_ms":clicks,"wheel_ms":scroll,"gap_ms":gaps,
        "recovery_ms":recovery,"apply_ms":apply,"scroll":series.report()});
    save_report("performance", hardware, &report)
}

fn save_report(prefix: &str, hardware: bool, report: &Value) -> Result<(), String> {
    let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/previews");
    let mode = if hardware { "hardware" } else { "software" };
    let profile = if cfg!(debug_assertions) {
        "debug"
    } else {
        "release"
    };
    let name = format!("{prefix}-{mode}-{profile}.json");
    fs::create_dir_all(&out)
        .and_then(|_| fs::write(out.join(name), report.to_string()))
        .map_err(|e| e.to_string())
}

pub(super) fn benchmark(app: &mut App) -> Result<(), String> {
    check(
        app.diagnostic && app.tray.is_none() && app.takeover.is_none() && !app.hidden,
        "仅允许使用非输入桌面的诊断实例",
    )?;
    let saved = app.session.live.clone();
    let recall = app.recall;
    app.command(1);
    for p in app.panels.values_mut() {
        p.isolated_display(true);
    }
    for hardware in [true, false] {
        Arc::make_mut(&mut app.session.live)
            .render
            .hardware_acceleration = hardware;
        app.command(1);
        pump(app, WAIT, |a| {
            !a.guard.frozen() && a.panels.values().filter(|p| p.shown).all(painted)
        })?;
        measure(app, hardware)?;
        drag::measure_motion(app, hardware)?;
        app.command(1);
    }
    for p in app.panels.values_mut() {
        p.isolated_display(false);
    }
    let panel = app.panels.get_mut(&PANEL_ID).unwrap();
    panel.focus = None;
    panel.selected.clear();
    panel.scroll = 0;
    app.session.live = saved;
    app.recall = recall;
    app.command(1);
    Ok(())
}

fn private_working_set() -> Result<usize, String> {
    use windows::Win32::{
        Foundation::HANDLE,
        System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX2},
    };
    let mut mem = PROCESS_MEMORY_COUNTERS_EX2 {
        cb: size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32,
        ..Default::default()
    };
    unsafe { GetProcessMemoryInfo(HANDLE(GetCurrentProcess()), (&raw mut mem).cast(), mem.cb) }
        .map_err(|e| e.to_string())?;
    check(
        mem.PrivateWorkingSetSize > 0 && mem.PrivateWorkingSetSize <= mem.WorkingSetSize,
        "当前 Windows 未返回可用的私有工作集大小",
    )?;
    Ok(mem.PrivateWorkingSetSize)
}

/// One default inbox visible. This process has not opened Settings, painted
/// any file icons, or initialized the other drawing backend.
fn empty(app: &mut App, hardware: bool) -> Result<(Id, Value), String> {
    Arc::make_mut(&mut app.session.live)
        .render
        .hardware_acceleration = hardware;
    app.hidden = true;
    app.sync();
    for p in app.panels.values_mut() {
        p.isolated_display(true);
    }
    app.hidden = false;
    app.scan();
    app.sync();
    pump(app, WAIT, |a| {
        a.ready && a.panels.values().filter(|p| p.shown).all(painted)
    })?;
    let shown: Vec<_> = app.panels.iter().filter(|(_, p)| p.shown).collect();
    check(
        shown.len() == 1 && shown[0].1.reachable() && app.panels.values().all(|p| p.len() == 0),
        "初始状态应仅显示一个空收件箱",
    )?;
    let id = *shown[0].0;
    let start = Instant::now();
    let mut samples = Vec::new();
    for n in 0..10 {
        let due = Duration::from_millis(1500 + 250 * n);
        pump(app, WAIT, |_| start.elapsed() >= due)?;
        samples.push(private_working_set()?);
    }
    let mut sorted = samples.clone();
    sorted.sort_unstable();
    let p = &app.panels[&id];
    Ok((
        id,
        json!({
            "visible_panels":1,"panel_windows":app.panels.len(),"items":0,"dpi":p.dpi,
            "panel_px":[p.rect.w,p.rect.h],"actual_gpu":p.renderer.hardware(),
            "sample_span_ms":ms(start.elapsed()),"private_working_set_bytes":samples,
            "median_bytes":(sorted[4]+sorted[5])/2,"max_bytes":sorted[9],
            "resources":resources(app)
        }),
    ))
}

fn toggle_search(app: &mut App, id: Id) -> Result<f64, String> {
    let panel = &app.panels[&id];
    let y = sirius_render::header_height(panel.dpi) / 2;
    let x = panel.rect.w - 3 * (33 * panel.dpi as i32 / 96).min(panel.rect.w / 4) / 2;
    check(
        panel.hit(x, y) == sirius_render::Hit::Search,
        "搜索按钮落点",
    )?;
    let point = (x as u16 as u32 | ((y as u16 as u32) << 16)) as isize;
    let previous = panel.searching;
    let start = Instant::now();
    enqueue(panel.h, WM_LBUTTONDOWN, 0, point)?;
    enqueue(panel.h, WM_LBUTTONUP, 0, point)?;
    pump(app, WAIT, |a| {
        a.panels[&id].searching != previous && painted(&a.panels[&id])
    })?;
    Ok(ms(start.elapsed()))
}

/// jobs::watch accumulates 256-entry batches off-thread, publishing a complete
/// directory snapshot on the last batch. Verify both an initially empty UI and
/// the still-interactive previous snapshot during an explicit refresh.
fn scan_and_click(app: &mut App, id: Id, refresh: bool) -> Result<Value, String> {
    let started = Instant::now();
    if refresh {
        app.index
            .send(Request::Refresh)
            .map_err(|e| e.to_string())?;
    } else {
        app.scan();
    }
    // Wait for the application's actual scan-start notification. App::scan
    // clears ready immediately, before the worker receives the request.
    pump(app, WAIT, |a| !a.ready && !a.panels[&id].status.is_empty())?;
    let mut inputs = Vec::new();
    let mut completed_before_ready = 0;
    while !app.ready {
        check(started.elapsed() < WAIT, "一万项目录扫描超时")?;
        inputs.push(if refresh {
            click(app, inputs.len() % 2)?
        } else {
            toggle_search(app, id)?
        });
        if !app.ready {
            completed_before_ready += 1;
            unsafe {
                MsgWaitForMultipleObjects(0, std::ptr::null(), 0, 8, QS_ALLINPUT);
            }
            pump(app, WAIT, |_| true)?;
        }
    }
    pump(app, WAIT, |a| {
        a.panels.values().filter(|p| p.shown).all(painted)
    })?;
    check(completed_before_ready > 0, "列表更新前未完成任何交互")?;
    check(
        app.panels[&PANEL_ID].len() == 10_000,
        "文档面板应完整接收一万项",
    )?;
    Ok(json!({
        "to_paint_ms":ms(started.elapsed()),"items":app.panels[&PANEL_ID].len(),
        "interaction":if refresh {"select_file"} else {"toggle_search"},
        "completed_before_ready":completed_before_ready,
        "response":stats(&inputs, 50.),"response_ms":inputs
    }))
}

fn empty_then_large(hardware: bool) -> Result<(), String> {
    let err = |e: std::io::Error| e.to_string();
    let temp = tempfile::tempdir().map_err(err)?;
    let blank = temp.path().join("Empty");
    let large = temp.path().join("Large");
    fs::create_dir(&blank).map_err(err)?;
    fs::create_dir(&large).map_err(err)?;
    let mut app = make_app(temp.path().join("profile"), &blank)?;
    let (inbox, memory) = empty(&mut app, hardware)?;
    eprintln!("SIRIUS_EMPTY {memory}");
    let filename = |i: usize| format!("测试文档-{i:05}.txt");
    for i in 0..10_000 {
        fs::write(large.join(filename(i)), b"Sirius").map_err(err)?;
    }
    app.index.send(Request::Quit).map_err(|e| e.to_string())?;
    app.index = jobs::watch(vec![large.clone()], app.sink.clone());
    let initial = scan_and_click(&mut app, inbox, false)?;
    let refresh = scan_and_click(&mut app, PANEL_ID, true)?;
    let p = &app.panels[&PANEL_ID];
    let paths: std::collections::HashSet<_> = p.rows.iter().map(|r| &r.entry.path).collect();
    check(
        p.reachable()
            && paths.len() == 10_000
            && (0..10_000).all(|i| paths.contains(&large.join(filename(i))))
            && app.panels.values().map(Canvas::len).sum::<usize>() == 10_000
            && p.selected.len() == 1
            && p.focus
                .and_then(|i| p.row(i))
                .is_some_and(|r| p.selected.contains(&r.entry.path)),
        "刷新后路径、数量或选中项不一致",
    )?;
    let report = json!({
        "debug":cfg!(debug_assertions),"requested_gpu":hardware,"empty":memory,
        "large":{"initial":initial,"refresh":refresh,"verified_unique_paths":paths.len(),
                 "resources":resources(&app),"private_working_set_bytes":private_working_set()?},
        "scope":"Fresh isolated test process per backend. Empty default desktop, no tray or settings. Real watcher and 10,000 temporary text files. One UI snapshot per scan. Private working set includes the test harness, excludes helpers and GPU allocations."
    });
    eprintln!("SIRIUS_LARGE {}", report["large"]);
    save_report("empty-large", hardware, &report)?;
    app.shutdown()?;
    temp.close().map_err(err)
}

#[test]
#[ignore = "Two isolated Windows graphics sessions, each creating 10,000 temporary files"]
fn empty_and_large() {
    // Separate processes keep each working set free of earlier test allocations,
    // graphics driver caches and Win32 class registrations.
    const MODE: &str = "SIRIUS_TEST_EMPTY_BACKEND";
    match std::env::var(MODE).as_deref() {
        Ok("GPU") | Ok("CPU") => crate::capture::IsolatedDesktop::new()
            .run(|| empty_then_large(std::env::var(MODE).as_deref() == Ok("GPU")))
            .unwrap(),
        _ => {
            for backend in ["GPU", "CPU"] {
                let status = std::process::Command::new(std::env::current_exe().unwrap())
                    .args([
                        "--ignored",
                        "--exact",
                        "diagnostic::performance::empty_and_large",
                        "--test-threads=1",
                        "--nocapture",
                    ])
                    .env(MODE, backend)
                    .status()
                    .unwrap();
                assert!(status.success(), "{backend} 隔离测试失败");
            }
        }
    }
}
