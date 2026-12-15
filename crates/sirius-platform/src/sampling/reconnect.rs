use super::*;
use sirius_core::TopologyGuard;
use std::time::{Duration, Instant};

fn edid(text: &str, serial: u32) -> [u8; 128] {
    let mut block = [0; 128];
    block[..8].copy_from_slice(&[0, 255, 255, 255, 255, 255, 255, 0]);
    // ABC, model 0x1234.
    block[8..12].copy_from_slice(&[0x04, 0x43, 0x34, 0x12]);
    block[12..16].copy_from_slice(&serial.to_le_bytes());
    block[18..20].copy_from_slice(&[1, 4]);
    block[21..23].copy_from_slice(&[52, 29]);
    block[57] = 0xff;
    block[59..59 + text.len()].copy_from_slice(text.as_bytes());
    block[127] = block[..127].iter().fold(0u8, |sum, b| sum.wrapping_sub(*b));
    block
}

fn target(valid: bool) -> DISPLAYCONFIG_TARGET_DEVICE_NAME {
    let mut target = DISPLAYCONFIG_TARGET_DEVICE_NAME::default();
    if valid {
        target.flags.Anonymous.value = 4;
        target.edidManufactureId = 0x4304;
        target.edidProductCodeId = 0x1234;
    }
    for (c, v) in target
        .monitorFriendlyDeviceName
        .iter_mut()
        .zip("Twin".encode_utf16())
    {
        *c = v;
    }
    target
}

fn screen(port: u32, primary: bool) -> Monitor {
    let bounds = Rect {
        x: if primary { 0 } else { -1920 },
        y: 0,
        w: 1920,
        h: 1080,
    };
    Monitor {
        path: format!(r"\\?\DISPLAY#ABC1234#port-{port}#{{class}}"),
        adapter: 42,
        output: port,
        primary,
        bounds,
        work: Rect { h: 1040, ..bounds },
        dpi: if primary { 96 } else { 144 },
        hz: if primary { 60.0 } else { 144.0 },
        ..Default::default()
    }
}

#[test]
fn upgrade_from_friendly_name_identity_preserves_the_layout_after_reconnection() {
    let mut layouts = Layouts::default();
    let mut old = screen(1, true);
    old.name = "Twin".into();
    old.model = old.name.clone();
    old.serial = "TWIN-A".into();
    old.size_cm = (52, 29);
    let before = layouts.identify(vec![old]).unwrap();
    let rect = Rect {
        x: 33,
        y: 72,
        w: 400,
        h: 320,
    };
    assert!(layouts.commit(&before, 1, rect, true));
    let original = before.primary().id.clone();
    for (port, valid) in [(1, false), (2, true), (3, false)] {
        let mut live = screen(port, true);
        apply_identity(&mut live, &target(valid), Some(&edid("TWIN-A", 0)));
        let after = layouts.identify(vec![live]).unwrap();
        assert_eq!(after.primary().id, original);
        let place = layouts.resolve(&after, 1).unwrap();
        assert!(!place.parked);
        assert_eq!(place.rect.x, rect.x + port as i32 - 1);
        assert!(layouts.commit(
            &after,
            1,
            Rect {
                x: rect.x + port as i32,
                ..rect
            },
            true
        ));
    }
}

#[test]
fn old_placeholder_serial_needs_binding_instead_of_an_unrelated_profile() {
    let mut layouts = Layouts::default();
    let mut old = screen(1, true);
    old.model = "4304-1234".into();
    old.name = "Twin".into();
    old.serial = "SERIAL NUMBER".into();
    old.size_cm = (52, 29);
    let before = layouts.identify(vec![old]).unwrap();
    assert!(layouts.commit(
        &before,
        1,
        Rect {
            x: 32,
            y: 72,
            w: 360,
            h: 220
        },
        true
    ));
    let mut live = screen(2, true);
    apply_identity(
        &mut live,
        &target(true),
        Some(&edid("SERIAL NUMBER", 0x33224455)),
    );
    assert!(layouts.identify(vec![live.clone()]).is_err());
    assert!(layouts.bind(&live.path, &before.primary().id));
    assert_eq!(layouts.identify(vec![live]).unwrap().key(), before.key());
}

#[test]
fn an_unverifiable_path_never_promotes_a_cached_serial() {
    let mut m = screen(1, true);
    m.path = m.path.replace("ABC1234", "Default_Monitor");
    apply_identity(&mut m, &target(false), Some(&edid("STALE", 0)));
    assert!(m.serial.is_empty());
    assert_eq!(m.size_cm, (0, 0));
}

#[test]
fn missing_target_ids_after_port_change_do_not_orphan_saved_layout() {
    let mut layouts = Layouts::default();
    let block = edid("TWIN-A", 0);
    let mut m = screen(1, true);
    apply_identity(&mut m, &target(true), Some(&block));
    let before = layouts.identify(vec![m]).unwrap();
    let rect = Rect {
        x: 32,
        y: 48,
        w: 317,
        h: 411,
    };
    assert!(layouts.commit(&before, 1, rect, true));
    let mut m = screen(9, true);
    apply_identity(&mut m, &target(false), Some(&block));
    let after = layouts.identify(vec![m]).unwrap();
    assert_eq!(before.key(), after.key());
    let found = layouts.resolve(&after, 1).unwrap();
    assert!(!found.parked);
    assert_eq!(found.rect, rect);
}

#[test]
fn conflicting_target_and_cached_edid_cannot_create_a_hybrid_identity() {
    let mut changed = target(true);
    changed.edidProductCodeId += 1;
    let mut m = screen(1, true);
    apply_identity(&mut m, &changed, Some(&edid("TWIN-A", 0)));
    assert!(m.identity_conflict && m.serial.is_empty());
    let mut layouts = Layouts::default();
    assert!(layouts.identify(vec![m.clone()]).is_err());
    assert!(layouts.bind(&m.path, "user-1"));
    assert_eq!(
        layouts.identify(vec![m.clone()]).unwrap().primary().id,
        "user-1"
    );
    assert!(layouts.bind(&m.path, ""));
    assert!(layouts.identify(vec![m]).is_err());
}

#[test]
fn stale_registry_during_reconnect_must_keep_writes_frozen() {
    let mut m = screen(3, true);
    m.path = m.path.replace("ABC1234", "abc1235");
    apply_identity(&mut m, &target(false), Some(&edid("OLD", 0)));
    let bad = Layouts::default().identify(vec![m]);
    let mut guard = TopologyGuard::default();
    let now = Instant::now();
    let at = |ms| now + Duration::from_millis(ms);
    guard.changed(now);
    let query = guard.poll(at(800)).unwrap();
    assert!(guard.submit(query, bad, at(800)).is_none());
    assert!(guard.error().is_some() && guard.frozen());
    assert!(guard.poll(at(3799)).is_none());
    let live = Layouts::default()
        .identify(vec![twin(3, true, 12340, true)])
        .unwrap();
    let retry = guard.poll(at(3800)).unwrap();
    assert!(guard.submit(retry, Ok(live.clone()), at(3800)).is_none());
    assert!(guard.frozen());
    let confirm = guard.poll(at(4000)).unwrap();
    assert_eq!(
        guard.submit(confirm, Ok(live.clone()), at(4000)),
        Some(live)
    );
    assert!(guard.error().is_none() && !guard.frozen());
}

#[test]
fn descriptor_placeholders_do_not_mask_independent_numeric_serials() {
    for text in ["SERIAL NUMBER", "0123456789", "1234567890123", "0x00000000"] {
        let a = parse_edid(&edid(text, 0x1245ab23)).unwrap().0;
        let b = parse_edid(&edid(text, 0x1245ab24)).unwrap().0;
        assert_ne!(a, b, "{text}");
    }
}

fn twin(port: u32, primary: bool, serial: u32, full: bool) -> Monitor {
    let mut m = screen(port, primary);
    apply_identity(&mut m, &target(full), Some(&edid("SERIAL NUMBER", serial)));
    m
}

#[test]
fn indistinguishable_pair_on_new_ports_stays_protected_until_bound() {
    let mut layouts = Layouts::default();
    let old = layouts
        .identify(vec![twin(1, true, 0, true), twin(2, false, 0, true)])
        .unwrap();
    assert!(layouts.commit(
        &old,
        1,
        Rect {
            x: -471,
            y: 19,
            w: 323,
            h: 344
        },
        true
    ));
    let pair = vec![twin(5, true, 0, false), twin(6, false, 0, false)];
    let original = layouts.clone();
    assert!(layouts.identify(pair.clone()).is_err());
    assert_eq!(original, layouts);
    for m in &pair {
        let id = &old
            .monitors
            .iter()
            .find(|p| p.primary == m.primary)
            .unwrap()
            .id;
        assert!(layouts.bind(&m.path, id));
    }
    assert_eq!(layouts.identify(pair).unwrap().key(), old.key());
}

// Virtual time only. A late result from the original path must not release
// writes while a replacement output is still being confirmed.
fn confirmed(guard: &mut TopologyGuard, now: Instant, t: Topology) -> Topology {
    let ms = |n| now + Duration::from_millis(n);
    guard.changed(now);
    assert!(guard.poll(ms(799)).is_none());
    let first = guard.poll(ms(800)).unwrap();
    let mut stale = t.clone();
    stale.monitors[0].output += 100;
    assert!(guard.submit(first, Ok(stale), ms(800)).is_none());
    let second = guard.poll(ms(1000)).unwrap();
    assert!(guard.submit(second, Ok(t.clone()), ms(1000)).is_none());
    assert!(guard.frozen());
    assert!(guard.poll(ms(1199)).is_none());
    let third = guard.poll(ms(1200)).unwrap();
    assert!(guard.submit(first, Ok(t.clone()), ms(1200)).is_none());
    let result = guard.submit(third, Ok(t), ms(1200)).unwrap();
    assert!(!guard.frozen());
    result
}

#[test]
fn thousand_mixed_dpi_disconnects_renumberings_and_reconnections_do_not_drift() {
    let mut layouts = Layouts::default();
    let mut guard = TopologyGuard::default();
    let a = twin(1, true, 91231, true);
    let b = twin(2, false, 91232, true);
    let dual = layouts.identify(vec![a.clone(), b]).unwrap();
    let first = Rect {
        x: 115,
        y: 81,
        w: 377,
        h: 443,
    };
    let second = Rect {
        x: -436,
        y: 603,
        w: 419,
        h: 424,
    };
    let edited = Rect {
        x: 531,
        y: 123,
        ..first
    };
    assert!(layouts.commit(&dual, 1, first, true));
    assert!(layouts.commit(&dual, 2, second, true));
    let single = layouts.identify(vec![a]).unwrap();
    assert!(layouts.commit(&single, 1, edited, true));
    let saved = layouts.clone();
    let start = Instant::now();
    for i in 0..1000 {
        let now = start + Duration::from_secs(6 * i);
        let a = twin(2, true, 91231, false);
        let one = confirmed(&mut guard, now, layouts.identify(vec![a.clone()]).unwrap());
        assert_eq!(one.key(), single.key());
        assert_eq!(layouts.resolve(&one, 1).unwrap().rect, edited);
        assert!(layouts.resolve(&one, 2).unwrap().parked);
        let b = twin(1, false, 91232, false);
        let mut remapped = layouts.identify(vec![b, a]).unwrap();
        assert_eq!(remapped.key(), dual.key());
        assert_eq!(remapped.primary().id, dual.primary().id);
        for m in &mut remapped.monitors {
            m.adapter += 1;
            m.dpi = if m.primary { 120 } else { 192 };
            m.work.h -= 37;
        }
        let adapted = confirmed(&mut guard, now + Duration::from_secs(2), remapped);
        let projected = layouts.resolve(&adapted, 2).unwrap();
        let work = adapted.monitors.iter().find(|m| !m.primary).unwrap().work;
        assert!(!projected.parked);
        assert_eq!(projected.rect.clamped(work), projected.rect);
        assert_eq!(work.right() - projected.rect.right(), 23);
        assert_eq!(work.bottom() - projected.rect.bottom(), 17);
        let original = confirmed(&mut guard, now + Duration::from_secs(4), dual.clone());
        assert_eq!(layouts.resolve(&original, 1).unwrap().rect, first);
        assert_eq!(layouts.resolve(&original, 2).unwrap().rect, second);
    }
    assert_eq!(saved, layouts);
}
