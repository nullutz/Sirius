use super::*;
use std::{fs, io::Write};
use tempfile::{TempDir, tempdir};
mod recovery;

fn index_id(path: &Path) -> String {
    sirius_index::Entry::read(path).unwrap().id.unwrap()
}

fn assert_mapping(relocation: &Relocation, request: &MoveRequest, original: &str) {
    assert_eq!(relocation.source, request.source);
    assert_eq!(relocation.target, request.target);
    assert_eq!(relocation.old_id, original);
    assert_eq!(relocation.new_id, index_id(&request.target));
}

struct Case {
    _root: TempDir,
    a: PathBuf,
    b: PathBuf,
    log: PathBuf,
    grants: Vec<Grant>,
}
impl Case {
    fn new() -> Self {
        let root = tempdir().unwrap();
        let (a, b, log) = (
            root.path().join("A"),
            root.path().join("B"),
            root.path().join("journal"),
        );
        fs::create_dir(&a).unwrap();
        fs::create_dir(&b).unwrap();
        let grants = vec![Grant::authorize(&a).unwrap(), Grant::authorize(&b).unwrap()];
        Case {
            _root: root,
            a,
            b,
            log,
            grants,
        }
    }
    fn files(&self, s: &str, t: &str) -> MoveRequest {
        let source = self.a.join(s);
        fs::write(&source, s.as_bytes()).unwrap();
        MoveRequest {
            source,
            target: self.b.join(t),
        }
    }
    fn preview(&self, r: &MoveRequest) -> Preview {
        preview(&self.grants, std::slice::from_ref(r), Conflict::Abort).unwrap()
    }
    fn execute(&self, p: Preview) -> Result<Report> {
        execute(&self.log, &self.grants, p, |_| true)
    }
}

#[test]
fn ordinary_move_with_local_consent_and_redacted_remote_preview() {
    let c = Case::new();
    let request = c.files("一份文档.txt", "整理完毕.txt");
    let p = c.preview(&request);
    assert!(p.summary().contains(request.source.to_str().unwrap()));
    assert!(p.summary().contains(request.target.to_str().unwrap()));
    assert_eq!(
        p.redacted(),
        serde_json::json!({"id":p.id(),"items":[{
            "source":"一份文档.txt","target":"整理完毕.txt","skipped":false,"cross_volume":false
        }]})
    );
    assert!(!c.log.exists());
    let result = execute(&c.log, &c.grants, p, |_| false).unwrap();
    assert!(result.cancelled);
    assert!(result.relocations.is_empty());
    assert!(request.source.exists() && !request.target.exists() && !c.log.exists());
    let p = c.preview(&request);
    let id = p.id().to_owned();
    assert_eq!(serde_json::to_value(&p).unwrap()["id"], id);
    let original = index_id(&request.source);
    let report = c.execute(p).unwrap();
    assert_eq!(report.relocations.len(), 1);
    assert_mapping(&report.relocations[0], &request, &original);
    assert_eq!(report.relocations[0].new_id, original);
    let wire = serde_json::to_value(&report).unwrap();
    assert_eq!(
        wire,
        serde_json::json!({"id":id,"moved":1,"skipped":0,"cancelled":false})
    );
    assert!(
        serde_json::from_value::<Report>(wire)
            .unwrap()
            .relocations
            .is_empty()
    );
    let diagnostic = format!("{report:?}");
    assert!(!diagnostic.contains("一份文档") && !diagnostic.contains("整理完毕"));
    assert!(!request.source.exists());
    assert_eq!(fs::read_to_string(&request.target).unwrap(), "一份文档.txt");
    assert!(pending(&c.log).unwrap().is_empty());
}

#[test]
fn closes_race_after_confirmation_and_rechecks_whole_batch_before_mutating() {
    let c = Case::new();
    let a = c.files("a", "A");
    let b = c.files("b", "B");
    let p = preview(&c.grants, &[a.clone(), b.clone()], Conflict::Abort).unwrap();
    assert!(
        execute(&c.log, &c.grants, p, |_| {
            fs::write(&b.source, b"c").unwrap();
            true
        })
        .is_err()
    );
    assert!(a.source.exists() && b.source.exists() && !a.target.exists() && !b.target.exists());
    let p = c.preview(&a);
    assert!(
        execute(&c.log, &c.grants, p, |_| {
            fs::write(&a.target, b"other").unwrap();
            true
        })
        .is_err()
    );
    assert_eq!(fs::read_to_string(&a.target).unwrap(), "other");
    assert!(a.source.exists());
    assert!(pending(&c.log).unwrap().is_empty());
}

#[test]
fn conflict_modes_never_clobber_files() {
    let c = Case::new();
    let a = c.files("alpha", "same.txt");
    let b = c.files("beta", "same.txt");
    fs::write(&a.target, b"existing").unwrap();
    let batch = [a.clone(), b.clone()];
    assert!(preview(&c.grants, &batch, Conflict::Abort).is_err());
    let skip = preview(&c.grants, &batch, Conflict::Skip).unwrap();
    let skipped = c.execute(skip).unwrap();
    assert_eq!(skipped.skipped, 2);
    assert!(skipped.relocations.is_empty());
    let p = preview(&c.grants, &batch, Conflict::Rename).unwrap();
    assert_eq!(p.redacted()["items"][0]["target"], "same (2).txt");
    assert_eq!(p.redacted()["items"][1]["target"], "same (3).txt");
    let report = c.execute(p).unwrap();
    assert_eq!(report.moved, 2);
    assert_eq!(report.relocations[0].target, c.b.join("same (2).txt"));
    assert_eq!(report.relocations[1].target, c.b.join("same (3).txt"));
    assert_eq!(fs::read_to_string(&a.target).unwrap(), "existing");
    assert_eq!(
        fs::read_to_string(c.b.join("same (2).txt")).unwrap(),
        "alpha"
    );
    assert_eq!(
        fs::read_to_string(c.b.join("same (3).txt")).unwrap(),
        "beta"
    );
}

#[test]
fn fails_closed_on_removed_grants_or_replaced_directories() {
    let c = Case::new();
    let a = c.files("file", "final");
    let p = c.preview(&a);
    assert!(execute(&c.log, &c.grants[..1], p, |_| true).is_err());
    let p = c.preview(&a);
    fs::rename(&c.b, c.a.join("moved")).unwrap();
    fs::create_dir(&c.b).unwrap();
    assert!(c.execute(p).is_err());
    assert!(preview(&c.grants, std::slice::from_ref(&a), Conflict::Abort).is_err());
    assert!(a.source.exists() && !a.target.exists());
}

#[test]
fn paths_reject_devices_streams_aliases_escapes_and_hard_links() {
    let c = Case::new();
    let a = c.files("source", "safe.txt");
    for path in [
        r"C:\",
        r"C:file",
        r"relative",
        r"\\?\C:\safe",
        r"\\server\share\file",
        r"C:\data\..\escape",
        r"C:\data\.\file",
        r"C:\data\\file",
        r"C:\data\file:stream",
        r"C:\data\CON.foo",
        r"C:\data\LPt².txt",
        r"C:\data\trailing.",
        r"C:\data\trailing ",
        r"C:\data\.SIRIUS-move-a",
        "C:\\data\\x\u{202e}txt.exe",
    ] {
        assert!(validate(Path::new(path)).is_err(), "{path}");
    }
    let outside = MoveRequest {
        target: c.log.clone(),
        ..a.clone()
    };
    assert!(preview(&c.grants, &[outside], Conflict::Abort).is_err());
    assert!(preview(&[], std::slice::from_ref(&a), Conflict::Abort).is_err());
    assert!(preview(&c.grants, &[a.clone(), a.clone()], Conflict::Rename).is_err());
    assert!(preview(&c.grants, &[], Conflict::Skip).is_err());
    assert!(preview(&c.grants, &vec![a.clone(); 101], Conflict::Skip).is_err());
    fs::hard_link(&a.source, c.b.join("other")).unwrap();
    assert!(preview(&c.grants, std::slice::from_ref(&a), Conflict::Abort).is_err());
    assert!(a.source.exists());
}

#[test]
fn recover_after_one_atomic_rename_without_repeating_or_cancelling_silently() {
    let c = Case::new();
    let a = c.files("a", "first");
    let b = c.files("b", "second");
    let old_a = index_id(&a.source);
    let old_b = index_id(&b.source);
    let p = preview(&c.grants, &[a.clone(), b.clone()], Conflict::Abort).unwrap();
    journal::Journal::open(&c.log).unwrap().begin(&p).unwrap();
    fs::rename(&a.source, &a.target).unwrap();
    let mut interrupted = pending(&c.log).unwrap();
    assert_eq!(interrupted.len(), 1);
    let resume = interrupted.pop().unwrap();
    assert_eq!(resume.id(), p.id());
    assert!(resume.summary().contains("恢复"));
    assert!(
        execute(&c.log, &c.grants, resume, |_| false)
            .unwrap()
            .cancelled
    );
    assert!(b.source.exists() && !b.target.exists());
    let replay = pending(&c.log).unwrap().pop().unwrap();
    let report = c.execute(pending(&c.log).unwrap().pop().unwrap()).unwrap();
    assert_eq!(report.moved, 2);
    assert_eq!(report.relocations.len(), 2);
    assert_mapping(&report.relocations[0], &a, &old_a);
    assert_mapping(&report.relocations[1], &b, &old_b);
    assert!(c.execute(replay).is_err());
    assert!(pending(&c.log).unwrap().is_empty());
    assert_eq!(fs::read_to_string(a.target).unwrap(), "a");
    assert_eq!(fs::read_to_string(b.target).unwrap(), "b");
}

#[test]
fn relocations_exclude_skipped_files_and_distinguish_same_name_replacements() {
    let c = Case::new();
    let skipped = c.files("skip.txt", "occupied.txt");
    let moved = c.files("file.txt", "file.txt");
    fs::write(&skipped.target, b"untouched").unwrap();
    let original = index_id(&moved.source);
    let preview = preview(&c.grants, &[skipped, moved.clone()], Conflict::Skip).unwrap();
    let report = c.execute(preview).unwrap();
    assert_eq!(
        (report.skipped, report.moved, report.relocations.len()),
        (1, 1, 1)
    );
    let r = &report.relocations[0];
    assert_mapping(r, &moved, &original);
    let kept = c.b.join("kept.txt");
    fs::rename(&moved.target, &kept).unwrap();
    fs::copy(&kept, &moved.target).unwrap();
    fs::copy(&kept, &moved.source).unwrap();
    assert_eq!(r.new_id, index_id(&kept));
    assert_ne!(r.new_id, index_id(&moved.target));
    assert_ne!(r.old_id, index_id(&moved.source));
}

#[test]
fn recovery_rejects_unrelated_same_bytes_and_corrupted_journal() {
    let c = Case::new();
    let a = c.files("first", "second");
    let p = c.preview(&a);
    journal::Journal::open(&c.log).unwrap().begin(&p).unwrap();
    fs::copy(&a.source, &a.target).unwrap();
    assert!(c.execute(pending(&c.log).unwrap().pop().unwrap()).is_err());
    assert!(a.source.exists());
    let journal = c.log.join(format!("{PREFIX}{}.plan", p.id()));
    let mut bytes = fs::read(&journal).unwrap();
    assert!(!String::from_utf8_lossy(&bytes).contains("first"));
    let mid = bytes.len() / 2;
    bytes[mid] ^= 1;
    fs::write(journal, bytes).unwrap();
    assert!(pending(&c.log).is_err());
    assert!(a.source.exists());
}

#[test]
fn log_lock_and_kernel_no_replace_are_authoritative() {
    let c = Case::new();
    let a = c.files("first", "second");
    let _lock = journal::Journal::open(&c.log).unwrap();
    assert!(journal::Journal::open(&c.log).is_err());
    let from = Directory::open(&c.a, false).unwrap();
    let to = Directory::open(&c.b, false).unwrap();
    let src = from.file("first", Mode::Source).unwrap();
    fs::write(&a.target, b"another").unwrap();
    assert!(to.rename(&src, "second").is_err());
    assert!(a.source.exists());
    assert_eq!(fs::read_to_string(&a.target).unwrap(), "another");
}

#[test]
fn preexisting_staging_prefix_is_never_overwritten() {
    let c = Case::new();
    let r = c.files("abcdef", "copy");
    let parent = parent(&c.grants, &r.source).unwrap();
    let src = parent.file("abcdef", Mode::Source).unwrap();
    let mut stage = parent.file("part", Mode::New).unwrap();
    stage.write_all(b"abc").unwrap();
    native::simple_stream(&src).unwrap();
    let offset = super::run::verify_prefix(&src, &stage).unwrap();
    super::run::append(&src, &stage, offset).unwrap();
    assert!(
        native::stamp(&src)
            .unwrap()
            .matches_bytes(&native::stamp(&stage).unwrap())
    );
    let mut invalid = parent.file("invalid", Mode::New).unwrap();
    invalid.write_all(b"abcX").unwrap();
    assert!(super::run::verify_prefix(&src, &invalid).is_err());
    assert!(super::run::append(&src, &invalid, 3).is_err());
    drop(invalid);
    assert_eq!(fs::read(c.a.join("invalid")).unwrap(), b"abcX");
}

#[test]
fn alternate_stream_is_not_lost_by_plain_stream_copy() {
    let c = Case::new();
    let a = c.files("source", "dest");
    fs::write(
        c.a.join("source:Zone.Identifier"),
        b"[ZoneTransfer]\r\nZoneId=3\r\n",
    )
    .unwrap();
    let dir = Directory::open(&c.a, false).unwrap();
    assert!(native::simple_stream(&dir.file("source", Mode::Read).unwrap()).is_err());
    c.execute(c.preview(&a)).unwrap();
    assert_eq!(
        fs::read(c.b.join("dest:Zone.Identifier")).unwrap(),
        b"[ZoneTransfer]\r\nZoneId=3\r\n"
    );
}

#[test]
fn source_replacement_with_identical_bytes_and_destination_substitution_fail() {
    let c = Case::new();
    let mut a = c.files("source", "dest");
    let p = c.preview(&a);
    fs::rename(&a.source, c.a.join("old")).unwrap();
    fs::write(&a.source, b"source").unwrap();
    assert!(c.execute(p).is_err());
    let nested = c.b.join("nested");
    fs::create_dir(&nested).unwrap();
    a.target = nested.join("dest");
    let p = c.preview(&a);
    fs::rename(&nested, c.b.join("other")).unwrap();
    fs::create_dir(&nested).unwrap();
    assert!(c.execute(p).is_err());
    assert!(a.source.exists() && !a.target.exists());
}

#[test]
#[ignore = "Requires the build output directory and Windows TEMP on different local volumes"]
fn cross_volume_with_interrupted_copy_and_published_target() {
    let exe = std::env::current_exe().unwrap();
    let other = tempfile::tempdir_in(exe.parent().unwrap()).unwrap();
    let mut c = Case::new();
    c.b = other.path().to_owned();
    c.grants.push(Grant::authorize(&c.b).unwrap());
    if c.grants[0].volume == c.grants.last().unwrap().volume {
        eprintln!(
            "Skipping cross-volume check. Set CARGO_TARGET_DIR on a different volume from TEMP."
        );
        return;
    }
    let payload = (0..420_000).map(|n| (n % 239) as u8).collect::<Vec<_>>();
    for stage in [
        "fresh",
        "partial",
        "published",
        "source-retired",
        "modified-part",
        "modified-target",
        "modified-target-same-bytes",
        "modified-source",
    ] {
        let r = c.files(stage, stage);
        fs::write(&r.source, &payload).unwrap();
        let p = c.preview(&r);
        let original = index_id(&r.source);
        assert!(p.plan.items[0].cross_volume);
        let report = if stage == "fresh" {
            c.execute(p).unwrap()
        } else {
            let log = journal::Journal::open(&c.log).unwrap();
            log.begin(&p).unwrap();
            let dir = Directory::open(&c.b, false).unwrap();
            let token = journal::nonce().unwrap();
            let mut dest = dir
                .file(&format!("{PREFIX}{token}.part"), Mode::New)
                .unwrap();
            let receipt = journal::CopyReceipt {
                token,
                identity: native::identity(&dest).unwrap(),
            };
            log.started_copy(p.id(), 0, &receipt).unwrap();
            if stage == "partial" {
                dest.write_all(&payload[..170_348]).unwrap();
            } else if stage == "modified-part" {
                dest.write_all(b"unexpected").unwrap();
            } else {
                dest.write_all(&payload).unwrap();
                dir.rename(&dest, stage).unwrap();
                if stage == "modified-target" {
                    dest.write_all(b"changed").unwrap();
                }
                if stage == "modified-source" {
                    fs::write(&r.source, b"changed").unwrap();
                }
                if stage == "source-retired" {
                    // Simulate the original leaving its location before .done.
                    fs::rename(&r.source, c.a.join("kept-for-test")).unwrap();
                }
            }
            dest.sync_all().unwrap();
            drop(dest);
            drop(log);
            if stage == "modified-target-same-bytes" {
                let kept = c.b.join("kept.bin");
                fs::rename(&r.target, &kept).unwrap();
                fs::copy(kept, &r.target).unwrap();
            }
            let resume = pending(&c.log)
                .unwrap()
                .into_iter()
                .find(|v| v.id() == p.id())
                .unwrap();
            let outcome = c.execute(resume);
            if stage.starts_with("modified") {
                assert!(outcome.is_err());
                assert!(r.source.exists());
                continue;
            }
            assert!(outcome.is_ok(), "{stage} failed {outcome:?}");
            outcome.unwrap()
        };
        assert_eq!((report.moved, report.relocations.len()), (1, 1));
        assert_mapping(&report.relocations[0], &r, &original);
        assert_ne!(report.relocations[0].new_id, original);
        assert_eq!(fs::read(&r.target).unwrap(), payload);
        assert!(!r.source.exists());
    }
    assert_eq!(pending(&c.log).unwrap().len(), 4);
    let moved = completed_relocations(&c.log, &c.grants).unwrap();
    assert_eq!(moved.len(), 4);
    for r in &moved {
        assert_ne!(r.old_id, r.new_id);
        assert_eq!(r.new_id, index_id(&r.target));
        assert!(!r.source.exists());
    }
    let kept = c.b.join("renamed-original");
    fs::rename(c.b.join("fresh"), &kept).unwrap();
    fs::copy(&kept, c.b.join("fresh")).unwrap();
    assert_eq!(completed_relocations(&c.log, &c.grants).unwrap().len(), 3);
    let copy = fs::read_dir(&c.log)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .find(|path| {
            path.extension().is_some_and(|s| s == "copy")
                && path
                    .with_file_name(format!(
                        "{}.done",
                        path.file_stem()
                            .unwrap()
                            .to_str()
                            .unwrap()
                            .trim_end_matches("-0")
                    ))
                    .exists()
        })
        .unwrap();
    fs::write(copy, b"invalid").unwrap();
    assert!(completed_relocations(&c.log, &c.grants).is_err());
}

#[test]
fn completed_only_uses_current_authorizations_and_reads_metadata_without_writes() {
    use std::os::windows::fs::OpenOptionsExt;
    let c = Case::new();
    assert!(completed_relocations(&c.log, &c.grants).unwrap().is_empty());
    assert!(!c.log.exists());
    fs::create_dir(&c.log).unwrap();
    assert!(completed_relocations(&c.log, &c.grants).unwrap().is_empty());
    assert_eq!(fs::read_dir(&c.log).unwrap().count(), 0);
    let a = c.files("note.txt", "dest.txt");
    let result = c.execute(c.preview(&a)).unwrap();
    // Same identity, but edited since publication. A pin follows the file,
    // and an exclusive data reader must not impede a metadata-only lookup.
    fs::write(&a.target, b"now edited").unwrap();
    let reader = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&a.target)
        .unwrap();
    let snapshot = || {
        fs::read_dir(&c.log)
            .unwrap()
            .flatten()
            .map(|e| (e.file_name(), fs::read(e.path()).unwrap()))
            .collect::<std::collections::BTreeMap<_, _>>()
    };
    let before = snapshot();
    assert_eq!(
        completed_relocations(&c.log, &c.grants).unwrap(),
        result.relocations
    );
    assert!(completed_relocations(&c.log, &[]).unwrap().is_empty());
    assert!(
        completed_relocations(&c.log, &c.grants[..1])
            .unwrap()
            .is_empty()
    );
    assert!(
        completed_relocations(&c.log, &c.grants[1..])
            .unwrap()
            .is_empty()
    );
    assert_eq!(before, snapshot());
    drop(reader);
    assert_eq!(fs::read(&a.target).unwrap(), b"now edited");
    assert!(!a.source.exists());
    let _busy = journal::Journal::open(&c.log).unwrap();
    assert!(completed_relocations(&c.log, &c.grants).is_err());
}

#[test]
fn repair_follows_only_contiguous_authorized_moves() {
    let mut c = Case::new();
    let last = c._root.path().join("final");
    fs::create_dir(&last).unwrap();
    c.grants.push(Grant::authorize(&last).unwrap());
    let a = c.files("first", "second");
    let b = MoveRequest {
        source: a.target.clone(),
        target: last.join("third"),
    };
    let first = c.execute(c.preview(&a)).unwrap();
    let second = c.execute(c.preview(&b)).unwrap();
    let candidates = completed_relocations(&c.log, &c.grants).unwrap();
    assert_eq!(candidates.len(), 2);
    assert!(candidates.contains(&second.relocations[0]));
    let from_start = candidates.iter().find(|r| r.source == a.source).unwrap();
    assert_eq!(from_start.old_id, first.relocations[0].old_id);
    assert_eq!(from_start.target, b.target);
    assert_eq!(from_start.new_id, index_id(&b.target));
    let grants = [c.grants[0].clone(), c.grants[2].clone()];
    assert!(completed_relocations(&c.log, &grants).unwrap().is_empty());

    // Never step over a newly occupied intermediate path or a replacement
    // directory, even if the leaf and the file at the final path still match.
    fs::write(&b.source, b"replacement").unwrap();
    assert!(completed_relocations(&c.log, &c.grants).unwrap().is_empty());
    fs::rename(&c.b, c._root.path().join("old")).unwrap();
    fs::create_dir(&c.b).unwrap();
    c.grants[1] = Grant::authorize(&c.b).unwrap();
    assert!(completed_relocations(&c.log, &c.grants).unwrap().is_empty());
    assert_eq!(fs::read(&b.target).unwrap(), b"first");
}

#[test]
fn repair_follows_verified_cross_volume_identity_changes() {
    let exe = std::env::current_exe().unwrap();
    let middle = tempfile::tempdir_in(exe.parent().unwrap()).unwrap();
    let mut c = Case::new();
    let grant = Grant::authorize(middle.path()).unwrap();
    if grant.volume == c.grants[0].volume {
        eprintln!("Skipping cross-volume chain. Separate TEMP and CARGO_TARGET_DIR.");
        return;
    }
    c.grants.push(grant);
    let mut a = c.files("source", "unused");
    a.target = middle.path().join("middle");
    let b = MoveRequest {
        source: a.target.clone(),
        target: c.b.join("result"),
    };
    let first = c.execute(c.preview(&a)).unwrap();
    let second = c.execute(c.preview(&b)).unwrap();
    assert_ne!(first.relocations[0].old_id, second.relocations[0].old_id);
    let changes = completed_relocations(&c.log, &c.grants).unwrap();
    let origin = changes.iter().find(|r| r.source == a.source).unwrap();
    assert_eq!(origin.old_id, first.relocations[0].old_id);
    assert_eq!(origin.new_id, second.relocations[0].new_id);
    assert_eq!(origin.target, b.target);
    assert!(
        completed_relocations(&c.log, &c.grants[..2])
            .unwrap()
            .is_empty()
    );
    assert_eq!(fs::read(&b.target).unwrap(), b"source");
}

#[test]
fn repair_does_not_infer_identity_from_an_empty_intermediate_name() {
    let c = Case::new();
    let a = c.files("source", "middle");
    c.execute(c.preview(&a)).unwrap();
    fs::rename(&a.target, c.b.join("other")).unwrap();
    fs::write(&a.target, b"source").unwrap();
    let b = MoveRequest {
        source: a.target,
        target: c.a.join("end"),
    };
    let verified = c.execute(c.preview(&b)).unwrap();
    assert_eq!(
        completed_relocations(&c.log, &c.grants).unwrap(),
        verified.relocations
    );
}

#[test]
fn completed_rejects_reused_sources_replaced_targets_and_wrong_parents() {
    let c = Case::new();
    let a = c.files("same", "first");
    let first = c.execute(c.preview(&a)).unwrap();
    let b = c.files("same", "second");
    assert!(completed_relocations(&c.log, &c.grants).unwrap().is_empty());
    let second = c.execute(c.preview(&b)).unwrap();
    let both = completed_relocations(&c.log, &c.grants).unwrap();
    assert_eq!(both.len(), 2);
    assert!(both.contains(&first.relocations[0]) && both.contains(&second.relocations[0]));
    fs::rename(&a.target, c.b.join("kept")).unwrap();
    fs::copy(c.b.join("kept"), &a.target).unwrap();
    assert_eq!(
        completed_relocations(&c.log, &c.grants).unwrap(),
        second.relocations
    );
    let old = c._root.path().join("old");
    fs::rename(&c.b, &old).unwrap();
    assert!(completed_relocations(&c.log, &c.grants).unwrap().is_empty());
    fs::create_dir(&c.b).unwrap();
    fs::rename(old.join("second"), &b.target).unwrap();
    let grants = [c.grants[0].clone(), Grant::authorize(&c.b).unwrap()];
    assert!(completed_relocations(&c.log, &grants).unwrap().is_empty());
}

#[test]
fn completed_ignores_pending_and_skipped_and_rejects_tampering() {
    let c = Case::new();
    let a = c.files("a", "target");
    let b = c.files("b", "conflict");
    fs::write(&b.target, b"user").unwrap();
    let skip = preview(&c.grants, std::slice::from_ref(&b), Conflict::Skip).unwrap();
    c.execute(skip).unwrap();
    let p = c.preview(&a);
    journal::Journal::open(&c.log).unwrap().begin(&p).unwrap();
    fs::rename(&a.source, &a.target).unwrap();
    assert!(completed_relocations(&c.log, &c.grants).unwrap().is_empty());
    let report = c.execute(pending(&c.log).unwrap().pop().unwrap()).unwrap();
    assert_eq!(
        completed_relocations(&c.log, &c.grants).unwrap(),
        report.relocations
    );
    for ext in ["plan", "done"] {
        let file = c.log.join(format!("{PREFIX}{}.{ext}", report.id));
        let sealed = fs::read(&file).unwrap();
        fs::write(&file, &sealed[..sealed.len() / 2]).unwrap();
        assert!(completed_relocations(&c.log, &c.grants).is_err());
        fs::write(&file, &sealed).unwrap();
    }
    assert_eq!(fs::read(&a.target).unwrap(), b"a");
    assert_eq!(fs::read(&b.target).unwrap(), b"user");
    assert!(b.source.exists() && !a.source.exists());
}

#[test]
fn completed_rejects_inconsistent_authenticated_receipt() {
    let c = Case::new();
    let a = c.files("a", "target");
    let p = c.preview(&a);
    let log = journal::Journal::open(&c.log).unwrap();
    log.begin(&p).unwrap();
    log.finish(&Report {
        id: p.id().into(),
        moved: 0,
        skipped: 1,
        cancelled: false,
        relocations: vec![],
    })
    .unwrap();
    drop(log);
    assert!(completed_relocations(&c.log, &c.grants).is_err());
    assert!(a.source.exists() && !a.target.exists());
}

// A mount point entirely inside the TempDir. No symbolic-link privilege,
// administrative token, external command or change to a real folder is needed.
fn make_junction(link: &Path, target: &Path) {
    use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
    use windows_sys::Win32::{
        Storage::FileSystem::{FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT},
        System::{
            IO::DeviceIoControl, Ioctl::FSCTL_SET_REPARSE_POINT,
            SystemServices::IO_REPARSE_TAG_MOUNT_POINT,
        },
    };
    let display = target.to_str().unwrap();
    let internal = format!(r"\??\{display}");
    let len1 = internal.encode_utf16().count() as u16 * 2;
    let len2 = display.encode_utf16().count() as u16 * 2;
    let mut data = IO_REPARSE_TAG_MOUNT_POINT.to_le_bytes().to_vec();
    for field in [12 + len1 + len2, 0, 0, len1, len1 + 2, len2] {
        data.extend(field.to_le_bytes());
    }
    for s in [&internal, display] {
        for w in s.encode_utf16().chain([0]) {
            data.extend(w.to_le_bytes());
        }
    }
    let file = fs::OpenOptions::new()
        .write(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
        .open(link)
        .unwrap();
    let mut written = 0;
    let ok = unsafe {
        DeviceIoControl(
            file.as_raw_handle(),
            FSCTL_SET_REPARSE_POINT,
            data.as_ptr().cast(),
            data.len() as u32,
            std::ptr::null_mut(),
            0,
            &mut written,
            std::ptr::null_mut(),
        )
    };
    assert_ne!(ok, 0, "{}", std::io::Error::last_os_error());
}

#[test]
fn rejects_junction_created_during_consent_and_blocks_journal_redirection() {
    let c = Case::new();
    let outside = c._root.path().join("not-authorized");
    fs::create_dir(&outside).unwrap();
    let link = c.b.join("subfolder");
    fs::create_dir(&link).unwrap();
    let mut a = c.files("source", "target");
    a.target = link.join("target");
    let p = c.preview(&a);
    assert!(
        execute(&c.log, &c.grants, p, |_| {
            make_junction(&link, &outside);
            true
        })
        .is_err()
    );
    assert!(Grant::authorize(&link).is_err());
    assert!(preview(&c.grants, std::slice::from_ref(&a), Conflict::Abort).is_err());
    assert!(pending(&link).is_err());
    assert!(a.source.exists());
    assert_eq!(fs::read_dir(&outside).unwrap().count(), 0);
}
