//! A thumbnail becoming available must not repaint every other window.
//! Run on a non-input desktop and use the actual helper for all requests.
use super::*;

const WAIT: Duration = Duration::from_secs(12);

fn ready(app: &App) -> bool {
    app.panels
        .values()
        .filter(|p| p.shown)
        .all(|p| p.reachable() && !p.failed)
        && app.icons.stats().2 == 0
        && !app.dirty_icons
}

fn invalidated(app: &App) -> Vec<Id> {
    app.panels
        .iter()
        .filter_map(|(&id, p)| {
            (p.shown && unsafe { GetUpdateRect(p.h, std::ptr::null_mut(), 0) != 0 }).then_some(id)
        })
        .collect()
}

fn refresh(app: &mut App, id: Id) -> Result<(), String> {
    let bytes = app.icons.stats().0;
    let p = app.panels.get_mut(&id).unwrap();
    let row = &mut p.rows[0];
    Arc::make_mut(&mut row.entry).modified += 1;
    app.paint_panel(id);
    // Leave the notification in the Windows queue until the chosen gesture.
    wait_for_helper(app)?;
    check(app.icons.stats().0 > bytes, "新版本图标未写入缓存")
}

fn exercise() -> Result<(), String> {
    let err = |e: std::io::Error| e.to_string();
    let tmp = tempfile::tempdir().map_err(err)?;
    let desktop = tmp.path().join("Desktop");
    fs::create_dir(&desktop).map_err(err)?;
    for ext in ["rs", "txt", "zip", "dat", "png"] {
        fs::write(desktop.join(format!("item.{ext}")), b"test").map_err(err)?;
    }
    let mut app = make_app(tmp.path().join("profile"), &desktop)?;
    app.hidden = true;
    app.sync();
    for p in app.panels.values_mut() {
        p.isolated_display(true);
    }
    app.scan();
    pump(&mut app, WAIT, |a| a.ready)?;
    for hardware in [true, false] {
        Arc::make_mut(&mut app.session.live)
            .render
            .hardware_acceleration = hardware;
        app.command(1);
        pump(&mut app, WAIT, |a| ready(a) && a.icons.stats().0 > 0)?;
        let ids: Vec<_> = app
            .panels
            .iter()
            .filter(|(_, p)| p.shown)
            .map(|(&id, p)| {
                assert_eq!(p.renderer.hardware(), hardware);
                id
            })
            .collect();
        assert_eq!(ids.len(), 5);
        for &id in &ids {
            app.paint_panel(id);
        }
        assert!(invalidated(&app).is_empty());
        let (a, b) = (ids[0], ids[1]);
        app.sync();
        assert!(
            invalidated(&app).is_empty(),
            "unchanged workspace should not paint"
        );
        app.panel_edit(b, |p| p.title.push('!'));
        assert_eq!(invalidated(&app), vec![b]);
        app.paint_panel(b);
        app.command(12);
        assert_eq!(
            invalidated(&app),
            ids,
            "explicit retry must refresh every backend"
        );
        for &id in &ids {
            app.paint_panel(id);
        }
        refresh(&mut app, a)?;
        app.event(Event(app.owner, ICONS, 0, 0));
        app.on_timer(TIMER_PAINT);
        let changed = invalidated(&app);
        eprintln!("SIRIUS_ICONS hardware={hardware} invalidated={changed:?} expected={a}");
        assert_eq!(changed, vec![a]);
        app.paint_panel(a);
        // A notification queued before this paint must not paint again.
        app.event(Event(app.owner, ICONS, 0, 0));
        app.on_timer(TIMER_PAINT);
        assert!(invalidated(&app).is_empty());

        // A press on B overlaps completion for A. No redraw during the
        // gesture, then update A without waiting for another mouse move.
        refresh(&mut app, a)?;
        app.input(b, WM_LBUTTONDOWN, 0, 20 | (70 << 16));
        assert!(app.drag.is_some());
        app.paint_panel(b);
        app.event(Event(app.owner, ICONS, 0, 0));
        app.on_timer(TIMER_PAINT);
        assert!(invalidated(&app).is_empty());
        app.cancel_drag();
        assert!(invalidated(&app).contains(&a));
        pump(&mut app, WAIT, |a| ready(a) && invalidated(a).is_empty())?;

        // A search replaces the viewport before the visible file completes.
        refresh(&mut app, a)?;
        let p = app.panels.get_mut(&a).unwrap();
        p.search = "no_such_result".into();
        p.filter();
        app.paint_panel(a);
        app.event(Event(app.owner, ICONS, 0, 0));
        app.on_timer(TIMER_PAINT);
        assert!(invalidated(&app).is_empty());
        let p = app.panels.get_mut(&a).unwrap();
        p.search.clear();
        p.filter();
        app.command(1);
    }
    app.shutdown()
}

#[test]
#[ignore = "Private desktop and a matching sirius-shell.exe beside the test executable"]
fn icon_completion_only_updates_the_current_viewport() {
    crate::isolated::IsolatedDesktop::new()
        .run(exercise)
        .unwrap();
}

fn wait_for_helper(app: &App) -> Result<(), String> {
    // Deliberately leave completion messages in the UI queue.
    let start = Instant::now();
    while app.icons.stats().2 != 0 && start.elapsed() < WAIT {
        std::thread::sleep(Duration::from_millis(3));
    }
    check(app.icons.stats().2 == 0, "图标助手未完成请求")
}

fn complete_frame(p: &Canvas) -> usize {
    let frame = p.frame_icons.as_ref().unwrap();
    let lost = frame
        .iter()
        .filter(|(_, img)| img.upgrade().is_none())
        .count();
    assert!(!frame.is_empty());
    assert_eq!(
        lost,
        0,
        "{} DPI, {lost}/{} icons replaced by placeholders",
        p.dpi,
        frame.len()
    );
    frame.len()
}

fn exact_frame(app: &App, id: Id) -> bool {
    let p = &app.panels[&id];
    let pixels = (p.cfg.icon_size * p.dpi / 96).clamp(16, 192);
    p.frame_icons.as_ref().unwrap().iter().all(|(i, img)| {
        let row = p.row(*i).unwrap();
        app.icons
            .cached(&row.entry.path, pixels, row.entry.icon_revision())
            .is_some_and(|resolved| std::sync::Weak::ptr_eq(img, &Arc::downgrade(&resolved)))
    })
}

fn transitions(hardware: bool) -> Result<(), String> {
    use sirius_core::Rect;
    let err = |e: std::io::Error| e.to_string();
    let tmp = tempfile::tempdir().map_err(err)?;
    let desktop = tmp.path().join("Desktop");
    fs::create_dir(&desktop).map_err(err)?;
    for i in 0..24 {
        fs::write(desktop.join(format!("note{i:02}.txt")), b"test").map_err(err)?;
    }
    let mut app = make_app(tmp.path().join("profile"), &desktop)?;
    Arc::make_mut(&mut app.session.live)
        .render
        .hardware_acceleration = hardware;
    app.hidden = true;
    app.sync();
    for p in app.panels.values_mut() {
        p.isolated_display(true);
    }
    app.scan();
    pump(&mut app, WAIT, |a| a.ready)?;
    app.command(1);
    pump(&mut app, WAIT, |a| ready(a) && a.icons.stats().0 > 0)?;
    let (&id, _) = app
        .panels
        .iter()
        .find(|(_, p)| p.shown && p.len() == 24)
        .unwrap();
    let p = app.panels.get_mut(&id).unwrap();
    assert_eq!(p.renderer.hardware(), hardware);
    p.frame_icons = Some(Vec::new());
    // Load all rows before narrowing so every subsequent visible item
    // has a real Shell image at a known physical pixel size.
    p.position(
        Rect {
            w: 660,
            h: 420,
            ..p.rect
        },
        96,
        true,
    );
    app.paint_panel(id);
    pump(&mut app, WAIT, |a| ready(a) && exact_frame(a, id))?;
    assert_eq!(complete_frame(&app.panels[&id]), 24);
    let p = app.panels.get_mut(&id).unwrap();
    p.position(
        Rect {
            w: 330,
            h: 274,
            ..p.rect
        },
        96,
        true,
    );
    app.paint_panel(id);
    let old = complete_frame(&app.panels[&id]);
    let mut checked = 0;
    for dpi in [144, 192, 120, 168] {
        let p = app.panels.get_mut(&id).unwrap();
        let px = |n| n * dpi as i32 / 96;
        p.position(
            Rect {
                w: px(330),
                h: px(274),
                ..p.rect
            },
            dpi,
            true,
        );
        app.paint_panel(id);
        checked += complete_frame(&app.panels[&id]);
    }
    wait_for_helper(&app)?;
    // No synchronous repaints here. Dispatch the real helper's coalesced
    // callbacks and require the latest size to supersede all substitutes.
    pump(&mut app, WAIT, |a| ready(a) && exact_frame(a, id))?;
    assert_eq!(app.panels[&id].renderer.hardware(), hardware);
    eprintln!("SIRIUS_CHANGE_DPI gpu={hardware} old={old} checked={checked} missing=0");

    // Cross the column boundary in both directions before the last animation
    // can settle, then fold all pending callbacks into the final repaint.
    let start = Instant::now();
    let p = app.panels.get_mut(&id).unwrap();
    p.position(
        Rect {
            w: 330,
            h: 274,
            ..p.rect
        },
        96,
        true,
    );
    p.begin_resize();
    let mut resized = 0;
    for (ms, w) in [
        (0, 350),
        (8, 351),
        (17, 500),
        (26, 350),
        (34, 501),
        (42, 330),
        (160, 330),
    ] {
        let p = app.panels.get_mut(&id).unwrap();
        p.position(Rect { w, ..p.rect }, 96, true);
        p.advance_at(start + Duration::from_millis(ms));
        app.paint_panel(id);
        resized += complete_frame(&app.panels[&id]);
    }
    app.panels.get_mut(&id).unwrap().finish_resize(true);
    app.paint_panel(id);
    assert!(exact_frame(&app, id));

    // The first frame of a resize can pin an older image. Pause the
    // animation, then settle after the helper completes but before its
    // notification arrives. No further frame can be assumed.
    let p = app.panels.get_mut(&id).unwrap();
    p.position(
        Rect {
            w: 536,
            h: 445,
            ..p.rect
        },
        156,
        true,
    );
    p.begin_resize();
    p.position(Rect { w: 660, ..p.rect }, 156, true);
    // Hold the synthetic animation clock at frame zero through mouse-up.
    p.advance_at(Instant::now() + Duration::from_secs(1));
    app.paint_panel(id);
    complete_frame(&app.panels[&id]);
    let p = app.panels.get_mut(&id).unwrap();
    p.finish_resize(true);
    assert!(p.animating);
    p.pause_reflow();
    wait_for_helper(&app)?;
    app.paint_panel(id);
    let p = &app.panels[&id];
    let first = p.row(0).unwrap();
    let latest = app
        .icons
        .cached(
            &first.entry.path,
            p.cfg.icon_size * p.dpi / 96,
            first.entry.icon_revision(),
        )
        .unwrap();
    assert!(std::sync::Weak::ptr_eq(
        &p.frame_icons.as_ref().unwrap()[0].1,
        &Arc::downgrade(&latest)
    ));
    pump(&mut app, WAIT, |a| ready(a) && exact_frame(a, id))?;

    app.command(1);
    assert!(!app.panels[&id].shown);
    // Force real LRU eviction while hidden. Stamp variations keep Shell on
    // the same disposable file. Limit each batch to avoid queue saturation.
    let entry = app.panels[&id].rows[0].entry.clone();
    for batch in 0..17 {
        for n in 0..64 {
            let mut revision = entry.icon_revision();
            revision.stamp = revision.stamp.wrapping_add(1 + batch * 64 + n);
            app.icons.get(&entry.path, 16, revision);
        }
        wait_for_helper(&app)?;
    }
    let (bytes, previews, _) = app.icons.stats();
    assert!(bytes <= 9 * 1024 * 1024 && previews >= 24);
    app.command(1);
    let p = &app.panels[&id];
    let visible = complete_frame(p);
    assert!(p.frame_icons.as_ref().unwrap().iter().all(|(_, img)| {
        let icon = img.upgrade().unwrap();
        icon.width.max(icon.height) <= 16
    }));
    let p = app.panels.get_mut(&id).unwrap();
    p.position(
        Rect {
            w: 454,
            h: 377,
            ..p.rect
        },
        132,
        true,
    );
    app.paint_panel(id);
    complete_frame(&app.panels[&id]);
    pump(&mut app, WAIT, |a| ready(a) && exact_frame(a, id))?;
    eprintln!(
        "SIRIUS_ICON_EVICT gpu={hardware} resize={resized} previews={previews} restored={visible}"
    );

    // A replacement at the same path has a different cache identity.
    let p = app.panels.get_mut(&id).unwrap();
    Arc::make_mut(&mut p.rows[0].entry).modified += 1;
    app.paint_panel(id);
    assert!(
        app.panels[&id].frame_icons.as_ref().unwrap()[0]
            .1
            .upgrade()
            .is_none()
    );
    pump(&mut app, WAIT, |a| ready(a) && exact_frame(a, id))?;
    app.shutdown()
}

#[test]
#[ignore = "Private desktop with matching sirius-shell.exe"]
fn private_real_icons_across_sizes() {
    for hardware in [true, false] {
        crate::isolated::IsolatedDesktop::new()
            .run(move || transitions(hardware))
            .unwrap();
    }
}
