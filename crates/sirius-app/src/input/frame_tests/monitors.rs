//! Real extended displays, isolated HWNDs. Never move the system pointer or
//! modify display settings. A clone group is one desktop rectangle.
use super::*;
use sirius_core::Monitor;

fn send(app: &mut App, msg: u32, point: LPARAM) {
    unsafe {
        SendMessageW(app.panels[&ID].h, msg, 0, point);
    }
    while let Some(event) = pop() {
        app.event(event);
    }
}

fn check_point(app: &mut App, x: i32, y: i32, expected: Hit) {
    let panel = &app.panels[&ID];
    let h = panel.h;
    let screen = POINT {
        x: panel.rect.x + x,
        y: panel.rect.y + y,
    };
    let mut client = screen;
    unsafe {
        assert_eq!(
            WindowFromPoint(screen),
            h,
            "screen {},{} {expected:?}",
            screen.x,
            screen.y
        );
        assert_eq!(
            SendMessageW(h, WM_NCHITTEST, 0, point_at(screen.x, screen.y)),
            HTCLIENT as isize
        );
        assert_ne!(ScreenToClient(h, &mut client), 0);
        assert_eq!((client.x, client.y), (x, y));
        assert_ne!(ClientToScreen(h, &mut client), 0);
        assert_eq!((client.x, client.y), (screen.x, screen.y));
    }
    assert_eq!(panel.hit(x, y), expected);
    assert!(panel.current_target(x, y, expected));
    let at = point_at(x, y);
    send(app, WM_MOUSEMOVE, at);
    assert_eq!(app.panels[&ID].hover, Some(expected));
    match expected {
        Hit::Item(i) => {
            send(app, WM_LBUTTONDOWN, at);
            assert!(app.drag.is_some());
            send(app, WM_LBUTTONUP, at);
            let p = &app.panels[&ID];
            assert_eq!(p.focus, Some(i));
            assert_eq!(p.selected.len(), 1);
            assert!(p.selected.contains(&p.row(i).unwrap().entry.path));
        }
        Hit::Search => {
            for opened in [true, false] {
                send(app, WM_LBUTTONDOWN, at);
                send(app, WM_LBUTTONUP, at);
                assert_eq!(app.panels[&ID].searching, opened);
                app.paint_panel(ID);
            }
        }
        Hit::Resize => {
            send(app, WM_LBUTTONDOWN, at);
            if app.guard.frozen() {
                // A real WM_DPICHANGED can suspend writes during resampling.
                assert!(app.drag.is_none());
            } else {
                assert!(
                    app.drag
                        .as_ref()
                        .is_some_and(|d| d.gesture == Gesture::Resize)
                );
                send(app, WM_CANCELMODE, 0);
            }
        }
        Hit::Menu => {} // Hit and hover only. Never enter a modal popup.
        _ => unreachable!(),
    }
    assert!(app.drag.is_none());
    app.paint_panel(ID);
}

fn check_window(
    app: &mut App,
    m: &Monitor,
    rect: Rect,
    columns: usize,
    hardware: bool,
    restored: bool,
) {
    let p = &app.panels[&ID];
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let mut native = RECT::default();
    let mut client = RECT::default();
    let dpi = unsafe {
        let target = MonitorFromWindow(p.h, MONITOR_DEFAULTTONULL);
        assert!(!target.is_null());
        assert_ne!(GetMonitorInfoW(target, &mut info), 0);
        assert_ne!(GetWindowRect(p.h, &mut native), 0);
        assert_ne!(GetClientRect(p.h, &mut client), 0);
        GetDpiForWindow(p.h)
    };
    let bounds = |r: RECT| Rect {
        x: r.left,
        y: r.top,
        w: r.right - r.left,
        h: r.bottom - r.top,
    };
    assert_eq!(bounds(info.rcMonitor), m.bounds);
    assert_eq!(bounds(native), rect);
    assert_eq!(bounds(client), Rect { x: 0, y: 0, ..rect });
    assert_eq!(dpi, m.dpi);
    assert_eq!(p.dpi, dpi);
    assert!(p.reachable());
    assert_eq!(p.renderer.hardware(), hardware);
    assert_eq!(p.layout().columns, columns);

    // Independent DIP samples near the first and last icon in two rows.
    let px = |v: i32| (v * dpi as i32 + 48) / 96;
    for row in 0..2 {
        for col in [0, columns - 1] {
            check_point(
                app,
                px(49 + col as i32 * 82),
                px(69 + row as i32 * 73),
                Hit::Item(row * columns + col),
            );
        }
    }
    check_point(app, rect.w - px(48), px(19), Hit::Search);
    check_point(app, rect.w - px(13), px(18), Hit::Menu);
    check_point(app, rect.w - px(10), rect.h - px(10), Hit::Resize);
    assert_eq!(app.panels[&ID].renderer.hardware(), hardware);
    eprintln!(
        "SIRIUS_EXTENDED gpu={hardware} restored={restored} bounds={:?} hz={:.3} dpi={dpi} window={rect:?} columns={columns} hits=7 clicks=4 search=2 resize_guarded={}",
        m.bounds,
        m.hz,
        app.guard.frozen()
    );
}

#[test]
#[ignore = "real extended displays, layered windows on a private non-input desktop"]
fn extended_display_native_round_trip() -> Result<(), String> {
    crate::isolated::IsolatedDesktop::create()?.run(|| {
        let temp = tempfile::tempdir().map_err(|e| e.to_string())?;
        let desktop = temp.path().join("empty");
        std::fs::create_dir(&desktop).map_err(|e| e.to_string())?;
        let mut app = crate::diagnostic::make_app(temp.path().join("profile"), &desktop)?;
        let mut route = app.topo.monitors.clone();
        route.sort_by_key(|m| (!m.primary,m.bounds.x,m.bounds.y,m.bounds.w,m.bounds.h));
        route.dedup_by_key(|m| m.bounds);
        if route.len() < 2 {
            eprintln!("SKIPPED extended_display_native_round_trip requires two distinct desktop rectangles");
            return app.shutdown();
        }
        route.push(route[0].clone());
        let cfg = Panel { id: ID, ..Panel::default() };
        let mut panel = Canvas::create(&cfg, app.sink.clone(), true)?;
        panel.isolated_display(true);
        seed_rows(&mut panel);
        let h = panel.h;
        app.panels.insert(ID, panel);
        for hardware in [true, false] {
            let mut settings = Workspace::default();
            settings.render.hardware_acceleration = hardware;
            for (step,m) in route.iter().enumerate() {
                let px = |v: i32| (v*m.dpi as i32 + 48) / 96;
                let (columns,w,height) = if step % 2 == 0 { (4,352,274) } else {(5,434,322)};
                let rect = Rect { x: m.work.x + (m.work.w-px(w))/2, y:m.work.y + (m.work.h-px(height))/2, w:px(w),h:px(height) };
                assert_eq!(rect.clamped(m.work), rect, "insufficient monitor work area");
                for restored in [false,true] {
                    let p = app.panels.get_mut(&ID).unwrap();
                    if restored || step == 0 {
                        p.update(&cfg,&settings,rect,false,m.dpi);
                        assert_eq!(unsafe { IsWindowVisible(h) },0);
                        assert_ne!(unsafe { WindowFromPoint(POINT{x:rect.x+px(49),y:rect.y+px(69)}) },h);
                    }
                    p.update(&cfg,&settings,rect,true,m.dpi);
                    p.reveal(&app.icons)?;
                    while let Some(event) = pop() {
                        app.event(event);
                    }
                    check_window(&mut app,m,rect,columns,hardware,restored);
                }
            }
        }
        assert_eq!(app.revision,0);
        app.shutdown()
    })
}
