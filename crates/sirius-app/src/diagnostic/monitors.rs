//! The HWND and renderer are real. Display paths are injected into this
//! disposable instance; these checks do not certify physical hotplug or DWM.
use super::*;
use sirius_core::{Monitor, Rect};
use sirius_render::Hit;

fn display(id: &str, x: i32, dpi: u32, hz: f64) -> Monitor {
    let area = Rect {
        x,
        y: 0,
        w: 1920,
        h: 1080,
    };
    Monitor {
        id: id.into(),
        name: id.into(),
        path: id.into(),
        primary: x == 0,
        dpi,
        hz,
        bounds: area,
        work: area,
        ..Default::default()
    }
}
fn pack(x: i32, y: i32) -> isize {
    (x as u16 as u32 | ((y as u16 as u32) << 16)) as isize
}
fn move_at(app: &mut App, id: Id, screen_x: i32, screen_y: i32, release: bool) {
    let pos = app.panels[&id].rect;
    let msg = if release { WM_LBUTTONUP } else { WM_MOUSEMOVE };
    app.input(id, msg, 0, pack(screen_x - pos.x, screen_y - pos.y));
    if !release {
        app.frame()
    }
}
fn client_size(app: &App, id: Id) -> (i32, i32) {
    let mut client = RECT::default();
    assert_ne!(unsafe { GetClientRect(app.panels[&id].h, &mut client) }, 0);
    (client.right, client.bottom)
}

#[test]
#[ignore = "layered test windows on a private desktop, injected display failures"]
fn failed_hotplug_keeps_visible_panels_reachable() -> Result<(), String> {
    crate::isolated::IsolatedDesktop::create()?.run(failed_hotplug)
}

fn failed_hotplug() -> Result<(), String> {
    let temp = tempfile::tempdir().map_err(|e| e.to_string())?;
    let mut app = make_app(temp.path().join("profile"), temp.path())?;
    let views = sirius_platform::fallback();
    let mut main = views.primary().clone();
    main.id = "present".into();
    let single = Topology {
        monitors: vec![main.clone()],
    };
    let x = views.monitors.iter().map(|m| m.bounds.x).min().unwrap() - 1920;
    let absent = display("unplugged", x, 96, 60.);
    let dual = Topology {
        monitors: vec![main, absent],
    };
    let at = Rect {
        x: x + 350,
        y: 120,
        w: 330,
        h: 274,
    };
    let stays = Rect { x: 60, ..at }.clamped(single.primary().work);
    let mut w = Workspace::default();
    assert!(w.layouts.commit(&dual, 2, at, true));
    assert!(w.layouts.commit(&dual, 3, stays, true));
    assert!(w.layouts.commit(&dual, 4, at, false));
    // A different profile for the surviving output hides 2. The failed
    // sample cannot authorize switching to that profile or changing 3.
    assert!(w.layouts.set_visible(&single, 2, false));
    app.session = Session::from_snapshot(w);
    app.topo = dual.clone();
    app.hidden = true;
    app.sync();
    for panel in app.panels.values_mut() {
        panel.isolated_display(true);
    }
    app.hidden = false;
    app.sync();
    assert!(app.panels[&3].reachable() && !app.panels[&4].reachable());
    let before = app.session.live.clone();
    let revision = app.revision;
    let focus = unsafe { GetFocus() };
    let next = |app: &mut App| {
        app.guard
            .poll(Instant::now() + Duration::from_secs(5))
            .unwrap()
    };
    app.environment();
    let stale = next(&mut app);
    app.environment();
    let current = next(&mut app);
    app.reply(Reply::Sample(stale, Err("old".into())));
    assert_eq!(app.panels[&2].rect, at);
    app.reply(Reply::Sample(current, Err("identity pending".into())));
    assert!(app.guard.frozen() && app.guard.error().is_some());
    assert!(app.panels[&2].shown && !app.panels[&4].shown);
    assert_eq!(app.panels[&3].rect, stays);
    let rescue = app.panels[&2].rect;
    assert_eq!(rescue.clamped(views.primary().work), rescue);
    app.paint_panel(2);
    let mut actual = RECT::default();
    assert_ne!(unsafe { GetWindowRect(app.panels[&2].h, &mut actual) }, 0);
    assert_eq!((actual.left, actual.top), (rescue.x, rescue.y));
    assert_eq!(client_size(&app, 2), (rescue.w, rescue.h));
    assert!(app.panels[&2].reachable());
    assert_eq!(unsafe { GetFocus() }, focus);
    eprintln!("SIRIUS_RESCUE original={at:?} protected={rescue:?} retained={stays:?}");
    app.input(2, WM_LBUTTONDOWN, 0, pack(120, 16));
    assert!(app.drag.is_none());
    app.command(8);
    assert_eq!(app.panels[&2].rect, rescue);
    assert!(!app.panels[&4].shown);
    let paints = app.panels[&2].paints;
    let retry = next(&mut app);
    app.reply(Reply::Sample(retry, Err("still pending".into())));
    assert_eq!(app.panels[&2].rect, rescue);
    assert_eq!(app.panels[&2].paints, paints);

    // The monitor is still present but 30 pixels of the right edge
    // (including the menu and grip) now lie outside its work area.
    let mut smaller = single.clone();
    let work = &mut smaller.monitors[0].work;
    work.x = stays.x - 30;
    work.w = stays.w;
    let usable = *work;
    smaller.monitors[0].bounds = usable;
    app.protected_views = Some(smaller);
    app.sync();
    for again in [false, true] {
        if again {
            app.command(1);
            assert!(!app.panels[&3].shown);
            app.command(1);
        }
        app.paint_panel(3);
        let p = &app.panels[&3];
        assert_eq!(p.rect, stays.clamped(usable), "partially clipped panel");
        assert_eq!(client_size(&app, 3), (p.rect.w, p.rect.h));
        assert!(p.current_target(p.rect.w - 4, 15, Hit::Menu));
        assert!(p.current_target(p.rect.w - 4, p.rect.h - 4, Hit::Resize));
        assert!(p.current_target(p.rect.w - (48 * p.dpi / 96) as i32, 15, Hit::Search));
        let mut screen = RECT::default();
        assert_ne!(unsafe { GetWindowRect(p.h, &mut screen) }, 0);
        assert!(screen.left >= usable.x && screen.right <= usable.right());
        eprintln!(
            "SIRIUS_CLIP restored={again} rect={:?} work={usable:?}",
            p.rect
        );
        assert_eq!(app.session.live, before);
    }
    let first = next(&mut app);
    app.reply(Reply::Sample(first, Ok(single.clone())));
    assert!(app.guard.frozen() && app.panels[&2].shown);
    let second = next(&mut app);
    app.reply(Reply::Sample(second, Ok(single)));
    assert!(!app.guard.frozen() && !app.panels[&2].shown);
    app.environment();
    for _ in 0..2 {
        let n = next(&mut app);
        app.reply(Reply::Sample(n, Ok(dual.clone())));
    }
    assert!(app.panels[&2].shown && !app.panels[&4].shown);
    assert_eq!(app.panels[&2].rect, at);
    assert_eq!(app.session.live, before);
    assert_eq!(app.revision, revision);
    assert!(!app.session.can_undo());
    app.shutdown()
}

#[test]
#[ignore = "private desktop, temporary settings store and synthetic monitor paths"]
fn binding_while_sampling_survives_disk_reload() -> Result<(), String> {
    crate::isolated::IsolatedDesktop::create()?.run(|| {
        let temp = tempfile::tempdir().map_err(|e| e.to_string())?;
        let root = temp.path().join("profile");
        let mut app = make_app(root.clone(), temp.path())?;
        let mut raw = vec![
            display("port-a", 0, 96, 60.),
            display("port-b", -1920, 96, 60.),
        ];
        for m in &mut raw {
            m.model = "twins".into();
            m.name = "Twin".into();
        }
        let mut w = Workspace::default();
        assert!(w.layouts.bind("port-a", "east"));
        assert!(w.layouts.bind("port-b", "west"));
        let original = w.layouts.identify(raw.clone())?;
        let at = Rect {
            x: -1520,
            y: 120,
            w: 330,
            h: 274,
        };
        assert!(w.layouts.commit(&original, 2, at, true));
        app.session = Session::from_snapshot(w);
        app.topo = original.clone();
        app.sync();
        app.environment();
        let next = |app: &mut App| {
            app.guard
                .poll(Instant::now() + Duration::from_secs(5))
                .unwrap()
        };
        let stale = next(&mut app);
        app.edit(|w| {
            assert!(w.layouts.bind("port-a", "west"));
            assert!(w.layouts.bind("port-b", "east"));
        });
        let bound = app.state().layouts.identify(raw.clone())?;
        assert_eq!(bound.primary().id, "west");
        assert_eq!(bound.key(), original.key());
        let first = next(&mut app);
        app.reply(Reply::Sample(stale, Ok(original.clone())));
        assert!(app.guard.awaiting(first));
        app.reply(Reply::Sample(first, Ok(bound.clone())));
        assert!(app.guard.frozen());
        let second = next(&mut app);
        app.reply(Reply::Sample(second, Ok(bound.clone())));
        assert!(!app.guard.frozen());
        assert_eq!(app.panels[&2].rect, Rect { x: 400, ..at });
        assert_eq!(app.revision, 1);
        app.shutdown()?;
        let (store, loaded) = Store::<Session>::open(root).map_err(|e| e.to_string())?;
        assert!(!loaded.recovered && !loaded.unclean);
        let mut saved = loaded.value.ok_or("绑定没有写入临时存档")?;
        assert_eq!(saved.live.layouts.identify(raw.clone())?, bound);
        assert_eq!(saved.live.layouts.version_count(&bound), 1);
        assert_eq!(saved.live.placement(&bound, 2).0, Rect { x: 400, ..at });
        assert!(saved.undo());
        assert_eq!(saved.live.layouts.identify(raw)?, original);
        assert_eq!(saved.live.placement(&original, 2).0, at);
        store.close().map_err(|e| e.to_string())
    })
}

#[test]
#[ignore = "layered test windows on a private desktop, injected display messages"]
fn display_notice_cannot_race_a_drop() -> Result<(), String> {
    crate::isolated::IsolatedDesktop::create()?.run(|| {
        let temp = tempfile::tempdir().map_err(|e| e.to_string())?;
        let mut app = make_app(temp.path().join("profile"), temp.path())?;
        app.topo = Topology {
            monitors: vec![
                display("left", -1920, 96, 60.),
                display("main", 0, 144, 120.),
            ],
        };
        let mut w = Workspace::default();
        assert!(w.layouts.commit(
            &app.topo,
            2,
            Rect {
                x: -880,
                y: 130,
                w: 330,
                h: 274
            },
            true
        ));
        app.session = Session::from_snapshot(w);
        app.sync();
        paint(&mut app)?;
        let h = app.panels[&2].h;
        let before = app.session.live.clone();
        let revision = app.revision;
        let press = pack(125, 18);
        for message in [WM_DISPLAYCHANGE, WM_SETTINGCHANGE, WM_POWERBROADCAST] {
            app.guard = TopologyGuard::default();
            app.event(Event(h, message, 0, 0));
            app.input(2, WM_LBUTTONDOWN, 0, press);
            move_at(&mut app, 2, 500, 300, true);
            assert_eq!(
                app.revision, revision,
                "panel notice {message} preceded owner"
            );
            assert!(app.guard.frozen() && app.drag.is_none());
        }
        app.guard = TopologyGuard::default();
        app.input(2, WM_LBUTTONDOWN, 0, press);
        move_at(&mut app, 2, 500, 300, false);
        assert_eq!(app.panels[&2].dpi, 144);
        let dpi = |n: usize| n | (n << 16);
        app.event(Event(h, WM_DPICHANGED, dpi(144), 0));
        assert!(app.drag.is_some() && !app.guard.frozen());
        app.event(Event(h, WM_DPICHANGED, dpi(192), 0));
        move_at(&mut app, 2, 650, 320, true);
        assert_eq!(
            app.revision, revision,
            "unexpected DPI committed a stale drag"
        );
        assert!(app.guard.frozen() && app.drag.is_none());
        assert_eq!(app.session.live, before);
        app.shutdown()
    })
}
fn drag_case(app: &mut App, hardware: bool, dpi: u32) -> Result<(), String> {
    let left = display("left", -1920, 96, 60.);
    let right = display("right", 0, dpi, 144.);
    let initial = Rect {
        x: -650,
        y: 150,
        w: 330,
        h: 274,
    };
    app.topo = Topology {
        monitors: vec![left, right],
    };
    app.guard = TopologyGuard::default();
    let mut s = Workspace::default();
    s.render.hardware_acceleration = hardware;
    s.layouts.commit(&app.topo, 2, initial, true);
    app.session = Session::from_snapshot(s);
    app.sync();
    paint(app)?;
    let original = app.session.live.clone();
    let rev = app.revision;
    let gpu = app.panels[&2].renderer.hardware();
    eprintln!("SIRIUS_DPI requested_gpu={hardware} actual_gpu={gpu} right_dpi={dpi}");
    let at = (200, 18);
    check(
        matches!(app.panels[&2].hit(at.0, at.1), Hit::Title | Hit::TitleText),
        "标题栏抓取点无效",
    )?;
    app.input(2, WM_LBUTTONDOWN, 0, pack(at.0, at.1));
    // Equal intersections retain the preceding output. Ten pixels later
    // the right display wins. The higher DPI makes the resized left edge
    // extend back onto the left display. That must not flip the drop.
    let y = initial.y + at.1;
    move_at(app, 2, 35, y, false);
    check(app.panels[&2].dpi == 96, "屏幕面积相同时未保留原目标")?;
    move_at(app, 2, 45, y, false);
    // The scaled rectangle itself can have a majority on the left.
    // A repeated input, or a return to equal areas, must not move it back.
    for x in [45, 45, 35, 35, 45] {
        move_at(app, 2, x, y, false);
        check(app.panels[&2].dpi == dpi, "重复采样在相交边界反复切换")?;
    }
    let p = &app.panels[&2];
    let scale = |n: i32| (n * dpi as i32 + 48) / 96;
    let mut actual = RECT::default();
    check(
        p.dpi == dpi
            && !p.failed
            && p.renderer.hardware() == gpu
            && p.rect.x + scale(at.0) == 45
            && p.rect.y + scale(at.1) == y
            && unsafe { GetWindowRect(p.h, &mut actual) } != 0
            && actual.left == p.rect.x
            && actual.right - actual.left == p.rect.w,
        "跨屏抓取点或窗口尺寸偏移",
    )?;
    check(
        app.revision == rev && *app.state() == *original,
        "拖动中污染布局",
    )?;
    move_at(app, 2, 45, y, true);
    let placed = app
        .state()
        .layouts
        .resolve(&app.topo, 2)
        .ok_or("缺失落点")?;
    check(
        placed.monitor_id == "right"
            && placed.rect.x == 0
            && placed.rect.w == scale(initial.w)
            && app.panels[&2].dpi == dpi
            && app.revision == rev + 1,
        &format!("松手跳回错误屏幕，目标 DPI {dpi}，实际 {placed:?}"),
    )?;
    // Reverse transfer after reloading the exact state from disk format.
    let bytes = serde_json::to_vec(&app.session).unwrap();
    app.session = serde_json::from_slice(&bytes).unwrap();
    app.sync();
    app.input(2, WM_LBUTTONDOWN, 0, pack(scale(at.0), scale(at.1)));
    move_at(app, 2, -500, 210, false);
    check(
        app.panels[&2].dpi == 96 && app.panels[&2].rect.x + scale(at.0) * 96 / dpi as i32 == -500,
        "反向跨屏抓取点不连续",
    )?;
    let state = app.session.live.clone();
    app.event(Event(app.owner, WM_DISPLAYCHANGE, 0, 0));
    check(
        app.guard.frozen()
            && app.drag.is_none()
            && app.revision == rev + 1
            && *app.state() == *state
            && app.panels[&2].rect == placed.rect,
        "拖动期间断屏没有取消布局写入",
    )?;
    app.input(2, WM_LBUTTONUP, 0, pack(0, 0));
    app.frame();
    check(
        *app.state() == *state && app.revision == rev + 1,
        "过期输入或帧覆盖了已恢复的位置",
    )?;
    check(
        app.session.undo() && app.session.live.layouts == original.layouts,
        "撤销没有还原原始双屏布局",
    )?;
    Ok(())
}
fn collapsed_vertical(app: &mut App, hardware: bool) -> Result<(), String> {
    let top = display("top", 0, 96, 60.);
    let mut lower = display("lower", 0, 144, 144.);
    lower.primary = false;
    lower.bounds.y = 1080;
    lower.work = lower.bounds;
    app.topo = Topology {
        monitors: vec![top, lower],
    };
    app.guard = TopologyGuard::default();
    let mut w = Workspace::default();
    w.render.hardware_acceleration = hardware;
    w.panels.iter_mut().find(|p| p.id == 2).unwrap().collapsed = true;
    w.layouts.commit(
        &app.topo,
        2,
        Rect {
            x: 55,
            y: 220,
            w: 330,
            h: 274,
        },
        true,
    );
    app.session = Session::from_snapshot(w);
    app.sync();
    paint(app)?;
    app.input(2, WM_LBUTTONDOWN, 0, pack(100, 18));
    // A full panel at y=990 would be mostly on the lower display. Its
    // collapsed 42 px header, however, is entirely on the upper display.
    move_at(app, 2, 155, 1008, false);
    check(app.panels[&2].dpi == 96, "折叠面板误用不可见内容选择屏幕")?;
    move_at(app, 2, 155, 1008, true);
    check(
        app.state()
            .layouts
            .resolve(&app.topo, 2)
            .is_some_and(|p| p.monitor_id == "top")
            && app.panels[&2].rect.y == 990,
        &format!("折叠标题落点应为 y=990，实际 {:?}", app.panels[&2].rect),
    )?;
    // Reload a real Session snapshot. The native layered HWND must only
    // cover the visible 42 px, including after the panel is hidden.
    app.session = serde_json::from_slice(&serde_json::to_vec(&app.session).unwrap()).unwrap();
    app.sync();
    for collapsed in [true, false, true] {
        if app.panels[&2].cfg.collapsed != collapsed {
            app.input(2, WM_LBUTTONDOWN, 0, pack(16, 16));
            app.input(2, WM_LBUTTONUP, 0, pack(16, 16));
        }
        paint(app)?;
        let p = &app.panels[&2];
        let (y, height) = if collapsed { (990, 42) } else { (806, 274) };
        check(
            p.cfg.collapsed == collapsed
                && p.rect.y == y
                && p.rect.h == 274
                && p.dpi == 96
                && client_size(app, 2) == (330, height),
            "折叠、展开或再次折叠时改变了显示器、标题落点或可命中的窗口高度",
        )?;
    }
    app.visibility(2, false);
    app.visibility(2, true);
    check(
        app.panels[&2].rect.y == 990 && client_size(app, 2) == (330, 42),
        "显隐丢失折叠位置",
    )?;
    app.input(2, WM_LBUTTONDOWN, 0, pack(100, 18));
    move_at(app, 2, 155, 1054, true);
    check(app.panels[&2].rect.y == 1038, "折叠标题未吸附在工作区底边")?;
    check(app.session.undo(), "缺少折叠拖动撤销")?;
    app.sync();
    check(app.panels[&2].rect.y == 990, "撤销未恢复前一折叠位置")?;
    Ok(())
}

fn release_and_cancel(app: &mut App, hardware: bool) -> Result<(), String> {
    app.topo = Topology {
        monitors: vec![
            display("left", -1920, 96, 60.),
            display("right", 0, 120, 144.),
        ],
    };
    app.guard = TopologyGuard::default();
    let mut s = Workspace::default();
    s.render.hardware_acceleration = hardware;
    let original = Rect {
        x: 552,
        y: 314,
        w: 257,
        h: 140,
    };
    s.layouts.commit(&app.topo, 2, original, true);
    app.session = Session::from_snapshot(s);
    app.sync();
    paint(app)?;
    let old = app.session.live.clone();
    let rev = app.revision;
    let grip = pack(97, 22);
    for (msg, key) in [
        (WM_KEYDOWN, VK_ESCAPE as usize),
        (WM_CANCELMODE, 0),
        (WM_CAPTURECHANGED, 0),
        (WM_KILLFOCUS, 0),
    ] {
        app.input(2, WM_LBUTTONDOWN, 0, grip);
        move_at(app, 2, -515, 395, false);
        check(app.panels[&2].dpi == 96, "中断测试未跨屏")?;
        app.input(2, msg, key, 0);
        check(
            app.drag.is_none()
                && app.panels[&2].rect == original
                && app.panels[&2].dpi == 120
                && client_size(app, 2) == (257, 140),
            &format!("中断 {msg:#x} 后窗口未恢复原始像素尺寸"),
        )?;
        app.input(2, WM_LBUTTONUP, 0, grip);
        app.frame();
        check(
            app.revision == rev && *app.state() == *old,
            "取消后仍写入布局",
        )?;
        paint(app)?;
    }
    // Release on another screen before the frame clock has fired. The last
    // mouse move and the release must not both be committed.
    app.input(2, WM_LBUTTONDOWN, 0, grip);
    app.input(2, WM_MOUSEMOVE, 0, pack(150, 20));
    move_at(app, 2, -515, 395, true);
    app.frame();
    let p = &app.panels[&2];
    let expected = Rect {
        x: -593,
        y: 377,
        w: 206,
        h: 112,
    };
    check(
        p.rect == expected
            && client_size(app, 2) == (206, 112)
            && p.dpi == 96
            && app.state().placement(&app.topo, 2).0 == expected
            && app.revision == rev + 1,
        &format!(
            "松手预期 {expected:?}，实际 {:?}，窗口 {:?}",
            p.rect,
            client_size(app, 2)
        ),
    )?;
    // Repeat both directions to catch rounding drift from earlier drops.
    for cycle in 0..4 {
        app.input(2, WM_LBUTTONDOWN, 0, pack(78, 18));
        // The newly grabbed (78, 18) converts to (97.5, 22.5).
        move_at(app, 2, 650, 337, true);
        check(
            app.panels[&2].rect == original && client_size(app, 2) == (257, 140),
            &format!(
                "最小尺寸从 100% 返回 125% 时发生偏移，实际 {:?}，窗口 {:?}",
                app.panels[&2].rect,
                client_size(app, 2)
            ),
        )?;
        app.input(2, WM_LBUTTONDOWN, 0, grip);
        move_at(app, 2, -515, 395, true);
        check(
            app.panels[&2].rect == expected && app.revision == rev + 3 + cycle * 2,
            "反复跨屏后最小尺寸漂移或发生额外提交",
        )?;
    }
    Ok(())
}

fn interrupts(app: &mut App, hardware: bool) -> Result<(), String> {
    app.topo = Topology {
        monitors: vec![
            display("left", -1920, 96, 60.),
            display("right", 0, 144, 144.),
        ],
    };
    app.guard = TopologyGuard::default();
    let mut w = Workspace::default();
    w.render.hardware_acceleration = hardware;
    let id = w.add("跨空间显示".into(), Kind::Virtual);
    w.spaces.shared.insert(id);
    let original = Rect {
        x: -810,
        y: 240,
        w: 330,
        h: 274,
    };
    let destination = Rect {
        x: 185,
        y: 110,
        w: 495,
        h: 411,
    };
    w.layouts.commit(&app.topo, id, original, true);
    let peer = w.new_space("目标空间".into(), "clean", false)?;
    w.layouts.commit(&app.topo, id, destination, true);
    w.switch(1)?;
    app.session = Session::from_snapshot(w);
    app.sync();
    paint(app)?;
    let grip = pack(123, 17);
    let rev = app.revision;
    for key in [1, 2, 5] {
        app.input(id, WM_LBUTTONDOWN, 0, grip);
        move_at(app, id, 712, 430, false);
        check(
            app.panels[&id].dpi == 144 && app.drag.is_some(),
            "共享面板未进入跨屏预览",
        )?;
        if key == 1 {
            // Ctrl+Alt+R is registered on the Shell thread. Deliver its
            // completion through the same queue without touching Explorer.
            app.sink
                .icon_shortcut(Ok(sirius_shell::IconShortcut::Shown));
            app.event(Event(app.owner, WAKE, 0, 0));
        } else {
            app.event(Event(app.owner, WM_HOTKEY, key, 0));
        }
        check(app.drag.is_none(), "快捷键没有终止几何拖动")?;
        app.input(id, WM_LBUTTONUP, 0, grip);
        app.frame();
        if key == 2 {
            app.event(Event(app.owner, WM_HOTKEY, key, 0));
        }
        if key == 5 {
            check(
                app.state().spaces.id == peer
                    && app.panels[&id].rect == destination
                    && app.revision == rev + 1,
                "旧手势污染新工作空间",
            )?;
        } else {
            check(
                app.panels[&id].rect == original && app.revision == rev,
                "快捷键留下旧拖动位置",
            )?;
        }
    }
    let live = app.session.live.clone();
    let full = app.topo.clone();
    paint(app)?;
    for late_frame in [false, true] {
        app.input(id, WM_LBUTTONDOWN, 0, grip);
        move_at(app, id, -410, 311, false);
        check(
            app.panels[&id].dpi == 96,
            &format!(
                "目标断开前未跨屏，手势 {}，冻结 {}，面板 {:?}",
                app.drag.is_some(),
                app.guard.frozen(),
                app.panels[&id].rect
            ),
        )?;
        // The surviving monitor must not inherit the drop from a vanished
        // target, even if its display-change broadcast is delayed.
        app.topo.monitors.remove(0);
        if late_frame {
            app.frame();
        }
        app.input(id, WM_LBUTTONUP, 0, grip);
        app.frame();
        check(
            app.drag.is_none() && *app.state() == *live && app.revision == rev + 1,
            "目标消失后仍向存活屏幕提交",
        )?;
        app.topo = full.clone();
        app.sync();
        paint(app)?;
        check(
            app.panels[&id].rect == destination,
            "重新接入未恢复原双屏位置",
        )?;
    }
    app.input(id, WM_LBUTTONDOWN, 0, grip);
    move_at(app, id, -410, 311, false);
    app.event(Event(app.panels[&id].h, WM_DISPLAYCHANGE, 0, 0));
    app.input(id, WM_LBUTTONUP, 0, grip);
    check(
        app.guard.frozen()
            && app.drag.is_none()
            && *app.state() == *live
            && app.panels[&id].rect == destination,
        "面板先收到断屏通知时未冻结布局",
    )
}
fn exercise() -> Result<(), String> {
    let temp = tempfile::tempdir().map_err(|e| e.to_string())?;
    let mut app = make_app(temp.path().join("profile"), temp.path())?;
    for hw in [true, false] {
        for dpi in [120, 144, 168, 192] {
            drag_case(&mut app, hw, dpi)?;
        }
        release_and_cancel(&mut app, hw)?;
        collapsed_vertical(&mut app, hw)?;
        interrupts(&mut app, hw)?;
    }
    app.shutdown()
}
#[test]
#[ignore = "Real layered HWNDs on a private desktop, simulated display paths"]
fn mixed_dpi_drag_and_unplug() {
    const CHILD: &str = "SIRIUS_TEST_DPI_CHILD";
    if std::env::var_os(CHILD).is_some() {
        crate::isolated::IsolatedDesktop::new()
            .run(exercise)
            .unwrap();
    } else {
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--ignored",
                "--exact",
                "diagnostic::monitors::mixed_dpi_drag_and_unplug",
                "--test-threads=1",
                "--nocapture",
            ])
            .env(CHILD, "1")
            .status()
            .unwrap();
        assert!(status.success(), "跨屏回归失败");
    }
}
