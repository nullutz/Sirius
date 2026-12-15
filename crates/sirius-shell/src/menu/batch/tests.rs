use super::*;
use std::{fs, os::windows::process::CommandExt, path::PathBuf};

fn samples(root: &Path) -> Vec<Arc<Entry>> {
    let files = [
        root.join("文件 1.txt"),
        root.join("目录 2"),
        root.join("3 & 4.txt"),
    ];
    fs::write(&files[0], "first").unwrap();
    fs::create_dir(&files[1]).unwrap();
    fs::write(&files[2], "third").unwrap();
    files
        .iter()
        .map(|path| Arc::new(Entry::read(path).unwrap()))
        .collect()
}

#[test]
fn unsupported_selections_never_become_single_item_menus() {
    let root = tempfile::tempdir().unwrap();
    let items = samples(root.path());
    let mut unknown = (*items[0]).clone();
    unknown.id = None;
    let unknown = Arc::new(unknown);
    let other = root.path().join("目录 2").join("elsewhere");
    fs::write(&other, "separate").unwrap();
    let other = Arc::new(Entry::read(&other).unwrap());
    assert!(MenuSelection::new(vec![]).is_err());
    assert!(MenuSelection::new(vec![unknown.clone()]).is_ok());
    assert!(MenuSelection::new(vec![unknown, items[1].clone()]).is_err());
    assert!(MenuSelection::new(vec![items[0].clone(), other]).is_err());
    assert!(MenuSelection::new(vec![items[0].clone(); 2]).is_err());
    assert!(MenuSelection::new(vec![items[0].clone(); MenuSelection::LIMIT + 1]).is_err());
    // Reject device and stream names before touching the filesystem.
    for folder in [r"\\.\pipe", r"C:\folder:stream", r"C:\folder\.."] {
        let batch = items
            .iter()
            .map(|item| {
                let mut child = (**item).clone();
                child.path = Path::new(folder).join(&child.name);
                Arc::new(child)
            })
            .collect();
        assert!(MenuSelection::new(batch).is_err(), "{folder}");
    }
}

#[test]
fn count_mismatch_truncation_unknown_fields_or_tail_reject_the_whole_packet() {
    let root = tempfile::tempdir().unwrap();
    let selection = MenuSelection::new(samples(root.path())).unwrap();
    let wire = selection.encode().unwrap();
    assert_eq!(MenuSelection::decode(&wire[..], 3).unwrap().0, selection.0);
    for count in [0, 1, 2, 4, usize::MAX] {
        assert!(MenuSelection::decode(&wire[..], count).is_err());
    }
    for n in [0, 1, wire.len() / 2, wire.len() - 1] {
        assert!(MenuSelection::decode(&wire[..n], 3).is_err());
    }
    let extra = [&wire[..], b"\n"].concat();
    assert!(MenuSelection::decode(extra.as_slice(), 3).is_err());
    let mut value: serde_json::Value = serde_json::from_slice(&wire).unwrap();
    value[0]["extra"] = serde_json::json!(true);
    let extra = serde_json::to_vec(&value).unwrap();
    assert!(MenuSelection::decode(extra.as_slice(), 3).is_err());
    assert!(MenuSelection::decode(io::repeat(0), 3).is_err());
}

#[test]
fn replacing_any_selected_item_before_invocation_cancels_the_batch() {
    for changed in 0..3 {
        let root = tempfile::tempdir().unwrap();
        let items = samples(root.path());
        let original = items[changed].path.clone();
        let packet = MenuSelection::new(items).unwrap().encode().unwrap();
        let request = Request::Many(MenuSelection::decode(&packet[..], 3).unwrap());
        assert!(
            request
                .check(|_| panic!("valid selection rejected"))
                .unwrap()
        );
        // Simulate waiting for the user's choice without constructing a popup.
        fs::rename(&original, root.path().join("original")).unwrap();
        if changed == 1 {
            fs::create_dir(&original).unwrap();
        } else {
            fs::write(&original, "other").unwrap();
        }
        let mut warned = false;
        let permitted = request
            .check(|_| {
                warned = true;
                Ok(())
            })
            .unwrap();
        assert!(warned && !permitted);
        assert!(original.exists() && root.path().join("original").exists());
    }
}

#[test]
#[ignore = "Windows Shell IDataObject for temporary items on a non-input desktop. No context menu."]
fn native_folder_receives_every_selected_file_and_directory() {
    crate::dragdrop::cross_process::private_sta(|| {
        let root = tempfile::tempdir().unwrap();
        let selection = MenuSelection::new(samples(root.path())).unwrap();
        selection.verify().unwrap();
        let children = Children::bind(&selection).unwrap();
        // Use the exact parent and child PIDLs passed to GetUIObjectOf,
        // asking for CF_HDROP instead of binding a third-party menu.
        let data = children
            .object::<windows::Win32::System::Com::IDataObject>(HWND::default())
            .unwrap();
        let paths = crate::dragdrop::paths(&data).unwrap();
        assert_eq!(
            paths,
            selection
                .0
                .iter()
                .map(|e| e.path.clone())
                .collect::<Vec<_>>()
        );
        selection.verify().unwrap();
        for (expected, actual) in selection.0.iter().zip(&paths) {
            expected.identity().verify(actual).unwrap();
        }
    });
}

#[test]
#[ignore = "Transfer a bounded batch to a private test child over stdin. No menu or verbs."]
fn private_stdin_transfers_all_128_rows_and_does_not_leak() {
    const CHILD: &str = "SIRIUS_TEST_MENU_PIPE";
    let handle_flags = |handle| {
        let mut flags = 0;
        unsafe { GetHandleInformation(HANDLE(handle), &mut flags).unwrap() };
        flags
    };
    if std::env::var_os(CHILD).is_some() {
        let batch = MenuSelection::receive(MenuSelection::LIMIT).unwrap();
        assert_eq!(
            handle_flags(io::stdin().as_raw_handle()) & HANDLE_FLAG_INHERIT.0,
            0
        );
        for (i, item) in batch.0.iter().enumerate() {
            assert_eq!(item.name, format!("item-{i}-{}.txt", "x".repeat(80)));
        }
        batch.verify().unwrap();
        return;
    }
    let root = tempfile::tempdir().unwrap();
    let items = (0..MenuSelection::LIMIT)
        .map(|i| {
            let path: PathBuf = root.path().join(format!("item-{i}-{}.txt", "x".repeat(80)));
            fs::write(&path, i.to_string()).unwrap();
            Arc::new(Entry::read(&path).unwrap())
        })
        .collect();
    let wire = MenuSelection::new(items).unwrap().encode().unwrap();
    assert!(wire.len() > 32768);
    let reader = send(wire).unwrap();
    assert_eq!(
        handle_flags(reader.as_raw_handle()) & HANDLE_FLAG_INHERIT.0,
        0
    );
    let result = Command::new(std::env::current_exe().unwrap())
        .creation_flags(CREATE_NO_WINDOW.0)
        .args([
            "--exact",
            "menu::batch::tests::private_stdin_transfers_all_128_rows_and_does_not_leak",
            "--ignored",
        ])
        .env(CHILD, "1")
        .stdin(reader)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(String::from_utf8_lossy(&result.stdout).contains("1 passed"));
}
