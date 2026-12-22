use super::*;
use sirius_core::{Monitor, Rect, Topology};
use sirius_storage::Validate;
pub(super) fn topology() -> Topology {
    let r = Rect {
        x: 0,
        y: 0,
        w: 1920,
        h: 1080,
    };
    Topology {
        monitors: vec![Monitor {
            id: "main".into(),
            bounds: r,
            work: r,
            dpi: 96,
            hz: 120.,
            primary: true,
            ..Default::default()
        }],
    }
}
fn run(s: &mut Session, c: &Control, tool: &str, a: Value) -> Result<Value, String> {
    dispatch::transact(
        c,
        s,
        &topology(),
        Command {
            tool: tool.into(),
            arguments: a,
        },
    )
}
fn card() -> Value {
    json!({"title":"今日任务","components":[{"type":"ProgressBar","value":0.0},{"type":"Checklist","items":[{"id":"t1","text":"验证恢复","checked":false}]}]})
}
#[test]
fn permission_matrix_and_batch_rollback() {
    let mut c = Control::default();
    let mut s = Session::default();
    let old = s.live.clone();
    for tool in [
        "upsert_widget_content",
        "create_panel",
        "preview_move",
        "confirm_move",
        "run_action",
        "batch",
        "undo_last_transaction",
        "restore_layout",
        "delete_layout_snapshot",
        "exec",
    ] {
        assert!(c.authorize(tool).is_err());
    }
    let items = json!({"commands":[{"tool":"create_workspace","arguments":{"name":"Coding","template":"coding"}},{"tool":"upsert_widget_content","arguments":card()}]});
    c.layout = true;
    assert!(run(&mut s, &c, "batch", items.clone()).is_err());
    assert!(!s.can_undo() && Arc::ptr_eq(&old, &s.live));
    c.widgets = true;
    for bad in [
        "confirm_move",
        "run_action",
        "batch",
        "undo_last_transaction",
        "run_shell",
    ] {
        let mut commands = items.clone();
        commands["commands"]
            .as_array_mut()
            .unwrap()
            .push(json!({"tool":bad,"arguments":{}}));
        assert!(run(&mut s, &c, "batch", commands).is_err());
        assert!(Arc::ptr_eq(&old, &s.live));
    }
    let results = run(&mut s, &c, "batch", items).unwrap();
    let id = results[1]["panel_id"].as_u64().unwrap();
    assert_eq!(s.live.spaces.name, "Coding");
    let v = resource(&s, &topology(), &format!("sirius://panels/{id}")).unwrap();
    assert_eq!(v["components"], card()["components"]);
    assert!(s.valid());
    run(&mut s, &c, "undo_last_transaction", json!({})).unwrap();
    assert!(!s.can_undo());
    assert_eq!(s.live.panels, old.panels);
    assert_eq!(s.live.spaces_list(), old.spaces_list());
}
#[test]
fn widget_permission_cannot_replace_folder_access_paths_or_install_buttons() {
    let c = Control {
        widgets: true,
        ..Default::default()
    };
    let mut w = Workspace::default();
    let id = w.add("项目".into(), Kind::Folder(r"C:\private\project".into()));
    let mut s = Session::from_snapshot(w);
    let mut takeover = card();
    takeover["panel_id"] = id.into();
    assert!(run(&mut s, &c, "upsert_widget_content", takeover).is_err());
    assert!(run(&mut s,&c,"upsert_widget_content",json!({"title":"X","components":[{"type":"ActionButton","label":"打开","action_id":"unknown"}]})).is_err());
    assert!(run(&mut s, &c, "create_panel", json!({"title":"X"})).is_err());
    for uri in [
        "sirius://monitors",
        "sirius://panels",
        "sirius://workspaces",
        "sirius://history",
        &format!("sirius://panels/{id}"),
    ] {
        assert!(
            !resource(&s, &topology(), uri)
                .unwrap()
                .to_string()
                .contains("private")
        )
    }
}
#[test]
fn switching_bindings_inside_batch_targets_the_correct_monitor_even_after_restart() {
    let mut a = topology().primary().clone();
    a.model = "twins".into();
    a.path = "primary-port".into();
    let mut b = a.clone();
    b.path = "other-port".into();
    b.primary = false;
    b.work.x = -1920;
    b.bounds.x = -1920;
    let physical = vec![a, b];
    let c = Control {
        layout: true,
        ..Default::default()
    };
    let mut w = Workspace::default();
    assert!(w.layouts.bind(&physical[0].path, "office"));
    assert!(w.layouts.bind(&physical[1].path, "home"));
    let original = w.layouts.identify(physical.clone()).unwrap();
    let default_rect = Rect {
        x: 91,
        y: 32,
        w: 380,
        h: 370,
    };
    assert!(w.layouts.commit(&original, 1, default_rect, true));
    let peer = w.new_space("工作".into(), "clean", false).unwrap();
    let panel = w.panels[0].id;
    assert_eq!(w.layouts.identify(physical.clone()).unwrap(), original);
    assert_eq!(w.layouts.version_count(&original), 0);
    assert!(w.layouts.bind(&physical[0].path, "home"));
    assert!(w.layouts.bind(&physical[1].path, "office"));
    let remapped = w.layouts.identify(physical.clone()).unwrap();
    assert_eq!(remapped.primary().id, "home");
    w.switch(1).unwrap();
    let mut s = Session::from_snapshot(w);
    let desired = Rect {
        x: -1300,
        y: 20,
        w: 410,
        h: 310,
    };
    dispatch::transact(
        &c,
        &mut s,
        &original,
        Command {
            tool: "batch".into(),
            arguments: json!({"commands":[
                {"tool":"switch_workspace","arguments":{"workspace_id":peer}},
                {"tool":"update_panel","arguments":{"panel_id":panel,"rect":desired}}
            ]}),
        },
    )
    .unwrap();
    let mut s: Session = serde_json::from_slice(&serde_json::to_vec(&s).unwrap()).unwrap();
    let display = s.live.layouts.identify(physical.clone()).unwrap();
    let r = s.live.layouts.resolve(&display, panel).unwrap();
    assert_eq!((r.rect, r.monitor_id.as_str()), (desired, "office"));
    assert!(s.undo());
    assert_eq!(s.live.layouts.identify(physical).unwrap(), original);
    assert_eq!(s.live.placement(&original, 1).0, default_rect);
}
#[test]
fn restore_layout_in_cross_space_batch_preserves_live_offline_and_locked_rows() {
    let mut main = topology().primary().clone();
    main.model = "twins".into();
    main.path = "port-a".into();
    let mut other = main.clone();
    other.primary = false;
    other.path = "port-b".into();
    other.dpi = 144;
    other.work.x = -1920;
    other.bounds.x = -1920;
    let mut w = Workspace::default();
    assert!(w.layouts.bind(&main.path, "right"));
    assert!(w.layouts.bind(&other.path, "left"));
    let dual = w
        .layouts
        .identify(vec![main.clone(), other.clone()])
        .unwrap();
    let single = w.layouts.identify(vec![main.clone()]).unwrap();
    let home = Rect {
        x: 128,
        y: 125,
        w: 420,
        h: 300,
    };
    let away = Rect { x: -1110, ..home };
    let locked = Rect { x: 950, ..home };
    let temporary = Rect { y: 560, ..home };
    assert!(w.layouts.commit(&dual, 2, home, true));
    let snapshot = w.layouts.snapshot(w.panels.iter().map(|p| p.id));
    w.spaces.snapshots.insert("home".into(), snapshot);
    assert!(w.layouts.commit(&dual, 1, away, false));
    assert!(w.layouts.commit(&dual, 3, locked, true));
    w.panels[2].locked = true;
    let peer = w.new_space("反向绑定".into(), "clean", false).unwrap();
    let peer_panel = w.panels[0].id;
    assert!(w.layouts.bind(&main.path, "left"));
    assert!(w.layouts.bind(&other.path, "right"));
    w.switch(1).unwrap();
    let original = w.layouts.clone();
    let c = Control {
        layout: true,
        ..Default::default()
    };
    let invoke = |s: &mut Session, tool: &str, arguments| {
        dispatch::transact(
            &c,
            s,
            &single,
            Command {
                tool: tool.into(),
                arguments,
            },
        )
        .unwrap()
    };
    let restart = |s: &Session| {
        let reopened: Session = serde_json::from_slice(&serde_json::to_vec(s).unwrap()).unwrap();
        assert!(reopened.valid());
        reopened
    };
    let mut s = Session::from_snapshot(w);
    invoke(
        &mut s,
        "update_panel",
        json!({"panel_id":2,"rect":temporary}),
    );
    let mut s = restart(&s);
    let b1 = s.live.clone();
    assert_eq!(
        b1.layouts.identify(vec![main.clone(), other]).unwrap(),
        dual
    );
    assert_eq!(b1.placement(&dual, 2), (home, true, false));
    assert_eq!(b1.placement(&single, 2), (temporary, true, false));
    assert!(b1.placement(&single, 1).2);
    invoke(
        &mut s,
        "batch",
        json!({"commands":[
            {"tool":"switch_workspace","arguments":{"workspace_id":peer}},
            {"tool":"update_panel","arguments":{"panel_id":peer_panel,"rect":temporary}},
            {"tool":"switch_workspace","arguments":{"workspace_id":1}},
            {"tool":"restore_layout","arguments":{"name":"home"}}
        ]}),
    );
    let mut s = restart(&s);
    assert_eq!(s.live.placement(&single, 2), (home, true, false));
    assert_eq!(s.live.placement(&single, 1), b1.placement(&single, 1));
    assert_eq!(s.live.placement(&single, 3), (locked, true, false));
    assert!(s.live.panel(3).unwrap().locked);
    assert_eq!(
        s.live.layouts.version_count(&dual),
        original.version_count(&dual)
    );
    for id in 1..=3 {
        assert_eq!(
            s.live.layouts.resolve(&dual, id),
            original.resolve(&dual, id)
        );
    }
    let mut copy = (*s.live).clone();
    copy.switch(peer).unwrap();
    let reversed = copy.layouts.identify(vec![main]).unwrap();
    let placed = copy.layouts.resolve(&reversed, peer_panel).unwrap();
    assert_eq!(
        (placed.monitor_id.as_str(), placed.rect),
        ("left", temporary)
    );
    assert!(s.undo());
    assert_eq!(s.live, b1);
}

#[test]
fn switching_to_ambiguous_import_aborts_the_whole_geometry_batch() {
    let mut a = topology().primary().clone();
    a.model = "twins".into();
    a.path = "first".into();
    let mut b = a.clone();
    b.path = "second".into();
    b.primary = false;
    b.bounds.x = -1920;
    b.work.x = -1920;
    let mut w = Workspace::default();
    let peer = w.new_space("双屏".into(), "clean", false).unwrap();
    let old = w.layouts.identify(vec![a.clone(), b.clone()]).unwrap();
    w.layouts.commit(
        &old,
        w.panels[0].id,
        Rect {
            x: 40,
            y: 30,
            w: 310,
            h: 240,
        },
        true,
    );
    w.switch(1).unwrap();
    a.path = "third".into();
    b.path = "fourth".into();
    let sample = w.layouts.identify(vec![a, b]).unwrap();
    let mut s = Session::from_snapshot(w);
    let initial = s.live.clone();
    let c = Control {
        layout: true,
        ..Default::default()
    };
    let result = dispatch::transact(
        &c,
        &mut s,
        &sample,
        Command {
            tool: "batch".into(),
            arguments: json!({"commands":[
                {"tool":"create_panel","arguments":{"title":"不应提交"}},
                {"tool":"switch_workspace","arguments":{"workspace_id":peer}}
            ]}),
        },
    );
    assert!(result.unwrap_err().contains("显示器"));
    assert!(Arc::ptr_eq(&s.live, &initial) && !s.can_undo());
}
#[test]
fn restore_layout_keeps_the_folded_header_at_the_displayed_position() {
    let c = Control {
        layout: true,
        ..Default::default()
    };
    let t = topology();
    let mut w = Workspace::default();
    w.panels.iter_mut().find(|p| p.id == 1).unwrap().collapsed = true;
    let r = Rect {
        x: 50,
        y: 990,
        w: 330,
        h: 274,
    };
    assert!(w.layouts.commit_folded(&t, 1, r, true, 42));
    let mut s = Session::from_snapshot(w);
    run(&mut s, &c, "snapshot_layout", json!({"name":"fold"})).unwrap();
    run(
        &mut s,
        &c,
        "update_panel",
        json!({"panel_id":1,"rect":{"x":20,"y":50,"w":330,"h":274}}),
    )
    .unwrap();
    run(&mut s, &c, "restore_layout", json!({"name":"fold"})).unwrap();
    let s: Session = serde_json::from_slice(&serde_json::to_vec(&s).unwrap()).unwrap();
    assert!(s.valid());
    let p = s.live.panel(1).unwrap();
    assert_eq!(s.live.display_placement(&t, p).0.y, 990);
    assert_eq!(s.live.placement(&t, 1).0.y, 806);
    let description = resource(&s, &t, "sirius://panels/1").unwrap();
    assert_eq!(description["rect"]["y"], 806);
    assert_eq!(description["display_rect"]["y"], 990);
    assert_eq!(
        description["display_rect"]["h"],
        sirius_render::header_height(96)
    );
}

#[test]
fn named_snapshot_preserves_automatic_hiding_and_explicitly_shown_categories() {
    let c = Control {
        layout: true,
        ..Default::default()
    };
    let t = topology();
    let mut s = Session::default();
    let id = s
        .live
        .panels
        .iter()
        .find(|p| p.hides_when_empty())
        .unwrap()
        .id;
    assert!(s.live.layouts.resolve(&t, id).is_none());
    run(&mut s, &c, "snapshot_layout", json!({"name":"auto"})).unwrap();
    let unchanged = s.live.clone();
    assert!(run(&mut s, &c, "restore_layout", json!({"name":"auto"})).is_err());
    assert!(Arc::ptr_eq(&unchanged, &s.live));
    run(
        &mut s,
        &c,
        "update_panel",
        json!({"panel_id":id,"visible":true}),
    )
    .unwrap();
    run(&mut s, &c, "snapshot_layout", json!({"name":"shown"})).unwrap();
    let mut s: Session = serde_json::from_slice(&serde_json::to_vec(&s).unwrap()).unwrap();
    assert!(s.valid());
    run(&mut s, &c, "restore_layout", json!({"name":"auto"})).unwrap();
    assert!(s.live.layouts.resolve(&t, id).is_none());
    run(&mut s, &c, "restore_layout", json!({"name":"shown"})).unwrap();
    assert!(s.live.layouts.resolve(&t, id).unwrap().visible);
    assert!(s.undo());
    assert!(s.live.layouts.resolve(&t, id).is_none());
}

#[test]
fn restore_layout_preserves_live_references_content_and_other_panels() {
    let c = Control {
        layout: true,
        ..Default::default()
    };
    let mut s = Session::default();
    let t = topology();
    let pos = s.live.placement(&t, 1).0;
    run(&mut s, &c, "snapshot_layout", json!({"name":"A"})).unwrap();
    run(
        &mut s,
        &c,
        "update_panel",
        json!({"panel_id":1,"title":"保留","rect":{"x":100,"y":100,"w":480,"h":380}}),
    )
    .unwrap();
    let extra = run(&mut s, &c, "create_panel", json!({"title":"B"})).unwrap();
    let id = extra["panel_id"].as_u64().unwrap();
    let e = s.live.placement(&t, id);
    run(&mut s, &c, "restore_layout", json!({"name":"A"})).unwrap();
    assert_eq!(s.live.placement(&t, 1).0, pos);
    assert_eq!(s.live.panel(1).unwrap().title, "保留");
    assert_eq!(s.live.placement(&t, id), e);
}
#[test]
fn no_op_requests_do_not_claim_an_undo_and_clients_cannot_bypass_locks() {
    let c = Control {
        layout: true,
        ..Default::default()
    };
    let mut s = Session::default();
    let original = s.live.clone();
    let r = run(
        &mut s,
        &c,
        "create_panel",
        json!({"title":"保留","locked":true}),
    )
    .unwrap();
    let id = &r["panel_id"];
    let live = s.live.clone();
    assert!(
        run(
            &mut s,
            &c,
            "update_panel",
            json!({"panel_id":id,"locked":false})
        )
        .is_err()
    );
    for (name, args) in [
        ("update_panel", json!({"panel_id":id,"title":"保留"})),
        ("switch_workspace", json!({"workspace_id":1})),
        ("organize_desktop_items", json!({"preview":false})),
        (
            "batch",
            json!({"commands":[
                {"tool":"update_panel","arguments":{"panel_id":id,"title":"编辑"}},
                {"tool":"update_panel","arguments":{"panel_id":id,"title":"保留"}}
            ]}),
        ),
    ] {
        assert!(
            run(&mut s, &c, name, args)
                .unwrap_err()
                .contains("没有变更")
        );
        assert!(Arc::ptr_eq(&live, &s.live));
    }
    assert!(s.undo() && !s.can_undo());
    assert_eq!(s.live.panels, original.panels);
}
#[test]
fn layout_history_restores_defaults_without_changing_new_locked_or_deleted_panels() {
    let c = Control {
        layout: true,
        ..Default::default()
    };
    let t = topology();
    let mut s = Session::default();
    let first = s.live.placement(&t, 1);
    let original = s.live.placement(&t, 2);
    let a = Rect {
        x: 85,
        y: 71,
        w: 322,
        h: 241,
    };
    let b = Rect {
        x: 552,
        y: 67,
        w: 348,
        h: 250,
    };
    run(&mut s, &c, "update_panel", json!({"panel_id":1,"rect":a})).unwrap();
    assert_eq!(s.live.layouts.version_count(&t), 2);
    run(&mut s,&c,"batch",json!({"commands":[
        {"tool":"update_panel","arguments":{"panel_id":2,"rect":a}},
        {"tool":"update_panel","arguments":{"panel_id":2,"rect":b,"visible":false,"title":"保留此标题"}},
        {"tool":"create_panel","arguments":{"title":"后来新增"}}
    ]})).unwrap();
    let restored: Session = serde_json::from_slice(&serde_json::to_vec(&s).unwrap()).unwrap();
    let mut v = (*restored.live).clone();
    let later = v.panels.last().unwrap().id;
    let later_at = v.placement(&t, later);
    assert_eq!(v.layouts.version_count(&t), 3);
    assert_eq!(v.placement(&t, 2), (b, false, false));
    v.locked = true;
    assert!(!v.restore_geometry(&t, 1));
    v.locked = false;
    v.panels.iter_mut().find(|p| p.id == 1).unwrap().locked = true;
    let before = v.clone();
    assert!(v.restore_geometry(&t, 2));
    v.finish_layout(&before, &t);
    assert_eq!(v.placement(&t, 1).0, a);
    assert_eq!(v.placement(&t, 2), original);
    assert!(v.layouts.resolve(&t, 2).is_none());
    assert_eq!(v.placement(&t, later), later_at);
    assert_eq!(v.panel(2).unwrap().title, "保留此标题");
    assert!(v.restore_geometry(&t, 1));
    assert_eq!(v.placement(&t, 2), (b, false, false));
    v.remove(2);
    v.panels.iter_mut().find(|p| p.id == 1).unwrap().locked = false;
    assert!(v.restore_geometry(&t, 4));
    assert_eq!(v.placement(&t, 1), first);
    assert!(v.panel(2).is_none() && v.layouts.resolve(&t, 2).is_none());
    assert!(v.valid());
}

#[test]
fn earlier_deletions_preserve_locked_panels_and_defaults_after_history_restore() {
    let t = topology();
    let c = Control {
        layout: true,
        ..Default::default()
    };
    let mut s = Session::default();
    let old_slot = s.live.placement(&t, 2);
    let moved = s.live.placement(&t, 3);
    let locked = s.live.placement(&t, 4);
    run(&mut s,&c,"batch",json!({"commands":[
        {"tool":"update_panel","arguments":{"panel_id":3,"visible":false,"rect":{"x":15,"y":16,"w":410,"h":255}}},
        {"tool":"update_panel","arguments":{"panel_id":4,"locked":true}}
    ]})).unwrap();
    run(&mut s, &c, "delete_panel", json!({"panel_id":2})).unwrap();
    assert_eq!(s.live.layouts.version_count(&t), 2);
    assert_eq!(s.live.placement(&t, 4), locked);
    let mut v: Workspace = serde_json::from_slice(&serde_json::to_vec(&s.live).unwrap()).unwrap();
    let later = v.add("占用空格".into(), Kind::Virtual);
    assert_eq!(v.placement(&t, later), old_slot);
    let before = v.clone();
    assert!(v.restore_geometry(&t, 1));
    v.finish_layout(&before, &t);
    assert_eq!(v.placement(&t, 3), moved);
    assert!(v.layouts.resolve(&t, 3).is_none());
    assert_eq!(v.placement(&t, 4), locked);
    assert_eq!(v.placement(&t, later), old_slot);
    assert!(v.panel(2).is_none());
    assert!(v.valid());
    v.new_space("副本".into(), "default", true).unwrap();
    assert_eq!(v.placement(&t, v.panels[1].id), moved);
    assert_eq!(v.placement(&t, v.panels[2].id), locked);
    assert_eq!(v.placement(&t, v.panels.last().unwrap().id), old_slot);
    assert!(v.valid());
    assert!(s.undo());
    assert!(s.live.panel(2).is_some());
    assert_eq!(s.live.placement(&t, 4), locked);
}

#[test]
fn replacing_a_shared_panel_reuses_its_peer_slot_without_moving_local_panels() {
    let t = topology();
    let mut w = Workspace::default();
    let peer = w.new_space("极简".into(), "clean", false).unwrap();
    w.switch(1).unwrap();
    let shared = w.add("共享".into(), Kind::Virtual);
    w.spaces.shared.insert(shared);
    w.switch(peer).unwrap();
    let slot = w.placement(&t, shared);
    let local = w.add("本地固定".into(), Kind::Virtual);
    w.panels.last_mut().unwrap().locked = true;
    let at = w.placement(&t, local);
    assert!(w.layouts.commit(
        &t,
        shared,
        Rect {
            x: 56,
            y: 42,
            w: 320,
            h: 230
        },
        true
    ));
    assert!(w.layouts.commit(
        &t,
        shared,
        Rect {
            x: 64,
            y: 68,
            w: 320,
            h: 230
        },
        true
    ));
    let versions = w.layouts.version_count(&t);
    w.switch(1).unwrap();
    w.remove_shared(shared);
    let newer = w.add("后续共享".into(), Kind::Virtual);
    w.spaces.shared.insert(newer);
    w.switch(peer).unwrap();
    assert!(w.panel(shared).is_none());
    assert_eq!(w.placement(&t, local), at);
    assert_eq!(w.placement(&t, newer), slot);
    assert_eq!(w.layouts.version_count(&t), versions);
    assert!(w.valid());
}

#[test]
fn rejected_grid_imports_cannot_steal_an_implicit_slot_or_reference_missing_ids() {
    for extra in [json!({"1":1}), json!({"999":22})] {
        let mut doc = serde_json::to_value(Workspace::default()).unwrap();
        doc["layouts"]["default_slots"] = extra;
        let invalid: Workspace = serde_json::from_value(doc).unwrap();
        assert!(!invalid.valid());
    }
}

#[test]
fn inherited_visibility_round_trip_in_batch_preserves_projection_and_other_edits() {
    let t = topology();
    let c = Control {
        layout: true,
        ..Default::default()
    };
    let mut both = t.clone();
    let mut side = both.monitors[0].clone();
    side.id = "side".into();
    side.primary = false;
    side.bounds.x = -1920;
    side.work.x = -1920;
    both.monitors.push(side);
    let mut v = Workspace::default();
    assert!(v.layouts.commit(
        &both,
        1,
        Rect {
            x: 50,
            y: 80,
            w: 312,
            h: 226
        },
        true
    ));
    let mut s = Session::from_snapshot(v);
    let original = s.live.clone();
    let mut args = json!({"commands":[
        {"tool":"update_panel","arguments":{"panel_id":1,"visible":false}},
        {"tool":"update_panel","arguments":{"panel_id":1,"visible":true}}
    ]});
    let mut grid = Session::default();
    let old_grid = grid.live.clone();
    let mut inbox = args.clone();
    for command in inbox["commands"].as_array_mut().unwrap() {
        command["arguments"]["panel_id"] = 8.into();
    }
    assert!(
        run(&mut grid, &c, "batch", inbox)
            .unwrap_err()
            .contains("没有变更")
    );
    assert!(Arc::ptr_eq(&old_grid, &grid.live) && !grid.can_undo());
    assert!(
        run(&mut s, &c, "batch", args.clone())
            .unwrap_err()
            .contains("没有变更")
    );
    assert!(Arc::ptr_eq(&original, &s.live) && !s.can_undo());
    args["commands"][1]["arguments"]["title"] = "保留标题".into();
    run(&mut s, &c, "batch", args).unwrap();
    assert_eq!(s.live.panel(1).unwrap().title, "保留标题");
    assert_eq!(s.live.layouts.version_count(&t), 0);
    assert_eq!(s.live.layouts, original.layouts);
    assert!(s.undo() && !s.can_undo());
}

#[test]
fn geometry_round_trip_in_one_batch_does_not_burn_undo_or_layout_history() {
    let c = Control {
        layout: true,
        ..Default::default()
    };
    let mut s = Session::default();
    let pos = Rect {
        x: 33,
        y: 42,
        w: 312,
        h: 218,
    };
    run(&mut s, &c, "update_panel", json!({"panel_id":1,"rect":pos})).unwrap();
    let unchanged = s.live.clone();
    let r = run(
        &mut s,
        &c,
        "batch",
        json!({"commands":[
            {"tool":"update_panel","arguments":{"panel_id":1,"rect":Rect{x:621,..pos}}},
            {"tool":"update_panel","arguments":{"panel_id":1,"rect":pos}}
        ]}),
    );
    assert!(r.unwrap_err().contains("没有变更"));
    assert!(Arc::ptr_eq(&unchanged, &s.live));
    assert!(s.undo() && !s.can_undo());
}

#[test]
fn named_snapshot_capacity_can_be_reclaimed_with_one_undoable_batch() {
    let c = Control {
        layout: true,
        ..Default::default()
    };
    let mut s = Session::default();
    for i in 0..16 {
        run(
            &mut s,
            &c,
            "snapshot_layout",
            json!({"name":format!("办公 {i}")}),
        )
        .unwrap();
    }
    let full = s.live.clone();
    let id = full.spaces.id;
    let extra = json!({"name":"新布局"});
    let denial = run(&mut s, &c, "snapshot_layout", extra.clone()).unwrap_err();
    assert!(denial.contains("16") && denial.contains("delete_layout_snapshot"));
    assert!(Arc::ptr_eq(&s.live, &full));
    let args = json!({"name":"办公 2","workspace_id":id});
    let replace = json!({"commands":[
        {"tool":"delete_layout_snapshot","arguments":args},
        {"tool":"snapshot_layout","arguments":extra}
    ]});
    let result = run(&mut s, &c, "batch", replace).unwrap();
    assert_eq!(result[0]["deleted"], true);
    assert_eq!(result[1]["saved"], true);
    assert_eq!(s.live.spaces.snapshots.len(), 16);
    assert!(s.live.spaces.snapshots.contains_key("新布局"));
    assert!(!s.live.spaces.snapshots.contains_key("办公 2"));
    assert_eq!(s.live.layouts, full.layouts);
    let mut reopened: Session = serde_json::from_slice(&serde_json::to_vec(&s).unwrap()).unwrap();
    assert!(reopened.valid());
    run(&mut reopened, &c, "undo_last_transaction", json!({})).unwrap();
    assert_eq!(reopened.live, full);
}

#[test]
fn named_snapshot_delete_is_exact_authorized_and_scoped_to_the_active_workspace() {
    let mut c = Control {
        layout: true,
        ..Default::default()
    };
    let mut s = Session::default();
    let home = s.live.spaces.id;
    let name = " 研发 & HQ ";
    run(&mut s, &c, "snapshot_layout", json!({"name":name})).unwrap();
    let copy = run(
        &mut s,
        &c,
        "create_workspace",
        json!({"name":"副本","copy_current":true}),
    )
    .unwrap()["workspace_id"]
        .as_u64()
        .unwrap();
    let before = s.live.clone();
    assert_ne!(home, copy);
    assert!(before.spaces.snapshots.contains_key(name));
    let args = json!({"name":name,"workspace_id":copy});
    let delete = json!({"tool":"delete_layout_snapshot","arguments":args});
    c.layout = false;
    c.widgets = true;
    assert!(run(&mut s, &c, "delete_layout_snapshot", args.clone()).is_err());
    assert!(run(&mut s, &c, "batch", json!({"commands":[delete]})).is_err());
    c.layout = true;
    for bad in [
        json!({"name":name}),
        json!({"name":name,"workspace_id":home}),
        json!({"name":name.trim(),"workspace_id":copy}),
        json!({"name":name.to_lowercase(),"workspace_id":copy}),
        json!({"name":name,"workspace_id":copy,"all":true}),
    ] {
        assert!(run(&mut s, &c, "delete_layout_snapshot", bad).is_err());
    }
    let switch = json!({"tool":"switch_workspace","arguments":{"workspace_id":home}});
    for commands in [json!([switch, delete]), json!([delete, delete])] {
        assert!(run(&mut s, &c, "batch", json!({"commands":commands})).is_err());
        assert!(Arc::ptr_eq(&s.live, &before));
    }
    assert_eq!(
        run(&mut s, &c, "delete_layout_snapshot", args).unwrap()["deleted"],
        true
    );
    assert!(s.live.spaces.snapshots.is_empty());
    let mut original = (*s.live).clone();
    original.switch(home).unwrap();
    assert!(original.spaces.snapshots.contains_key(name));
    assert!(s.undo());
    assert_eq!(s.live, before);
}

#[test]
#[ignore = "Real pipe and writer on an isolated non-input desktop with a temporary profile"]
fn named_snapshot_pipe_audits_and_replays_without_deleting_a_restored_copy() -> Result<(), String> {
    crate::isolated::IsolatedDesktop::new().run(|| {
        let tmp = tempfile::tempdir().map_err(|e| e.to_string())?;
        let root = tmp.path().join("profile");
        let desktop = tmp.path().join("empty");
        std::fs::create_dir(&desktop).map_err(|e| e.to_string())?;
        let mut app = crate::diagnostic::make_app(root.clone(), &desktop)?;
        app.hidden = true;
        app.topo = topology();
        let token = app.control.diagnostic_session(app.sink.clone())?;
        let request = |app: &mut App, input: Value| -> Result<Value, String> {
            let token = token.clone();
            let job = std::thread::spawn(move || sirius_ipc::request(&token, &input));
            crate::diagnostic::pump(app, Duration::from_secs(10), |_| job.is_finished())?;
            job.join().map_err(|_| "管道客户端异常")?
        };
        let name = " 项目 & 归档 ";
        let query = json!({"tool":"get_topology_and_layout","arguments":{}});
        let save = json!({"tool":"snapshot_layout","arguments":{
            "name":name,"expected_revision":0,"operation_id":"snapshot-create"
        }});
        assert_eq!(request(&mut app, save)?["revision"], 1);
        app.control.layout = false;
        let current = request(&mut app, query.clone())?;
        assert_eq!(current["data"]["snapshots"], json!([name]));
        let delete = json!({"tool":"delete_layout_snapshot","arguments":{
            "name":name,"workspace_id":current["data"]["workspace_id"],
            "expected_revision":current["revision"],"operation_id":"snapshot-delete"
        }});
        assert_eq!(request(&mut app, delete.clone())?["ok"], false);
        app.control.layout = true;
        let mut stale = delete.clone();
        stale["arguments"]["expected_revision"] = 0.into();
        assert_eq!(request(&mut app, stale)?["ok"], false);
        assert_eq!(request(&mut app, query.clone())?, current);
        let receipt = request(&mut app, delete.clone())?;
        assert_eq!(receipt["revision"], 2);
        assert_eq!(receipt["data"]["deleted"], true);
        assert_eq!(
            request(&mut app, query.clone())?["data"]["snapshots"],
            json!([])
        );
        let mut conflict = delete.clone();
        conflict["arguments"]["name"] = "另一个".into();
        assert_eq!(request(&mut app, conflict)?["ok"], false);
        let undo = json!({"tool":"undo_last_transaction","arguments":{
            "expected_revision":2,"operation_id":"snapshot-undo"
        }});
        assert_eq!(request(&mut app, undo)?["revision"], 3);
        assert_eq!(request(&mut app, delete.clone())?, receipt);
        app.control.layout = false;
        assert_eq!(request(&mut app, delete.clone())?["ok"], false);
        let restored = request(&mut app, query)?;
        assert_eq!(restored["revision"], 3);
        assert_eq!(restored["data"], current["data"]);
        app.shutdown()?;

        let (store, loaded) = Store::<Session>::open(root).map_err(|e| e.to_string())?;
        assert_eq!(loaded.revision, 3);
        let session = loaded.value.unwrap();
        assert!(session.live.spaces.snapshots.contains_key(name));
        assert_eq!(session.history.events.len(), 3);
        assert_eq!(session.history.events[1].tool, "delete_layout_snapshot");
        assert!(
            !serde_json::to_string(&session.history)
                .unwrap()
                .contains(name)
        );
        let hash = digest(&serde_json::to_vec(&delete).unwrap());
        assert_eq!(
            session.history.replay(&digest(b"snapshot-delete"), &hash)?,
            Some(receipt)
        );
        store.close().map_err(|e| e.to_string())
    })
}

#[test]
fn committed_operation_replay_is_exact_even_after_restart() {
    let mut h = History::default();
    h.record(
        "create_panel",
        digest(b"op"),
        digest(b"request"),
        success(123, json!({"panel_id":91})),
    );
    let serialized = serde_json::to_string(&h).unwrap();
    let restored: History = serde_json::from_str(&serialized).unwrap();
    assert_eq!(
        restored
            .replay(&digest(b"op"), &digest(b"request"))
            .unwrap()
            .unwrap()["revision"],
        123
    );
    assert!(restored.replay(&digest(b"op"), &digest(b"other")).is_err());
}

#[test]
fn locked_workspace_rejects_panel_and_widget_creation_without_geometry() {
    let c = Control {
        layout: true,
        widgets: true,
        ..Default::default()
    };
    let mut w = Workspace::default();
    w.locked = true;
    let mut s = Session::from_snapshot(w);
    let before = s.live.clone();
    assert!(run(&mut s, &c, "create_panel", json!({"title": "未授权面板"})).is_err());
    assert!(run(&mut s, &c, "upsert_widget_content", card()).is_err());
    assert!(Arc::ptr_eq(&before, &s.live));
    assert!(!s.can_undo());
}

#[test]
fn specialized_media_and_calendar_panels_round_trip_through_control_and_undo() {
    let c = Control {
        layout: true,
        widgets: true,
        ..Default::default()
    };
    let mut s = Session::default();
    let old_count = s.live.panels.len();

    let media = run(
        &mut s,
        &c,
        "create_panel",
        json!({"title": "音乐播放器", "kind": "media_player"}),
    )
    .unwrap();
    let media_id = media["panel_id"].as_u64().unwrap();
    let media_doc = resource(&s, &topology(), &format!("sirius://panels/{media_id}")).unwrap();
    assert_eq!(media_doc["type"], "MediaPlayerPanel");

    let cal = run(
        &mut s,
        &c,
        "create_panel",
        json!({"title": "日程表", "kind": "calendar"}),
    )
    .unwrap();
    let cal_id = cal["panel_id"].as_u64().unwrap();
    let cal_doc = resource(&s, &topology(), &format!("sirius://panels/{cal_id}")).unwrap();
    assert_eq!(cal_doc["type"], "CalendarPanel");

    // Widget upserts must never overwrite specialized applet panels
    let mut takeover = card();
    takeover["panel_id"] = media_id.into();
    assert!(run(&mut s, &c, "upsert_widget_content", takeover).is_err());
    let mut takeover_cal = card();
    takeover_cal["panel_id"] = cal_id.into();
    assert!(run(&mut s, &c, "upsert_widget_content", takeover_cal).is_err());

    // Invalid kind is rejected cleanly
    assert!(
        run(
            &mut s,
            &c,
            "create_panel",
            json!({"title": "Bad", "kind": "folder"})
        )
        .is_err()
    );

    // Undo cleanly removes calendar panel
    assert_eq!(s.live.panels.len(), old_count + 2);
    run(&mut s, &c, "undo_last_transaction", json!({})).unwrap();
    assert_eq!(s.live.panels.len(), old_count + 1);
    assert!(s.live.panel(cal_id).is_none());
    assert!(s.live.panel(media_id).is_some());
}
