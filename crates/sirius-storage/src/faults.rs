//! Test-only boundaries in the real writer. A separate process is killed by
//! the parent while blocked on a chosen boundary; no Drop code runs there.
use super::*;
use std::{
    cell::RefCell,
    env,
    os::windows::fs::OpenOptionsExt,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

const PREFIX: &str = "Sirius-Storage-Kill-";
const CHILD: &str = "SIRIUS_STORAGE_TEST_ROOT";

enum Action {
    Full,
    Pause(PathBuf),
    Rewrite(Vec<u8>),
    WriteHistory(u64, Vec<u8>),
    SubstitutePending,
}
thread_local! {
    static FAULT: RefCell<Option<(String, String, Action)>> = const { RefCell::new(None) };
}
fn inject(name: &str, phase: &str, action: Action) {
    FAULT.set(Some((name.into(), phase.into(), action)));
}
pub(super) fn probe(path: &Path, phase: &str) -> io::Result<()> {
    let name = path.file_name().unwrap().to_string_lossy();
    let hit = FAULT.with_borrow(|f| {
        f.as_ref()
            .is_some_and(|(n, p, _)| p == phase && name.starts_with(n))
    });
    if !hit {
        return Ok(());
    }
    match FAULT.take().unwrap().2 {
        Action::Full => Err(io::Error::from_raw_os_error(112)), // Windows ERROR_DISK_FULL
        Action::Rewrite(bytes) => fs::write(path, bytes),
        Action::WriteHistory(id, bytes) => {
            fs::write(history(path.parent().unwrap().parent().unwrap(), id), bytes)
        }
        Action::SubstitutePending => {
            let pending = fs::read_dir(path.parent().unwrap())?
                .filter_map(Result::ok)
                .find(|e| e.path().extension().is_some_and(|s| s == "pending"))
                .unwrap()
                .path();
            fs::rename(&pending, path.with_extension("moved"))?;
            fs::write(pending, b"foreign content")
        }
        Action::Pause(root) => {
            File::create_new(root.join("paused"))?;
            thread::sleep(Duration::from_secs(30));
            panic!("parent did not terminate worker")
        }
    }
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
struct Layout {
    panels: Vec<(i32, i32, u32, u32)>,
    receipt: String,
}
impl Validate for Layout {
    fn valid(&self) -> bool {
        !self.panels.is_empty() && !self.receipt.is_empty()
    }
}
fn layout(n: i32) -> Layout {
    Layout {
        panels: vec![(-1700 + n, 84, 410, 302), (354, -n, 240, 530)],
        receipt: format!("operation-{n}"),
    }
}
type Profile = Store<Layout>;
fn seed(root: &Path) -> io::Result<()> {
    let (mut s, _) = Profile::open(root.to_owned())?;
    s.save(1, &layout(1))?;
    s.save(2, &layout(2))?;
    s.close()
}
fn head(root: &Path) -> PathBuf {
    root.join("workspaces/default.json")
}
fn history(root: &Path, n: u64) -> PathBuf {
    root.join("history").join(format!("{n:020}.json"))
}
fn assert_no_pending(root: &Path) -> io::Result<()> {
    for dir in ["workspaces", "history", "recovery"] {
        for e in fs::read_dir(root.join(dir))? {
            let name = e?.file_name().to_string_lossy().into_owned();
            assert!(
                !name.ends_with(".pending") || name.starts_with("interrupted-"),
                "{name}"
            );
        }
    }
    Ok(())
}

#[test]
#[ignore = "invoked only by the termination test"]
fn interrupt_worker() -> io::Result<()> {
    let Some(root) = env::var_os(CHILD) else {
        eprintln!("SKIPPED standalone worker, invoked by termination_boundaries");
        return Ok(());
    };
    let root = PathBuf::from(root);
    assert_eq!(root.parent(), Some(env::temp_dir().as_path()));
    assert!(
        root.file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with(PREFIX)
    );
    let spec = fs::read_to_string(root.join("boundary"))?;
    let parts = spec.split('|').collect::<Vec<_>>();
    let _lease = lease(&root)?;
    inject(parts[0], parts[1], Action::Pause(root.clone()));
    match parts[2] {
        "rescue" => Profile::rescue(&root, &layout(9))?,
        "repair" => {
            let (mut store, loaded) = Profile::open(root)?;
            assert!(loaded.recovered);
            store.save(loaded.revision + 1, &loaded.value.unwrap())?;
        }
        "save" => Profile::open(root)?.0.save(3, &layout(3))?,
        _ => panic!("unknown fixture"),
    }
    panic!("did not reach {spec}")
}

fn kill_at(root: &Path, spec: &str) -> io::Result<()> {
    fs::write(root.join("boundary"), spec)?;
    let mut child = Command::new(env::current_exe()?)
        .args([
            "--ignored",
            "--exact",
            "faults::interrupt_worker",
            "--test-threads=1",
            "--nocapture",
        ])
        .env(CHILD, root)
        .stdout(Stdio::null())
        .spawn()?;
    let end = Instant::now() + Duration::from_secs(15);
    let paused = root.join("paused");
    while !paused.exists() {
        if let Some(status) = child.try_wait()? {
            panic!("worker exited before {spec} ({status})");
        }
        if Instant::now() > end {
            let _ = child.kill();
            let _ = child.wait();
            panic!("worker timeout before {spec}");
        }
        thread::sleep(Duration::from_millis(5));
    }
    let conflict = lease(root);
    child.kill()?;
    assert!(!child.wait()?.success());
    assert_eq!(conflict.unwrap_err().kind(), io::ErrorKind::WouldBlock);
    Ok(())
}

#[test]
fn termination_boundaries() -> io::Result<()> {
    for spec in [
        "session.lock|partial|save",
        "00000000000000000002.json|partial|save",
        "00000000000000000002.json|verified|save",
        "00000000000000000002.json|published|save",
        "default.json|partial|save",
        "default.json|before_flush|save",
        "default.json|verified|save",
        "default.json|published|save",
        "damaged-|before_flush|repair",
        "damaged-|published|repair",
        "default.json|verified|repair",
        "default.json|published|repair",
        "default.json|verified|rescue",
        "default.json|published|rescue",
    ] {
        let tmp = tempfile::Builder::new().prefix(PREFIX).tempdir()?;
        let root = tmp.path();
        seed(root)?;
        if !spec.ends_with("|save") {
            fs::write(head(root), b"damaged")?;
        }
        if spec.ends_with("|rescue") {
            fs::write(history(root, 1), b"damaged")?;
        }
        kill_at(root, spec)?;
        let _lease = lease(root)?;
        if spec == "default.json|verified|rescue" {
            assert!(Profile::open(root.into()).is_err());
            assert_eq!(fs::read(head(root))?, b"damaged");
            Profile::rescue(root, &layout(9))?;
        }
        let (mut store, loaded) = Profile::open(root.into())?;
        let expected = if spec.ends_with("|rescue") {
            9
        } else if spec.ends_with("|repair") {
            1
        } else if spec == "default.json|published|save" {
            3
        } else {
            2
        };
        assert_eq!(loaded.value, Some(layout(expected)), "{spec}");
        if spec.ends_with("|save") {
            assert!(loaded.unclean, "{spec}");
        }
        if !spec.ends_with("|save") {
            let copies = fs::read_dir(root.join("recovery"))?
                .filter_map(Result::ok)
                .filter(|e| e.file_name().to_string_lossy().starts_with("damaged-"))
                .collect::<Vec<_>>();
            assert_eq!(copies.len(), 1, "{spec}");
            assert_eq!(fs::read(copies[0].path())?, b"damaged");
        }
        assert_no_pending(root)?;
        store.save(loaded.revision + 1, &layout(10))?;
        store.close()?;
        let (store, next) = Profile::open(root.into())?;
        assert_eq!(next.value, Some(layout(10)));
        assert!(!next.unclean && !next.recovered);
        store.close()?;
    }
    Ok(())
}

#[test]
fn disk_full_preserves_committed_head_and_allows_retry() -> io::Result<()> {
    for target in ["00000000000000000002.json", "default.json"] {
        for phase in ["partial", "before_flush", "verified"] {
            let temp = tempfile::tempdir()?;
            let root = temp.path();
            seed(root)?;
            let old = fs::read(head(root))?;
            let (mut store, _) = Profile::open(root.into())?;
            inject(target, phase, Action::Full);
            assert_eq!(
                store.save(3, &layout(3)).unwrap_err().raw_os_error(),
                Some(112)
            );
            assert_eq!(old, fs::read(head(root))?);
            assert_no_pending(root)?;
            store.save(3, &layout(3))?;
            store.close()?;
            assert_eq!(fs::read(history(root, 2))?, old);
            assert_eq!(import::<Layout>(&head(root))?, layout(3));
        }
    }
    Ok(())
}

#[test]
fn disk_full_during_recovery_and_session_start() -> io::Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    seed(root)?;
    inject("session.lock", "partial", Action::Full);
    assert!(Profile::open(root.into()).is_err());
    assert_no_pending(root)?;
    fs::write(head(root), b"damaged")?;
    inject("damaged-", "before_flush", Action::Full);
    assert!(Profile::open(root.into()).is_err());
    assert_eq!(fs::read(head(root))?, b"damaged");
    assert_no_pending(root)?;
    let (mut s, restored) = Profile::open(root.into())?;
    assert_eq!(restored.value, Some(layout(1)));
    inject("default.json", "verified", Action::Full);
    assert!(s.save(restored.revision + 1, &layout(1)).is_err());
    assert_eq!(fs::read(head(root))?, b"damaged");
    assert_eq!(import::<Layout>(&history(root, 1))?, layout(1));
    s.save(restored.revision + 1, &layout(1))?;
    s.close()
}

#[test]
fn real_windows_sharing_violation_keeps_old_version() -> io::Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    seed(root)?;
    let (mut store, _) = Profile::open(root.into())?;
    let lock = File::options().read(true).share_mode(1).open(head(root))?;
    let err = store.save(3, &layout(3)).unwrap_err();
    assert!(matches!(err.raw_os_error(), Some(5 | 32)), "{err}");
    assert_eq!(import::<Layout>(&head(root))?, layout(2));
    assert_no_pending(root)?;
    drop(lock);
    store.save(3, &layout(3))?;
    store.close()
}

#[test]
fn writer_rechecks_after_slow_stage_on_save_and_rescue() -> io::Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    seed(root)?;
    let (mut s, _) = Profile::open(root.into())?;
    let alien = encode(20, &layout(20))?;
    inject("default.json", "verified", Action::Rewrite(alien.clone()));
    assert!(s.save(3, &layout(3)).is_err());
    assert_eq!(fs::read(head(root))?, alien);
    s.close()?;
    for path in [head(root), history(root, 1), history(root, 2)] {
        fs::write(path, b"broken")?;
    }
    inject("default.json", "verified", Action::Rewrite(alien.clone()));
    assert!(Profile::rescue(root, &layout(6)).is_err());
    assert_eq!(fs::read(head(root))?, alien);
    assert_no_pending(root)
}

#[test]
fn retention_cannot_count_equal_length_corruption_with_restored_timestamps() -> io::Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let (mut store, _) = Profile::open(root.into())?;
    for rev in 1..=14 {
        store.save(rev, &layout(rev as i32))?;
    }
    // Histories 2..=13 have just been checked. Simulate a sync/restore
    // tool preserving size and timestamps while corrupting eight of them.
    for id in 6..=13 {
        let path = history(root, id);
        let meta = fs::metadata(&path)?;
        fs::write(&path, vec![b'!'; meta.len() as usize])?;
        File::options()
            .write(true)
            .open(&path)?
            .set_modified(meta.modified()?)?;
        assert_eq!(meta.modified()?, fs::metadata(&path)?.modified()?);
    }
    store.save(15, &layout(15))?;
    store.close()?;
    let valid: Vec<_> = (2..=14)
        .filter(|id| import::<Layout>(&history(root, *id)).is_ok())
        .collect();
    assert_eq!(valid, [2, 3, 4, 5, 14]);
    for id in 6..=13 {
        assert!(fs::read(history(root, id))?.iter().all(|b| *b == b'!'));
    }
    Ok(())
}

#[test]
fn save_does_not_publish_if_predecessor_changes_during_staging() -> io::Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    seed(root)?;
    let (mut store, _) = Profile::open(root.into())?;
    let old = fs::read(head(root))?;
    inject(
        "default.json",
        "verified",
        Action::WriteHistory(2, b"damaged".to_vec()),
    );
    assert!(store.save(3, &layout(3)).is_err());
    assert_eq!(fs::read(head(root))?, old);
    assert_no_pending(root)?;
    store.close()
}

#[test]
fn new_committed_history_cannot_silently_supersede_a_successful_save() -> io::Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    seed(root)?;
    let (mut store, _) = Profile::open(root.into())?;
    let old = fs::read(head(root))?;
    let newer = encode(17, &layout(17))?;
    inject(
        "default.json",
        "verified",
        Action::WriteHistory(17, newer.clone()),
    );
    assert!(store.save(3, &layout(3)).is_err());
    assert_eq!(fs::read(head(root))?, old);
    assert_eq!(fs::read(history(root, 17))?, newer);
    store.close()?;
    let (store, loaded) = Profile::open(root.into())?;
    assert_eq!(loaded.value, Some(layout(17)));
    assert!(loaded.recovered);
    store.close()
}

#[test]
fn before_publish_external_head_or_history_wins_without_data_loss() -> io::Result<()> {
    for in_history in [false, true] {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path();
        seed(root)?;
        let (mut store, _) = Profile::open(root.into())?;
        let replacement = encode(8, &layout(8))?;
        let action = if in_history {
            Action::WriteHistory(8, replacement.clone())
        } else {
            Action::Rewrite(replacement.clone())
        };
        inject("default.json", "before_publish", action);
        assert!(store.save(3, &layout(3)).is_err());
        assert_no_pending(root)?;
        let replaced = if in_history {
            assert_eq!(import::<Layout>(&head(root))?, layout(2));
            history(root, 8)
        } else {
            head(root)
        };
        assert_eq!(fs::read(replaced)?, replacement);
        store.close()?;
        let (store, loaded) = Profile::open(root.into())?;
        assert_eq!(loaded.value, Some(layout(8)));
        assert_eq!(loaded.recovered, in_history);
        store.close()?;
    }
    Ok(())
}

#[test]
fn interrupted_save_can_repair_a_damaged_same_numbered_backup() -> io::Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    seed(root)?;
    let (mut store, _) = Profile::open(root.into())?;
    inject("default.json", "verified", Action::Full);
    assert!(store.save(3, &layout(3)).is_err());
    store.close()?;
    let old = fs::read(head(root))?;
    let path = history(root, 2);
    assert_eq!(fs::read(&path)?, old);
    let bad = b"damaged";
    fs::write(&path, bad)?;
    let (mut store, loaded) = Profile::open(root.into())?;
    assert_eq!(loaded.value, Some(layout(2)));
    inject("damaged-", "before_flush", Action::Full);
    assert!(store.save(3, &layout(3)).is_err());
    assert_eq!(fs::read(&path)?, bad);
    assert_eq!(fs::read(head(root))?, old);
    store.save(3, &layout(3))?;
    assert_eq!(fs::read(path)?, old);
    assert_eq!(
        fs::read(root.join(format!("recovery/damaged-{}.json", hex(&fingerprint(bad)))))?,
        bad
    );
    store.close()?;
    let (store, loaded) = Profile::open(root.into())?;
    assert_eq!(loaded.value, Some(layout(3)));
    store.close()
}

#[test]
fn never_repair_conflicting_or_unknown_history() -> io::Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    seed(root)?;
    let (mut store, _) = Profile::open(root.into())?;
    let old = fs::read(head(root))?;
    let mut future: Document = serde_json::from_slice(&old)?;
    future.schema += 1;
    for data in [
        encode(2, &layout(9))?,
        encode(5, &layout(5))?,
        serde_json::to_vec(&future)?,
        br#"{"schema":2,"unknown":true}"#.to_vec(),
    ] {
        fs::write(history(root, 2), &data)?;
        assert!(store.save(3, &layout(3)).is_err());
        assert_eq!(fs::read(head(root))?, old);
        assert_eq!(fs::read(history(root, 2))?, data);
    }
    store.close()
}

#[test]
fn recovered_save_does_not_reuse_the_lost_head_after_damage_to_latest_history() -> io::Result<()> {
    for missing in [true, false] {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path();
        seed(root)?;
        let (mut store, _) = Profile::open(root.into())?;
        store.save(3, &layout(3))?;
        store.close()?;
        if missing {
            fs::remove_file(head(root))?;
        } else {
            fs::write(head(root), b"cut off")?;
        }
        fs::write(history(root, 2), b"cut off too")?;
        let (mut store, loaded) = Profile::open(root.into())?;
        assert_eq!(loaded.value, Some(layout(1)));
        assert!(store.save(3, &layout(9)).is_err());
        store.save(loaded.revision + 1, &layout(9))?;
        store.close()?;
        let (store, loaded) = Profile::open(root.into())?;
        assert_eq!(loaded.value, Some(layout(9)));
        assert!(loaded.revision > 3);
        assert_eq!(fs::read(history(root, 2))?, b"cut off too");
        store.close()?;
    }
    Ok(())
}

#[test]
fn external_rescue_after_losing_the_head_reserves_the_missing_revision() -> io::Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    seed(root)?;
    fs::remove_file(head(root))?;
    fs::write(history(root, 1), b"damaged")?;
    let snapshot = root.join("snapshots/manual.json");
    export(&snapshot, 1, &layout(9))?;
    let value = import::<Layout>(&snapshot)?;
    inject("default.json", "before_flush", Action::Full);
    assert_eq!(
        Profile::rescue(root, &value).unwrap_err().raw_os_error(),
        Some(112)
    );
    assert!(!head(root).exists());
    assert_no_pending(root)?;
    Profile::rescue(root, &value)?;
    let (store, loaded) = Profile::open(root.into())?;
    assert_eq!(loaded.value, Some(value));
    assert!(
        loaded.revision > 2,
        "rescue reused revision {}",
        loaded.revision
    );
    assert_eq!(fs::read(history(root, 1))?, b"damaged");
    store.close()
}

#[test]
fn restored_windows_history_with_changed_extension_case_is_not_an_empty_profile() -> io::Result<()>
{
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    seed(root)?;
    let old = fs::read(history(root, 1))?;
    fs::remove_file(history(root, 1))?;
    fs::remove_file(head(root))?;
    let backup = history(root, 1).with_extension("JsOn");
    fs::write(&backup, &old)?;
    let (mut store, loaded) = Profile::open(root.into())?;
    assert_eq!(loaded.value, Some(layout(1)));
    assert!(loaded.recovered);
    inject("default.json", "before_publish", Action::Full);
    assert_eq!(
        store
            .save(loaded.revision + 1, &layout(3))
            .unwrap_err()
            .raw_os_error(),
        Some(112)
    );
    assert_eq!(fs::read(&backup)?, old);
    assert!(!head(root).exists());
    store.save(loaded.revision + 1, &layout(3))?;
    store.close()?;
    let (mut store, reloaded) = Profile::open(root.into())?;
    assert_eq!(reloaded.value, Some(layout(3)));
    for n in 4..=18 {
        store.save(n, &layout(n as i32))?;
    }
    assert_eq!(store.backups()?.len(), KEEP + 1);
    assert_eq!(fs::read(&backup)?, old);
    store.close()
}

#[test]
fn a_restored_uppercase_history_blocks_stale_writes_and_manual_rescue() -> io::Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    seed(root)?;
    let (mut store, _) = Profile::open(root.into())?;
    let newer = history(root, 8).with_extension("JSON");
    fs::write(&newer, encode(8, &layout(8))?)?;
    assert!(store.save(3, &layout(3)).is_err());
    assert_eq!(import::<Layout>(&head(root))?, layout(2));
    store.close()?;
    fs::write(head(root), b"damage")?;
    for path in [history(root, 1), history(root, 2)] {
        fs::write(path, b"damage")?;
    }
    assert!(Profile::rescue(root, &layout(9)).is_err());
    let (store, loaded) = Profile::open(root.into())?;
    assert_eq!(loaded.value, Some(layout(8)));
    assert_eq!(import::<Layout>(&newer)?, layout(8));
    store.close()
}

#[test]
fn unusable_history_filenames_cannot_exhaust_a_healthy_head() -> io::Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    seed(root)?;
    for id in [u64::MAX - 2, u64::MAX - 1, u64::MAX] {
        fs::write(history(root, id), b"damaged")?;
    }
    let (mut store, loaded) = Profile::open(root.into())?;
    assert_eq!(loaded.revision, 2);
    store.save(3, &layout(3))?;
    assert_eq!(fs::read(history(root, u64::MAX))?, b"damaged");
    store.close()
}

#[test]
fn rejected_save_must_not_delete_a_replacement_pending_file() -> io::Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    seed(root)?;
    let (mut store, _) = Profile::open(root.into())?;
    inject("default.json", "flushed", Action::SubstitutePending);
    assert!(store.save(3, &layout(3)).is_err());
    assert_eq!(import::<Layout>(&head(root))?, layout(2));
    assert!(!head(root).with_extension("moved").exists());
    assert_no_pending(root)?;
    inject("default.json", "before_publish", Action::SubstitutePending);
    assert!(store.save(3, &layout(3)).is_err());
    assert_eq!(import::<Layout>(&head(root))?, layout(2));
    assert_eq!(
        import::<Layout>(&head(root).with_extension("moved"))?,
        layout(3)
    );
    assert!(
        fs::read_dir(root.join("workspaces"))?
            .filter_map(Result::ok)
            .any(|e| fs::read(e.path()).is_ok_and(|data| data == b"foreign content"))
    );
    store.close()
}

#[test]
fn recheck_history_covers_automatic_repair_and_manual_rescue() -> io::Result<()> {
    for rescue in [false, true] {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path();
        seed(root)?;
        fs::write(head(root), b"damaged")?;
        let replacement = encode(1, &layout(11))?;
        inject(
            "default.json",
            "verified",
            Action::WriteHistory(1, replacement.clone()),
        );
        if rescue {
            fs::write(history(root, 1), b"damaged")?;
            assert!(Profile::rescue(root, &layout(3)).is_err());
        } else {
            let (mut store, loaded) = Profile::open(root.into())?;
            assert!(loaded.recovered);
            assert!(
                store
                    .save(loaded.revision + 1, &loaded.value.unwrap())
                    .is_err()
            );
            store.close()?;
        }
        assert_eq!(fs::read(head(root))?, b"damaged");
        assert_eq!(fs::read(history(root, 1))?, replacement);
        let (store, loaded) = Profile::open(root.into())?;
        assert_eq!(loaded.value, Some(layout(11)));
        store.close()?;
    }
    Ok(())
}

#[test]
fn unrelated_session_file_survives_open_and_close() -> io::Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    seed(root)?;
    let marker = root.join("recovery/session.lock");
    fs::write(&marker, b"unrelated user backup")?;
    assert!(Profile::open(root.into()).is_err());
    assert_eq!(fs::read(&marker)?, b"unrelated user backup");
    fs::remove_file(&marker)?;
    let (store, _) = Profile::open(root.into())?;
    fs::write(&marker, b"other data")?;
    assert!(store.close().is_err());
    assert_eq!(fs::read(marker)?, b"other data");
    Ok(())
}

#[test]
fn damaged_files_never_displace_good_history_or_win_by_name() -> io::Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let (mut s, _) = Profile::open(root.into())?;
    for n in 1..=14 {
        s.save(n, &layout(n as i32))?;
    }
    // Only versions 2..6 remain valid. Extra damaged entries must neither
    // be counted against the retention minimum nor deleted as valid history.
    for id in 7..=13 {
        fs::write(history(root, id), b"broken")?;
    }
    fs::write(history(root, 17), encode(3, &layout(47))?)?;
    s.save(15, &layout(15))?;
    s.close()?;
    for id in 2..=6 {
        assert_eq!(import::<Layout>(&history(root, id))?, layout(id as i32));
    }
    for id in 7..=13 {
        assert_eq!(fs::read(history(root, id))?, b"broken");
    }
    fs::write(head(root), b"truncated")?;
    let (mut s, loaded) = Profile::open(root.into())?;
    assert_eq!(loaded.value, Some(layout(14)));
    assert_eq!(loaded.revision, 17);
    assert!(s.save(17, &layout(17)).is_err());
    s.save(18, &layout(18))?;
    s.close()?;
    assert_eq!(import::<Layout>(&history(root, 17))?, layout(47));
    Ok(())
}

#[test]
fn stale_head_and_damaged_revision_cannot_rewind_the_writer() -> io::Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    seed(root)?;
    let (mut s, _) = Profile::open(root.into())?;
    s.save(3, &layout(3))?;
    s.close()?;
    let old = fs::read(history(root, 1))?;
    fs::write(head(root), &old)?;
    let (mut s, loaded) = Profile::open(root.into())?;
    assert_eq!(loaded.value, Some(layout(2)));
    assert!(loaded.recovered);
    assert_eq!(fs::read(s.recovery_head.as_ref().unwrap())?, old);
    s.save(loaded.revision + 1, &layout(4))?;
    s.save(41, &layout(41))?;
    s.close()?;
    let mut d: Document = serde_json::from_slice(&fs::read(head(root))?)?;
    d.digest.clear();
    fs::write(head(root), serde_json::to_vec(&d)?)?;
    let (mut s, loaded) = Profile::open(root.into())?;
    assert_eq!(loaded.value, Some(layout(4)));
    assert_eq!(loaded.revision, 41);
    assert!(s.save(41, &layout(41)).is_err());
    s.save(42, &layout(42))?;
    s.close()
}

#[test]
fn pending_collision_never_replays_or_moves_unrelated_files() -> io::Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    seed(root)?;
    let unowned = root.join("workspaces/default.notes.pending");
    fs::write(&unowned, b"keep")?;
    let pending = root.join("workspaces/default.42.17.pending");
    let receipt = encode(99, &layout(99))?;
    fs::write(&pending, &receipt)?;
    let old = root.join("recovery/interrupted-0-default.42.17.pending");
    fs::write(&old, b"older interrupted write")?;
    let (s, loaded) = Profile::open(root.into())?;
    assert!(loaded.unclean && !loaded.recovered);
    assert_eq!(loaded.value, Some(layout(2)));
    assert_eq!(fs::read(&unowned)?, b"keep");
    assert_eq!(fs::read(old)?, b"older interrupted write");
    assert_eq!(
        fs::read(root.join("recovery/interrupted-1-default.42.17.pending"))?,
        receipt
    );
    assert!(!pending.exists());
    s.close()?;
    let (s, loaded) = Profile::open(root.into())?;
    assert!(!loaded.unclean);
    s.close()
}

#[test]
fn migration_retains_exact_legacy_bytes_and_prevents_downgrade() -> io::Result<()> {
    #[derive(Serialize, Deserialize)]
    struct Legacy {
        x: i32,
    }
    impl Validate for Legacy {
        const SCHEMA: u32 = 0;
        fn valid(&self) -> bool {
            true
        }
    }
    #[derive(Serialize, Deserialize)]
    struct Current {
        x: i32,
        #[serde(default)]
        workspace: String,
    }
    impl Validate for Current {
        const SCHEMA: u32 = 2;
        fn valid(&self) -> bool {
            self.workspace.len() < 64
        }
    }
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let (mut legacy, _) = Store::<Legacy>::open(root.into())?;
    legacy.save(4, &Legacy { x: -749 })?;
    legacy.close()?;
    let old = fs::read(head(root))?;
    let (mut s, loaded) = Store::<Current>::open(root.into())?;
    let mut v = loaded.value.unwrap();
    assert_eq!(v.x, -749);
    assert!(v.workspace.is_empty());
    v.workspace = "研究".into();
    inject("default.json", "before_flush", Action::Full);
    assert!(s.save(5, &v).is_err());
    assert_eq!(fs::read(head(root))?, old);
    s.save(5, &v)?;
    s.close()?;
    assert_eq!(fs::read(history(root, 4))?, old);
    let new = fs::read(head(root))?;
    assert!(
        matches!(Store::<Legacy>::open(root.into()), Err(e) if e.kind()==io::ErrorKind::Unsupported)
    );
    assert!(Store::rescue(root, &Legacy { x: 0 }).is_err());
    assert_eq!(fs::read(head(root))?, new);
    Ok(())
}

#[test]
fn unopenable_documents_cannot_be_published() -> io::Result<()> {
    #[derive(Serialize, Deserialize)]
    struct Broken {
        #[serde(skip_serializing, default)]
        important: bool,
    }
    impl Validate for Broken {
        fn valid(&self) -> bool {
            self.important
        }
    }
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let (mut s, _) = Profile::open(root.into())?;
    for r in [u64::MAX - 1, u64::MAX] {
        assert!(s.save(r, &layout(1)).is_err());
        assert!(export(&head(root), r, &layout(1)).is_err());
    }
    let broken = Broken { important: true };
    assert!(export(&head(root), 1, &broken).is_err());
    assert!(!head(root).exists());
    fs::write(head(root), b"damaged")?;
    assert!(Store::rescue(root, &broken).is_err());
    fs::write(history(root, u64::MAX), b"damaged")?;
    assert!(Profile::rescue(root, &layout(9)).is_err());
    assert_eq!(fs::read(head(root))?, b"damaged");
    s.close()
}
