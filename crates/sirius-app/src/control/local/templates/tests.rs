use super::*;

fn recipe() -> Template {
    Template {
        format: Format::Workflow,
        on_enter: Some("ide".into()),
        on_checklist_complete: Some("report".into()),
    }
}

// Register ordinary inert fixture bytes. No native process is launched here.
fn registered(dir: &Path) -> Control {
    let mut c = Control::default();
    for id in ["ide", "report"] {
        let path = dir.join(format!("{id}.exe"));
        if !path.exists() {
            fs::write(&path, b"fixture").unwrap();
        }
        let action = Action::register(path, Some(dir.to_owned())).unwrap();
        c.actions.insert(id.into(), action);
    }
    c
}

#[test]
fn round_trip_preserves_only_event_ids_and_requires_fresh_registration() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let path = root.join("工作流.json");
    let mut c = registered(root);
    c.token = "test-session-value".into();
    c.grants.insert(1, Grant::authorize(root).unwrap());
    c.bind_workflow((1, false), Some("ide".into()));
    c.bind_workflow((1, true), Some("report".into()));
    let saved = c.capture_template(1);
    assert_eq!(saved, recipe());
    sirius_storage::export(&path, 1, &saved).unwrap();
    let original = fs::read_to_string(&path).unwrap();
    assert!(!original.contains(".exe") && !original.contains("test-session-value"));
    assert!(!original.contains(root.file_name().unwrap().to_str().unwrap()));
    assert!(sirius_storage::export(&path, 2, &saved).is_err());
    assert_eq!(fs::read_to_string(&path).unwrap(), original);
    let decoded: Template = sirius_storage::import(&path).unwrap();
    assert_eq!(saved, decoded);
    let w = Workspace::default();
    let mut fresh = Control::default();
    let target = fresh.workflow_target(&w);
    assert!(
        fresh
            .apply_template(&w, target, decoded, |_| panic!("missing grant"))
            .is_err()
    );
    assert!(fresh.actions.is_empty() && fresh.grants.is_empty() && fresh.workflows.is_empty());
    fs::write(&path, original.replace("report", "other")).unwrap();
    assert!(sirius_storage::import::<Template>(&path).is_err());
}

#[test]
fn applying_both_slots_requires_a_single_local_review_and_cancels_stale_prompts() {
    let temp = tempfile::tempdir().unwrap();
    let mut c = registered(temp.path());
    let w = Workspace::default();
    let target = c.workflow_target(&w);
    c.bind_workflow((1, false), Some("report".into()));
    c.bind_workflow((2, true), Some("ide".into()));
    c.workspace_changed(&w, true, 3);
    c.workflow_receipt(3, true);
    let original = c.workflows.clone();
    c.apply_template(&w, target, recipe(), |shown| {
        assert!(shown.contains("report → ide"));
        assert!(shown.contains("ide.exe") && shown.contains("report.exe"));
        assert!(shown.contains(&temp.path().display().to_string()));
        false
    })
    .unwrap();
    assert_eq!(c.workflows, original);
    assert_eq!(c.workflow_queue.len(), 1);
    c.apply_template(&w, target, recipe(), |_| true).unwrap();
    assert!(c.workflow_queue.is_empty());
    assert_eq!(c.capture_template(1), recipe());
    assert_eq!(c.workflows[&(2, true)], "ide");
    let mut single = c.capture_template(1);
    single.on_enter = None;
    c.apply_template(&w, target, single, |_| true).unwrap();
    assert!(!c.workflows.contains_key(&(1, false)));
    c.forget_action("report");
    assert!(!c.has_workflow(1));
    assert!(c.has_workflow(2));
}

#[test]
fn stale_context_unknown_second_action_and_invalid_templates_never_partially_bind() {
    let temp = tempfile::tempdir().unwrap();
    let mut c = registered(temp.path());
    let mut w = Workspace::default();
    let target = c.workflow_target(&w);
    let no_prompt = |_: &str| -> bool { panic!("unexpected confirmation") };
    w.spaces.id = 2;
    assert!(c.apply_template(&w, target, recipe(), no_prompt).is_err());
    w.spaces.id = 1;
    w.spaces.document = Some(10);
    assert!(c.apply_template(&w, target, recipe(), no_prompt).is_err());
    w.spaces.document = None;
    c.generation += 1;
    assert!(c.apply_template(&w, target, recipe(), no_prompt).is_err());
    let target = c.workflow_target(&w);
    c.forget_action("report");
    assert!(c.apply_template(&w, target, recipe(), no_prompt).is_err());
    assert!(c.workflows.is_empty());
    let mut v = serde_json::to_value(recipe()).unwrap();
    v["executable"] = json!("ignored.exe");
    assert!(serde_json::from_value::<Template>(v).is_err());
    let mut invalid = recipe();
    invalid.on_checklist_complete = None;
    for id in [
        None,
        Some(String::new()),
        Some("exe /flag".into()),
        Some("x".repeat(65)),
    ] {
        invalid.on_enter = id;
        assert!(!invalid.valid());
    }
}
