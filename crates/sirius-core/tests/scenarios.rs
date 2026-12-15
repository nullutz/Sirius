use sirius_core::{Layouts, MIN_PANEL_DIP, Monitor, Rect, Topology, TopologyGuard};
use std::time::{Duration, Instant};

fn rect(x: i32, y: i32, w: i32, h: i32) -> Rect {
    Rect { x, y, w, h }
}
fn monitor(id: &str, x: i32) -> Monitor {
    Monitor {
        id: id.into(),
        name: format!("Screen {id}"),
        path: format!("path-{id}"),
        serial: format!("sn-{id}"),
        model: "0001".into(),
        primary: x == 0,
        hz: if x == 0 { 60.0 } else { 144.0 },
        dpi: 96,
        bounds: rect(x, 0, 1920, 1080),
        work: rect(x, 0, 1920, 1040),
        ..Default::default()
    }
}

fn displays(n: usize) -> Topology {
    let mut monitors = vec![monitor("a", 0), monitor("b", -1920), monitor("c", 1920)];
    monitors.truncate(n);
    Topology { monitors }
}

#[test]
fn single_dual_restart_restore_park_recall_without_drift() {
    let (a, b, c) = (displays(2), displays(1), displays(3));
    let mut layouts = Layouts::default();
    let r1 = rect(45, 24, 320, 400);
    let r2 = rect(-1665, 747, 211, 255);
    let b1 = rect(200, 200, 300, 300);
    assert!(layouts.commit(&a, 1, r1, true));
    assert!(layouts.commit(&a, 2, r2, true));
    assert!(layouts.resolve(&b, 2).unwrap().parked);
    assert!(layouts.commit(&b, 1, b1, true));
    let encoded = serde_json::to_vec(&layouts).unwrap();
    let reopened: Layouts = serde_json::from_slice(&encoded).unwrap();
    assert!(reopened.validate());
    for _ in 0..1000 {
        assert_eq!(reopened.resolve(&a, 1).unwrap().rect, r1);
        assert_eq!(reopened.resolve(&a, 2).unwrap().rect, r2);
        assert_eq!(reopened.resolve(&b, 1).unwrap().rect, b1);
        let parked = reopened.resolve(&b, 2).unwrap();
        assert!(parked.parked);
        assert_eq!(parked.rect.clamped(b.primary().work), parked.rect);
        assert_eq!(reopened.resolve(&c, 2).unwrap().rect, r2);
        assert_eq!(reopened.resolve(&c, 1).unwrap().rect, r1);
    }
    assert_eq!(serde_json::to_vec(&reopened).unwrap(), encoded);
    assert_eq!(reopened.version_count(&c), 0);
    assert!(layouts.commit(&b, 2, b1, false));
    assert!(!layouts.resolve(&b, 2).unwrap().parked);
    assert!(!layouts.resolve(&b, 2).unwrap().visible);
    assert!(layouts.resolve(&a, 2).unwrap().visible);
    assert_eq!(layouts.resolve(&a, 2).unwrap().rect, r2);
}

#[test]
fn mirrored_arrangement_preserves_each_physical_target_after_unplug() {
    let extended = displays(2);
    let homes = [rect(20, 20, 320, 300), rect(-1670, 90, 500, 360)];
    let tiles = [rect(10, 10, 945, 1020), rect(965, 10, 945, 1020)];
    let mut initial = Layouts::default();
    assert!(initial.commit(&extended, 1, homes[0], true));
    assert!(initial.commit(&extended, 2, homes[1], true));
    for reversed in [false, true] {
        let mut mirror = Topology {
            monitors: vec![monitor("a", 0), monitor("b", 0)],
        };
        if reversed {
            mirror.monitors.reverse();
        }
        let mut live = initial.clone();
        let batch = [(1, tiles[0], true), (2, tiles[1], true)];
        assert!(live.arrange(&mirror, &batch));
        live.finish_edit(&mirror, &initial, 1..=2);
        let mut saved: Layouts =
            serde_json::from_slice(&serde_json::to_vec(&live).unwrap()).unwrap();
        assert!(saved.validate());
        for (i, screen) in ["a", "b"].into_iter().enumerate() {
            let solo = Topology {
                monitors: vec![monitor(screen, 0)],
            };
            let id = i as u64 + 1;
            let projected = saved.resolve(&solo, id).unwrap();
            assert!(
                !projected.parked,
                "online {screen} lost its tile {projected:?}"
            );
            assert!(projected.visible);
            assert_eq!(projected.monitor_id, screen);
            assert_eq!(projected.rect, tiles[i]);
            assert!(saved.resolve(&solo, 3 - id).unwrap().parked);
            assert_eq!(saved.resolve(&extended, id).unwrap().rect, homes[i]);
        }
        mirror.monitors.reverse();
        assert!(!saved.arrange(&mirror, &batch));
    }
}

#[test]
fn primary_swap_with_taskbar_and_dpi_changes_scales_both_axes_together() {
    let mut dual = displays(2);
    dual.monitors[0].bounds = rect(0, 0, 2560, 1440);
    dual.monitors[0].work = rect(0, 0, 2560, 1392);
    dual.monitors[1].bounds = rect(-1920, 209, 1920, 1080);
    dual.monitors[1].work = dual.monitors[1].bounds;
    let mut layouts = Layouts::default();
    let left = rect(-364, 999, 352, 274);
    let right = rect(72, 64, 440, 300);
    assert!(layouts.commit(&dual, 1, left, true));
    assert!(layouts.commit(&dual, 2, right, true));
    let mut swapped = dual.clone();
    swapped.monitors[0].primary = false;
    swapped.monitors[0].bounds = rect(1920, -209, 2560, 1440);
    swapped.monitors[0].work = swapped.monitors[0].bounds;
    swapped.monitors[1].primary = true;
    swapped.monitors[1].bounds = rect(0, 0, 1920, 1080);
    swapped.monitors[1].work = rect(0, 0, 1920, 1008);
    swapped.monitors[1].dpi = 144;
    swapped.monitors.reverse();
    assert!(swapped.valid());
    assert_eq!(swapped.key(), dual.key());
    let saved = layouts.clone();
    // Same output mode. Moving the taskbar must not shrink the height
    // while the very same DPI change enlarges the width.
    let expected = rect(1374, 573, 528, 411);
    assert_eq!(layouts.resolve(&swapped, 1).unwrap().rect, expected);
    let second = layouts.resolve(&swapped, 2).unwrap().rect;
    assert_eq!((second.w, second.h), (right.w, right.h));
    assert!(!layouts.commit(&swapped, 1, expected, true));
    assert_eq!(layouts, saved);
    assert_eq!(layouts.resolve(&dual, 1).unwrap().rect, left);
    assert_eq!(layouts.resolve(&dual, 2).unwrap().rect, right);
}

#[test]
fn a_taskbar_on_the_new_primary_does_not_cover_the_next_row_of_tiles() {
    let mut left = displays(2);
    left.monitors[1].work = left.monitors[1].bounds;
    let mut swapped = left.clone();
    for m in &mut swapped.monitors {
        m.primary = !m.primary;
        m.bounds.x += 1920;
        m.work = m.bounds;
        if m.primary {
            m.work.h -= 48;
        }
    }
    assert!(swapped.valid());
    assert_eq!(swapped.key(), left.key());

    // Four standard 10 DIP gap tiles in a 1920×1080 work area. Only
    // the taskbar and virtual origin change, both screens stay at 96 DPI.
    let mut layouts = Layouts::default();
    let tiles = [
        (1, rect(-1910, 10, 945, 525), true),
        (2, rect(-955, 10, 945, 525), true),
        (3, rect(-1910, 545, 945, 525), true),
        (4, rect(-955, 545, 945, 525), true),
    ];
    assert!(layouts.arrange(&left, &tiles));
    let original = layouts.clone();
    let projected = |l: &Layouts, id| {
        l.resolve_with_minimum(&swapped, id, MIN_PANEL_DIP)
            .unwrap()
            .rect
    };
    for id in [1, 2] {
        let upper = projected(&layouts, id);
        let lower = projected(&layouts, id + 2);
        assert!(
            upper.bottom() < lower.y,
            "overlapping tiles {upper:?} {lower:?}"
        );
        assert_eq!((upper.h, lower.h), (502, 502));
        assert_eq!((upper.y, lower.bottom()), (10, 1022));
    }
    let mut side = swapped.clone();
    side.monitors[1].work = rect(48, 0, 1872, 1080);
    for id in [1, 3] {
        let first = layouts.resolve(&side, id).unwrap().rect;
        let next = layouts.resolve(&side, id + 1).unwrap().rect;
        assert!(first.right() < next.x);
        assert_eq!((first.x, next.right()), (58, 1910));
        assert_eq!((first.w, next.w), (921, 921));
    }
    assert_eq!(layouts, original);

    // Drag the top left tile ten pixels higher, preserving the temporary
    // height. Restoring the full work area must recover its original height.
    let moved = Rect {
        y: 0,
        ..projected(&layouts, 1)
    };
    assert!(layouts.commit(&swapped, 1, moved, true));
    let reloaded: Layouts = serde_json::from_slice(&serde_json::to_vec(&layouts).unwrap()).unwrap();
    assert!(reloaded.validate());
    assert_eq!(projected(&reloaded, 1), moved);
    assert_eq!(
        reloaded.resolve(&left, 1).unwrap().rect,
        rect(-1910, 0, 945, 525)
    );
    for (id, r, _) in &tiles[1..] {
        assert_eq!(reloaded.resolve(&left, *id).unwrap().rect, *r);
    }
}

#[test]
fn moving_in_portrait_preserves_dimensions_after_restart_and_disconnect() {
    let mut landscape = displays(2);
    landscape.monitors[1].bounds = rect(-3840, 0, 3840, 2160);
    landscape.monitors[1].work = rect(-3840, 0, 3840, 2112);
    let mut portrait = landscape.clone();
    portrait.monitors[1].bounds = rect(-1080, 0, 1080, 1920);
    portrait.monitors[1].work = rect(-1080, 0, 1080, 1848);
    portrait.monitors[1].dpi = 144;
    let original = rect(-3800, 80, 430, 360);
    let mut layouts = Layouts::default();
    assert!(layouts.commit(&landscape, 1, original, true));
    let adapted = layouts
        .resolve_with_minimum(&portrait, 1, MIN_PANEL_DIP)
        .unwrap()
        .rect;
    assert_eq!(adapted.w, 309);
    let moved = Rect {
        x: -1080,
        y: 0,
        ..adapted
    };
    assert!(layouts.commit(&portrait, 1, moved, true));
    let single = displays(1);
    assert!(layouts.commit(&single, 2, rect(50, 100, 320, 246), true));
    let mut layouts: Layouts =
        serde_json::from_slice(&serde_json::to_vec(&layouts).unwrap()).unwrap();
    assert!(layouts.validate());
    let restored = rect(-3840, 0, 430, 360);
    assert_eq!(layouts.resolve(&landscape, 1).unwrap().rect, restored);
    assert_eq!(layouts.resolve(&portrait, 1).unwrap().rect, moved);
    let mut swap = portrait.clone();
    for m in &mut swap.monitors {
        m.primary = !m.primary;
        m.bounds.x += 1080;
        m.work.x += 1080;
    }
    // Changing only the virtual origin translates the user's exact pixels.
    assert_eq!(
        layouts.resolve(&swap, 1).unwrap().rect,
        Rect { x: 0, ..moved }
    );
    assert!(layouts.resolve(&single, 1).unwrap().parked);
    let resized = Rect { w: 350, ..moved };
    assert!(layouts.commit(&portrait, 1, resized, true));
    assert_eq!(layouts.resolve(&landscape, 1).unwrap().rect.w, 1244);
    assert!(layouts.restore_previous(&landscape, 1));
    assert_eq!(layouts.resolve(&landscape, 1).unwrap().rect, restored);
    assert!(layouts.restore_previous(&landscape, 3));
    assert_eq!(layouts.resolve(&landscape, 1).unwrap().rect, original);
}

#[test]
fn folded_moves_do_not_accumulate_rounding_or_accept_corrupt_size_sources() {
    let mut high = displays(2);
    high.monitors[1].dpi = 144;
    let mut low = displays(2);
    low.monitors[1].work.h = 1080;
    let mut medium = displays(2);
    medium.monitors[1].dpi = 120;
    medium.monitors[1].work.h = 1030;
    let mut layouts = Layouts::default();
    assert!(layouts.commit(&high, 1, rect(-1902, 18, 499, 389), true));
    for _ in 0..1000 {
        for (t, x, w, h, title) in [(&low, -1920, 333, 259, 42), (&medium, -1900, 416, 324, 53)] {
            let projected = layouts.resolve_with_minimum(t, 1, MIN_PANEL_DIP).unwrap();
            assert_eq!((projected.rect.w, projected.rect.h), (w, h));
            let y = t.monitors[1].work.bottom() - title;
            assert!(layouts.commit_folded(t, 1, rect(x, y, w, h), true, title));
            assert_eq!(layouts.folded_top(t, 1, title), Some(y));
            let at_home = layouts.resolve(&high, 1).unwrap().rect;
            assert_eq!((at_home.w, at_home.h), (499, 389));
            assert_eq!(at_home.bottom(), high.monitors[1].work.bottom());
        }
    }
    assert_eq!(layouts.version_count(&high), 6);
    assert!(layouts.validate());
    let encoded = serde_json::to_value(&layouts).unwrap();
    let roundtrip: Layouts = serde_json::from_value(encoded.clone()).unwrap();
    assert_eq!(roundtrip, layouts);
    for (field, invalid) in [
        ("screen", serde_json::json!([960, 1080])),
        ("pixels", serde_json::json!([800, 390])),
        ("work", serde_json::json!([0, 1040])),
        ("dpi", serde_json::json!(0)),
    ] {
        let mut bad = encoded.clone();
        bad["profiles"]["a,b"]["current"]["1"]["size_source"][field] = invalid;
        assert!(!serde_json::from_value::<Layouts>(bad).unwrap().validate());
    }
}

#[test]
fn old_layout_can_gain_a_mode_on_a_real_move_without_rewriting_history() {
    let original = displays(1);
    let mut layouts = Layouts::default();
    let r = rect(12, 12, 352, 274);
    assert!(layouts.commit(&original, 1, r, true));
    let mut legacy = serde_json::to_value(&layouts).unwrap();
    legacy["profiles"]["a"]["current"]["1"]
        .as_object_mut()
        .unwrap()
        .remove("screen");
    let mut old: Layouts = serde_json::from_value(legacy.clone()).unwrap();
    assert!(old.validate());
    assert!(!old.commit(&original, 1, r, true));
    assert_eq!(serde_json::to_value(&old).unwrap(), legacy);
    assert!(old.commit(&original, 1, Rect { x: 8, ..r }, true));
    let mut changed = original.clone();
    changed.monitors[0].dpi = 144;
    changed.monitors[0].work.h = 1020;
    assert_eq!(
        old.resolve(&changed, 1).unwrap().rect,
        rect(12, 18, 528, 411)
    );
    assert!(old.restore_previous(&original, 1));
    assert_eq!(old.resolve(&original, 1).unwrap().rect, r);
    assert!(old.validate());
}

#[test]
fn snapping_back_in_portrait_keeps_the_exact_landscape_pixels() {
    let mut landscape = displays(2);
    landscape.monitors[1].bounds = rect(-3840, 0, 3840, 2160);
    landscape.monitors[1].work = rect(-3840, 0, 3840, 2120);
    let mut portrait = landscape.clone();
    portrait.monitors[1].bounds = rect(-1080, 0, 1080, 1920);
    portrait.monitors[1].work = rect(-1080, 0, 1080, 1860);
    portrait.monitors[1].dpi = 144;
    let original = rect(-3840, 0, 430, 360);
    let mut layouts = Layouts::default();
    assert!(layouts.commit(&landscape, 1, original, true));
    let before = layouts.clone();
    let projected = layouts
        .resolve_with_minimum(&portrait, 1, MIN_PANEL_DIP)
        .unwrap()
        .rect;
    assert_eq!(projected.w, 309);
    let dragged = Rect {
        x: projected.x + 9,
        ..projected
    };
    let snapped = dragged.snapped(portrait.monitors[1].work, &[], 15);
    assert_eq!(snapped, projected);
    let changed = layouts.commit(&portrait, 1, snapped, true);
    layouts.finish_edit(&portrait, &before, 1..=1);
    assert_eq!(layouts.resolve(&landscape, 1).unwrap().rect, original);
    assert!(!changed);
    assert_eq!(layouts, before);

    // Tiling to the displayed rectangle while hiding this panel still
    // changes visibility, but does not replace the source pixels.
    assert!(layouts.arrange(&portrait, &[(1, snapped, false)]));
    assert!(!layouts.resolve(&landscape, 1).unwrap().visible);
    assert_eq!(layouts.resolve(&landscape, 1).unwrap().rect, original);
    assert!(layouts.restore_previous(&portrait, 1));
    let moved = Rect { x: 75, ..snapped };
    assert!(layouts.arrange(&portrait, &[(1, moved, true)]));
    assert_eq!(layouts.resolve(&portrait, 1).unwrap().monitor_id, "a");
    assert_eq!(layouts.resolve(&portrait, 1).unwrap().rect, moved);
    assert!(layouts.restore_previous(&landscape, 1));
    assert_eq!(layouts.resolve(&landscape, 1).unwrap().rect, original);
}

#[test]
fn folded_dpi_round_trip_preserves_source_without_blocking_an_explicit_recall() {
    let mut original = displays(2);
    original.monitors[1].dpi = 144;
    let low = displays(2);
    let mut live = Layouts::default();
    let folded = rect(-1920, 977, 500, 403);
    assert!(live.commit_folded(&original, 1, folded, true, 63));
    let source = live.clone();
    for _ in 0..1000 {
        let mut shown = live
            .resolve_with_minimum(&low, 1, MIN_PANEL_DIP)
            .unwrap()
            .rect;
        shown.y = live.folded_top(&low, 1, 42).unwrap();
        assert_eq!(shown, rect(-1920, 998, 333, 269));
        assert!(!live.commit_folded(&low, 1, shown, true, 42));
        assert_eq!(live.folded_top(&original, 1, 63), Some(977));
        assert_eq!(
            live.resolve(&original, 1).unwrap().rect,
            rect(-1920, 637, 500, 403)
        );
    }
    assert_eq!(live, source);
    let single = displays(1);
    let parked = live
        .resolve_with_minimum(&single, 1, MIN_PANEL_DIP)
        .unwrap();
    assert!(parked.parked);
    let recalled = Rect {
        y: live.folded_top(&single, 1, 42).unwrap(),
        ..parked.rect
    };
    // Same projected pixels, but an explicit drop onto a different owner.
    assert!(live.commit_folded(&single, 1, recalled, true, 42));
    live.finish_edit(&single, &source, 1..=1);
    let mut saved: Layouts = serde_json::from_slice(&serde_json::to_vec(&live).unwrap()).unwrap();
    assert!(saved.validate());
    let online = saved.resolve(&single, 1).unwrap();
    assert!(!online.parked);
    assert_eq!(online.monitor_id, "a");
    assert_eq!(saved.folded_top(&single, 1, 42), Some(recalled.y));
    assert_eq!(saved.resolve(&original, 1), source.resolve(&original, 1));
    assert!(saved.restore_previous(&single, 1));
    assert_eq!(saved.resolve(&single, 1).unwrap(), parked);
}

#[test]
fn named_restore_keeps_live_parked_rows_out_of_single_display_edits() {
    let (dual, single) = (displays(2), displays(1));
    let mut live = Layouts::default();
    let primary = rect(120, 50, 360, 300);
    let left = rect(-1480, 80, 380, 290);
    let moved = rect(750, 120, 360, 300);
    // The old snapshot has an online placement for 1 and an automatic
    // grid slot for 2. Panel 3 stays online. Panel 4 will be locked.
    assert!(live.commit(&dual, 1, primary, true));
    assert!(live.commit(&dual, 3, primary, true));
    let snapshot = live.snapshot(1..=4);
    assert!(live.commit(&dual, 1, left, false));
    assert!(live.commit_folded(&dual, 2, Rect { y: 980, ..left }, true, 42));
    assert!(live.commit(&dual, 4, moved, true));
    let original = live.clone();
    assert!(live.commit(&single, 3, moved, true));
    live.finish_edit(&single, &original, 1..=4);
    let saved: Layouts = serde_json::from_slice(&serde_json::to_vec(&live).unwrap()).unwrap();
    for id in [1, 2] {
        assert!(saved.resolve(&single, id).unwrap().parked);
    }

    let mut restored = saved.clone();
    let count = restored.restore_snapshot(&single, &snapshot, 1..=3);
    restored.finish_edit(&single, &saved, 1..=4);
    let restored: Layouts =
        serde_json::from_slice(&serde_json::to_vec(&restored).unwrap()).unwrap();
    assert!(restored.validate());
    for id in [1, 2, 4] {
        assert_eq!(restored.resolve(&single, id), saved.resolve(&single, id));
    }
    assert_eq!(restored.folded_top(&single, 2, 42), Some(980));
    assert_eq!(count, 1);
    assert_eq!(restored.resolve(&single, 3).unwrap().rect, primary);
    assert_eq!(
        restored.version_count(&single),
        saved.version_count(&single) + 1
    );
    assert_eq!(restored.version_count(&dual), original.version_count(&dual));
    for id in 1..=4 {
        assert_eq!(restored.resolve(&dual, id), original.resolve(&dual, id));
    }
    assert_eq!(restored.folded_top(&dual, 2, 42), Some(980));
    let mut all_parked = original.clone();
    assert_eq!(all_parked.restore_snapshot(&single, &snapshot, 1..=2), 0);
    assert_eq!(all_parked, original);
}

#[test]
fn profile_defaults_do_not_import_later_decisions() {
    let a = displays(2);
    let b = displays(1);
    let mut layouts = Layouts::default();
    layouts.commit(&a, 1, rect(28, 20, 300, 400), true);
    layouts.commit(&b, 2, rect(40, 20, 300, 400), false);
    assert!(layouts.resolve(&a, 2).is_none());
    layouts.commit(&a, 1, rect(300, 80, 300, 400), true);
    assert!(layouts.resolve(&a, 2).is_none());
    assert!(!layouts.resolve(&b, 2).unwrap().visible);
}

#[test]
fn implicit_history_survives_copy_and_rejects_conflicting_rows() {
    let t = displays(2);
    let initial = Layouts::default();
    let mut layouts = initial.clone();
    let first = rect(30, 50, 400, 240);
    let second = rect(-540, 80, 330, 260);
    assert!(layouts.commit(&t, 1, first, true));
    layouts.finish_edit(&t, &initial, [1, 2].into_iter());
    let before = layouts.clone();
    assert!(layouts.commit(&t, 2, second, false));
    layouts.finish_edit(&t, &before, [1, 2].into_iter());
    assert_eq!(layouts.version_count(&t), 3);
    assert!(layouts.validate());

    let mut encoded = serde_json::to_value(&layouts).unwrap();
    encoded["profiles"][t.key()]["previous_defaults"][0] = serde_json::json!([1, 2]);
    let conflict: Layouts = serde_json::from_value(encoded.clone()).unwrap();
    assert!(!conflict.validate());
    // Legacy snapshots lack the distinction between defaults and newer panels.
    encoded["profiles"][t.key()]
        .as_object_mut()
        .unwrap()
        .remove("previous_defaults");
    let mut legacy: Layouts = serde_json::from_value(encoded).unwrap();
    assert!(legacy.validate());
    assert!(!legacy.restore_panels(&t, 1, [1, 2].into_iter()));
    assert_eq!(legacy.resolve(&t, 2).unwrap().rect, second);

    layouts.remap(&[(1, 101), (2, 102)].into());
    assert!(layouts.validate());
    assert!(layouts.restore_panels(&t, 2, [101].into_iter()));
    assert!(layouts.resolve(&t, 101).is_none());
    assert_eq!(layouts.resolve(&t, 102).unwrap().rect, second);
    assert!(!layouts.resolve(&t, 102).unwrap().visible);
    assert!(layouts.restore_panels(&t, 1, [101, 102].into_iter()));
    assert_eq!(layouts.resolve(&t, 101).unwrap().rect, first);
    assert!(layouts.validate());
}

#[test]
fn implicit_grid_survives_holes_copy_and_restart_without_affecting_templates() {
    let mut layouts = Layouts::default();
    let legacy = serde_json::to_value(&layouts).unwrap();
    assert!(legacy.get("default_slots").is_none());
    layouts.remove_with_grid(2, [1, 2, 3, 4].into_iter());
    layouts.remove_with_grid(1, [1, 3, 4].into_iter());
    assert_eq!(layouts.default_slot(3, 0), 2);
    assert_eq!(layouts.default_slot(4, 1), 3);
    layouts.append_to_grid(9, [3, 4].into_iter());
    layouts.append_to_grid(10, [3, 4, 9].into_iter());
    assert_eq!(layouts.default_slot(9, 2), 0);
    assert_eq!(layouts.default_slot(10, 3), 1);
    layouts.remap(&[(3, 13), (4, 14), (9, 19), (10, 20)].into());
    let encoded = serde_json::to_value(&layouts).unwrap();
    let copy: Layouts = serde_json::from_value(encoded.clone()).unwrap();
    assert!(copy.validate());
    assert_eq!(copy.default_slot(13, 0), 2);
    assert_eq!(copy.default_slot(19, 2), 0);
    assert_eq!(copy.default_slot(3, 0), 0);
    assert_eq!(copy.empty_profiles().default_slot(13, 0), 0);
    for invalid in [0, 128] {
        let mut doc = encoded.clone();
        doc["default_slots"]["13"] = invalid.into();
        assert!(!serde_json::from_value::<Layouts>(doc).unwrap().validate());
    }
}

#[test]
fn deleting_panels_does_not_evict_history_on_disconnected_displays() {
    let mut layouts = Layouts::default();
    let screens = [displays(1), displays(2)];
    for t in &screens {
        for id in 1..=5 {
            assert!(layouts.commit(
                t,
                id,
                rect(42 + t.monitors.len() as i32, 60, 310, 220),
                true
            ));
        }
        for i in 0..=5 {
            assert!(layouts.commit(t, 99, rect(i * 50, 35, 320, 245), true));
        }
    }
    for id in 1..=5 {
        layouts.remove(id);
    }
    let mut layouts: Layouts =
        serde_json::from_slice(&serde_json::to_vec(&layouts).unwrap()).unwrap();
    for t in &screens {
        assert_eq!(layouts.version_count(t), 6);
        assert!(layouts.restore_panels(t, 5, [99].into_iter()));
        assert_eq!(layouts.resolve(t, 99).unwrap().rect, rect(0, 35, 320, 245));
        assert!((1..=5).all(|id| layouts.resolve(t, id).is_none()));
    }
    assert!(layouts.validate());
}

#[test]
fn inherited_round_trip_discards_temporary_profile_but_keeps_manual_bindings() {
    let old = displays(1);
    let new = displays(2);
    let mut original = Layouts::default();
    assert!(original.commit(&old, 1, rect(42, 60, 310, 220), true));
    let mut layouts = original.clone();
    assert!(layouts.set_visible(&new, 1, false));
    layouts.finish_edit(&new, &original, [1].into_iter());
    assert_eq!(layouts.version_count(&new), 2);
    assert!(layouts.bind("manual-path", "a"));
    assert!(layouts.set_visible(&new, 1, true));
    layouts.finish_edit(&new, &original, [1].into_iter());
    assert_eq!(layouts.version_count(&new), 0);
    assert!(original.bind("manual-path", "a"));
    assert_eq!(layouts, original);
    assert!(layouts.commit(&old, 1, rect(200, 80, 310, 220), true));
    assert_eq!(layouts.resolve(&new, 1).unwrap().rect.x, 200);
}

#[test]
fn temporary_recall_or_visibility_cannot_reassign_a_panel() {
    let a = displays(2);
    let b = displays(1);
    let mut layouts = Layouts::default();
    let original = rect(-1100, 120, 708, 500);
    layouts.commit(&a, 99, original, true);
    assert!(layouts.set_visible(&b, 99, false));
    assert!(layouts.resolve(&b, 99).unwrap().parked);
    assert_eq!(layouts.resolve(&a, 99).unwrap().rect, original);
    assert!(layouts.resolve(&a, 99).unwrap().visible);
    let mut fallback = displays(1);
    fallback.monitors[0].id = "protected-0".into();
    let temporary = layouts.resolve(&fallback, 99).unwrap();
    assert!(!temporary.parked);
    assert!(!layouts.commit(&fallback, 99, temporary.rect, true));
    assert!(!layouts.set_visible(&fallback, 99, true));
    assert_eq!(layouts.version_count(&fallback), 0);
}

#[test]
fn rotation_taskbar_and_dpi_preserve_edge_anchors() {
    let t = displays(2);
    let mut layouts = Layouts::default();
    let p = rect(-220, 710, 210, 320);
    layouts.commit(&t, 5, p, true);
    let mut rotated = t.clone();
    let m = &mut rotated.monitors[1];
    m.work = rect(-1000, -256, 1000, 1860);
    m.bounds = rect(-1080, -256, 1080, 1920);
    m.dpi = 192;
    m.hz = 240.0;
    assert!(rotated.valid());
    assert_eq!(rotated.key(), t.key());
    let r = layouts.resolve(&rotated, 5).unwrap().rect;
    assert_eq!(r.right(), -20);
    assert_eq!(r.bottom(), 1584);
    assert_eq!(r.clamped(rotated.monitors[1].work), r);
    assert_eq!(layouts.resolve(&t, 5).unwrap().rect, p);
    rotated.monitors[0].primary = false;
    rotated.monitors[1].primary = true;
    rotated.monitors.reverse();
    assert_eq!(rotated.key(), t.key());
    rotated.monitors[1].bounds = rotated.monitors[0].bounds;
    assert_ne!(rotated.key(), t.key());
}

#[test]
fn histories_cap_per_profile_restore_only_geometry() {
    let mut l = Layouts::default();
    let t = displays(2);
    let single = displays(1);
    for x in 0..12 {
        assert!(l.commit(&t, 1, rect(x, 50, 100, 300), true));
    }
    assert!(l.commit(&single, 1, rect(77, 33, 100, 300), true));
    assert!(l.validate());
    assert_eq!(l.version_count(&t), 6);
    assert_eq!(l.version_count(&single), 1);
    assert!(!l.restore_previous(&t, 6));
    assert!(l.restore_previous(&t, 5));
    assert_eq!(l.resolve(&t, 1).unwrap().rect.x, 6);
    assert_eq!(l.resolve(&single, 1).unwrap().rect.x, 77);
    l.remove(1);
    assert!(l.resolve(&t, 1).is_none());
    assert!(l.resolve(&single, 1).is_none());
    assert!(!l.restore_previous(&t, 1));
}

#[test]
fn serial_match_survives_port_swap_and_manual_wins() {
    let mut l = Layouts::default();
    let mut raw = displays(2).monitors;
    let t = l.identify(raw.clone()).unwrap();
    l.commit(&t, 1, rect(5, 5, 50, 50), true);
    let a = t.primary().id.clone();
    let b = t.monitors.iter().find(|m| !m.primary).unwrap().id.clone();
    let [first, second] = raw.as_mut_slice() else {
        unreachable!()
    };
    std::mem::swap(&mut first.path, &mut second.path);
    assert_eq!(l.identify(raw.clone()).unwrap().primary().id, a);
    assert!(l.bind(&raw[0].path, &b));
    assert!(l.bind(&raw[1].path, &a));
    assert_eq!(l.identify(raw.clone()).unwrap().primary().id, b);
    assert!(l.bind(&raw[0].path, ""));
    assert!(l.bind(&raw[1].path, ""));
    assert_eq!(l.identify(raw).unwrap().primary().id, a);
    assert!(l.validate());
}

#[test]
fn duplicates_can_reuse_known_ports_but_unknown_pair_requires_binding() {
    let mut l = Layouts::default();
    let mut raw = displays(2).monitors;
    for m in &mut raw {
        m.serial = "DUPLICATE".into();
    }
    let t = l.identify(raw.clone()).unwrap();
    assert!(l.commit(&t, 1, rect(45, 50, 200, 200), true));
    assert_eq!(l.identify(raw.clone()).unwrap(), t);
    for m in &mut raw {
        m.path.push('2');
    }
    assert!(l.identify(raw.clone()).is_err());
    for m in &raw {
        let old = t.monitors.iter().find(|old| old.name == m.name).unwrap();
        assert!(l.bind(&m.path, &old.id));
    }
    assert_eq!(l.identify(raw).unwrap().key(), t.key());
}

#[test]
fn invalid_samples_never_commit() {
    let mut l = Layouts::default();
    let mut t = displays(2);
    t.monitors[0].id = "b".into();
    assert!(!l.commit(&t, 1, rect(0, 0, 300, 350), true));
    assert!(!l.commit(&displays(1), 1, rect(0, 0, i32::MAX, 40), true));
    assert!(!l.commit(&displays(0), 1, rect(0, 0, 1, 1), true));
    assert!(!l.commit(&displays(1), 0, rect(0, 0, 1, 1), true));
    assert_eq!(l, Layouts::default());
}

#[test]
fn reject_inconsistent_imports_and_exclude_deleted_panel_ids() {
    let mut l = Layouts::default();
    let t = displays(2);
    assert!(l.commit(&t, 1, rect(10, 30, 250, 300), true));
    assert!(l.commit(&t, 2, rect(200, 200, 400, 200), false));
    l.remove(1);
    assert!(l.validate());
    assert_eq!(l.panel_ids().collect::<Vec<_>>(), vec![2]);
    let doc = serde_json::to_value(l).unwrap();
    let valid = |value| serde_json::from_value::<Layouts>(value).is_ok_and(|l| l.validate());
    let mut modified = doc.clone();
    modified["profiles"]["a,b"]["current"]["2"]["normalized"][0] = 0.into();
    assert!(!valid(modified));
    let mut modified = doc.clone();
    modified["profiles"]["a,b"]["previous"][0]["1"]["dpi"] = 0.into();
    assert!(!valid(modified));
    let mut modified = doc.clone();
    modified["profiles"]["b,a"] = doc["profiles"]["a,b"].clone();
    assert!(!valid(modified));
    assert!(valid(doc));
}

#[test]
fn drag_tie_and_snap_across_negative_coordinates() {
    let t = displays(2);
    assert_eq!(t.target(rect(-50, 0, 100, 200), Some("b")).id, "b");
    assert_eq!(t.target(rect(-49, 0, 100, 200), Some("b")).id, "a");
    assert_eq!(t.target(rect(-51, 0, 100, 200), Some("a")).id, "b");
    assert_eq!(
        rect(-1915, 10, 210, 150).snapped(t.monitors[1].work, &[rect(-1707, 12, 130, 144)], 6),
        rect(-1917, 12, 210, 150)
    );
    assert_eq!(
        rect(1000, 1000, 2000, 2000).clamped(t.primary().work),
        t.primary().work
    );
}

#[test]
fn debounce_stale_sample_protection_and_auto_recovery() {
    let start = Instant::now();
    let time = |ms| start + Duration::from_millis(ms);
    let mut g = TopologyGuard::default();
    assert!(!g.frozen());
    g.changed(time(0));
    assert!(g.frozen());
    assert_eq!(g.wait_ms(time(0)), Some(800));
    assert!(g.poll(time(799)).is_none());
    let stale = g.poll(time(800)).unwrap();
    g.changed(time(810));
    let id = g.poll(time(1610)).unwrap();
    assert!(g.submit(stale, Ok(displays(2)), time(1611)).is_none());
    assert!(g.submit(id, Ok(displays(1)), time(1612)).is_none());
    assert_eq!(g.wait_ms(time(1612)), Some(200));
    let id = g.poll(time(1812)).unwrap();
    assert!(g.submit(id, Ok(displays(2)), time(1812)).is_none());
    let id = g.poll(time(2012)).unwrap();
    assert!(g.submit(id, Err("offline".into()), time(2012)).is_none());
    assert_eq!(g.error(), Some("offline"));
    assert!(g.frozen());
    let id = g.poll(time(5012)).unwrap();
    assert!(g.submit(id, Ok(displays(2)), time(5012)).is_none());
    let id = g.poll(time(5212)).unwrap();
    let mut t = displays(2);
    t.monitors[0].hz = 165.0;
    assert_eq!(g.submit(id, Ok(t.clone()), time(5212)), Some(t));
    assert!(!g.frozen());
    assert_eq!(g.wait_ms(time(5212)), None);
    assert_eq!(g.error(), None);
}
