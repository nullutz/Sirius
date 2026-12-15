//! A wheel packet and another UI event can be dispatched in the same
//! message-loop turn, before the posted request has a chance to paint.
use super::*;

fn flush(app: &mut App, id: Id) -> Result<(), String> {
    pump(app, WAIT, |a| {
        let p = &a.panels[&id];
        painted(p)
            && !a.dirty_icons
            && a.icons.stats().2 == 0
            && unsafe {
                PeekMessageW(
                    &mut MSG::default(),
                    p.h,
                    WHEEL_PAINT,
                    WHEEL_PAINT,
                    PM_NOREMOVE,
                ) == 0
            }
    })
}

fn run() -> Result<(), String> {
    let err = |e: std::io::Error| e.to_string();
    let tmp = tempfile::tempdir().map_err(err)?;
    let desktop = tmp.path().join("Desktop");
    fs::create_dir(&desktop).map_err(err)?;
    for n in 0..48 {
        fs::write(desktop.join(format!("wheel{n:02}.txt")), b"test").map_err(err)?;
    }
    let mut app = make_app(tmp.path().join("profile"), &desktop)?;
    app.hidden = true;
    app.sync();
    for p in app.panels.values_mut() {
        p.isolated_display(true)
    }
    app.scan();
    pump(&mut app, WAIT, |a| a.ready)?;
    let mut results = Vec::new();
    for hardware in [true, false] {
        Arc::make_mut(&mut app.session.live)
            .render
            .hardware_acceleration = hardware;
        app.command(1);
        let (&id, p) = app
            .panels
            .iter()
            .find(|(_, p)| p.shown && p.len() == 48)
            .unwrap();
        assert!(p.reachable() && p.renderer.hardware() == hardware);
        let touch = Touch::new(p)?;
        let (x, y) = touch.client;
        let client = (x | (y << 16)) as isize;
        let row = p.layout().row_height;
        let next_row = sirius_render::Hit::Item(p.layout().columns);
        let all = p.rows.clone();
        let wheel = |app: &mut App| {
            app.input(id, WM_MOUSEWHEEL, (-120i32 << 16) as usize, touch.screen);
            assert!(app.panels[&id].wheel_ready());
        };
        flush(&mut app, id)?;
        let mut offsets = Vec::new();
        for case in ["unused-key", "orphan-up", "append"] {
            let p = app.panels.get_mut(&id).unwrap();
            if case == "append" {
                p.replace(all[..47].to_vec(), "");
            }
            p.scroll_to(0);
            app.paint_panel(id);
            if case == "orphan-up" {
                app.input(id, WM_RBUTTONDOWN, 0, client);
                assert!(app.context_press.is_some());
                app.input(id, WM_CANCELMODE, 0, 0);
                assert!(app.context_press.is_none());
            }
            // Dispatch an actual wheel message followed by an unrelated
            // event before the wheel's own posted paint is delivered.
            wheel(&mut app);
            match case {
                "unused-key" => app.input(id, WM_KEYDOWN, VK_F6 as usize, 0),
                "orphan-up" => app.input(id, WM_RBUTTONUP, 0, client),
                _ => app.panels.get_mut(&id).unwrap().replace(all.clone(), ""),
            }
            flush(&mut app, id)?;
            let p = &app.panels[&id];
            offsets.push(p.scroll);
            if p.scroll == row {
                assert_eq!(p.hover, Some(next_row));
                assert_eq!(p.hit(x, y), next_row);
                assert!(p.current_target(x, y, next_row));
            }
        }
        // The opposite cases must still stop a pending movement. The
        // previous row is pinned at button-down, and reordering invalidates
        // its identity. Keyboard navigation explicitly takes ownership.
        for case in ["right-down", "reorder", "home"] {
            let p = app.panels.get_mut(&id).unwrap();
            p.replace(all.clone(), "");
            p.scroll_to(0);
            app.paint_panel(id);
            wheel(&mut app);
            match case {
                "right-down" => {
                    app.input(id, WM_RBUTTONDOWN, 0, client);
                    assert!(app.context_press.is_some());
                    app.input(id, WM_CANCELMODE, 0, 0);
                }
                "reorder" => {
                    let mut changed = all.clone();
                    changed.swap(0, 1);
                    app.panels.get_mut(&id).unwrap().replace(changed, "");
                }
                _ => app.input(id, WM_KEYDOWN, VK_HOME as usize, 0),
            }
            flush(&mut app, id)?;
            assert_eq!(app.panels[&id].scroll, 0, "{case}");
        }
        // Two fractional packets on opposite sides of an append must
        // round once, even if the first packet has already been painted.
        let p = app.panels.get_mut(&id).unwrap();
        p.replace(all[..47].to_vec(), "");
        p.scroll_to(0);
        app.paint_panel(id);
        for n in 0..2 {
            if n == 1 {
                app.panels.get_mut(&id).unwrap().replace(all.clone(), "");
            }
            app.input(id, WM_MOUSEWHEEL, (-1i32 << 16) as usize, touch.screen);
            app.paint_panel(id);
        }
        flush(&mut app, id)?;
        assert_eq!(app.panels[&id].scroll, (row * 2 + 60) / 120);
        // Wait for a revision requested by this frame, leaving its icon
        // notification in the queue until the wheel has a pending position.
        let p = app.panels.get_mut(&id).unwrap();
        p.scroll_to(0);
        Arc::make_mut(&mut p.rows[0].entry).modified += 1;
        app.paint_panel(id);
        let started = Instant::now();
        while app.icons.stats().2 != 0 && started.elapsed() < WAIT {
            std::thread::sleep(Duration::from_millis(3));
        }
        assert!(app.panels[&id].icon_updates.ready() && painted(&app.panels[&id]));
        wheel(&mut app);
        app.event(Event(app.owner, ICONS, 0, 0));
        app.on_timer(TIMER_PAINT);
        let early = !painted(&app.panels[&id]);
        app.panels.get_mut(&id).unwrap().cancel_pending_scroll();
        let recovered = !painted(&app.panels[&id]);
        flush(&mut app, id)?;
        assert_eq!(app.panels[&id].scroll, 0);
        eprintln!(
            "SIRIUS_WHEEL_CONFLICT gpu={hardware} offsets={offsets:?} expected={row} icon_early={early} recovered={recovered}"
        );
        results.push(offsets == [row; 3] && !early && recovered);
        app.command(1);
    }
    app.shutdown()?;
    check(
        results == [true, true],
        "滚动尾帧丢失或图标通知绕过滚动调度",
    )
}

#[test]
#[ignore = "Requires matching helper on a private non-input Windows desktop"]
fn preserves_queued_motion() {
    crate::isolated::IsolatedDesktop::new().run(run).unwrap();
}
