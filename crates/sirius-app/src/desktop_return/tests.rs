//! Real Win32 windows on a private desktop. No activation of the input desktop.
use super::*;
use crate::diagnostic::{make_app, pump};
use sirius_render::{Hit, header_height};
use std::{ptr::null, time::Duration};

fn fake(name: &str, parent: HWND) -> HWND {
    let name = wide(name);
    unsafe {
        let instance = GetModuleHandleW(null());
        let wc = WNDCLASSW {
            lpfnWndProc: Some(DefWindowProcW),
            hInstance: instance,
            lpszClassName: name.as_ptr(),
            ..Default::default()
        };
        assert_ne!(RegisterClassW(&wc), 0);
        let h = CreateWindowExW(
            0,
            name.as_ptr(),
            null(),
            if parent.is_null() { WS_POPUP } else { WS_CHILD },
            0,
            0,
            1400,
            900,
            parent,
            NONE,
            instance,
            null(),
        );
        assert!(!h.is_null());
        ShowWindow(h, SW_SHOWNOACTIVATE);
        h
    }
}

fn above(a: HWND, b: HWND) -> bool {
    let mut h = a;
    for _ in 0..2048 {
        h = unsafe { GetWindow(h, GW_HWNDNEXT) };
        if h.is_null() {
            return false;
        }
        if h == b {
            return true;
        }
    }
    false
}

fn front(h: HWND) {
    let ok = unsafe {
        SetWindowPos(
            h,
            HWND_TOP,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        )
    };
    assert_ne!(ok, 0);
}

fn position(x: i32, y: i32) -> isize {
    (x as u16 as u32 | (y as u16 as u32) << 16) as isize
}

fn exercise_input(app: &mut App) {
    let p = &app.panels[&2];
    let l = p.layout();
    let y = header_height(p.dpi) + l.row_height / 2;
    let x = (0..p.rect.w)
        .rev()
        .find(|x| l.hit(*x, y) == Hit::Item(l.columns - 1))
        .unwrap()
        - 6;
    let file = p.row(l.columns - 1).unwrap().entry.path.clone();
    let title_y = header_height(p.dpi) / 2;
    let title_x = (0..p.rect.w)
        .find(|x| l.hit(*x, title_y) == Hit::Title)
        .unwrap();
    for msg in [WM_MOUSEMOVE, WM_LBUTTONDOWN, WM_LBUTTONUP] {
        app.input(2, msg, 0, position(x, y));
    }
    assert!(app.panels[&2].selected.contains(&file));
    let before = app.panels[&2].rect;
    app.input(2, WM_LBUTTONDOWN, 0, position(title_x, title_y));
    app.input(2, WM_MOUSEMOVE, 0, position(title_x + 10, title_y + 20));
    app.frame();
    assert_ne!(app.panels[&2].rect, before);
    app.event(Event(app.owner, LOWER_PANELS, 0, 0));
    assert!(app.layer == Layer::Pending);
    let previous = app.desktop;
    let generation = app.sink.pin_generation();
    let send = |a: &mut App, unavailable| {
        a.reply(Reply::Scan {
            epoch: a.epoch,
            views: Views::default(),
            pins: vec![],
            failed: Default::default(),
            desktop: DesktopScan {
                generation: previous.generation + 1,
                unavailable,
            },
            ready: !unavailable,
        })
    };
    send(app, true);
    assert!(!app.ready && app.desktop.unavailable);
    assert_eq!(app.sink.pin_generation(), generation + 1);
    send(app, false);
    assert!(!app.ready && app.pending_scan.is_some() && !app.panels[&2].rows.is_empty());
    app.pending_scan = None;
    app.desktop = previous;
    app.ready = true;
    app.cancel_drag();
    assert!(app.layer == Layer::Desktop);
    assert_eq!(app.panels[&2].rect, before);
}

fn exercise_scan(app: &mut App) -> Result<(), String> {
    let p = app.panels.get_mut(&2).unwrap();
    let x = 25;
    let y = header_height(p.dpi) + p.layout().row_height / 2;
    assert_eq!(p.hit(x, y), Hit::Item(0));
    p.selected.clear();
    p.focus = None;
    p.paint(&app.icons)?;
    let rows = p.rows.clone();
    let mut changed = rows.clone();
    changed.swap(0, 1);
    p.replace(changed.clone(), "");
    // A second directory notification may arrive before WM_PAINT.
    p.replace(changed, "");
    let at = position(x, y);
    app.input(2, WM_LBUTTONDOWN, 0, at);
    assert!(app.drag.is_none() && app.panels[&2].selected.is_empty());
    app.input(2, WM_RBUTTONDOWN, 0, at);
    assert!(app.context_press.is_none());
    app.paint_panel(2);
    app.input(2, WM_RBUTTONDOWN, 0, at);
    assert!(app.context_press.is_some());
    app.input(2, WM_CANCELMODE, 0, 0);
    assert!(app.context_press.is_none());
    app.input(2, WM_LBUTTONDOWN, 0, at);
    app.input(2, WM_LBUTTONUP, 0, at);
    let p = app.panels.get_mut(&2).unwrap();
    assert_eq!(p.selected.len(), 1);
    assert!(p.selected.contains(&rows[1].entry.path));
    p.replace(rows, "");
    p.paint(&app.icons)?;
    Ok(())
}

fn exercise_pin_race(app: &mut App, base: &std::path::Path) -> Result<(), String> {
    let path = base.join("drop.txt");
    std::fs::write(&path, b"original").unwrap();
    let file = sirius_index::Entry::read(&path).unwrap();
    let mut old = app.state().clone();
    let id = old.add("共享".into(), Kind::Virtual);
    old.spaces.shared.insert(id);
    let peer = old.new_space("另一空间".into(), "clean", false)?;
    old.switch(1)?;
    let original = app.session.clone();
    app.session = Session::from_snapshot(old);
    let target = |a: &App| pins::Target::capture(a, id, None);
    let old_target = target(app);
    Arc::make_mut(&mut app.session.live).switch(peer)?;
    assert!(app.accept_pins(old_target, vec![file.clone()]).is_err());
    assert!(
        app.state().pins.is_empty(),
        "a late drop crossed workspaces"
    );
    Arc::make_mut(&mut app.session.live).switch(1)?;

    let before_import = target(app);
    app.sink.invalidate_pins();
    assert!(app.accept_pins(before_import, vec![file.clone()]).is_err());
    let request = target(app);
    Arc::make_mut(&mut app.session.live).pin(2, vec![file.clone()]);
    assert!(app.accept_pins(request, vec![file.clone()]).is_err());
    assert_eq!(app.state().pins[0].panel, 2);
    let locate = pins::Target::capture(app, 2, Some(path.clone()));
    Arc::make_mut(&mut app.session.live).pins.clear();
    assert!(app.accept_pins(locate, vec![file.clone()]).is_err());
    assert!(app.state().pins.is_empty() && !app.session.can_undo());

    // Two concurrent requests touching different files must remain independent.
    let other = base.join("other.txt");
    std::fs::write(&other, b"another").unwrap();
    let other = sirius_index::Entry::read(&other).unwrap();
    let request = target(app);
    let other_request = target(app);
    app.accept_pins(request, vec![file])?;
    app.accept_pins(other_request, vec![other])?;
    assert_eq!(app.state().pins.len(), 2);
    assert!(app.session.undo() && app.state().pins.len() == 1);
    assert!(app.session.undo() && app.state().pins.is_empty());
    app.session = original;
    app.scan();
    Ok(())
}

fn exercise_repair_failure(app: &mut App, shell: HWND, other: HWND) {
    let rect = app.panels[&2].rect;
    let invalid = sirius_core::Rect { w: 16_385, ..rect };
    let active = || desktop_root(shell, shell);
    let owner = app.owner;
    let timer_pending = |id| unsafe { KillTimer(owner, id) != 0 };
    app.show_settings(false);
    assert!(app.settings.is_some());
    timer_pending(TIMER_SETTINGS);
    timer_pending(TIMER_SETTLED);
    front(shell);
    front(other);
    let focus = unsafe { GetActiveWindow() };

    // Model a bad transient surface size at the first desktop transition.
    // A stale foreground event must not consume the single permitted retry.
    app.panels.get_mut(&2).unwrap().rect = invalid;
    app.repair_desktop(active);
    let p = &app.panels[&2];
    assert!(p.failed && p.shown && p.retry_desktop && !p.reachable());
    assert_eq!(unsafe { IsWindowVisible(p.h) }, 0);
    assert!(timer_pending(TIMER_SETTINGS) && timer_pending(TIMER_SETTLED));
    app.panels.get_mut(&2).unwrap().rect = rect;
    app.repair_desktop(|| desktop_root(shell, other));
    assert!(app.panels[&2].retry_desktop);
    app.repair_desktop(active);
    let p = &app.panels[&2];
    assert!(!p.failed && !p.retry_desktop && !needs_restore(p));
    assert!(above(other, p.h) && above(p.h, shell));
    assert_eq!(unsafe { GetActiveWindow() }, focus);
    assert!(timer_pending(TIMER_SETTINGS) && !timer_pending(TIMER_SETTLED));

    // Two failed attempts must not keep scheduling paints. Explicit user
    // retry still restores the requested geometry from the workspace.
    app.panels.get_mut(&2).unwrap().rect = invalid;
    let before = app.panels[&2].paints;
    app.repair_desktop(active);
    assert!(timer_pending(TIMER_SETTLED));
    app.repair_desktop(active);
    assert!(!timer_pending(TIMER_SETTLED));
    app.repair_desktop(active);
    let p = &app.panels[&2];
    assert_eq!(p.paints - before, 2);
    assert!(p.failed && !p.retry_desktop && !p.reachable());
    app.command(12);
    assert!(app.panels[&2].reachable());

    // Either a manual retry or hiding the panel cancels a pending retry.
    for command in [12, 1] {
        app.panels.get_mut(&2).unwrap().rect = invalid;
        app.repair_desktop(active);
        assert!(app.panels[&2].retry_desktop);
        app.command(command);
        assert!(!app.panels[&2].retry_desktop);
        let before = app.panels[&2].paints;
        app.repair_desktop(active);
        assert_eq!(app.panels[&2].paints, before);
        if command == 1 {
            assert!(app.hidden && !app.panels[&2].reachable());
            app.command(1);
        }
        assert!(app.panels[&2].reachable());
    }
    app.close_settings();
}

fn exercise_window_events(app: &mut App, other: HWND, child: HWND) -> Result<(), String> {
    // The hook skips our process, so deliver our synthetic application's
    // WinEvents to the callback and pump the real broker messages.
    let notify = |event, h| unsafe {
        window_event(NONE, event, h, OBJID_WINDOW, CHILDID_SELF as i32, 0, 0);
    };
    for event in [EVENT_OBJECT_SHOW, EVENT_SYSTEM_FOREGROUND] {
        app.command(8);
        let panel = app.panels[&2].h;
        assert!(above(panel, other));
        app.event(Event(panel, LOWER_PANELS, 0, 0));
        notify(EVENT_OBJECT_SHOW, child);
        pump(app, Duration::from_secs(1), |_| true)?;
        assert!(app.layer == Layer::Raised && above(panel, other));

        notify(event, other);
        pump(app, Duration::from_secs(1), |a| a.layer == Layer::Desktop)?;
    }
    Ok(())
}

fn exercise_background_launch(
    app: &mut App,
    root: HWND,
    other: HWND,
    active: HWND,
) -> Result<(), String> {
    let panel = app.panels[&2].h;
    let second = app
        .panels
        .values()
        .find(|p| p.shown && p.h != panel)
        .unwrap()
        .h;
    front(root);
    front(other);
    front(active);
    unsafe {
        SetActiveWindow(active);
    }
    let focus = unsafe { GetActiveWindow() };
    assert_eq!(focus, active);
    // A passive reveal must be below existing applications on its first frame.
    unsafe {
        ShowWindow(panel, SW_HIDE);
    }
    front(panel);
    place_above_desktop(panel, root);
    app.panels.get_mut(&2).unwrap().reveal(&app.icons)?;
    assert!(above(other, panel) && above(panel, root));

    // Show an inactive app behind two panels. A different app remains
    // in front throughout, so checking only the foreground HWND would miss it.
    front(second);
    front(panel);
    front(active);
    unsafe {
        ShowWindow(other, SW_HIDE);
        assert_ne!(
            SetWindowPos(
                other,
                second,
                0,
                0,
                0,
                0,
                SWP_SHOWWINDOW | SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE
            ),
            0
        );
    }
    assert!(above(active, panel) && above(panel, second) && above(second, other));
    let paints = app.panels[&2].paints;
    app.lower_above(root);
    assert!(above(active, other) && above(other, panel));
    assert!(above(panel, second) && above(second, root));
    assert_eq!(app.panels[&2].paints, paints);
    assert_eq!(unsafe { GetActiveWindow() }, focus);
    // A click gives the panel keyboard focus. Lowering it must not take
    // that focus away from keyboard navigation and inline search.
    unsafe {
        SetActiveWindow(panel);
    }
    assert_eq!(unsafe { GetActiveWindow() }, panel);
    app.lower_above(root);
    assert!(above(active, other) && above(other, panel));
    assert_eq!(unsafe { GetActiveWindow() }, panel);
    unsafe {
        SetActiveWindow(active);
    }
    Ok(())
}

fn scenario() -> Result<(), String> {
    let tmp = tempfile::tempdir().map_err(|e| e.to_string())?;
    let desktop = tmp.path().join("Desktop");
    std::fs::create_dir(&desktop).unwrap();
    for n in 0..500 {
        let ext = ["txt", "rs", "png", "zip", "dat"][n % 5];
        std::fs::write(desktop.join(format!("测试-{n}.{ext}")), b"desktop test").unwrap();
    }
    let mut app = make_app(tmp.path().join("profile"), &desktop)?;
    exercise_pin_race(&mut app, tmp.path())?;
    let shell = fake("Progman", NONE);
    let worker = fake("WorkerW", NONE);
    assert_eq!(desktop_root(shell, worker), None);
    let view = fake("SHELLDLL_DefView", worker);
    assert_eq!(desktop_root(shell, worker), Some(worker));
    assert_eq!(desktop_root(shell, shell), Some(shell));
    let other = fake("Sirius.OrdinaryApp", NONE);
    let active = fake("Sirius.SecondApp", NONE);
    assert_eq!(desktop_root(shell, other), None);
    let listener = Watch::start(app.owner).ok_or("注册前台事件失败")?;
    assert!(!listener.shown.is_null());
    assert!(Watch::start(app.owner).is_none());
    app.hidden = true;
    app.sync();
    for p in app.panels.values_mut() {
        p.isolated_display(true)
    }
    app.scan();
    pump(&mut app, Duration::from_secs(20), |a| {
        a.ready && !a.guard.frozen()
    })?;
    let empty = app
        .panels
        .iter()
        .find(|(_, p)| p.cfg.hides_when_empty() && p.rows.is_empty())
        .map(|(&id, _)| id)
        .unwrap();
    app.visibility(empty, true);
    assert!(app.panels[&empty].shown);
    assert!(
        app.state()
            .layouts
            .resolve(&app.topo, empty)
            .unwrap()
            .visible
    );
    app.command(6);
    pump(&mut app, Duration::from_secs(12), |a| {
        a.ready && !a.guard.frozen()
    })?;
    assert!(!app.panels[&empty].shown);
    app.command(1);
    assert!(app.hidden);
    let id = *app
        .panels
        .iter()
        .find(|(id, p)| **id != 2 && p.len() > 0)
        .unwrap()
        .0;
    let rect = app.panels[&id].rect;
    Arc::make_mut(&mut app.session.live)
        .layouts
        .commit(&app.topo, id, rect, false);
    for hardware in [true, false] {
        Arc::make_mut(&mut app.session.live)
            .render
            .hardware_acceleration = hardware;
        app.command(1);
        pump(&mut app, Duration::from_secs(12), |a| {
            a.panels.values().filter(|p| p.shown).all(Canvas::reachable)
        })?;
        assert!(app.panels[&2].shown);
        assert!(!app.desktop_inaccessible());
        unsafe {
            ShowWindow(app.panels[&2].h, SW_HIDE);
        }
        assert!(app.desktop_inaccessible());
        app.repair_desktop(|| desktop_root(shell, shell));
        assert!(!app.desktop_inaccessible());
        exercise_repair_failure(&mut app, shell, other);
        exercise_scan(&mut app)?;
        exercise_window_events(&mut app, other, view)?;
        exercise_background_launch(&mut app, worker, other, active)?;
        let revision = app.revision;
        let original = app.session.live.clone();
        for round in 0..20 {
            let root = if round < 10 { shell } else { worker };
            for p in app.panels.values().filter(|p| p.shown) {
                unsafe {
                    match round % 4 {
                        0 => {
                            ShowWindow(p.h, SW_SHOWMINNOACTIVE);
                        }
                        1 => {
                            ShowWindow(p.h, SW_HIDE);
                        }
                        2 => {
                            SetWindowPos(
                                p.h,
                                NONE,
                                p.rect.x + 12,
                                p.rect.y,
                                p.rect.w / 2,
                                p.rect.h / 2,
                                SWP_NOACTIVATE | SWP_NOZORDER,
                            );
                        }
                        _ => {}
                    }
                }
            }
            front(root);
            front(other);
            let focus = unsafe { GetActiveWindow() };
            assert!(
                above(root, app.panels[&2].h),
                "round {round}: failed to simulate desktop above panel, active={focus:?}"
            );
            // A stale activation notification must do nothing.
            app.repair_desktop(|| desktop_root(shell, other));
            app.lower_above(root);
            assert!(above(root, app.panels[&2].h));
            app.repair_desktop(|| desktop_root(shell, root));
            for p in app.panels.values().filter(|p| p.shown) {
                assert!(
                    p.reachable() && !needs_restore(p),
                    "round {round}: size or reachability"
                );
                assert_eq!(p.renderer.hardware(), hardware);
                assert!(
                    above(p.h, root) && above(other, p.h),
                    "round {round}: incorrect Z order"
                );
                assert_eq!(
                    unsafe { GetWindowLongW(p.h, GWL_EXSTYLE) } as u32 & WS_EX_TOPMOST,
                    0
                );
                // A duplicate OLE registration must be refused by Windows.
                let error = sirius_shell::register_drop(native(p.h), |_| {})
                    .err()
                    .expect("丢失拖放注册");
                assert_eq!(error.code().0, DRAGDROP_E_ALREADYREGISTERED);
            }
            assert_eq!(unsafe { IsWindowVisible(app.panels[&id].h) }, 0);
            assert_eq!(unsafe { GetActiveWindow() }, focus);
            let paints = app.panels[&2].paints;
            // A panel can be above an application which was shown without
            // activation. The desktop is already below both of them.
            front(app.panels[&2].h);
            assert!(above(app.panels[&2].h, other) && above(other, root));
            if round % 2 == 0 {
                app.lower_above(root);
            } else {
                app.repair_desktop(|| desktop_root(shell, root));
            }
            assert!(above(other, app.panels[&2].h) && above(app.panels[&2].h, root));
            assert_eq!(unsafe { GetActiveWindow() }, focus);
            assert_eq!(app.panels[&2].paints, paints);
            exercise_input(&mut app);
            assert_eq!(app.revision, revision);
            assert_eq!(app.state(), original.as_ref());
            pump(&mut app, Duration::from_secs(6), |a| !a.guard.frozen())?;
        }
        app.command(1);
        app.repair_desktop(|| desktop_root(shell, shell));
        assert!(
            app.hidden
                && app
                    .panels
                    .values()
                    .all(|p| unsafe { IsWindowVisible(p.h) } == 0)
        );
    }
    drop(listener);
    unsafe {
        DestroyWindow(active);
        DestroyWindow(other);
        DestroyWindow(worker);
        DestroyWindow(shell);
    }
    app.shutdown()
}

#[test]
#[ignore = "Native non-input desktop, synthetic shell transitions. No Win+D injection."]
fn desktop_return_round_trips() {
    const CHILD: &str = "SIRIUS_TEST_RETURN_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--ignored",
                "--exact",
                "desktop_return::tests::desktop_return_round_trips",
                "--nocapture",
                "--test-threads=1",
            ])
            .env(CHILD, "1")
            .status()
            .unwrap();
        assert!(status.success());
        return;
    }
    crate::isolated::IsolatedDesktop::new()
        .run(scenario)
        .unwrap();
}
