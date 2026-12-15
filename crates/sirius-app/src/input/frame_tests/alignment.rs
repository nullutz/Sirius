//! Synthetic client messages on an isolated desktop. No system cursor movement.
use super::*;

fn bounds(h: HWND) -> Rect {
    let mut r = RECT::default();
    assert_ne!(unsafe { GetWindowRect(h, &mut r) }, 0);
    Rect {
        x: r.left,
        y: r.top,
        w: r.right - r.left,
        h: r.bottom - r.top,
    }
}

fn check_guide(h: HWND, vertical: bool, edge: i32) {
    let r = bounds(h);
    let center = POINT {
        x: r.x + r.w / 2,
        y: r.y + r.h / 2,
    };
    assert_eq!(if vertical { center.x } else { center.y }, edge);
    assert!(if vertical { r.h > r.w } else { r.w > r.h });
    unsafe {
        assert_ne!(IsWindowVisible(h), 0);
        assert_ne!(WindowFromPoint(center), h);
        assert_eq!(
            SendMessageW(h, WM_NCHITTEST, 0, point_at(center.x, center.y)),
            HTTRANSPARENT as isize
        );
        assert_eq!(
            SendMessageW(h, WM_MOUSEACTIVATE, 0, 0),
            MA_NOACTIVATE as isize
        );
    }
}

// The captured HWND follows the pointer. Express each sample in the current
// client coordinates, including a release ahead of the next frame.
fn sample(app: &mut App, msg: u32, x: i32, y: i32) {
    let r = app.panels[&ID].rect;
    app.input(ID, msg, 0, point_at(x + 105 - r.x, y + 18 - r.y));
    app.frame();
}

#[test]
#[ignore = "Native alignment guides on a private non-input desktop with a disposable profile"]
fn alignment_guides_follow_threshold_and_only_snap_on_release() -> Result<(), String> {
    with_file_panels(|mut app, _| {
        // Fix the test scale without changing Windows display settings.
        for screen in &mut app.topo.monitors {
            screen.dpi = 96;
        }
        let work = app.topo.primary().work;
        let origin = Rect {
            x: work.x + 34,
            y: work.y + 48,
            w: 256,
            h: 162,
        };
        let peer = Rect {
            x: work.x + 348,
            y: work.y + 112,
            ..origin
        };
        let x = peer.x - origin.w;
        let y = peer.y;
        let live = Arc::make_mut(&mut app.session.live);
        for panel in &mut live.panels {
            panel.locked = panel.id == 3;
            let r = match panel.id {
                ID => origin,
                3 => peer,
                // Hidden edges just outside the threshold must not qualify.
                _ => Rect {
                    x: x - 5,
                    y: y + 5,
                    ..origin
                },
            };
            live.layouts
                .commit(&app.topo, panel.id, r, matches!(panel.id, ID | 3));
        }
        app.sync();
        app.paint_panel(ID);
        app.paint_panel(3);
        let before = app.session.live.clone();
        let revision = app.revision;
        let focus = unsafe { GetFocus() };
        let h = app.panels[&ID].h;
        assert_eq!(bounds(h), origin);
        assert_eq!(bounds(app.panels[&3].h), peer);

        app.input(ID, WM_LBUTTONDOWN, 0, point_at(105, 18));
        for (dx, dy) in [(4, 4), (5, 4), (5, 5), (4, 5), (2, 2)] {
            sample(&mut app, WM_MOUSEMOVE, x - dx, y + dy);
            let lines = app.drag.as_ref().unwrap().guides.handles();
            let visible =
                lines.map(|line| line.is_some_and(|h| unsafe { IsWindowVisible(h) != 0 }));
            assert_eq!(visible, [dx <= 4, dy <= 4]);
            assert_eq!(
                bounds(h),
                Rect {
                    x: x - dx,
                    y: y + dy,
                    ..origin
                }
            );
            assert_eq!(unsafe { GetFocus() }, focus);
            assert_eq!(app.revision, revision);
        }
        let [v, hline] = app
            .drag
            .as_ref()
            .unwrap()
            .guides
            .handles()
            .map(Option::unwrap);
        check_guide(v, true, peer.x);
        check_guide(hline, false, peer.y);
        app.input(ID, WM_KEYDOWN, VK_ESCAPE as usize, 0);
        assert!(app.drag.is_none());
        assert_eq!(unsafe { IsWindow(v) | IsWindow(hline) }, 0);
        app.input(ID, WM_LBUTTONUP, 0, point_at(105, 18));
        app.frame();
        assert_eq!(bounds(h), origin);
        assert_eq!(app.state(), before.as_ref());
        assert_eq!(app.revision, revision);

        app.input(ID, WM_LBUTTONDOWN, 0, point_at(105, 18));
        sample(&mut app, WM_MOUSEMOVE, x - 3, y + 3);
        let handles = app
            .drag
            .as_ref()
            .unwrap()
            .guides
            .handles()
            .map(Option::unwrap);
        // Switch from beside the peer to below it with no intermediate tick.
        sample(&mut app, WM_LBUTTONUP, peer.x + 2, peer.bottom() + 1);
        assert!(app.drag.is_none());
        assert!(handles.into_iter().all(|w| unsafe { IsWindow(w) == 0 }));
        let dropped = Rect {
            y: peer.bottom(),
            ..peer
        };
        assert_eq!(bounds(h), dropped);
        assert_eq!(app.state().placement(&app.topo, ID).0, dropped);
        assert_eq!(bounds(app.panels[&3].h), peer);
        assert_eq!(app.revision, revision + 1);
        app.command(6);
        assert_eq!(app.state(), before.as_ref());
        assert_eq!(bounds(h), origin);
        assert_eq!(app.revision, revision + 2);
        app.shutdown()
    })
}
