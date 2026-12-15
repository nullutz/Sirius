use super::*;

#[test]
#[ignore = "real panel HWND on a private non-input desktop"]
fn private_panel_recovery() -> Result<(), String> {
    crate::isolated::IsolatedDesktop::create()?.run(|| {
        let icons = Icons::start(|| {});
        let button = |id: &str| {
            Kind::Widget(vec![Component::ActionButton {
                label: "打开项目".into(),
                action_id: id.into(),
            }])
        };
        let mut cfg = Panel {
            kind: button("project_one"),
            ..Default::default()
        };
        let mut state = Workspace::default();
        let mut p = Canvas::hidden_test_panel(&cfg)?;
        p.isolated_display(true);
        let rect = Rect {
            x: 45,
            y: 55,
            w: 330,
            h: 274,
        };
        for hardware in [true, false] {
            state.render.hardware_acceleration = hardware;
            // Reject before texture allocation. The very first failure must
            // not make a blank layered window intercept another application's input.
            p.update(&cfg, &state, Rect { w: 16_385, ..rect }, true, 96);
            assert!(p.reveal(&icons).is_err());
            assert!(p.failed && p.shown && !p.reachable() && p.renderer.failure().is_some());
            assert_eq!(unsafe { IsWindowVisible(p.h) }, 0);
            p.renderer.retry();
            p.update(&cfg, &state, rect, true, 96);
            p.reveal(&icons)?;
            assert!(!p.failed && p.reachable() && p.renderer.failure().is_none());
            assert_eq!(p.renderer.hardware(), hardware);
            let (target, [x, y, u, b]) = p.layout().widget_controls().next().unwrap();
            let (x, y) = ((x + u) / 2, (y + b) / 2);
            let hit = Hit::Widget(target);
            assert_eq!(p.hit(x, y), hit);
            assert!(p.current_target(x, y, hit));

            // Same slot, dimensions and label but a different action. No
            // input should reach it until a successful paint has published it.
            p.widget_focus = Some(target);
            cfg.kind = button(if hardware {
                "project_two"
            } else {
                "project_three"
            });
            p.update(&cfg, &state, rect, true, 96);
            assert_eq!(p.widget_focus, None);
            assert!(!p.current_target(x, y, p.hit(x, y)));
            p.position(Rect { w: 16_385, ..rect }, 96, false);
            assert!(p.paint(&icons).is_err());
            assert_eq!(p.hit(x, y), Hit::Body);
            assert!(!p.current_target(x, y, hit));
            assert_eq!(unsafe { IsWindowVisible(p.h) }, 0);
            p.position(rect, 96, false);
            p.paint(&icons)?;
            assert!(p.reachable() && p.current_target(x, y, hit));
        }

        // Missing synthetic rows exercise selection without launching a
        // helper or asking the Shell about any user files.
        let empty = Panel::default();
        p.update(&empty, &state, rect, true, 96);
        p.replace(
            (0..25)
                .map(|i| {
                    let mut row = super::tests::row(&format!("synthetic-{i}"), &i.to_string());
                    row.missing = true;
                    row
                })
                .collect(),
            "",
        );
        let offset = p.layout().row_height;
        let index = p.layout().columns;
        p.scroll_to(offset);
        p.select(index, false, false);
        let selected = p.selected.clone();
        assert_eq!(selected.len(), 1);
        for hardware in [false, true, false, true] {
            state.render.hardware_acceleration = hardware;
            p.update(&empty, &state, rect, true, 96);
            p.paint(&icons)?;
            assert_eq!(p.renderer.hardware(), hardware);
            assert_eq!((p.scroll, p.focus, p.rect), (offset, Some(index), rect));
            assert_eq!(p.selected, selected);
            assert!(p.current_target(20, 80, Hit::Item(index)));
        }
        // A hidden empty file panel has no WM_PAINT to evict stale resources.
        p.replace(Vec::new(), "");
        assert!(p.renderer.hardware());
        p.update(&empty, &state, rect, false, 96);
        assert!(!p.renderer.hardware() && !p.reachable());
        p.update(&empty, &state, rect, true, 96);
        p.reveal(&icons)?;
        assert!(p.renderer.hardware() && p.reachable());
        Ok(())
    })
}

#[test]
#[ignore = "native DWM attributes on a private non-input desktop"]
fn material_preserves_layered_bounds_and_submitted_hits() -> Result<(), String> {
    crate::isolated::IsolatedDesktop::create()?.run(|| {
        let mut state = Workspace::default();
        let mut cfg = Panel::default();
        let icons = Icons::start(|| {});
        let mut panel = Canvas::hidden_test_panel(&cfg)?;
        panel.isolated_display(true);
        panel.replace(
            (0..30)
                .map(|i| {
                    let mut row = super::tests::row(&format!("dummy-{i}"), &i.to_string());
                    row.missing = true;
                    row
                })
                .collect(),
            "",
        );
        let mut rect = Rect {
            x: 40,
            y: 55,
            w: 390,
            h: 274,
        };
        let mut accepted = 0;
        for (step, (hardware, low, enabled, collapsed)) in [
            (true, false, true, false),
            (true, false, true, true),
            (true, false, true, false),
            (true, true, true, false),
            (true, false, true, false),
            (false, false, true, false),
            (true, false, true, false),
            (true, false, false, false),
        ]
        .into_iter()
        .enumerate()
        {
            state.render.hardware_acceleration = hardware;
            state.render.low_power = low;
            state.render.frosted = enabled;
            state.render.dark = step % 2 == 0;
            cfg.collapsed = collapsed;
            rect.w += 13;
            let restore = !panel.shown;
            panel.update(&cfg, &state, rect, true, 96);
            if restore {
                panel.reveal(&icons)?;
            } else {
                panel.paint(&icons)?;
            }
            assert_eq!(panel.renderer.hardware(), hardware);
            let mut client = RECT::default();
            assert_ne!(unsafe { GetClientRect(panel.h, &mut client) }, 0);
            let height = if collapsed { header_height(96) } else { rect.h };
            assert_eq!((client.right, client.bottom), (rect.w, height));
            assert!(panel.current_target(rect.w - 10, 18, Hit::Menu));
            if !collapsed {
                assert!(panel.current_target(rect.w - 48, 18, Hit::Search));
                assert!(panel.current_target(rect.w - 3, rect.h - 3, Hit::Resize));
                assert!(panel.current_target(20, 80, Hit::Item(0)));
            }
            let kind = backdrop::read_kind(panel.h);
            if panel.frosted_applied() {
                assert!(hardware && enabled && !low);
                assert_eq!(
                    kind,
                    Some(windows_sys::Win32::Graphics::Dwm::DWMSBT_TRANSIENTWINDOW)
                );
                accepted += 1;
            } else if accepted != 0 {
                assert_eq!(kind, Some(windows_sys::Win32::Graphics::Dwm::DWMSBT_NONE));
            }
            if step == 1 || step == 4 {
                panel.update(&cfg, &state, rect, false, 96);
                assert!(!panel.frosted_applied());
                if accepted != 0 {
                    assert_eq!(
                        backdrop::read_kind(panel.h),
                        Some(windows_sys::Win32::Graphics::Dwm::DWMSBT_NONE)
                    );
                }
            }
        }
        eprintln!("SIRIUS_BACKDROP accepted={accepted}/5 transitions=8 hides=2");
        Ok(())
    })
}
