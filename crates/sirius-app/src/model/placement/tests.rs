use super::*;
use sirius_index::{Rule, RuleKind};
use std::fs;

struct Desktop {
    root: tempfile::TempDir,
    files: Vec<Entry>,
}
impl Desktop {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let files = ["z.txt", "b.txt", "c.txt", "a.txt", "d.txt"].map(|name| {
            let path = root.path().join(name);
            fs::write(&path, name).unwrap();
            Entry::read(&path).unwrap()
        });
        Self {
            root,
            files: files.into(),
        }
    }
    fn rows(&self, s: &Workspace, id: Id) -> Vec<Row> {
        let root = self.root.path().to_owned();
        let catalog = Catalog::from([(
            root.clone(),
            self.files.iter().cloned().map(Arc::new).collect(),
        )]);
        classify(s, &[root], &catalog, true)
            .0
            .remove(&id)
            .unwrap_or_default()
    }
}
fn names(rows: &[Row]) -> Vec<&str> {
    rows.iter().map(|r| r.entry.name.as_str()).collect()
}
fn sample() -> (Desktop, Workspace, Id, Id) {
    let d = Desktop::new();
    let mut w = Workspace::default();
    w.new_space("软件分类".into(), "clean", false).unwrap();
    let inbox = w.panels[0].id;
    w.panels[0].title = "日常应用".into();
    let dev = w.add("开发".into(), Kind::Virtual);
    (d, w, inbox, dev)
}

#[test]
fn legacy_assignments_are_never_implicitly_on_top_and_survive_unpin() {
    let (d, mut w, _, dev) = sample();
    w.pin(dev, vec![d.files[0].clone(), d.files[1].clone()]);
    let legacy = serde_json::to_value(&w).unwrap();
    assert!(legacy["panels"][1].get("top").is_none());
    assert!(legacy["panels"][1].get("order").is_none());
    let mut w: Workspace = serde_json::from_value(legacy).unwrap();
    let prior = d.rows(&w, dev);
    assert_eq!(names(&prior), ["b.txt", "z.txt"]);
    assert!(prior.iter().all(|r| r.assigned && !r.pinned));
    w.panels[1].set_top(&d.files[0], true);
    assert_eq!(names(&d.rows(&w, dev)), ["z.txt", "b.txt"]);
    w.panels[1].set_top(&d.files[0], false);
    assert_eq!(names(&d.rows(&w, dev)), names(&prior));
    assert_eq!(w.pins.len(), 2);
    w.reset_items(dev, &[Arc::new(d.files[0].clone())]);
    assert_eq!(names(&d.rows(&w, dev)), ["b.txt"]);
}

#[test]
fn automatic_rows_survive_reordering_without_capturing_rules() {
    let (d, mut w, inbox, dev) = sample();
    let rows = d.rows(&w, inbox);
    assert_eq!(names(&rows), ["a.txt", "b.txt", "c.txt", "d.txt", "z.txt"]);
    w.place_items(
        inbox,
        vec![d.files[2].clone(), d.files[0].clone()],
        Some(1),
        &rows,
    )
    .unwrap();
    assert_eq!(
        names(&d.rows(&w, inbox)),
        ["a.txt", "c.txt", "z.txt", "b.txt", "d.txt"]
    );
    assert!(w.pins.is_empty());
    let before = w.clone();
    w.place_items(inbox, vec![d.files[2].clone()], Some(1), &d.rows(&w, inbox))
        .unwrap();
    assert_eq!(before, w);
    w.panels[0].set_top(&d.files[0], true);
    assert_eq!(names(&d.rows(&w, inbox))[0], "z.txt");
    w.panels[0].set_top(&d.files[0], false);
    assert_eq!(names(&d.rows(&w, inbox))[2], "z.txt");
    w.rules.push(Rule {
        panel: dev,
        kind: RuleKind::Prefix,
        pattern: "c.".into(),
    });
    assert_eq!(names(&d.rows(&w, dev)), ["c.txt"]);
}

#[test]
fn group_move_inserts_below_top_rows_and_round_trips_with_undo() {
    let (d, mut w, inbox, dev) = sample();
    w.pin(dev, vec![d.files[0].clone(), d.files[2].clone()]);
    w.panels[1].set_top(&d.files[0], true);
    let mut session = Session::from_snapshot(w.clone());
    let base = session.live.clone();
    w.place_items(dev, vec![d.files[1].clone()], Some(0), &d.rows(&w, dev))
        .unwrap();
    assert_eq!(names(&d.rows(&w, dev)), ["z.txt", "b.txt", "c.txt"]);
    assert_eq!(w.panels[1].sort, Sort::Manual);
    assert!(session.commit(&base, w).unwrap());
    let mut session: Session =
        serde_json::from_slice(&serde_json::to_vec(&session).unwrap()).unwrap();
    let mut copy = (*session.live).clone();
    assert_eq!(names(&d.rows(&copy, dev)), ["z.txt", "b.txt", "c.txt"]);
    copy.place_items(inbox, vec![d.files[0].clone()], None, &d.rows(&copy, inbox))
        .unwrap();
    assert!(d.rows(&copy, inbox)[0].pinned);
    assert_eq!(names(&d.rows(&copy, dev)), ["b.txt", "c.txt"]);
    assert!(session.undo());
    assert_eq!(names(&d.rows(&session.live, dev)), ["z.txt", "c.txt"]);
    for e in &d.files {
        assert_eq!(fs::read_to_string(&e.path).unwrap(), e.name);
    }
}

#[test]
fn a_dragged_block_keeps_its_order_when_limited_by_the_top_section() {
    let (d, mut w, _, dev) = sample();
    w.pin(
        dev,
        vec![d.files[1].clone(), d.files[2].clone(), d.files[4].clone()],
    );
    w.panels[1].set_top(&d.files[1], true);
    w.panels[1].set_top(&d.files[2], true);
    w.place_items(
        dev,
        vec![d.files[0].clone(), d.files[3].clone()],
        Some(0),
        &d.rows(&w, dev),
    )
    .unwrap();
    assert_eq!(
        names(&d.rows(&w, dev)),
        ["b.txt", "c.txt", "z.txt", "a.txt", "d.txt"]
    );
}

#[test]
fn explicit_sort_can_return_to_manual_order_and_repair_preserves_slot() {
    let (d, mut w, _, dev) = sample();
    w.place_items(dev, vec![d.files[0].clone(), d.files[1].clone()], None, &[])
        .unwrap();
    assert_eq!(names(&d.rows(&w, dev)), ["z.txt", "b.txt"]);
    w.panels[1].sort = Sort::Name;
    assert_eq!(names(&d.rows(&w, dev)), ["b.txt", "z.txt"]);
    w.panels[1].sort = Sort::Manual;
    w.replace_item(dev, &d.files[0].path, d.files[2].clone())
        .unwrap();
    assert_eq!(names(&d.rows(&w, dev)), ["c.txt", "b.txt"]);
}
