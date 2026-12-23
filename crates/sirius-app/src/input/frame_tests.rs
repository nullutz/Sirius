use super::*;

mod alignment;
mod mixed_clock;
mod monitors;

fn point_at(x: i32, y: i32) -> isize {
    (u32::from(x as u16) | (u32::from(y as u16) << 16)) as isize
}

fn with_file_panels(
    exercise: impl FnOnce(App, std::time::Duration) -> Result<(), String> + Send + 'static,
) -> Result<(), String> {
    crate::isolated::IsolatedDesktop::new().run(move || {
        use crate::diagnostic::{make_app, pump};
        use std::time::Duration;
        let root = tempfile::tempdir().unwrap();
        let desktop = root.path().join("desktop");
        std::fs::create_dir(&desktop).unwrap();
        for name in ["a.txt", "b.txt", "c.txt", "x.png", "y.png"] {
            std::fs::write(desktop.join(name), b"test").unwrap();
        }
        let mut app = make_app(root.path().join("profile"), &desktop)?;
        let live = Arc::make_mut(&mut app.session.live);
        live.render.hardware_acceleration = false;
        for (id, x) in [(2, 20), (3, 386)] {
            live.layouts.commit(
                &app.topo,
                id,
                Rect {
                    x,
                    y: 38,
                    w: 350,
                    h: 274,
                },
                true,
            );
        }
        app.hidden = true;
        app.sync();
        for id in [2, 3] {
            app.panels.get_mut(&id).unwrap().isolated_display(true);
        }
        let wait = Duration::from_secs(8);
        app.scan();
        pump(&mut app, wait, |a| a.ready && !a.guard.frozen())?;
        app.hidden = false;
        app.sync();
        exercise(app, wait)
    })
}

fn names(a: &App, id: Id) -> Vec<String> {
    a.panels[&id]
        .rows
        .iter()
        .map(|r| r.entry.name.clone())
        .collect()
}

fn at(a: &App, from: Id, id: Id, index: usize, after: bool) -> isize {
    let p = &a.panels[&id];
    let [left, top, right, _] = p.layout().tile_bounds(index, &[]).unwrap();
    point_at(
        p.rect.x - a.panels[&from].rect.x + if after { right - 5 } else { left + 5 },
        p.rect.y - a.panels[&from].rect.y + top + 20,
    )
}

#[test]
#[ignore = "Two real panels on a private desktop with synthetic mouse messages, no raw input"]
fn icon_selection_follows_panel_and_desktop_clicks() -> Result<(), String> {
    fn click(app: &mut App, id: Id, point: isize) {
        app.input(id, WM_LBUTTONDOWN, 0, point);
        app.input(id, WM_LBUTTONUP, 0, point);
    }
    fn cleared(app: &App, id: Id) -> bool {
        let panel = &app.panels[&id];
        panel.selected.is_empty() && panel.focus.is_none()
    }

    with_file_panels(|mut app, _| {
        let revision = app.revision;
        let a = at(&app, 2, 2, 0, false);
        let x = at(&app, 3, 3, 0, false);
        let blank = point_at(270, 212);
        let title = point_at(130, 19);
        assert_eq!(app.panels[&3].hit(270, 212), Hit::Body);
        assert_eq!(app.panels[&3].hit(130, 19), Hit::Title);

        click(&mut app, 2, a);
        assert_eq!(app.panels[&2].selected.len(), 1);
        click(&mut app, 3, x);
        assert!(cleared(&app, 2));
        assert_eq!(app.panels[&3].selected.len(), 1);
        click(&mut app, 3, blank);
        assert!(cleared(&app, 3));
        click(&mut app, 2, a);
        assert_eq!(app.panels[&2].selected.len(), 1);
        click(&mut app, 3, title);
        assert!(cleared(&app, 2) && cleared(&app, 3));
        assert!(app.panels[&3].cfg.collapsed);
        assert!(app.render_panel(3, false));
        click(&mut app, 2, a);
        assert_eq!(app.panels[&2].selected.len(), 1);
        click(&mut app, 3, title);
        assert!(cleared(&app, 2) && cleared(&app, 3));
        assert!(!app.panels[&3].cfg.collapsed);
        assert!(app.render_panel(3, false));
        click(&mut app, 2, a);
        assert_eq!(app.panels[&2].selected.len(), 1);
        click(&mut app, 3, blank);
        assert!(cleared(&app, 2) && cleared(&app, 3));
        assert_eq!(app.revision, revision + 2);
        let revision = app.revision;

        // Exercise Ctrl and Shift without changing the keyboard state of
        // the input desktop. A delayed desktop result must not break a drag.
        let p = app.panels.get_mut(&2).unwrap();
        p.select(0, false, false);
        p.select(2, false, true);
        assert_eq!(p.selected.len(), 2);
        p.select(0, true, false);
        assert_eq!(p.selected.len(), 3);
        app.input(2, WM_LBUTTONDOWN, 0, a);
        app.desktop_blank_click(true, false);
        assert_eq!(app.panels[&2].selected.len(), 3);
        app.input(2, WM_LBUTTONUP, 0, a);
        assert_eq!(app.panels[&2].selected.len(), 1);
        assert!(!app.desktop_double_click_enabled());
        app.desktop_blank_click(true, false);
        assert!(cleared(&app, 2) && !app.hidden);

        app.input(2, WM_LBUTTONDOWN, 0, point_at(4, 125));
        app.input(2, WM_MOUSEMOVE, 0, a);
        app.input(2, WM_LBUTTONUP, 0, a);
        assert_eq!(app.panels[&2].selected.len(), 1);
        app.input(2, WM_KEYDOWN, VK_ESCAPE as usize, 0);
        assert!(cleared(&app, 2));
        assert_eq!(app.revision, revision);
        assert!(app.desktop_click.is_none());
        app.shutdown()
    })
}

#[test]
#[ignore = "Private non-input desktop with real panel HWNDs, a disposable index and synthetic mouse messages"]
fn quick_release_orders_and_moves_without_shell_or_unpin() -> Result<(), String> {
    with_file_panels(|mut app, wait| {
        use crate::diagnostic::pump;
        assert_eq!(names(&app, 2), ["a.txt", "b.txt", "c.txt"]);
        let revision = app.revision;
        // A coalesced move may leave only the down and up events.
        app.input(2, WM_LBUTTONDOWN, 0, at(&app, 2, 2, 0, false));
        app.input(2, WM_LBUTTONUP, 0, at(&app, 2, 2, 2, true));
        pump(&mut app, wait, |a| a.ready && a.revision == revision + 1)?;
        assert_eq!(names(&app, 2), ["b.txt", "c.txt", "a.txt"]);
        assert!(app.state().pins.is_empty());
        app.paint_panel(2);
        app.panels.get_mut(&2).unwrap().select(0, false, false);
        app.panels.get_mut(&2).unwrap().select(2, false, true);
        app.input(2, WM_LBUTTONDOWN, 0, at(&app, 2, 2, 0, false));
        app.input(2, WM_MOUSEMOVE, 0, point_at(358, 80));
        assert!(app.drag.is_some());
        app.input(2, WM_MOUSEMOVE, 0, at(&app, 2, 3, 1, false));
        assert!(app.panels[&3].marquee.is_some());
        app.input(2, WM_LBUTTONUP, 0, at(&app, 2, 3, 1, false));
        assert!(app.panels[&3].marquee.is_none());
        pump(&mut app, wait, |a| a.ready && a.revision == revision + 2)?;
        assert_eq!(names(&app, 2), ["c.txt"]);
        assert_eq!(names(&app, 3), ["x.png", "b.txt", "a.txt", "y.png"]);
        assert!(
            app.panels[&3].rows[1..3]
                .iter()
                .all(|r| r.assigned && !r.pinned)
        );
        // A previously assigned file moves directly left across a gutter.
        // A positional drop validating against the pre-edit view must fail.
        app.paint_panel(2);
        app.paint_panel(3);
        let pending = pins::Target::for_drop(&app, 3, Some(1));
        let x = (*app.panels[&3].rows[0].entry).clone();
        app.input(3, WM_LBUTTONDOWN, 0, at(&app, 3, 3, 1, false));
        app.input(3, WM_LBUTTONUP, 0, at(&app, 3, 2, 0, false));
        pump(&mut app, wait, |a| a.ready && a.revision == revision + 3)?;
        assert_eq!(names(&app, 2), ["b.txt", "c.txt"]);
        assert_eq!(names(&app, 3), ["x.png", "a.txt", "y.png"]);
        assert!(app.accept_pins(pending, vec![x]).is_err());
        app.command(6);
        pump(&mut app, wait, |a| a.ready && a.revision == revision + 4)?;
        assert_eq!(names(&app, 3), ["x.png", "b.txt", "a.txt", "y.png"]);
        app.command(6);
        pump(&mut app, wait, |a| a.ready && a.revision == revision + 5)?;
        assert_eq!(names(&app, 2), ["b.txt", "c.txt", "a.txt"]);
        assert_eq!(names(&app, 3), ["x.png", "y.png"]);
        app.shutdown()
    })
}

#[test]
#[ignore = "Native layered drag preview on a private non-input desktop, no global pointer injection"]
fn drag_preview_tracks_cursor_and_leaves_drop_target_reachable() -> Result<(), String> {
    use crate::diagnostic::pump;

    fn send(app: &mut App, msg: u32, coords: isize) {
        let key = if msg == WM_KEYDOWN {
            VK_ESCAPE as usize
        } else {
            0
        };
        unsafe {
            SendMessageW(app.panels[&2].h, msg, key, coords);
        }
        while let Some(event) = pop() {
            app.event(event);
        }
    }

    fn preview(app: &App, pos: isize, target: Id) -> (HWND, RECT) {
        let window = app.drag_preview_hwnd().expect("no drag preview");
        let mut bounds = RECT::default();
        let (x, y) = point(pos);
        let mut screen = POINT { x, y };
        assert!(app.panels[&2].drag_origin);
        unsafe {
            assert_ne!(IsWindowVisible(window), 0);
            assert_ne!(GetWindowRect(window, &mut bounds), 0);
            assert!(bounds.right > bounds.left && bounds.bottom > bounds.top);
            assert_ne!(ClientToScreen(app.panels[&2].h, &mut screen), 0);
            assert_eq!(WindowFromPoint(screen), app.panels[&target].h);
            // The hotspot may be offset. Also test the middle of the graphic.
            let center = POINT {
                x: bounds.left + (bounds.right - bounds.left) / 2,
                y: bounds.top + (bounds.bottom - bounds.top) / 2,
            };
            assert_eq!(WindowFromPoint(center), app.panels[&target].h);
        }
        (window, bounds)
    }

    fn cleared(app: &App, former: Option<HWND>) {
        assert!(app.drag.is_none() && app.drag_preview_hwnd().is_none());
        assert!(
            app.panels
                .values()
                .all(|p| !p.drag_origin && p.marquee.is_none())
        );
        if let Some(window) = former {
            assert_eq!(unsafe { IsWindowVisible(window) }, 0);
        }
    }

    with_file_panels(|mut app, wait| {
        // With the packaged Shell helper present, exercise the cached file
        // icon. Debug builds without that helper exercise the fallback.
        if std::env::current_exe()
            .unwrap()
            .with_file_name("sirius-shell.exe")
            .is_file()
        {
            pump(&mut app, wait, |a| {
                a.panels[&2].drag_icon(&a.icons, 0).is_some()
            })?;
        }
        // An off-centre grab must stay under the pointer without jumping.
        let [left, top, _, _] = app.panels[&2].icon_bounds(0).unwrap();
        let start = point_at(left + 6, top + 9);
        let local = at(&app, 2, 2, 1, false);
        let (x, y) = point(at(&app, 2, 3, 1, false));
        let dest = point_at(x + 4, y + 8);
        let revision = app.revision;
        send(&mut app, WM_LBUTTONDOWN, start);
        let (x, y) = point(start);
        send(&mut app, WM_MOUSEMOVE, point_at(x + 2, y + 1));
        assert!(app.drag_preview_hwnd().is_none() && !app.panels[&2].drag_origin);
        send(&mut app, WM_MOUSEMOVE, local);
        let (window, first) = preview(&app, local, 2);
        let origin = app.panels[&2].rect;
        assert_eq!(first.left + 6, origin.x + point(local).0);
        assert_eq!(first.top + 9, origin.y + point(local).1);
        send(&mut app, WM_MOUSEMOVE, dest);
        let (second, last) = preview(&app, dest, 3);
        assert_eq!(window, second);
        assert_eq!(last.left - first.left, point(dest).0 - point(local).0);
        assert_eq!(last.top - first.top, point(dest).1 - point(local).1);
        assert!(app.panels[&3].marquee.is_some());
        send(&mut app, WM_KEYDOWN, 0);
        cleared(&app, Some(window));
        send(&mut app, WM_LBUTTONUP, dest);
        assert_eq!(app.revision, revision);
        assert_eq!(names(&app, 2), ["a.txt", "b.txt", "c.txt"]);

        send(&mut app, WM_LBUTTONDOWN, start);
        send(&mut app, WM_MOUSEMOVE, dest);
        let (window, _) = preview(&app, dest, 3);
        // Release over a different tile than the last motion sample.
        let release = at(&app, 2, 3, 0, false);
        send(&mut app, WM_LBUTTONUP, release);
        cleared(&app, Some(window));
        pump(&mut app, wait, |a| a.ready && a.revision == revision + 1)?;
        assert_eq!(names(&app, 2), ["b.txt", "c.txt"]);
        assert_eq!(names(&app, 3), ["a.txt", "x.png", "y.png"]);

        // Even a down/up pair with no MOVE can reorder a tile. It must not
        // leave behind a hidden source icon or a floating preview window.
        app.paint_panel(2);
        let release = at(&app, 2, 2, 1, true);
        send(&mut app, WM_LBUTTONDOWN, start);
        send(&mut app, WM_LBUTTONUP, release);
        cleared(&app, None);
        pump(&mut app, wait, |a| a.ready && a.revision == revision + 2)?;
        assert_eq!(names(&app, 2), ["c.txt", "b.txt"]);
        app.shutdown()
    })
}

const ID: Id = 2;
const START: Rect = Rect {
    x: 36,
    y: 50,
    w: 350,
    h: 274,
};

fn first_frame(app: &mut App, hardware: bool) -> Result<(), String> {
    let p = app.panels.get_mut(&ID).unwrap();
    let cfg = p.cfg.clone();
    let mut settings = Workspace::default();
    settings.render.hardware_acceleration = hardware;
    p.update(&cfg, &settings, START, false, 96);
    p.update(&cfg, &settings, START, true, 96);
    p.reveal(&app.icons)?;
    p.begin_resize();
    p.position(Rect { w: 351, ..START }, 96, true);
    p.finish_resize(true);
    p.paint(&app.icons)?;
    assert!(p.animating && p.current_target(280, 139, Hit::Item(5)));
    assert_eq!(p.hit(280, 139), Hit::Item(5));
    assert_eq!(p.layout().hit(280, 139), Hit::Item(7));
    assert_eq!(p.renderer.hardware(), hardware);
    Ok(())
}

fn moving_grid_hover(app: &mut App, hardware: bool) -> Result<(), String> {
    let point = point_at(280, 139);
    first_frame(app, hardware)?;
    app.input(ID, WM_MOUSEMOVE, 0, point);
    app.paint_panel(ID);
    assert_eq!(app.panels[&ID].hover, Some(Hit::Item(5)));
    // A stationary pointer generates no second WM_MOUSEMOVE. Advancing
    // the animation alone must move the highlight as well as the hit box.
    let start = Instant::now();
    let p = app.panels.get_mut(&ID).unwrap();
    let mut sequence = vec![p.hit(280, 139)];
    for ms in (8..=112).step_by(8) {
        p.advance_at(start + std::time::Duration::from_millis(ms));
        p.paint(&app.icons)?;
        let hit = p.hit(280, 139);
        assert!(p.current_target(280, 139, hit));
        assert_eq!(p.hover, Some(hit), "hover at {ms} ms");
        if sequence.last() != Some(&hit) {
            sequence.push(hit);
        }
    }
    eprintln!("SIRIUS_HOVER gpu={hardware} point=280,139 sequence={sequence:?}");
    assert!(!p.animating && p.current_target(280, 139, Hit::Item(7)));
    assert_eq!(p.hover, Some(p.hit(280, 139)), "settled hover");
    assert_eq!(p.renderer.hardware(), hardware);
    app.input(ID, WM_MOUSELEAVE, 0, 0);
    app.paint_panel(ID);
    assert_eq!(app.panels[&ID].hover, None);

    // A pending wheel frame should carry a new hover. If the scroll is
    // cancelled instead, invalidate just the hover without losing the point.
    let h = app.panels[&ID].h;
    let dirty = || unsafe { GetUpdateRect(h, std::ptr::null_mut(), 0) != 0 };
    for reverse in [false, true] {
        app.input(ID, WM_MOUSEMOVE, 0, point_at(20, 80));
        app.paint_panel(ID);
        let p = app.panels.get_mut(&ID).unwrap();
        assert_eq!(p.hover, Some(Hit::Item(0)));
        p.cancel_wheel();
        p.scroll_wheel(-120, Some((114, 80)), 60.);
        assert!(p.wheel_ready());
        app.input(ID, WM_MOUSEMOVE, 0, point_at(114, 80));
        assert!(!dirty(), "cell change bypassed the queued wheel frame");
        let p = app.panels.get_mut(&ID).unwrap();
        if reverse {
            p.scroll_wheel(120, Some((114, 80)), 60.);
        } else {
            p.cancel_pending_scroll();
        }
        assert!(dirty(), "cancelled wheel swallowed a hover change");
        app.paint_panel(ID);
        let p = &app.panels[&ID];
        assert_eq!(p.scroll, 0);
        assert_eq!(p.hover, Some(Hit::Item(1)));
        assert!(p.current_target(114, 80, Hit::Item(1)));
    }
    Ok(())
}

#[test]
#[ignore = "real layered windows on an isolated non-input desktop"]
fn submitted_reflow_press_and_dpi() -> Result<(), String> {
    crate::isolated::IsolatedDesktop::create()?.run(exercise)
}

// An HWND can accept SetWindowPos but suppress the requested move.
unsafe extern "system" fn hold_origin(
    h: HWND,
    m: u32,
    w: WPARAM,
    l: LPARAM,
    _: usize,
    _: usize,
) -> LRESULT {
    unsafe {
        if m == WM_WINDOWPOSCHANGING {
            (*(l as *mut WINDOWPOS)).flags |= SWP_NOMOVE;
        }
        windows_sys::Win32::UI::Shell::DefSubclassProc(h, m, w, l)
    }
}

fn blocked_move(app: &mut App) -> Result<(), String> {
    use windows_sys::Win32::UI::Shell::{RemoveWindowSubclass, SetWindowSubclass};
    let p = &app.panels[&ID];
    let h = p.h;
    let before = app.revision;
    let original = p.rect;
    assert!(matches!(p.hit(130, 19), Hit::Title | Hit::TitleText));
    for release in [false, true] {
        app.input(ID, WM_LBUTTONDOWN, 0, point_at(130, 19));
        assert!(app.drag.is_some());
        assert_ne!(unsafe { SetWindowSubclass(h, Some(hold_origin), 77, 0) }, 0);
        app.input(ID, WM_MOUSEMOVE, 0, point_at(178, 19));
        if release {
            app.input(ID, WM_LBUTTONUP, 0, point_at(178, 19));
        } else {
            app.frame();
        }
        unsafe {
            RemoveWindowSubclass(h, Some(hold_origin), 77);
        }
        let mut native = RECT::default();
        assert_ne!(unsafe { GetWindowRect(h, &mut native) }, 0);
        assert_eq!((native.left, native.top), (original.x, original.y));
        assert_eq!(
            app.panels[&ID].rect, original,
            "unapplied native movement changed layout"
        );
        assert!(app.drag.is_none());
        assert_eq!(app.revision, before);
    }
    Ok(())
}

fn resize_samples(app: &mut App, hardware: bool) -> Result<(), String> {
    let p = app.panels.get_mut(&ID).unwrap();
    let mut settings = Workspace::default();
    settings.render.hardware_acceleration = hardware;
    let cfg = p.cfg.clone();
    p.update(&cfg, &settings, START, false, 96);
    p.update(&cfg, &settings, START, true, 96);
    p.reveal(&app.icons)?;
    assert_eq!(p.hit(347, 271), Hit::Resize);
    blocked_move(app)?;
    let revision = app.revision;
    app.input(ID, WM_LBUTTONDOWN, 0, point_at(347, 271));
    let d = app.drag.as_mut().unwrap();
    assert!(d.gesture == Gesture::Resize);
    d.timing = Some(Vec::new());
    app.input(ID, WM_MOUSEMOVE, 0, point_at(348, 271));
    app.frame();
    let p = &app.panels[&ID];
    assert!(p.animating && p.rect.w == 351);
    assert_eq!(p.renderer.hardware(), hardware);
    app.frame(); // animation only, no new pointer event or geometry
    let d = app.drag.as_ref().unwrap();
    assert_eq!(
        d.frames, 1,
        "stationary animation counted as another size change"
    );
    assert_eq!(d.timing.as_ref().unwrap().len(), 1);
    app.input(ID, WM_CANCELMODE, 0, 0);
    assert_eq!(app.revision, revision);
    assert_eq!(app.panels[&ID].rect, START);
    Ok(())
}

#[test]
#[ignore = "real compositor clock, layered windows and a disposable profile"]
fn geometry_traces_on_round_trip() -> Result<(), String> {
    crate::isolated::IsolatedDesktop::create()?.run(|| {
        let temp = tempfile::tempdir().map_err(|e| e.to_string())?;
        let mut app = crate::diagnostic::make_app(temp.path().join("profile"), temp.path())?;
        let cfg = Panel {
            id: ID,
            ..Panel::default()
        };
        let mut p = Canvas::hidden_test_panel(&cfg)?;
        p.isolated_display(true);
        // Keep the synthetic grip coordinates fixed while using the real
        // output identity and its compositor clock.
        for display in &mut app.topo.monitors {
            display.dpi = 96;
        }
        let target = app.topo.primary();
        let base = Rect {
            x: target.work.x + 36,
            y: target.work.y + 50,
            ..START
        };
        let dpi = target.dpi;
        app.panels.insert(ID, p);
        let revision = app.revision;
        for hardware in [false, true] {
            let mut settings = Workspace::default();
            settings.render.hardware_acceleration = hardware;
            let p = app.panels.get_mut(&ID).unwrap();
            p.update(&cfg, &settings, base, false, dpi);
            p.update(&cfg, &settings, base, true, dpi);
            p.reveal(&app.icons)?;
            assert_eq!(p.renderer.hardware(), hardware);
            for resize in [false, true] {
                let (x, y) = if resize { (347, 271) } else { (130, 19) };
                app.input(ID, WM_LBUTTONDOWN, 0, point_at(x, y));
                app.drag.as_mut().unwrap().timing = Some(Vec::new());
                for (i, delta) in [30, 64, 0].into_iter().enumerate() {
                    let offset = if resize {
                        0
                    } else {
                        app.panels[&ID].rect.x - base.x
                    };
                    app.input(ID, WM_MOUSEMOVE, 0, point_at(x + delta - offset, y));
                    crate::diagnostic::pump(&mut app, std::time::Duration::from_secs(3), |a| {
                        a.drag.as_ref().is_some_and(|d| d.frames > i)
                    })?;
                    let d = app.drag.as_ref().unwrap();
                    let row = &d.timing.as_ref().unwrap()[i];
                    assert_eq!((row.painted, row.hardware), (resize, hardware));
                    assert!(row.hz > 0. && row.input_qpc > 0 && row.submit_qpc >= row.input_qpc);
                    assert!(row.submit_us >= row.input_us);
                    let mut actual = RECT::default();
                    assert_ne!(unsafe { GetWindowRect(app.panels[&ID].h, &mut actual) }, 0);
                    let (left, width) = if resize {
                        (base.x, base.w + delta)
                    } else {
                        (base.x + delta, base.w)
                    };
                    assert_eq!((actual.left, actual.right - actual.left), (left, width));
                }
                app.input(ID, WM_LBUTTONUP, 0, point_at(x, y));
                assert_eq!(app.panels[&ID].rect, base);
                assert_eq!(app.revision, revision);
            }
        }
        let log = app.root.join("logs/session.jsonl");
        app.shutdown()?;
        let contents = std::fs::read_to_string(log).map_err(|e| e.to_string())?;
        let mut records = Vec::new();
        for line in contents.lines() {
            let row: serde_json::Value = serde_json::from_str(line).unwrap();
            if row["event"] == "drag_samples" {
                let data = &row["data"];
                assert_eq!(data["version"], 2);
                assert!(data["qpc_hz"].as_u64().unwrap() > 0);
                assert_eq!(data["updates"], 3);
                assert_eq!(data["samples"].as_array().unwrap().len(), 3);
                assert_eq!(
                    data["kind"],
                    if records.len().is_multiple_of(2) {
                        "move"
                    } else {
                        "resize"
                    }
                );
                records.push(line);
            }
        }
        assert_eq!(records.len(), 4);
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/previews");
        std::fs::create_dir_all(&path).map_err(|e| e.to_string())?;
        let name = if cfg!(debug_assertions) {
            "roundtrip-debug.jsonl"
        } else {
            "roundtrip-release.jsonl"
        };
        std::fs::write(path.join(name), records.join("\n")).map_err(|e| e.to_string())?;
        eprintln!("SIRIUS_ROUNDTRIP traces=4 updates=12 revision={revision}");
        Ok(())
    })
}

fn seed_rows(p: &mut Canvas) {
    p.replace(
        (0..60)
            .map(|i| Row {
                entry: Arc::new(sirius_index::Entry {
                    path: PathBuf::from(format!("synthetic-{i}")),
                    name: i.to_string(),
                    id: Some(i.to_string()),
                    is_dir: false,
                    modified: 0,
                    size: 0,
                    type_icon_only: true,
                    path_bound: false,
                }),
                missing: true,
                assigned: false,
                pinned: false,
                desktop: false,
            })
            .collect(),
        "",
    );
}

fn exercise() -> Result<(), String> {
    let temp = tempfile::tempdir().map_err(|e| e.to_string())?;
    let mut app = crate::diagnostic::make_app(temp.path().join("profile"), temp.path())?;
    // The fixed 350 -> 351 column threshold in this fixture is at 96 DPI.
    for display in &mut app.topo.monitors {
        display.dpi = 96;
    }
    let mut p = Canvas::hidden_test_panel(&Panel {
        id: ID,
        ..Panel::default()
    })?;
    p.isolated_display(true);
    seed_rows(&mut p);
    app.panels.insert(ID, p);
    let press = point_at(280, 139);
    for hardware in [false, true] {
        resize_samples(&mut app, hardware)?;
        moving_grid_hover(&mut app, hardware)?;
        first_frame(&mut app, hardware)?;
        app.input(ID, WM_LBUTTONDOWN, 0, press);
        assert!(app.drag.is_some());
        app.paint_panel(ID);
        let panel = &app.panels[&ID];
        let left = panel.hit(280, 139);
        assert!(panel.selected.contains(&panel.row(5).unwrap().entry.path));
        assert_eq!(left, Hit::Item(5));
        assert!(panel.current_target(280, 139, left));
        app.input(ID, WM_LBUTTONUP, 0, press);
        app.paint_panel(ID);
        assert_eq!(app.panels[&ID].focus, Some(5));
        assert!(app.panels[&ID].current_target(280, 139, Hit::Item(7)));

        first_frame(&mut app, hardware)?;
        app.input(ID, WM_RBUTTONDOWN, 0, press);
        assert!(app.context_press.is_some());
        std::thread::sleep(std::time::Duration::from_millis(220));
        app.frame();
        app.paint_panel(ID);
        let panel = &app.panels[&ID];
        let right = panel.hit(280, 139);
        assert!(app.context_press.as_ref().unwrap().matches(panel, right));
        assert_eq!(right, Hit::Item(5));
        assert!(panel.current_target(280, 139, right));
        app.input(ID, WM_CANCELMODE, 0, 0);
        app.paint_panel(ID);
        assert!(app.context_press.is_none());
        assert!(app.panels[&ID].current_target(280, 139, Hit::Item(7)));

        first_frame(&mut app, hardware)?;
        let p = app.panels.get_mut(&ID).unwrap();
        let scaled = Rect {
            w: 702,
            h: 548,
            ..START
        };
        p.position(scaled, 192, false);
        p.paint(&app.icons)?;
        let expected = p.layout().hit(560, 278);
        let scaled_hit = p.hit(560, 278);
        assert_eq!(expected, Hit::Item(7));
        assert_eq!(scaled_hit, expected);
        assert!(p.current_target(560, 278, expected));
        let mut settings = Workspace::default();
        settings.render.hardware_acceleration = hardware;
        let cfg = p.cfg.clone();
        p.update(&cfg, &settings, scaled, false, 192);
        p.update(&cfg, &settings, scaled, true, 192);
        p.reveal(&app.icons)?;
        let mut client = RECT::default();
        assert_ne!(unsafe { GetClientRect(p.h, &mut client) }, 0);
        assert_eq!((client.right, client.bottom), (702, 548));
        assert!(p.current_target(690, 24, Hit::Menu));
        assert!(p.current_target(699, 545, Hit::Resize));
        assert!(p.current_target(560, 278, expected));
        let menu = p.hit(690, 24);
        let grip = p.hit(699, 545);
        assert_eq!((menu, grip), (Hit::Menu, Hit::Resize));

        let handle = p.h;
        app.input(ID, WM_LBUTTONDOWN, 0, point_at(560, 278));
        assert!(app.drag.is_some());
        app.event(Event(handle, WM_DPICHANGED, 0, 0));
        eprintln!(
            "SIRIUS_PRESS gpu={} point=280,139 left={left:?} right={right:?} scaled=560,278 hit={scaled_hit:?} client={}x{} menu={menu:?} grip={grip:?} dpi_cancelled={} frozen={}",
            app.panels[&ID].renderer.hardware(),
            client.right,
            client.bottom,
            app.drag.is_none(),
            app.guard.frozen()
        );
        assert!(app.drag.is_none() && app.guard.frozen());
        app.guard = TopologyGuard::default();

        // A queued blank-area press can start a marquee before the
        // post-scan frame is painted. Never select the unseen occupant.
        let p = app.panels.get_mut(&ID).unwrap();
        let mut rows = p.rows.clone();
        rows.swap(0, 1);
        let hidden = rows[0].entry.path.clone();
        p.replace(rows, "");
        app.input(ID, WM_LBUTTONDOWN, 0, point_at(4, 125));
        app.input(ID, WM_LBUTTONUP, 0, point_at(89, 177));
        assert!(!app.panels[&ID].selected.contains(&hidden));
        app.paint_panel(ID);
        app.input(ID, WM_LBUTTONDOWN, 0, point_at(4, 125));
        app.input(ID, WM_LBUTTONUP, 0, point_at(89, 177));
        assert!(app.panels[&ID].selected.contains(&hidden));
        assert_eq!(app.panels[&ID].selected.len(), 1);
    }
    app.shutdown()
}

#[test]
#[ignore = "Win32 point hit on a private non-input desktop"]
fn native_window_hits_after_hide_resize_and_scale() -> Result<(), String> {
    crate::isolated::IsolatedDesktop::create()?.run(|| {
        let temp = tempfile::tempdir().map_err(|e| e.to_string())?;
        let mut app = crate::diagnostic::make_app(temp.path().join("profile"), temp.path())?;
        let cfg = Panel {
            id: ID,
            ..Panel::default()
        };
        let mut p = Canvas::create(&cfg, app.sink.clone(), true)?;
        p.isolated_display(true);
        let hwnd = p.h;
        seed_rows(&mut p);
        app.panels.insert(ID, p);
        for hardware in [true, false] {
            let mut state = Workspace::default();
            state.render.hardware_acceleration = hardware;
            for (step, dpi) in [96_u32, 120, 144, 168, 192, 96].into_iter().enumerate() {
                // A 352 DIP grid is just above the four-column threshold.
                // Keep the points independent of Layout::hit and the row order.
                let scale = |v: i32| (v * dpi as i32 + 48) / 96;
                let rect = Rect {
                    x: 40 + step as i32 * 7,
                    y: 22 + step as i32 * 4,
                    w: scale(352),
                    h: scale(274),
                };
                let panel = app.panels.get_mut(&ID).unwrap();
                panel.update(&cfg, &state, rect, false, dpi);
                state.render.frosted = step % 2 != 0;
                panel.update(&cfg, &state, rect, true, dpi);
                panel.reveal(&app.icons)?;
                assert_eq!(panel.renderer.hardware(), hardware);
                assert_eq!(panel.layout().columns, 4);
                for (dx, dy, hit) in [
                    (30, 69, Hit::Item(0)),
                    (285, 69, Hit::Item(3)),
                    (30, 144, Hit::Item(4)),
                    (285, 144, Hit::Item(7)),
                    (304, 19, Hit::Search),
                    (339, 18, Hit::Menu),
                    (342, 264, Hit::Resize),
                ] {
                    let mut screen = POINT {
                        x: rect.x + scale(dx),
                        y: rect.y + scale(dy),
                    };
                    assert_eq!(
                        unsafe { WindowFromPoint(screen) },
                        hwnd,
                        "hw={hardware} dpi={dpi} {hit:?}"
                    );
                    assert_eq!(
                        unsafe {
                            SendMessageW(hwnd, WM_NCHITTEST, 0, point_at(screen.x, screen.y))
                        },
                        HTCLIENT as isize
                    );
                    assert_ne!(unsafe { ScreenToClient(hwnd, &mut screen) }, 0);
                    assert_eq!((screen.x, screen.y), (scale(dx), scale(dy)));
                    let panel = &app.panels[&ID];
                    assert_eq!(
                        panel.hit(screen.x, screen.y),
                        hit,
                        "hw={hardware} dpi={dpi}"
                    );
                    assert!(panel.current_target(screen.x, screen.y, hit));
                    if let Hit::Item(index) = hit {
                        let at = point_at(screen.x, screen.y);
                        for msg in [WM_MOUSEMOVE, WM_LBUTTONDOWN, WM_LBUTTONUP] {
                            unsafe {
                                SendMessageW(hwnd, msg, 0, at);
                            }
                            while let Some(event) = pop() {
                                app.event(event);
                            }
                        }
                        let p = &app.panels[&ID];
                        assert_eq!(p.focus, Some(index));
                        assert_eq!(p.selected.len(), 1);
                        assert!(p.selected.contains(&p.row(index).unwrap().entry.path));
                    }
                }
                eprintln!("SIRIUS_NATIVE gpu={hardware} dpi={dpi} hits=7 clicks=4");
            }
        }
        app.shutdown()
    })
}

#[test]
#[ignore = "isolated message pump with a real layered window"]
fn wheel_paint_precedes_the_tail_of_a_worker_burst() -> Result<(), String> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    crate::isolated::IsolatedDesktop::create()?.run(|| {
        let temp = tempfile::tempdir().map_err(|e| e.to_string())?;
        let mut app = crate::diagnostic::make_app(temp.path().join("profile"), temp.path())?;
        let cfg = Panel {
            id: ID,
            ..Panel::default()
        };
        let mut p = Canvas::create(&cfg, app.sink.clone(), true)?;
        seed_rows(&mut p);
        p.update(&cfg, &Workspace::default(), START, true, 96);
        p.reveal(&app.icons)?;
        let row = p.layout().row_height;
        let hwnd = p.h;
        app.panels.insert(ID, p);
        let completed = Arc::new(AtomicUsize::new(0));
        let sink = app.sink.clone();
        const TOTAL: usize = 2048;
        std::thread::scope(|scope| {
            let completed = &completed;
            scope.spawn(move || {
                for i in 0..TOTAL {
                    let n = completed.clone();
                    sink.send(Reply::Finished(Box::new(move |_| {
                        assert_eq!(n.fetch_add(1, Ordering::Relaxed), i);
                    })));
                }
            });
        });
        // Post a wheel frame behind all the callbacks, then use the same
        // native-message/deferred-event order as the application's pump.
        app.input(ID, WM_MOUSEWHEEL, ((-120i16) as u16 as usize) << 16, 0);
        let deadline = Instant::now() + std::time::Duration::from_secs(5);
        let mut wakes = 0;
        let mut first_paint = None;
        while completed.load(Ordering::Relaxed) < TOTAL || first_paint.is_none() {
            assert!(Instant::now() < deadline, "lost a wake-up or a wheel frame");
            let mut msg = MSG::default();
            if unsafe { PeekMessageW(&mut msg, NONE, 0, 0, PM_REMOVE) } == 0 {
                std::thread::yield_now();
                continue;
            }
            unsafe {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            while let Some(event) = pop() {
                if event.0 == app.owner && event.1 == WAKE {
                    wakes += 1;
                }
                app.event(event);
                if event.0 == hwnd && app.panels[&ID].scroll == row {
                    first_paint.get_or_insert((completed.load(Ordering::Relaxed), wakes));
                }
            }
        }
        eprintln!("SIRIUS_BURST jobs={TOTAL} before_paint={first_paint:?} wakes={wakes}");
        assert!(matches!(first_paint, Some((1..=32, 1))));
        assert_eq!(app.panels[&ID].scroll, row);
        assert_eq!(completed.load(Ordering::Relaxed), TOTAL);
        app.shutdown()
    })
}

#[test]
#[ignore = "worker producers racing a real Win32 queue on a private desktop"]
fn worker_wakes_survive_concurrent_and_reentrant_sends() -> Result<(), String> {
    use std::{
        sync::atomic::{AtomicUsize, Ordering},
        time::Duration,
    };
    crate::isolated::IsolatedDesktop::create()?.run(|| {
        let temp = tempfile::tempdir().map_err(|e| e.to_string())?;
        let mut app = crate::diagnostic::make_app(temp.path().join("profile"), temp.path())?;
        const PER_THREAD: usize = 512;
        let totals = Arc::new([const { AtomicUsize::new(0) }; 4]);
        let reentered = Arc::new(AtomicUsize::new(0));
        std::thread::scope(|scope| -> Result<(), String> {
            for slot in 0..totals.len() {
                let sink = app.sink.clone();
                let counts = &totals;
                let nested = &reentered;
                scope.spawn(move || {
                    for i in 0..PER_THREAD {
                        let counts = counts.clone();
                        let nested = nested.clone();
                        sink.send(Reply::Finished(Box::new(move |a| {
                            assert_eq!(counts[slot].fetch_add(1, Ordering::Relaxed), i);
                            if i % 64 == 0 {
                                a.sink.send(Reply::Finished(Box::new(move |_| {
                                    nested.fetch_add(1, Ordering::Relaxed);
                                })));
                            }
                        })));
                        if i % 8 == 0 {
                            std::thread::yield_now();
                        }
                    }
                });
            }
            crate::diagnostic::pump(&mut app, Duration::from_secs(6), |a| {
                !a.sink.wake_pending()
                    && totals
                        .iter()
                        .all(|n| n.load(Ordering::Relaxed) == PER_THREAD)
                    && reentered.load(Ordering::Relaxed) == 4 * PER_THREAD / 64
            })
        })?;
        // A later request must also wake the idle pump, even after the
        // final reply lands exactly at a batch boundary.
        app.sink
            .send(Reply::Finished(Box::new(|a| a.hidden = true)));
        crate::diagnostic::pump(&mut app, Duration::from_secs(3), |a| {
            a.hidden && !a.sink.wake_pending()
        })?;
        app.shutdown()
    })
}

fn busy_pump(full: bool) -> Result<(), String> {
    use std::sync::atomic::{AtomicUsize, Ordering};

    crate::isolated::IsolatedDesktop::create()?.run(move || {
        let temp = tempfile::tempdir().map_err(|e| e.to_string())?;
        let mut app = crate::diagnostic::make_app(temp.path().join("profile"), temp.path())?;
        const TOTAL: usize = 256;
        let first = Arc::new(AtomicUsize::new(TOTAL));
        app.dirty_icons = !full;
        for n in 0..TOTAL {
            let observed = first.clone();
            app.sink.send(Reply::Finished(Box::new(move |a| {
                if full && n == 0 {
                    // Saturate only this private thread's queue. A same-thread
                    // notification now enters wnd synchronously.
                    unsafe {
                        assert_ne!(PostMessageW(a.owner, ICONS, 0, 0), 0);
                        let mut sent = 0;
                        while PostMessageW(a.owner, WM_NULL, 0, 0) != 0 {
                            sent += 1;
                            assert!(sent <= 100_000);
                        }
                        assert!(sent > 0);
                    }
                }
                if a.dirty_icons == full {
                    observed.fetch_min(n, Ordering::Relaxed);
                }
                if n == TOTAL - 1 {
                    a.running = false;
                }
            })));
        }
        if !full {
            // An expired real WM_TIMER has lower priority than posted WAKE.
            unsafe {
                assert_ne!(SetTimer(app.owner, crate::TIMER_PAINT, 10, None), 0);
            }
            std::thread::sleep(std::time::Duration::from_millis(60));
        }
        app.message_loop();
        let count = first.load(Ordering::Relaxed);
        eprintln!("SIRIUS_FAIR full={full} before_dispatch={count}");
        assert!(!app.running);
        app.shutdown()?;
        assert!(count <= 64, "native event starved for {count} replies");
        Ok(())
    })
}

#[test]
#[ignore = "private GUI thread exercising a full native message queue"]
fn saturated_pump_yields_to_posted_work() -> Result<(), String> {
    busy_pump(true)
}

#[test]
#[ignore = "real Windows timer and application pump on a non-input desktop"]
fn saturated_pump_yields_to_due_timer() -> Result<(), String> {
    busy_pump(false)
}
