use super::*;
use sirius_index::{Rule, RuleKind};
use std::fs;

fn file(root: &Path, name: &str) -> Entry {
    let path = root.join(name);
    fs::write(&path, b"unchanged").unwrap();
    Entry::read(&path).unwrap()
}

fn view(live: Workspace, roots: &[&Path], entries: &[Entry]) -> Index {
    let mut files = Catalog::new();
    for entry in entries {
        files
            .entry(entry.path.parent().unwrap().to_owned())
            .or_default()
            .push(Arc::new(entry.clone()));
    }
    let desktop = roots.iter().map(|d| d.to_path_buf()).collect::<Vec<_>>();
    let (rows, _) = classify(&live, &desktop, &files, true);
    let rows = rows.into_iter().filter(|(id, _)| live.group(*id)).collect();
    Index {
        live: Arc::new(live),
        salt: [1; 32],
        rows,
    }
}

#[test]
fn queries_page_shortcuts_and_require_l2_even_for_discovery_of_names() {
    let d = tempfile::tempdir().unwrap();
    let ctrl = Control::default();
    for tool in [
        "list_desktop_items",
        "search_desktop_items",
        "move_desktop_items",
        "reorder_desktop_items",
        "pin_desktop_items",
        "unpin_desktop_items",
        "reset_desktop_items",
    ] {
        assert!(ctrl.authorize(tool).is_err());
    }
    let entries = ["项目 A.LNK", "项目 B.url", "项目 C.txt"].map(|name| file(d.path(), name));
    let mut index = view(Workspace::default(), &[d.path()], &entries);
    let page = index
        .query(&json!({"query":"项目","match":"prefix","kind":"shortcut","limit":1}))
        .unwrap();
    assert_eq!(page["total"], 2);
    assert_eq!(page["next_offset"], 1);
    assert_eq!(page["items"][0]["alias"], "项目 A");
    assert!(!page.to_string().contains("path"));
    assert!(
        !page
            .to_string()
            .contains(&d.path().file_name().unwrap().to_string_lossy().to_string())
    );
    let next = index
        .query(&json!({"panel_title":"应用程序","pinned":false,"offset":1}))
        .unwrap();
    assert_eq!(next["items"][0]["name"], "项目 B.url");
    assert!(next["next_offset"].is_null());
    for (query, mode, count) in [
        ("项目 A", "exact", 1),
        ("项目 a", "exact", 0),
        ("a.lnk", "suffix", 1),
        ("目 c", "contains", 1),
        ("项目 C", "exact", 0),
    ] {
        assert_eq!(
            index.query(&json!({"query":query,"match":mode})).unwrap()["total"],
            count
        );
    }
    let id = index.item_id(&entries[0]);
    index.salt = [2; 32];
    assert_ne!(index.item_id(&entries[0]), id);
}

#[test]
fn duplicate_names_need_identity_and_matching_aliases_are_not_prioritized() {
    let d = tempfile::tempdir().unwrap();
    let other = tempfile::tempdir().unwrap();
    let entries = [
        file(d.path(), "研发.lnk"),
        file(other.path(), "研发.lnk"),
        file(other.path(), "研发"),
    ];
    let index = view(Workspace::default(), &[d.path(), other.path()], &entries);
    let hits = index
        .query(&json!({"query":"研发","match":"exact"}))
        .unwrap();
    assert_eq!(hits["total"], 3);
    let mut args = json!({"workspace_id":index.live.spaces.id,"preview":false,
        "items":[{"name":"研发","target_panel_title":"图片"}]});
    assert!(index.change(&args, "move_desktop_items").is_err());
    args["items"][0]["source_panel_title"] = "应用程序".into();
    assert!(index.change(&args, "move_desktop_items").is_err());
    args["items"][0]["item_id"] = index.item_id(&entries[1]).into();
    let next = index
        .change(&args, "move_desktop_items")
        .unwrap()
        .edit
        .unwrap();
    assert_eq!(next.pins.len(), 1);
    assert_eq!(next.pins[0].item.path, entries[1].path);
    let duplicate = args["items"][0].clone();
    args["items"].as_array_mut().unwrap().push(duplicate);
    args["items"][1]["name"] = "研发.lnk".into();
    assert!(index.change(&args, "move_desktop_items").is_err());
}

#[test]
fn move_is_atomic_reversible_and_never_changes_files_or_rules() {
    let d = tempfile::tempdir().unwrap();
    let entries = ["当前.txt", "当前副本.txt", "代码.rs"].map(|name| file(d.path(), name));
    let mut live = Workspace::default();
    let target = live.add(" 研发 ".into(), Kind::Virtual);
    live.rules.push(Rule {
        panel: 1,
        kind: RuleKind::Prefix,
        pattern: "当前".into(),
    });
    let index = view(live, &[d.path()], &entries);
    let mut args = json!({"workspace_id":index.live.spaces.id,"preview":true,"items":[
        {"name":"当前.txt","source_panel_id":1,"target_panel_title":" 研发 "},
        {"name":"代码.rs","target_panel_id":2}]});
    let preview = index.change(&args, "move_desktop_items").unwrap();
    assert!(preview.edit.is_none());
    assert_eq!(preview.data["count"], 2);
    assert_eq!(preview.data["changes_files"], false);
    args["preview"] = false.into();
    let next = index
        .change(&args, "move_desktop_items")
        .unwrap()
        .edit
        .unwrap();
    assert_eq!(next.pins.len(), 2);
    assert!(
        next.pins
            .iter()
            .any(|p| p.panel == target && p.item.path == entries[0].path)
    );
    assert!(
        next.pins
            .iter()
            .any(|p| p.panel == 2 && p.item.path == entries[2].path)
    );
    assert_eq!(next.rules, index.live.rules);
    let mut s = Session::from_snapshot((*index.live).clone());
    assert!(s.commit(&s.live.clone(), next.clone()).unwrap());
    assert!(s.undo());
    assert_eq!(s.live, index.live);
    let moved = view(next, &[d.path()], &entries);
    let unpin = json!({"workspace_id":index.live.spaces.id,"preview":false,
        "items":[{"name":"当前.txt","source_panel_id":target}]});
    let release = moved.change(&unpin, "reset_desktop_items").unwrap();
    assert_eq!(release.data["items"][0]["target_panel_id"], 1);
    assert_eq!(release.edit.unwrap().pins.len(), 1);
    args["items"][1]["name"] = "代码".into();
    assert!(index.change(&args, "move_desktop_items").is_err());
    assert!(index.live.pins.is_empty());
    for entry in entries {
        assert_eq!(fs::read(entry.path).unwrap(), b"unchanged");
    }
}

#[test]
fn external_assignments_keep_identity_and_reset_drops_only_the_reference() {
    let d = tempfile::tempdir().unwrap();
    let mut live = Workspace::default();
    let e = file(d.path(), "asset.zip");
    live.pin(1, vec![e.clone()]);
    live.pins[0].item.path_bound = true;
    let index = view(live, &[], std::slice::from_ref(&e));
    let mut args = json!({"workspace_id":index.live.spaces.id,"preview":false,
        "items":[{"name":"asset.zip","target_panel_id":2}]});
    let next = index
        .change(&args, "move_desktop_items")
        .unwrap()
        .edit
        .unwrap();
    assert!(next.pins[0].item.path_bound);
    let moved = view(next, &[], std::slice::from_ref(&e));
    args["items"][0]
        .as_object_mut()
        .unwrap()
        .remove("target_panel_id");
    let result = moved.change(&args, "reset_desktop_items").unwrap();
    assert!(result.data["items"][0]["target_panel_id"].is_null());
    assert!(result.edit.unwrap().pins.is_empty());
    assert!(e.path.exists());
}

#[test]
fn reordering_and_unpinning_do_not_assign_or_reset_a_group() {
    let d = tempfile::tempdir().unwrap();
    let entries = ["a.txt", "b.txt", "c.txt", "d.txt"].map(|n| file(d.path(), n));
    let mut live = Workspace::default();
    let target = live.add("开发".into(), Kind::Virtual);
    live.pin(target, vec![entries[0].clone(), entries[3].clone()]);
    let index = view(live, &[d.path()], &entries);
    let ws = index.live.spaces.id;
    let args = json!({"workspace_id":ws,"preview":false,"items":[
        {"name":"d.txt","position":0},{"name":"c.txt","position":0}
    ]});
    let moved = index.change(&args, "reorder_desktop_items").unwrap();
    for i in 0..2 {
        assert_eq!(moved.data["items"][i]["position"], 0);
        assert_eq!(moved.data["items"][i]["assigned"], i == 0);
    }
    let after = view(moved.edit.unwrap(), &[d.path()], &entries);
    let pin =
        json!({"workspace_id":ws,"preview":false,"items":[{"name":"a.txt"},{"name":"b.txt"}]});
    let pinned = after.change(&pin, "pin_desktop_items").unwrap();
    let top = view(pinned.edit.unwrap(), &[d.path()], &entries);
    assert_eq!(
        top.query(&json!({"assigned":false,"pinned":true})).unwrap()["total"],
        1
    );
    let unpinned = top.change(&pin, "unpin_desktop_items").unwrap();
    assert_eq!(unpinned.data["items"][0]["target_panel_id"], target);
    assert_eq!(unpinned.data["items"][0]["position"], 1);
    assert!(unpinned.data["items"][0]["assigned"].as_bool().unwrap());
    assert_eq!(&unpinned.edit.unwrap(), &*after.live);
}

#[test]
fn refuses_wrong_workspace_locked_mirrored_ambiguous_and_replaced_items() {
    let d = tempfile::tempdir().unwrap();
    let e = file(d.path(), "test.txt");
    let mut live = Workspace::default();
    live.add("同名".into(), Kind::Virtual);
    live.add("同名".into(), Kind::Virtual);
    live.add("镜像".into(), Kind::Folder(d.path().to_owned()));
    live.panels[0].locked = true;
    let index = view(live, &[d.path()], std::slice::from_ref(&e));
    let mut args = json!({"workspace_id":index.live.spaces.id,"preview":true,
        "items":[{"name":"test.txt"}]});
    for title in ["应用程序", "镜像", "同名", "不存在"] {
        args["items"][0]["target_panel_title"] = title.into();
        assert!(index.change(&args, "move_desktop_items").is_err());
    }
    args["items"][0]["target_panel_title"] = "图片".into();
    assert!(index.change(&args, "move_desktop_items").is_ok());
    args["workspace_id"] = 999.into();
    assert!(index.change(&args, "move_desktop_items").is_err());
    args["workspace_id"] = index.live.spaces.id.into();
    fs::rename(&e.path, d.path().join("original")).unwrap();
    fs::write(&e.path, b"new").unwrap();
    assert!(index.change(&args, "move_desktop_items").is_err());
    let mut stale = (*index.live).clone();
    stale.pin(3, vec![e.clone()]);
    let replacement = Entry::read(&e.path).unwrap();
    let newer = view(stale, &[d.path()], std::slice::from_ref(&replacement));
    args["items"][0]["item_id"] = index.item_id(&e).into();
    assert!(newer.change(&args, "move_desktop_items").is_err());
    args["items"][0]["item_id"] = newer.item_id(&replacement).into();
    assert!(newer.change(&args, "move_desktop_items").is_err());
}
