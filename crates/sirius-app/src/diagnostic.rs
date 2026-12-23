//! Exercise the shipped EXE against a disposable profile. No Shell registrations,
//! tray, global keys, user desktop enumeration or icon takeover in this mode.
use super::*;
#[cfg(test)]
mod icon_refresh;
mod integration;
use sirius_index::Entry;
use std::{fs, time::Duration};

fn check(ok: bool, what: &str) -> Result<(), String> {
    if ok {
        Ok(())
    } else {
        Err(format!("回归检查失败：{what}"))
    }
}
pub(super) fn pump(
    app: &mut App,
    timeout: Duration,
    until: impl Fn(&App) -> bool,
) -> Result<(), String> {
    let started = Instant::now();
    loop {
        let mut msg = MSG::default();
        unsafe {
            while PeekMessageW(&mut msg, NONE, 0, 0, PM_REMOVE) != 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        while let Some(e) = pop() {
            app.event(e);
        }
        if until(app) {
            return Ok(());
        }
        if started.elapsed() > timeout {
            return Err("等待后台任务超时".into());
        }
        unsafe {
            MsgWaitForMultipleObjects(0, std::ptr::null(), 0, 100, QS_ALLINPUT);
        }
    }
}
fn paint(app: &mut App) -> Result<usize, String> {
    let mut gpu = 0;
    for p in app.panels.values_mut().filter(|p| p.shown) {
        p.paint(&app.icons)?;
        gpu += usize::from(p.renderer.hardware());
        check(unsafe { IsWindowVisible(p.h) } == 0, "诊断窗口必须保持隐藏")?;
    }
    Ok(gpu)
}
/// Executed only on capture::IsolatedDesktop. Keep the app in diagnostic
/// mode (no real tray, takeover, focus changes or pointer capture) while
/// exercising the actual visibility path of the native panel windows.
#[cfg(test)]
fn visibility_cycles(app: &mut App, id: Id) -> Result<(), String> {
    use sirius_render::{Hit, header_height};
    let expected: Vec<_> = app
        .panels
        .iter()
        .filter(|(_, p)| p.shown)
        .map(|(&key, p)| (key, p.rect, p.renderer.hardware()))
        .collect();
    let revision = app.revision;
    let recall = app.recall;
    let other = expected.iter().find(|(key, _, _)| *key != id).unwrap().0;
    app.command(1);
    for p in app.panels.values_mut() {
        p.isolated_display(true);
    }
    for cycle in 0..5 {
        // One panel temporarily uses header height, then expands on recall.
        Arc::make_mut(&mut app.session.live)
            .panels
            .iter_mut()
            .find(|c| c.id == other)
            .unwrap()
            .collapsed = cycle == 3;
        for &(key, r, _) in &expected {
            let h = app.panels[&key].h;
            check(unsafe { IsWindowVisible(h) } == 0, "全部隐藏后仍有可见面板")?;
            if cycle == 2 || cycle == 4 {
                // Disturb the native geometry without touching the layout.
                let ok = unsafe {
                    SetWindowPos(
                        h,
                        NONE,
                        r.x + 7,
                        r.y + 9,
                        r.w / 2,
                        r.h / 2,
                        SWP_NOACTIVATE | SWP_NOZORDER,
                    )
                };
                check(ok != 0, "模拟隐藏期间原生窗口尺寸变化")?;
            }
        }
        if cycle == 4 {
            app.command(8);
        } else {
            app.event(Event(app.owner, WM_HOTKEY, 2, 0));
        }
        pump(app, Duration::from_secs(2), |_| true)?;
        for &(key, r, hardware) in &expected {
            let p = &app.panels[&key];
            let mut actual = RECT::default();
            let mut client = RECT::default();
            let ok = unsafe {
                IsWindowVisible(p.h) != 0
                    && GetWindowRect(p.h, &mut actual) != 0
                    && GetClientRect(p.h, &mut client) != 0
            };
            let dip = |n: i32| (n * p.dpi as i32 + 48) / 96;
            let header = header_height(p.dpi);
            let height = if p.cfg.collapsed { header } else { r.h };
            check(
                ok && p.shown
                    && !p.failed
                    && p.rect == r
                    && p.renderer.hardware() == hardware
                    && (actual.left, actual.top) == (r.x, r.y)
                    && (client.right, client.bottom) == (r.w, height),
                "重显后窗口位置、客户区或绘制后端发生变化",
            )?;
            let layout = p.layout();
            let b = dip(33).min(r.w / 4);
            check(
                layout.hit(r.w - b / 2, header / 2) == Hit::Menu,
                "重显后菜单命中",
            )?;
            if !p.cfg.collapsed {
                check(
                    layout.hit(r.w - b - b / 2, header / 2) == Hit::Search
                        && layout.hit(r.w - 3, height - 3) == Hit::Resize,
                    "重显后搜索和缩放手柄命中",
                )?;
            }
        }
        let p = &app.panels[&id];
        check(p.hover.is_none(), "重显后不应保留之前的悬停项目")?;
        let l = p.layout();
        let dip = |n: i32| (n * p.dpi as i32 + 48) / 96;
        let x = p.rect.w - dip(15) - (p.rect.w - dip(15) - dip(8)) / (2 * l.columns as i32);
        let y = header_height(p.dpi) + dip(2) + l.row_height * 3 / 2 - l.scroll;
        let i = 2 * l.columns - 1;
        let path = p.row(i).ok_or("测试面板第二行缺少图标")?.entry.path.clone();
        let point = (x as u16 as u32 | ((y as u16 as u32) << 16)) as isize;
        app.input(id, WM_MOUSEMOVE, 0, point);
        check(
            app.panels[&id].hover == Some(Hit::Item(i)),
            "重显后右侧图标悬停",
        )?;
        app.input(id, WM_LBUTTONDOWN, 0, point);
        app.input(id, WM_LBUTTONUP, 0, point);
        let p = &app.panels[&id];
        check(
            p.focus == Some(i) && p.selected.contains(&path),
            "重显后点击右侧图标选错文件",
        )?;
        app.command(1);
    }
    shell_visibility(app, other)?;
    for p in app.panels.values_mut() {
        p.isolated_display(false);
    }
    app.recall = recall;
    app.command(1);
    check(app.revision == revision, "显隐不得改写布局")
}

/// Simulate Shell-level hide/minimize and a TaskbarCreated notification on
/// the non-input desktop. No system key events, Explorer restart or takeover.
#[cfg(test)]
fn shell_visibility(app: &mut App, hidden_id: Id) -> Result<(), String> {
    let saved = app.session.live.clone();
    let rect = app.panels[&hidden_id].rect;
    Arc::make_mut(&mut app.session.live)
        .layouts
        .commit(&app.topo, hidden_id, rect, false);
    app.command(1);
    let wait = Duration::from_secs(12);
    for cycle in 0..10 {
        for p in app.panels.values().filter(|p| p.shown) {
            unsafe {
                ShowWindow(
                    p.h,
                    if cycle % 2 == 0 {
                        SW_HIDE
                    } else {
                        SW_SHOWMINNOACTIVE
                    },
                );
            }
        }
        check(
            !app.hidden && app.shell_hid_panels() && app.desktop_inaccessible(),
            "系统隐藏或最小化后应识别桌面入口不可达",
        )?;
        let focus = unsafe { GetActiveWindow() };
        app.event(Event(app.owner, WM_HOTKEY, 2, 0));
        pump(app, wait, |_| true)?;
        check(
            !app.hidden
                && !app.desktop_inaccessible()
                && app
                    .panels
                    .values()
                    .filter(|p| p.shown)
                    .all(Canvas::reachable),
            "一次快捷键应召回系统隐藏的面板",
        )?;
        check(
            !app.panels[&hidden_id].shown
                && unsafe { IsWindowVisible(app.panels[&hidden_id].h) } == 0,
            "不得召回用户单独隐藏的面板",
        )?;
        check(
            unsafe { GetActiveWindow() } == focus
                && app.panels.values().all(|p| unsafe {
                    GetWindowLongW(p.h, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST == 0
                }),
            "召回不能抢焦点或成为置顶窗口",
        )?;
    }
    for p in app.panels.values().filter(|p| p.shown) {
        unsafe {
            ShowWindow(p.h, SW_HIDE);
        }
    }
    app.event(Event(app.owner, app.taskbar, 0, 0));
    check(app.shell_refresh, "重启后需等待稳定的工作区")?;
    pump(app, wait, |a| !a.shell_refresh && !a.guard.frozen())?;
    check(
        !app.desktop_inaccessible() && !app.panels[&hidden_id].shown,
        "重建后应恢复原有可见集",
    )?;
    app.command(1);
    app.event(Event(app.owner, app.taskbar, 0, 0));
    pump(app, wait, |a| !a.shell_refresh && !a.guard.frozen())?;
    check(
        app.hidden && !app.desktop_inaccessible() && app.panels.values().all(|p| !p.shown),
        "主动全部隐藏后不能擅自显示",
    )?;
    if saved.render.hardware_acceleration {
        let allocated = app
            .panels
            .values()
            .filter(|p| p.renderer.hardware())
            .count();
        Arc::make_mut(&mut app.session.live)
            .render
            .hardware_acceleration = false;
        app.sync();
        check(
            app.panels
                .values()
                .all(|p| !p.renderer.hardware() && !p.shown),
            "全部隐藏时关闭硬件加速应立即释放 GPU 后端",
        )?;
        eprintln!("hidden GPU renderers released: {allocated}");
    }
    app.session.live = saved;
    app.sync();
    check(
        app.panels
            .values()
            .all(|p| !p.renderer.hardware() && !p.shown),
        "隐藏时不应预分配 GPU 后端",
    )?;
    // Exercise the UI leg of the icon shortcut after rebuilding the
    // host. No global key registration or Shell visibility calls are needed.
    let recovery = app.root.join("recovery");
    check(
        app.diagnostic
            && !app.hotkey
            && app.takeover.is_none()
            && !app.auto.preparing()
            && !sirius_shell::recovery_pending(&recovery)
            && sirius_shell::auto_enabled(&recovery),
        "恢复快捷键回归只能在独立空恢复目录运行",
    )?;
    let startup = std::mem::take(&mut app.auto);
    for enabled in [false, true] {
        sirius_shell::set_auto(&recovery, enabled)?;
        app.auto = takeover::Startup::new(!enabled, true);
        app.sink
            .icon_shortcut(Ok(sirius_shell::IconShortcut::Shown));
        pump(app, wait, |a| a.auto.enabled == enabled)?;
        check(
            sirius_shell::auto_enabled(&recovery) == enabled
                && !sirius_shell::recovery_pending(&recovery)
                && app.takeover.is_none()
                && !app.auto.preparing()
                && app.hidden,
            "重建后图标快捷键应保留启动接管设置和面板显隐",
        )?;
    }
    app.auto = startup;
    Ok(())
}

#[test]
#[ignore = "Uses an isolated non-input desktop and temporary profile"]
fn tray_exit_stops_queued_callbacks() {
    crate::capture::IsolatedDesktop::new()
        .run(|| {
            let tmp = tempfile::tempdir().map_err(|e| e.to_string())?;
            let mut app = make_app(tmp.path().join("profile"), tmp.path())?;
            app.sink.send(Reply::TrayCommand(10));
            app.sink
                .send(Reply::Finished(Box::new(|app| app.hidden = true)));
            app.event(Event(app.owner, WAKE, 0, 0));
            let stopped = !app.running && !app.hidden;
            app.shutdown()?;
            check(stopped, "确认退出后仍执行了排队任务")
        })
        .unwrap();
}

#[test]
#[ignore = "Uses a private non-input desktop with synthetic Explorer window classes"]
fn nested_worker_host_is_detected() {
    crate::capture::IsolatedDesktop::new()
        .run(|| unsafe {
            let create = |name: &str, parent: HWND| {
                let name = wide(name);
                let instance = GetModuleHandleW(std::ptr::null());
                let class = WNDCLASSW {
                    hInstance: instance,
                    lpfnWndProc: Some(DefWindowProcW),
                    lpszClassName: name.as_ptr(),
                    ..Default::default()
                };
                if RegisterClassW(&class) == 0 {
                    return Err(std::io::Error::last_os_error().to_string());
                }
                let h = CreateWindowExW(
                    0,
                    name.as_ptr(),
                    std::ptr::null(),
                    if parent.is_null() { WS_POPUP } else { WS_CHILD },
                    0,
                    0,
                    240,
                    120,
                    parent,
                    NONE,
                    instance,
                    std::ptr::null(),
                );
                if h.is_null() {
                    return Err(std::io::Error::last_os_error().to_string());
                }
                Ok(h)
            };
            let root = create("Progman", NONE)?;
            let worker = create("WorkerW", root)?;
            let view = create("SHELLDLL_DefView", worker)?;
            let list = CreateWindowExW(
                0,
                wide("SysListView32").as_ptr(),
                std::ptr::null(),
                WS_CHILD,
                0,
                0,
                100,
                100,
                view,
                NONE,
                GetModuleHandleW(std::ptr::null()),
                std::ptr::null(),
            );
            check(!list.is_null(), "模拟桌面图标列表")?;
            check(
                crate::desktop_click::accepts_test_surface(view)
                    && crate::desktop_click::accepts_test_surface(worker)
                    && !crate::desktop_click::accepts_test_surface(list),
                "子宿主仅应接受隐藏图标后的桌面背景",
            )?;
            // On newer Explorer builds the wallpaper WorkerW can instead
            // be a sibling of DefView directly underneath Progman.
            SetParent(view, root);
            check(
                crate::desktop_click::accepts_test_surface(view)
                    && crate::desktop_click::accepts_test_surface(root)
                    && !crate::desktop_click::accepts_test_surface(worker)
                    && !crate::desktop_click::accepts_test_surface(list),
                "接管桌面时应识别 Progman 下的空白背景，排除同层壁纸窗口",
            )?;
            SetParent(view, worker);
            let overlay = CreateWindowExW(
                0,
                wide("STATIC").as_ptr(),
                std::ptr::null(),
                WS_CHILD,
                0,
                0,
                100,
                100,
                root,
                NONE,
                GetModuleHandleW(std::ptr::null()),
                std::ptr::null(),
            );
            check(!overlay.is_null(), "模拟其他窗口")?;
            SetParent(worker, overlay);
            check(
                !crate::desktop_click::accepts_test_surface(view),
                "不得把覆盖层识别为桌面",
            )?;
            let mut ancestor = root;
            for extra in 1..=4 {
                ancestor = CreateWindowExW(
                    0,
                    wide("WorkerW").as_ptr(),
                    std::ptr::null(),
                    WS_CHILD,
                    0,
                    0,
                    100,
                    100,
                    ancestor,
                    NONE,
                    GetModuleHandleW(std::ptr::null()),
                    std::ptr::null(),
                );
                check(!ancestor.is_null(), "模拟嵌套宿主")?;
                SetParent(worker, ancestor);
                check(
                    crate::desktop_click::accepts_test_surface(view) == (extra < 4),
                    "仅应接受四层以内的桌面宿主",
                )?;
            }
            SetParent(worker, root);
            let host = sirius_platform::probe_host();
            check(
                !sirius_platform::desktop_available()
                    && host.level() == 'C'
                    && host.progman == 0
                    && host.def_view == 0
                    && host.worker == 0,
                "独立桌面上的同名模拟窗口不属于系统 Shell，不能作为接管依据",
            )?;
            DestroyWindow(root);
            check(
                !sirius_platform::desktop_available()
                    && sirius_platform::probe_host().level() == 'C',
                "宿主消失后不应复用旧句柄",
            )?;
            Ok(())
        })
        .unwrap();
}

/// Exercise the grip hit test, frame submission and cancel path on hidden HWNDs.
fn resize_stress(app: &mut App, id: Id) -> Result<(), String> {
    let pack = |x: i32, y: i32| (x as u16 as u32 | ((y as u16 as u32) << 16)) as isize;
    let p = &app.panels[&id];
    let origin = p.rect;
    let saved = (
        app.revision,
        p.scroll,
        p.selected.clone(),
        p.renderer.hardware(),
    );
    let dip = |n: i32| n * p.dpi as i32 / 96;
    let widths = [dip(244), dip(302), dip(267), dip(273)];
    let x = origin.w - 3;
    let y = origin.h - 3;
    check(
        p.layout().hit(x, y) == sirius_render::Hit::Resize,
        "定位右下角缩放手柄",
    )?;
    app.input(id, WM_LBUTTONDOWN, 0, pack(x, y));
    let mut flowing = false;
    let mut columns = std::collections::BTreeSet::new();
    for step in 0..80 {
        let width = widths[step % widths.len()];
        app.input(id, WM_MOUSEMOVE, 0, pack(width - 3, y - (step % 21) as i32));
        app.frame();
        let p = &app.panels[&id];
        let mut actual = RECT::default();
        unsafe {
            GetClientRect(p.h, &mut actual);
        }
        check(
            !p.failed
                && p.rect.w == actual.right
                && p.rect.h == actual.bottom
                && p.renderer.hardware() == saved.3,
            "缩放时窗口和渲染帧的尺寸与后端一致",
        )?;
        check(
            app.revision == saved.0 && p.selected == saved.2,
            "缩放中写盘或丢失选择",
        )?;
        flowing |= p.animating;
        columns.insert(p.layout().columns);
    }
    if columns.len() > 1 {
        check(flowing, "变列时应启动过渡")?;
    }
    app.input(id, WM_KEYDOWN, VK_ESCAPE as usize, 0);
    let p = &app.panels[&id];
    let mut actual = RECT::default();
    unsafe {
        GetClientRect(p.h, &mut actual);
    }
    check(
        !p.animating
            && p.rect == origin
            && p.scroll == saved.1
            && app.revision == saved.0
            && actual.right == origin.w
            && actual.bottom == origin.h,
        "快速缩放后取消，尺寸、滚动位置、动画停止",
    )?;
    // Release while a column change is still in flight. Only the actual
    // frame clock can finish the transition here. No manual frame calls.
    if columns.len() > 1 {
        let release = pack(widths[0] - 3, y - 9);
        app.input(id, WM_LBUTTONDOWN, 0, pack(x, y));
        app.input(id, WM_MOUSEMOVE, 0, release);
        app.input(id, WM_LBUTTONUP, 0, release);
        pump(app, Duration::from_secs(3), |a| !a.panels[&id].animating)?;
        let p = &app.panels[&id];
        unsafe {
            GetClientRect(p.h, &mut actual);
        }
        check(
            app.revision == saved.0 + 1
                && actual.right == p.rect.w
                && actual.bottom == p.rect.h
                && p.selected == saved.2,
            "松手后应只提交一次并完成最后一帧",
        )?;
        app.command(6);
        pump(app, Duration::from_secs(12), |a| {
            a.ready && !a.guard.frozen()
        })?;
        app.paint_panel(id);
        check(app.panels[&id].rect == origin, "撤销应恢复缩放前布局")?;
    }
    Ok(())
}
fn cpu_ticks() -> Result<u64, String> {
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
    let mut entered = FILETIME::default();
    let mut exited = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    if unsafe {
        GetProcessTimes(
            GetCurrentProcess(),
            &mut entered,
            &mut exited,
            &mut kernel,
            &mut user,
        )
    } == 0
    {
        return Err(std::io::Error::last_os_error().to_string());
    }
    let ticks = |t: FILETIME| (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime);
    Ok(ticks(kernel) + ticks(user))
}
mod endurance;
#[cfg(test)]
mod monitors;
#[cfg(test)]
mod performance;
pub mod visible;
pub fn soak(seconds: u64) -> Result<(), String> {
    scenario(false, Some(seconds))
}
pub fn run(measure: bool) -> Result<(), String> {
    scenario(measure, None)
}
pub(super) fn make_app(root: PathBuf, desktop: &std::path::Path) -> Result<App, String> {
    register()?;
    let owner = window(SETTINGS, WS_POPUP, WS_EX_TOOLWINDOW)?;
    let (store, _) = Store::<Session>::open(root.clone()).map_err(|e| e.to_string())?;
    let session = Session::default();
    let topo = sirius_platform::sample(&session.live.layouts)?;
    let (sink, rx) = Sink::new(owner);
    let index = jobs::watch(vec![desktop.to_owned()], sink.clone());
    let token = owner as isize;
    let icons = Icons::start(move || post(token as _, ICONS, 0, 0));
    let writer = Writer::new(store, sink.clone());
    let applets = applets::Applets::new(root.clone());
    Ok(App {
        owner,
        diagnostic: true,
        root,
        session,
        revision: 0,
        epoch: 0,
        panels: BTreeMap::new(),
        settings: None,
        search: None,
        control: Default::default(),
        desktop_click: None,
        hidden: false,
        recall: false,
        layer: Default::default(),
        topo,
        protected_views: None,
        guard: TopologyGuard::default(),
        clock: FrameClock::new(token, FRAME),
        drag: None,
        context_press: None,
        icons,
        tray: None,
        tray_ok: false,
        auto: takeover::Startup::default(),
        hotkey: false,
        toggle_key: false,
        takeover: Default::default(),
        takeover_changed_at: None,
        desktop_watch: None,
        session_end: None,
        taskbar: u32::MAX,
        shell_refresh: false,
        ready: false,
        desktop: DesktopScan::default(),
        running: true,
        save_error: false,
        busy: false,
        writer,
        index,
        sink,
        rx,
        pending_scan: None,
        menu_queue: Default::default(),
        dirty_icons: false,
        refresh_flash: None,
        applets,
    })
}
/// An empty profile needs its own process before any populated renderer or
/// Settings window has been constructed. Keep the sampling protocol identical.
pub fn empty_measure(hardware: bool) -> Result<(), String> {
    let temp = tempfile::tempdir().map_err(|e| e.to_string())?;
    let desktop = temp.path().join("desktop");
    fs::create_dir(&desktop).map_err(|e| e.to_string())?;
    let started = Instant::now();
    let mut app = make_app(temp.path().join("profile"), &desktop)?;
    Arc::make_mut(&mut app.session.live)
        .render
        .hardware_acceleration = hardware;
    app.scan();
    app.sync();
    pump(&mut app, Duration::from_secs(15), |a| a.ready)?;
    let gpu = paint(&mut app)?;
    let first = started.elapsed().as_millis();
    let panels = app.panels.values().filter(|p| p.shown).count();
    check(
        panels == 1 && app.panels.values().all(|p| p.len() == 0),
        "空面板基准应仅显示收件箱",
    )?;
    idle_measure(&mut app)?;
    app.shutdown()?;
    println!(
        "{}",
        serde_json::json!({"first_hidden_paint_ms":first,"panels":panels,"items":0,"gpu_panels":gpu,"status":"pass"})
    );
    Ok(())
}
fn idle_measure(app: &mut App) -> Result<(), String> {
    let warm = Instant::now();
    pump(app, Duration::from_secs(15), |_| {
        warm.elapsed() >= Duration::from_secs(4)
    })?;
    let paints = |a: &App| a.panels.values().map(|p| p.paints).sum::<u64>();
    let before = paints(app);
    println!("SIRIUS_IDLE_BEGIN");
    let ticks = cpu_ticks()?;
    let start = Instant::now();
    let wakeups = visible::wait_idle(app, start, Duration::from_secs(60))?;
    let cpu = cpu_ticks()? - ticks;
    let elapsed = start.elapsed().as_secs_f64();
    let (bytes, previews, pending) = app.icons.stats();
    println!("SIRIUS_IDLE_END");
    println!(
        "{}",
        serde_json::json!({"measured_seconds":elapsed,"process_cpu_100ns":cpu,"percent_one_core":cpu as f64/100000.0/elapsed,
             "panel_paints":paints(app).saturating_sub(before),"message_wakeups":wakeups,
             "icon_bytes":bytes,"previews":previews,"icons_pending":pending})
    );
    Ok(())
}
fn scenario(measure: bool, soak: Option<u64>) -> Result<(), String> {
    let err = |e: std::io::Error| e.to_string();
    let temp = tempfile::tempdir().map_err(err)?;
    let root = temp.path().join("profile");
    let desktop = temp.path().join("Desktop");
    fs::create_dir(&desktop).map_err(err)?;
    for i in 0..500 {
        let extension = ["txt", "rs", "zip", "dat", "png"][i % 5];
        fs::write(desktop.join(format!("报告-{i:03}.{extension}")), b"Sirius").map_err(err)?;
    }
    // Five populated categories, including synthetic thumbnail candidates.
    let started = Instant::now();
    let mut app = make_app(root.clone(), &desktop)?;
    app.scan();
    app.sync();
    let wait = Duration::from_secs(15);
    pump(&mut app, wait, |a| a.ready)?;
    let gpu = paint(&mut app)?;
    let first = started.elapsed().as_millis();
    let shown = app.panels.values().filter(|p| p.shown).count();
    check(
        shown == 5 && app.panels.values().map(Canvas::len).sum::<usize>() == 500,
        "5 个面板、500 项",
    )?;
    check(!app.mapped(), "无托盘或恢复快捷键禁止接管")?;
    app.auto = takeover::Startup::new(true, true);
    app.schedule_takeover();
    app.start_takeover();
    check(
        !app.auto.preparing() && app.takeover.is_none(),
        "诊断模式禁止接管",
    )?;
    app.show_settings(false);
    check(
        app.settings
            .as_ref()
            .is_some_and(settings::Settings::valid_controls),
        "设置控件",
    )?;
    app.test_settings(2)?;
    app.command(26);
    if let Some(seconds) = soak {
        endurance::run(&mut app, &desktop, seconds)?;
    }
    if measure {
        idle_measure(&mut app)?;
    }
    app.test_rename(2)?;
    let title_y = sirius_render::header_height(app.panels[&2].dpi) / 2;
    let title_x = (0..app.panels[&2].rect.w)
        .rev()
        .find(|&x| app.panels[&2].hit(x, title_y) == sirius_render::Hit::Title)
        .ok_or("找不到标题栏空白区")?;
    let title_click = ((title_x as u16 as u32) | ((title_y as u16 as u32) << 16)) as isize;
    app.input(2, WM_LBUTTONDOWN, 0, title_click);
    app.input(2, WM_LBUTTONUP, 0, title_click);
    check(app.panels[&2].cfg.collapsed, "单击标题栏空白区应折叠面板")?;
    paint(&mut app)?;
    app.input(2, WM_LBUTTONDOWN, 0, title_click);
    app.input(2, WM_LBUTTONUP, 0, title_click);
    check(!app.panels[&2].cfg.collapsed, "再次单击标题栏空白区应展开面板")?;
    paint(&mut app)?;
    pump(&mut app, wait, |a| a.ready && !a.guard.frozen())?;
    #[cfg(test)]
    performance::benchmark(&mut app)?;
    let before = app.panels[&2].rect;
    let panel = app.panels.get_mut(&2).unwrap();
    panel.select(0, false, false);
    panel.scroll = 5;
    let selected = panel.selected.clone();
    app.command(11);
    check(paint(&mut app)? == 0, "CPU 后端")?;
    #[cfg(test)]
    {
        visibility_cycles(&mut app, 2)?;
        app.panels.get_mut(&2).unwrap().select(0, false, false);
    }
    resize_stress(&mut app, 2)?;
    check(
        app.panels[&2].rect == before
            && app.panels[&2].selected == selected
            && app.panels[&2].scroll == 5,
        "切换后保留位置、滚动和选择",
    )?;
    app.command(11);
    paint(&mut app)?;
    #[cfg(test)]
    visibility_cycles(&mut app, 2)?;
    resize_stress(&mut app, 2)?;
    app.command(1);
    check(!app.panels.values().any(|p| p.shown), "全部隐藏")?;
    app.command(1);
    app.menu_action(sirius_menu::Action::new(2).unwrap());
    check(app.state().locked, "菜单和托盘共用锁定命令")?;
    app.command(6);
    check(!app.state().locked, "撤销")?;
    pump(&mut app, wait, |a| a.ready && !a.guard.frozen())?;
    // Feed coordinates only into the in-process handler on hidden windows. No
    // system cursor movement, foreground access or real display changes.
    let point = |x: i32, y: i32| ((x as u16 as u32) | ((y as u16 as u32) << 16)) as isize;
    let header = sirius_render::header_height(app.panels[&2].dpi);
    let original = app.panels[&2].rect;
    let rev = app.revision;
    let grab = point(header * 2, header / 2);
    let moved = point(header * 2 - 55, header / 2 + 33);
    for cancel in [true, false] {
        app.input(2, WM_LBUTTONDOWN, 0, grab);
        app.input(2, WM_MOUSEMOVE, 0, moved);
        app.frame();
        check(app.panels[&2].rect != original, "窗口位置更新")?;
        if cancel {
            app.input(2, WM_KEYDOWN, VK_ESCAPE as usize, 0);
        } else {
            app.environment();
        }
        check(
            app.panels[&2].rect == original && app.revision == rev,
            "取消及断屏均不能写回位置",
        )?;
    }
    pump(&mut app, wait, |a| !a.guard.frozen())?;
    app.input(2, WM_LBUTTONDOWN, 0, grab);
    app.input(2, WM_LBUTTONUP, 0, moved);
    check(
        app.revision == rev + 1 && app.panels[&2].rect != original,
        "松手后提交一次",
    )?;
    app.command(6);
    pump(&mut app, wait, |a| a.ready && !a.guard.frozen())?;
    check(app.panels[&2].rect == original, "撤销后位置一致")?;
    app.visibility(2, false);
    check(!app.covered(), "隐藏包含文件的面板时必须拒绝接管")?;
    app.command(1);
    app.command(1);
    check(!app.panels[&2].shown, "临时显隐不得覆盖单独隐藏")?;
    app.visibility(2, true);
    check(app.covered(), "显示入口恢复")?;
    let path = desktop.join("报告-000.txt");
    let entry = Entry::read(&path).map_err(err)?;
    app.edit(|s| {
        let id = s.add("测试组".into(), Kind::Virtual);
        s.pin(id, vec![entry]);
    });
    pump(&mut app, wait, |a| a.ready && a.panels[&9].len() == 1)?;
    let renamed = desktop.join("已改名.txt");
    fs::rename(&path, &renamed).map_err(err)?;
    pump(&mut app, wait, |a| a.state().pins[0].item.path == renamed)?;
    app.command(5);
    check(app.state().pins[0].panel == 9, "自动分类保留固定项")?;
    app.edit(|s| s.remove(9));
    check(
        fs::read(&renamed).map_err(err)? == b"Sirius",
        "移除面板保持原文件",
    )?;
    app.command(6);
    check(app.state().pins[0].panel == 9, "撤销移除面板")?;
    pump(&mut app, wait, |a| a.ready && !a.guard.frozen())?;
    app.create_group(Some(2));
    app.command(3);
    check(
        app.state()
            .panels
            .iter()
            .rev()
            .take(2)
            .map(|p| p.title.as_str())
            .eq(["新建分组2", "新建分组1"])
            && app
                .state()
                .panels
                .iter()
                .rev()
                .take(2)
                .all(|p| app.panels[&p.id].shown),
        "面板与托盘直接新建并展示连续编号的分组",
    )?;
    pump(&mut app, wait, |a| a.ready && !a.guard.frozen())?;
    integration::exercise(&mut app)?;
    let revision = app.revision;
    app.shutdown()?;
    let (store, loaded) = Store::<Session>::open(root).map_err(err)?;
    check(
        !loaded.unclean
            && loaded.revision == revision
            && loaded.value.is_some_and(|s| {
                s.live.pins[0].item.path == renamed && s.live.render.hardware_acceleration
            }),
        "重启后恢复",
    )?;
    store.close().map_err(err)?;
    println!(
        "{}",
        serde_json::json!({"first_hidden_paint_ms":first,"panels":shown,"items":500,"gpu_panels":gpu,"revision":revision,"status":"pass"})
    );
    Ok(())
}
