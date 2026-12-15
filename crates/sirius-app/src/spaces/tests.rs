use super::*;
use sirius_core::Monitor;
use sirius_storage::Validate;
fn screen() -> Topology {
    let rect = Rect {
        x: -1920,
        y: 0,
        w: 1920,
        h: 1080,
    };
    Topology {
        monitors: vec![Monitor {
            id: "left".into(),
            primary: true,
            dpi: 96,
            hz: 144.,
            bounds: rect,
            work: rect,
            ..Default::default()
        }],
    }
}

fn check_grid(w: &Workspace, t: &Topology) {
    let monitor = t.primary();
    let mut visible: Vec<(&str, Rect)> = vec![];
    for panel in &w.panels {
        let (r, shown, parked) = w.placement(t, panel.id);
        assert!(shown && !parked);
        assert_eq!(r.clamped(monitor.work), r);
        assert!(r.w >= 206 * monitor.dpi as i32 / 96 && r.h >= 112 * monitor.dpi as i32 / 96);
        for &(title, earlier) in &visible {
            assert!(
                r.x >= earlier.right()
                    || earlier.x >= r.right()
                    || r.y >= earlier.bottom()
                    || earlier.y >= r.bottom(),
                "{} initial {:?} at {} DPI: {} {:?} covers {} {:?}",
                w.spaces.name,
                monitor.work,
                monitor.dpi,
                panel.title,
                r,
                title,
                earlier
            );
        }
        visible.push((&panel.title, r));
    }
}

#[test]
fn first_grid_survives_switch_copy_import_and_a_shared_panel_leaving() {
    let mut t = screen();
    t.monitors[0].dpi = 192;
    let mut w = Workspace::default();
    let shared = w.add("跨空间".into(), Kind::Virtual);
    w.spaces.shared.insert(shared);
    let lab = w.new_space("研究".into(), "research", false).unwrap();
    assert_eq!(w.panels.len(), 12);
    check_grid(&w, &t);
    let locked = w.panels.iter_mut().find(|p| p.title == "论文").unwrap();
    locked.locked = true;
    let expected = w
        .panels
        .iter()
        .map(|p| (p.id, w.placement(&t, p.id)))
        .collect::<BTreeMap<_, _>>();
    w.switch(1).unwrap();
    w.remove_shared(shared);
    let mut w: Workspace = serde_json::from_slice(&serde_json::to_vec(&w).unwrap()).unwrap();
    w.switch(lab).unwrap();
    assert!(w.panel(shared).is_none());
    let deleted = w.panels[0].id;
    w.remove(deleted);
    for panel in &w.panels {
        assert_eq!(expected[&panel.id], w.placement(&t, panel.id));
    }
    let added = w.add("补空格".into(), Kind::Virtual);
    assert_eq!(expected[&deleted], w.placement(&t, added));
    let positions = |w: &Workspace| {
        w.panels
            .iter()
            .map(|p| (p.title.clone(), w.placement(&t, p.id), p.locked))
            .collect::<Vec<_>>()
    };
    let current = positions(&w);
    w.new_space("复制研究".into(), "default", true).unwrap();
    assert_eq!(positions(&w), current);
    assert!(w.valid());

    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("workspace.json");
    sirius_storage::export(&path, 7, &w.without_peers()).unwrap();
    let source = sirius_storage::import::<Workspace>(&path).unwrap();
    let mut destination = Workspace::default();
    destination
        .import_space(source, "导入的研究".into())
        .unwrap();
    check_grid(&destination, &t);
    assert_eq!(positions(&destination), current);
    assert!(destination.valid());
    assert_eq!(destination.layouts.version_count(&t), 0);
}

#[test]
fn legacy_and_malformed_grids_keep_their_schema_boundary() {
    let mut w = Workspace::default();
    let id = w.add("旧版默认格位".into(), Kind::Virtual);
    w.panels.last_mut().unwrap().locked = true;
    let bytes = serde_json::to_string(&w).unwrap();
    assert!(!bytes.contains("initial_slots"));
    let mut w: Workspace = serde_json::from_str(&bytes).unwrap();
    assert_eq!(
        w.placement(&screen(), id).0,
        Rect {
            x: -1125,
            y: 403,
            w: 330,
            h: 274
        }
    );
    let peer = w.new_space("设计".into(), "design", false).unwrap();
    for invalid in [0, 7, 129] {
        let mut bad = w.clone();
        bad.spaces.initial_slots = Some(invalid);
        assert!(!bad.valid());
    }
    w.switch(1).unwrap();
    assert!(w.valid());
    Arc::make_mut(w.spaces.others.get_mut(&peer).unwrap()).initial_slots = Some(0);
    assert!(!w.valid());
}

#[test]
fn name_suggestions_handle_unicode_long_titles_existing_copies_and_rename() {
    let mut w = Workspace::default();
    assert_eq!(w.suggested_space_name("default", false), "default 2");
    let peer = w.new_space("研究".into(), "research", false).unwrap();
    assert_eq!(w.suggested_space_name("研究", false), "研究 2");
    assert!(w.check_space_name("研究", Some(peer)).is_ok());
    assert!(w.check_space_name(" Default ", Some(peer)).is_err());
    let name = "界".repeat(42);
    let candidate = w.suggested_space_name(&name, true);
    assert!(candidate.ends_with(" 副本"));
    w.new_space(candidate, "default", true).unwrap();
    let second = w.suggested_space_name(&name, true);
    assert!(second.ends_with(" 副本 2"));
    assert!(w.check_space_name(&second, None).is_ok());
}

#[test]
fn template_first_display_is_readable_before_tiling_or_saving() {
    for key in ["research", "coding", "design", "default", "clean"] {
        let mut w = Workspace::default();
        w.new_space(format!("模板-{key}"), key, false).unwrap();
        let before = serde_json::to_vec(&w).unwrap();
        for (width, height, dpi) in [
            (1920, 1080, 96),
            (1366, 720, 96),
            (1920, 1040, 120),
            (1920, 1040, 144),
            (1920, 1040, 192),
            (1080, 1860, 192),
        ] {
            let mut t = screen();
            let m = &mut t.monitors[0];
            m.bounds = Rect {
                x: -width,
                y: -80,
                w: width,
                h: height,
            };
            m.work = m.bounds;
            m.dpi = dpi;
            check_grid(&w, &t);
            assert_eq!(w.layouts.version_count(&t), 0);
        }
        assert_eq!(serde_json::to_vec(&w).unwrap(), before);
    }
}

#[test]
fn tile_fits_the_minimum_when_default_gaps_do_not_fit() {
    let mut t = screen();
    let m = &mut t.monitors[0];
    m.bounds = Rect {
        x: -412,
        y: 0,
        w: 412,
        h: 224,
    };
    m.work = m.bounds;
    let mut w = Workspace::default();
    w.new_space("微型".into(), "clean", false).unwrap();
    for i in 0..3 {
        w.add(i.to_string(), Kind::Virtual);
    }
    let ids = w.panels.iter().map(|p| p.id).collect::<Vec<_>>();
    w.tile(&t, &ids).unwrap();
    check_grid(&w, &t);
}

#[test]
fn tiling_is_atomic_across_mixed_dpi_monitors_and_excludes_hidden_locked_and_parked() {
    let display = |id: &str, x, w, h, dpi| {
        let bounds = Rect { x, y: 0, w, h };
        Monitor {
            id: id.into(),
            primary: x < 0,
            bounds,
            work: bounds,
            dpi,
            hz: 60.,
            ..Default::default()
        }
    };
    let mut t = Topology {
        monitors: vec![
            display("left", -412, 412, 224, 96),
            display("right", 0, 618, 336, 144),
            display("dock", 618, 640, 480, 96),
        ],
    };
    let mut w = Workspace::default();
    w.new_space("多屏".into(), "clean", false).unwrap();
    for i in 1..10 {
        w.add(format!("分组 {i}"), Kind::Virtual);
    }
    let ids = w.panels.iter().map(|p| p.id).collect::<Vec<_>>();
    for (i, &id) in ids.iter().enumerate() {
        let area = t.monitors[match i {
            4..=7 => 1,
            9 => 2,
            _ => 0,
        }]
        .work;
        let r = Rect {
            w: area.w / 2,
            h: area.h / 2,
            ..area
        };
        assert!(w.layouts.commit(&t, id, r, i != 8));
    }
    w.panels[0].locked = true;
    t.monitors.pop();
    let before = w.clone();
    let mut too_small = t.clone();
    too_small.monitors[1].work.w -= 1;
    assert!(w.tile(&too_small, &ids).is_err());
    assert_eq!(w, before);
    w.tile(&t, &ids).unwrap();
    w.finish_layout(&before, &t);
    assert_eq!(w.layouts.version_count(&t), 2);
    for &id in &[ids[0], ids[8], ids[9]] {
        assert_eq!(w.placement(&t, id), before.placement(&t, id));
    }
    assert!(!w.placement(&t, ids[8]).1);
    assert!(w.placement(&t, ids[9]).2);
    for (monitor, group) in t.monitors.iter().zip(ids[..8].as_chunks::<4>().0) {
        let area = monitor.work;
        let positions = group
            .iter()
            .map(|&id| {
                let (r, shown, parked) = w.placement(&t, id);
                assert!(shown && !parked);
                assert_eq!(r.clamped(area), r);
                assert_eq!((r.w * 2, r.h * 2), (area.w, area.h));
                (r.x, r.y)
            })
            .collect::<BTreeSet<_>>();
        assert_eq!(
            positions,
            BTreeSet::from([
                (area.x, 0),
                (area.x + area.w / 2, 0),
                (area.x, area.h / 2),
                (area.x + area.w / 2, area.h / 2)
            ])
        );
    }
    let mut session = Session::from_snapshot(before.clone());
    assert!(session.commit(&session.live.clone(), w).unwrap());
    assert!(session.undo());
    assert_eq!(*session.live, before);
    assert!(!session.can_undo());
}

#[test]
fn template_rules_remap_on_copy_and_never_override_a_manual_pin() {
    let mut w = Workspace::default();
    let original = w.new_space("研究".into(), "research", false).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let mut files = Vec::new();
    for name in ["文章.PDF", "数据.csv", "主稿.tex", "固定.pdf"] {
        let path = dir.path().join(name);
        std::fs::write(&path, b"sample").unwrap();
        files.push(Arc::new(sirius_index::Entry::read(&path).unwrap()));
    }
    let thesis = w.panels.iter().find(|p| p.title == "论文").unwrap().id;
    w.pin(thesis, vec![(*files[3]).clone()]);
    let desktop = [dir.path().to_path_buf()];
    let catalog = Catalog::from([(desktop[0].clone(), files)]);
    let routes = |w: &Workspace| {
        let (views, _) = classify(w, &desktop, &catalog, true);
        let mut result = BTreeMap::new();
        for (panel, rows) in views {
            for row in rows {
                assert!(
                    result
                        .insert(
                            row.entry.name.clone(),
                            (w.panel(panel).unwrap().title.clone(), row.assigned)
                        )
                        .is_none()
                );
            }
        }
        result
    };
    let expected = BTreeMap::from([
        ("文章.PDF".into(), ("文献".into(), false)),
        ("数据.csv".into(), ("研究数据".into(), false)),
        ("主稿.tex".into(), ("论文".into(), false)),
        ("固定.pdf".into(), ("论文".into(), true)),
    ]);
    assert_eq!(routes(&w), expected);
    w.new_space("副本".into(), "default", true).unwrap();
    assert_ne!(w.pins[0].panel, thesis);
    assert_eq!(routes(&w), expected);
    w.rules.insert(
        0,
        Rule {
            panel: w.rules[1].panel,
            kind: RuleKind::Extension,
            pattern: "pdf".into(),
        },
    );
    let altered = routes(&w);
    assert_eq!(altered["文章.PDF"].0, "研究数据");
    assert_eq!(altered["固定.pdf"], expected["固定.pdf"]);
    w.switch(original).unwrap();
    assert_eq!(routes(&w), expected);
    assert!(w.valid());
    assert_eq!(
        std::fs::read(dir.path().join("固定.pdf")).unwrap(),
        b"sample"
    );
}
#[test]
fn rc4_documents_migrate_then_protect_against_old_writers() {
    #[derive(Serialize, Deserialize)]
    struct Legacy {
        live: serde_json::Value,
    }
    impl Validate for Legacy {
        fn valid(&self) -> bool {
            true
        }
    }
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("rc4.json");
    let mut v = serde_json::to_value(Workspace::default()).unwrap();
    v.as_object_mut().unwrap().remove("spaces");
    v["panels"][0]["title"] = "旧版标题".into();
    sirius_storage::export(&path, 4, &Legacy { live: v }).unwrap();
    let session = sirius_storage::import::<Session>(&path).unwrap();
    assert_eq!(session.live.panels[0].title, "旧版标题");
    assert_eq!(session.live.spaces_list(), [(1, "Default".to_owned())]);
    let saved = tmp.path().join("new.json");
    sirius_storage::export(&saved, 5, &session).unwrap();
    assert_eq!(
        sirius_storage::import::<Legacy>(&saved)
            .err()
            .unwrap()
            .kind(),
        std::io::ErrorKind::Unsupported
    );
}
#[test]
fn copied_spaces_remap_ids_and_updates_never_cross_layouts() {
    let t = screen();
    let mut w = Workspace::default();
    let id = w.add("共享".into(), Kind::Virtual);
    w.spaces.shared.insert(id);
    let r = Rect {
        x: -1200,
        y: 30,
        w: 350,
        h: 210,
    };
    assert!(w.layouts.commit(&t, id, r, true));
    let peer = w.new_space("副本".into(), "default", true).unwrap();
    assert!(w.panel(1).is_none());
    assert_eq!(w.placement(&t, id).0, r);
    assert!(w.layouts.commit(&t, id, Rect { x: -710, ..r }, true));
    w.panels.iter_mut().find(|p| p.id == id).unwrap().title = "新名称".into();
    w.switch(1).unwrap();
    assert_eq!(w.placement(&t, id).0, r);
    assert_eq!(w.panel(id).unwrap().title, "新名称");
    assert!(w.valid());
    let detached = w.without_peers();
    assert_eq!(detached.spaces_list().len(), 1);
    let mut w: Workspace = serde_json::from_slice(&serde_json::to_vec(&w).unwrap()).unwrap();
    w.switch(peer).unwrap();
    assert_eq!(w.placement(&t, id).0.x, -710);
    w.import_space(detached, "导入".into()).unwrap();
    assert!(w.valid());
    w.remove(id);
    assert!(w.valid());
    w.switch(1).unwrap();
    assert!(w.panel(id).is_none());
}
#[test]
fn relocation_does_not_merge_distinct_pins_into_one_path() {
    use sirius_automation::Relocation;
    use sirius_index::Entry;
    let root = tempfile::tempdir().unwrap();
    let mut w = Workspace::default();
    let panel = w.add("共享".into(), Kind::Virtual);
    w.spaces.shared.insert(panel);
    let target = root.path().join("final.txt");
    let links = ["first", "middle"].map(|s| {
        let path = root.path().join(s);
        std::fs::write(&path, b"owned").unwrap();
        let entry = Entry::read(&path).unwrap();
        let old_id = entry.id.clone().unwrap();
        w.pin(if s == "first" { panel } else { 1 }, vec![entry]);
        Relocation {
            source: path,
            target: target.clone(),
            old_id,
            new_id: "final".into(),
        }
    });
    assert_eq!(w.pins.len(), 2);
    w.new_space("第二空间".into(), "default", false).unwrap();
    assert_eq!(w.pins.len(), 1);
    assert!(w.valid());
    assert_eq!(w.relocate(&links), 0);
    assert!(w.valid());
    assert_eq!(w.pins[0].item.path, links[0].source);
    w.switch(1).unwrap();
    assert!(
        links
            .iter()
            .all(|link| w.pins.iter().any(|p| p.item.path == link.source))
    );
}

#[test]
fn confirmed_moves_follow_shared_and_local_pins_even_after_restart_and_undo() {
    use sirius_automation::{Conflict, Grant, MoveRequest, execute, preview};
    use sirius_index::Entry;
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("in");
    let dest = dir.path().join("out");
    std::fs::create_dir(&source).unwrap();
    std::fs::create_dir(&dest).unwrap();
    let grants = [
        Grant::authorize(&source).unwrap(),
        Grant::authorize(&dest).unwrap(),
    ];
    let requests = ["共享", "独立", "替换"].map(|s| {
        let from = source.join(format!("{s}.txt"));
        std::fs::write(&from, b"file").unwrap();
        MoveRequest {
            source: from,
            target: dest.join(format!("新{s}.txt")),
        }
    });
    let mut w = Workspace::default();
    let panel = w.add("共享".into(), Kind::Virtual);
    w.spaces.shared.insert(panel);
    for (i, r) in requests.iter().enumerate() {
        w.pin(
            if i == 0 { panel } else { 1 },
            vec![Entry::read(&r.source).unwrap()],
        );
    }
    // A same-name replacement must not inherit an earlier file's pins.
    std::fs::rename(&requests[2].source, source.join("different.txt")).unwrap();
    std::fs::write(&requests[2].source, b"file").unwrap();
    let mut session = Session::from_snapshot(w);
    let base = session.live.clone();
    let mut next = (*base).clone();
    next.new_space("副本".into(), "default", true).unwrap();
    session.commit(&base, next).unwrap();
    let p = preview(&grants, &requests, Conflict::Abort).unwrap();
    let report = execute(&dir.path().join("log"), &grants, p, |_| true).unwrap();
    assert!(!serde_json::to_string(&report).unwrap().contains("共享"));
    session.relocate(&report.relocations);
    let mut restored: Session =
        serde_json::from_slice(&serde_json::to_vec(&session).unwrap()).unwrap();
    let check = |v: &Workspace| {
        assert!(v.valid());
        assert_eq!(v.pins.len(), 3);
        for r in &requests[..2] {
            let item = &v
                .pins
                .iter()
                .find(|p| p.item.path == r.target)
                .unwrap()
                .item;
            assert!(item.verify().is_ok());
            assert_eq!(item.name, r.target.file_name().unwrap().to_string_lossy());
        }
        assert!(v.pins.iter().any(|p| p.item.path == requests[2].source));
    };
    check(&restored.live);
    let mut other = (*restored.live).clone();
    other.switch(1).unwrap();
    check(&other);
    assert!(restored.undo());
    check(&restored.live);
    assert!(!restored.can_undo());
}
#[test]
fn template_switch_undo_ids_and_atomic_tile() {
    let t = screen();
    let mut session = Session::default();
    for &(key, name) in &TEMPLATES {
        let old = session.live.clone();
        let mut w = (*old).clone();
        let id = w.new_space(name.into(), key, false).unwrap();
        assert!(w.valid());
        let ids = w.panels.iter().map(|p| p.id).collect::<Vec<_>>();
        w.tile(&t, &ids).unwrap();
        assert_eq!(w.layouts.version_count(&t), 1);
        for (i, p) in w.panels.iter().enumerate() {
            let a = w.placement(&t, p.id).0;
            for q in &w.panels[i + 1..] {
                let b = w.placement(&t, q.id).0;
                assert!(
                    a.x >= b.right() || b.x >= a.right() || a.y >= b.bottom() || b.y >= a.bottom()
                );
            }
        }
        assert!(session.commit(&old, w).unwrap());
        assert!(session.undo());
        assert_eq!(session.live.spaces.id, 1);
        assert!(session.live.spaces.next > id);
    }
}
#[test]
fn duplicate_pins_on_share_fail_without_overwriting_user_choice() {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path().join("a.txt");
    std::fs::write(&p, b"protected").unwrap();
    let entry = sirius_index::Entry::read(&p).unwrap();
    let mut w = Workspace::default();
    w.pin(1, vec![entry.clone()]);
    w.new_space("B".into(), "default", false).unwrap();
    let id = w.add("test".into(), Kind::Virtual);
    w.pin(id, vec![entry]);
    let mut session = Session::from_snapshot(w.clone());
    let base = session.live.clone();
    w.spaces.shared.insert(id);
    assert!(session.commit(&base, w).is_err());
    assert_eq!(base, session.live);
    assert_eq!(std::fs::read(p).unwrap(), b"protected");
}
