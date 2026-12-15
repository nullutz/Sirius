use super::*;

#[test]
fn extended_query_matches_current_handles_for_subdirectories_and_links() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let path = root.join("条目 🟢.txt");
    fs::write(&path, b"example").unwrap();
    fs::hard_link(&path, root.join("linked.txt")).unwrap();
    fs::create_dir(root.join("目录")).unwrap();
    fs::write(root.join("DesKTOP.Ini"), b"meta").unwrap();
    let mut actual = Snapshot::new();
    let dir = open(root).unwrap();
    let (volume, _) = file_identity(&dir).unwrap();
    visit(root, &dir, volume, |name, item| {
        let mut checked = Entry::read(&item.path).unwrap();
        assert_eq!(checked.path_bound, !checked.is_dir);
        // The batched directory record does not include the link count.
        checked.path_bound = false;
        assert!(item.same_snapshot(&checked));
        assert!(item.id.is_some());
        actual.insert(name, item);
        true
    })
    .unwrap();
    assert_eq!(actual.len(), 3);
    assert!(actual[std::ffi::OsStr::new("目录")].is_dir);
    assert_eq!(
        actual[std::ffi::OsStr::new("linked.txt")].id,
        actual[std::ffi::OsStr::new("条目 🟢.txt")].id
    );
}

fn row(name: &str, flags: u32) -> Vec<u8> {
    let mut bytes = vec![0u8; 256];
    let units: Vec<u8> = name.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let attr = offset_of!(FILE_ID_EXTD_DIR_INFO, FileAttributes);
    let length = offset_of!(FILE_ID_EXTD_DIR_INFO, FileNameLength);
    let id = offset_of!(FILE_ID_EXTD_DIR_INFO, FileId);
    bytes[attr..attr + 4].copy_from_slice(&flags.to_le_bytes());
    bytes[length..length + 4].copy_from_slice(&(units.len() as u32).to_le_bytes());
    bytes[id..id + 16].copy_from_slice(&42u128.to_le_bytes());
    bytes[NAME..NAME + units.len()].copy_from_slice(&units);
    bytes
}

#[test]
fn synthetic_cloud_entry_needs_no_file_open_and_cannot_request_a_thumbnail() {
    let dir = tempfile::tempdir().unwrap();
    for flag in [
        FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS,
        FILE_ATTRIBUTE_OFFLINE,
        FILE_ATTRIBUTE_RECALL_ON_OPEN,
        FILE_ATTRIBUTE_UNPINNED,
        FILE_ATTRIBUTE_REPARSE_POINT,
    ] {
        let mut seen = 0;
        let bytes = row("offline.png", flag.0);
        assert!(
            decode(&bytes, dir.path(), 17, &mut |_, item| {
                assert!(item.icon_revision().type_icon_only);
                assert_eq!(item.id, Some(format!("{:016x}-{:032x}", 17, 42)));
                assert_eq!(item.path, dir.path().join("offline.png"));
                seen += 1;
                true
            })
            .unwrap()
        );
        assert_eq!(seen, 1);
    }
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[test]
fn malformed_pages_force_a_new_sequence() {
    let invalid = |bytes: &[u8]| decode(bytes, Path::new("unused"), 17, &mut |_, _| true).is_err();
    for name in ["", "..\\outside", "nested/file", "truncated\0.txt"] {
        assert!(invalid(&row(name, 0)));
    }
    let template = row("first", 0);
    assert!(invalid(&template[..NAME]));
    for (offset, value) in [
        (0, 3u32),
        (0, 8),
        (0, 256),
        (0, u32::MAX),
        (offset_of!(FILE_ID_EXTD_DIR_INFO, FileNameLength), 3),
        (offset_of!(FILE_ID_EXTD_DIR_INFO, FileNameLength), u32::MAX),
        (offset_of!(FILE_ID_EXTD_DIR_INFO, FileId), 0),
    ] {
        let mut bytes = template.clone();
        bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
        assert!(invalid(&bytes));
    }
}
