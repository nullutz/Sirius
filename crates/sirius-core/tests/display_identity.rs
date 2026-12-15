use sirius_core::{Layouts, Monitor, Rect, Topology, TopologyGuard};
use std::time::{Duration, Instant};

fn display(index: u32) -> Monitor {
    let bounds = Rect {
        x: (index as i32 - 1) * 1920,
        y: 0,
        w: 1920,
        h: 1080,
    };
    Monitor {
        name: "Twin".into(),
        model: "A123-45BC".into(),
        serial: format!("SN-00{index}"),
        size_cm: (51, 29),
        path: format!("path-{index}"),
        bounds,
        work: Rect { h: 1040, ..bounds },
        dpi: 96,
        hz: 60.,
        primary: index == 1,
        adapter: 54,
        output: index,
        ..Default::default()
    }
}

fn rect(x: i32) -> Rect {
    Rect {
        x,
        y: 55,
        w: 340,
        h: 249,
    }
}

#[test]
fn legacy_model_promotion_needs_unique_full_evidence_and_survives_a_restart() {
    let mut layouts = Layouts::default();
    let mut old = display(1);
    old.model = old.name.clone();
    let first = layouts.identify(vec![old]).unwrap();
    assert!(layouts.commit(&first, 1, rect(20), true));

    let mut paired = display(2);
    paired.serial = display(1).serial;
    // Even two different hardware models can share a marketing label.
    paired.model = "C001-1234".into();
    assert!(layouts.identify(vec![display(1), paired]).is_err());
    let mut other = display(1);
    other.size_cm = (72, 51);
    assert!(layouts.identify(vec![other]).is_err());

    let mut moved = display(1);
    moved.path = "new connector".into();
    let upgraded = layouts.identify(vec![moved.clone()]).unwrap();
    assert_eq!(upgraded.key(), first.key());
    assert!(layouts.commit(&upgraded, 1, rect(62), true));
    let encoded = serde_json::to_string(&layouts).unwrap();
    assert!(!encoded.contains(&moved.serial) && !encoded.contains(&moved.path));
    let persisted: Layouts = serde_json::from_str(&encoded).unwrap();
    assert!(persisted.validate());
    moved.path = "switch again".into();
    moved.name = "Updated label".into();
    let restored = persisted.identify(vec![moved.clone()]).unwrap();
    assert_eq!(restored.key(), first.key());
    assert_eq!(persisted.resolve(&restored, 1).unwrap().rect, rect(62));
    moved.serial = "SN-902".into();
    assert_ne!(persisted.identify(vec![moved]).unwrap().key(), first.key());
}

#[test]
fn identity_regression_unbinding_after_edits_recovers_serial_matches() {
    let mut l = Layouts::default();
    let raw = vec![display(1), display(2)];
    let initial = l.identify(raw.clone()).unwrap();
    assert!(l.commit(&initial, 1, rect(20), true));
    let a = initial.primary().id.clone();
    let b = initial
        .monitors
        .iter()
        .find(|m| !m.primary)
        .unwrap()
        .id
        .clone();
    assert!(l.bind("path-1", &b));
    assert!(l.bind("path-2", &a));
    let manual = l.identify(raw.clone()).unwrap();
    assert_eq!(manual.primary().id, b);
    assert!(l.commit(&manual, 1, rect(80), true));
    let mut restored: Layouts = serde_json::from_slice(&serde_json::to_vec(&l).unwrap()).unwrap();
    assert!(restored.bind("path-1", ""));
    assert!(restored.bind("path-2", ""));
    assert_eq!(restored.identify(raw).unwrap(), initial);
}

#[test]
fn identity_regression_old_bound_signatures_do_not_swap_canonical_hardware_ids() {
    let mut l = Layouts::default();
    let raw = vec![display(1), display(2)];
    let initial = l.identify(raw.clone()).unwrap();
    assert!(l.commit(&initial, 1, rect(20), true));
    let a = initial.monitors[0].id.clone();
    let b = initial.monitors[1].id.clone();
    let mut encoded = serde_json::to_value(&l).unwrap();
    let known = &mut encoded["registry"]["known"];
    let old_a = known[&a].clone();
    known[&a] = known[&b].clone();
    known[&b] = old_a;
    // The old independent binding had no manual_only flag.
    known["user-1700000000000"] = known[&b].clone();
    let legacy: Layouts = serde_json::from_value(encoded).unwrap();
    assert!(legacy.validate());
    assert_eq!(legacy.identify(raw).unwrap(), initial);
}

#[test]
fn identity_regression_contradictory_physical_size_does_not_claim_a_serial() {
    let mut l = Layouts::default();
    let t = l.identify(vec![display(1)]).unwrap();
    assert!(l.commit(&t, 1, rect(40), true));
    let mut replacement = display(1);
    replacement.size_cm = (70, 40);
    assert!(l.identify(vec![replacement]).is_err());
    assert_eq!(l.resolve(&t, 1).unwrap().rect, rect(40));
}

#[test]
fn identity_regression_independent_id_does_not_shadow_original_after_unbind() {
    let mut l = Layouts::default();
    let raw = vec![display(1)];
    let initial = l.identify(raw.clone()).unwrap();
    assert!(l.commit(&initial, 1, rect(20), true));
    assert!(l.bind("path-1", "user-1000"));
    let independent = l.identify(raw.clone()).unwrap();
    assert!(l.commit(&independent, 1, rect(180), false));
    assert!(l.validate());
    assert!(l.bind("path-1", ""));
    let normal = l.identify(raw.clone()).unwrap();
    assert_eq!(normal, initial);
    assert_eq!(l.resolve(&normal, 1).unwrap().rect, rect(20));
    assert!(l.bind("path-1", "user-1000"));
    assert_eq!(
        l.resolve(&l.identify(raw).unwrap(), 1).unwrap().rect,
        rect(180)
    );
}

#[test]
fn identity_regression_weak_match_does_not_steal_a_known_serial_on_another_port() {
    let mut l = Layouts::default();
    let initial = l.identify(vec![display(1)]).unwrap();
    assert!(l.commit(&initial, 1, rect(20), true));
    let mut ambiguous = display(1);
    ambiguous.serial.clear();
    assert_eq!(
        l.identify(vec![ambiguous.clone()]).unwrap().key(),
        initial.key()
    );
    ambiguous.path = "unknown-port".into();
    assert!(l.identify(vec![ambiguous.clone()]).is_err());
    assert!(l.bind("unknown-port", &initial.primary().id));
    assert_eq!(l.identify(vec![ambiguous]).unwrap().key(), initial.key());
}

#[test]
fn identity_regression_duplicate_paths_and_inconsistent_clones_are_not_writable() {
    let mut l = Layouts::default();
    let mut same_path = display(2);
    same_path.path = "PATH-1".into();
    assert!(l.identify(vec![display(1), same_path]).is_err());
    let mut clone = display(2);
    clone.bounds = display(1).bounds;
    clone.work = display(1).work;
    clone.primary = true;
    let mut t = l.identify(vec![display(1), clone]).unwrap();
    assert!(t.valid());
    t.monitors[1].work.h -= 40;
    assert!(!l.commit(&t, 1, rect(50), true));
}

#[test]
fn identity_regression_adapter_or_output_change_requires_a_confirming_sample() {
    let t = Layouts::default().identify(vec![display(1)]).unwrap();
    let start = Instant::now();
    let at = |ms| start + Duration::from_millis(ms);
    for index in 0..4 {
        let mut guard = TopologyGuard::default();
        guard.changed(start);
        let id = guard.poll(at(800)).unwrap();
        assert!(guard.submit(id, Ok(t.clone()), at(800)).is_none());
        let mut next = t.clone();
        match index {
            0 => next.monitors[0].adapter += 1,
            1 => next.monitors[0].output += 1,
            2 => next.monitors[0].serial.clear(),
            _ => next.monitors[0].model = "replacement".into(),
        }
        let id = guard.poll(at(1000)).unwrap();
        assert!(guard.submit(id, Ok(next.clone()), at(1000)).is_none());
        assert!(guard.frozen());
        let id = guard.poll(at(1200)).unwrap();
        assert_eq!(guard.submit(id, Ok(next.clone()), at(1200)), Some(next));
    }
}

#[test]
fn startup_is_read_only_until_confirmed_and_superseded_by_a_real_event() {
    let t = Layouts::default().identify(vec![display(1)]).unwrap();
    let mut guard = TopologyGuard::default();
    let start = Instant::now();
    let at = |ms| start + Duration::from_millis(ms);
    guard.take_initial(start, &t);
    assert!(guard.frozen());
    assert_eq!(guard.wait_ms(start), Some(200));
    assert!(guard.poll(at(199)).is_none());
    let first = guard.poll(at(200)).unwrap();
    assert!(guard.frozen());
    guard.changed(at(210));
    guard.take_initial(at(220), &t);
    assert_eq!(guard.wait_ms(at(220)), Some(790));
    assert!(guard.submit(first, Ok(t.clone()), at(260)).is_none());
    let next = guard.poll(at(1010)).unwrap();
    assert!(guard.submit(next, Ok(t.clone()), at(1010)).is_none());
    let last = guard.poll(at(1210)).unwrap();
    assert!(guard.submit(first, Ok(t.clone()), at(1210)).is_none());
    assert_eq!(guard.submit(last, Ok(t.clone()), at(1210)), Some(t.clone()));
    assert!(!guard.frozen());
    let mut fast = TopologyGuard::default();
    fast.take_initial(start, &t);
    let id = fast.poll(at(200)).unwrap();
    let mut other = t.clone();
    other.monitors[0].hz = 165.;
    assert_eq!(fast.submit(id, Ok(other.clone()), at(200)), Some(other));
    assert!(!fast.frozen());
    let mut failed = TopologyGuard::default();
    failed.take_initial(start, &Topology::default());
    assert!(failed.frozen());
    assert_eq!(failed.wait_ms(start), Some(800));
}

#[test]
fn mirror_and_extended_profiles_roundtrip_without_aliasing() {
    let mut l = Layouts::default();
    let extended = l.identify(vec![display(1), display(2)]).unwrap();
    assert!(l.commit(&extended, 1, rect(2160), true));
    let x = display(1);
    let mut y = display(2);
    y.primary = true;
    y.bounds = x.bounds;
    y.work = x.work;
    let mirrored = l.identify(vec![x, y]).unwrap();
    assert_ne!(mirrored.key(), extended.key());
    assert!(l.commit(&mirrored, 1, rect(421), false));
    let l: Layouts = serde_json::from_slice(&serde_json::to_vec(&l).unwrap()).unwrap();
    for (t, x, visible) in [(&extended, 2160, true), (&mirrored, 421, false)] {
        let found = l.resolve(t, 1).unwrap();
        assert_eq!((found.rect, found.visible), (rect(x), visible));
    }
}
