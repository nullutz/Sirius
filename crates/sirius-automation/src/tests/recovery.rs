use super::*;

#[test]
fn source_attribute_change_after_batch_preflight_prevents_same_volume_rename() {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::FILE_WRITE_ATTRIBUTES;
    let c = Case::new();
    let item = c.files("unaltered", "target");
    let preview = c.preview(&item);
    let path = item.source.clone();
    let time = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
    run::AT_COMMIT.set(Some(Box::new(move || {
        fs::OpenOptions::new()
            .access_mode(FILE_WRITE_ATTRIBUTES)
            .open(path)
            .unwrap()
            .set_modified(time)
            .unwrap();
    })));
    let outcome = c.execute(preview);
    assert!(run::AT_COMMIT.take().is_none());
    assert!(outcome.is_err(), "moved a file changed after preflight");
    assert_eq!(fs::read(&item.source).unwrap(), b"unaltered");
    assert!(!item.target.exists());
    assert_eq!(
        fs::metadata(&item.source).unwrap().modified().unwrap(),
        time
    );
    assert_eq!(pending(&c.log).unwrap().len(), 1);
}

#[test]
#[ignore = "Requires TEMP and the test output on different local volumes"]
fn changes_after_the_final_hash_retain_both_files_and_the_journal() {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::FILE_WRITE_ATTRIBUTES;
    let exe = std::env::current_exe().unwrap();
    let other = tempfile::tempdir_in(exe.parent().unwrap()).unwrap();
    let mut missed = Vec::new();
    for phase in ["fresh", "partial", "published"] {
        for change in [
            "source-stream",
            "target-stream",
            "source-time",
            "target-time",
        ] {
            let mut c = Case::new();
            let dst = tempfile::tempdir_in(other.path()).unwrap();
            let grant = Grant::authorize(dst.path()).unwrap();
            if grant.volume == c.grants[0].volume {
                eprintln!(
                    "Skipping cross-volume check. Set CARGO_TARGET_DIR on another local volume."
                );
                return;
            }
            c.grants.push(grant);
            let mut item = c.files("source", "published");
            item.target = dst.path().join("published");
            let bytes = vec![b'S'; 163_859];
            fs::write(&item.source, &bytes).unwrap();
            let initial = c.preview(&item);
            let id = initial.id().to_owned();
            let preview = if phase == "fresh" {
                initial
            } else {
                let log = journal::Journal::open(&c.log).unwrap();
                log.begin(&initial).unwrap();
                let dir = Directory::open(dst.path(), false).unwrap();
                let token = journal::nonce().unwrap();
                let mut tmp = dir
                    .file(&format!("{PREFIX}{token}.part"), Mode::New)
                    .unwrap();
                let copy = journal::CopyReceipt {
                    token,
                    identity: native::identity(&tmp).unwrap(),
                };
                log.started_copy(&id, 0, &copy).unwrap();
                if phase == "published" {
                    tmp.write_all(&bytes).unwrap();
                    dir.rename(&tmp, "published").unwrap();
                } else {
                    tmp.write_all(&bytes[..70_033]).unwrap();
                }
                tmp.sync_all().unwrap();
                drop(tmp);
                drop(log);
                pending(&c.log).unwrap().pop().unwrap()
            };

            let changed = if change.starts_with("source") {
                &item.source
            } else {
                &item.target
            };
            let stream = changed.with_file_name(format!("{}:late", name(changed)));
            let extra = stream.clone();
            let path = changed.clone();
            let time = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
            // Use a separate Windows handle while the real transfer holds
            // share=0 on the default data stream. No scheduler timing involved.
            run::AT_COMMIT.set(Some(Box::new(move || {
                let attributes = fs::OpenOptions::new()
                    .access_mode(
                        FILE_WRITE_ATTRIBUTES
                            | windows_sys::Win32::Storage::FileSystem::FILE_READ_ATTRIBUTES,
                    )
                    .open(path)
                    .unwrap();
                if change.ends_with("stream") {
                    let previous = attributes.metadata().unwrap().modified().unwrap();
                    fs::write(extra, b"independent data").unwrap();
                    // Metadata alone must not be the reason for rejecting a
                    // newly added stream. Restore the original write time.
                    attributes.set_modified(previous).unwrap();
                } else {
                    attributes.set_modified(time).unwrap();
                }
            })));
            let result = c.execute(preview);
            assert!(
                run::AT_COMMIT.take().is_none(),
                "did not reach commit: {result:?}"
            );
            if result.is_ok() {
                missed.push((phase, change, item.source.exists(), stream.exists()));
                continue;
            }
            assert_eq!(fs::read(&item.source).unwrap(), bytes);
            assert_eq!(fs::read(&item.target).unwrap(), bytes);
            let mut unfinished = pending(&c.log).unwrap();
            assert_eq!(unfinished.len(), 1);
            assert_eq!(unfinished[0].id(), id);
            assert!(c.log.join(format!("{PREFIX}{id}-0.copy")).is_file());
            assert!(!c.log.join(format!("{PREFIX}{id}.done")).exists());
            if change.ends_with("stream") {
                assert!(result.unwrap_err().contains("数据流"));
                assert!(c.execute(unfinished.pop().unwrap()).is_err());
                assert_eq!(fs::read(&stream).unwrap(), b"independent data");
                assert_eq!(fs::read(&item.source).unwrap(), bytes);
                assert_eq!(fs::read(&item.target).unwrap(), bytes);
                assert_eq!(pending(&c.log).unwrap().len(), 1);
            } else {
                assert_eq!(fs::metadata(changed).unwrap().modified().unwrap(), time);
            }
        }
    }
    assert!(
        missed.is_empty(),
        "(phase, change, source present, stream present): {missed:?}"
    );
}

#[test]
#[ignore = "Requires TEMP and the test output on different local volumes"]
fn recovery_checks_every_existing_prefix_before_the_first_rename() {
    let exe = std::env::current_exe().unwrap();
    let other = tempfile::tempdir_in(exe.parent().unwrap()).unwrap();
    for stage in ["bad-prefix", "overlong", "published-stream"] {
        let mut c = Case::new();
        let dst = tempfile::tempdir_in(other.path()).unwrap();
        let grant = Grant::authorize(dst.path()).unwrap();
        if c.grants[0].volume == grant.volume {
            eprintln!("Skipping cross-volume check. Set CARGO_TARGET_DIR on another local volume.");
            return;
        }
        c.grants.push(grant);
        let first = c.files("first", "complete");
        let mut second = c.files("second", "destination");
        second.target = dst.path().join("destination");
        let p = preview(&c.grants, &[first.clone(), second.clone()], Conflict::Abort).unwrap();
        let log = journal::Journal::open(&c.log).unwrap();
        log.begin(&p).unwrap();
        fs::rename(&first.source, &first.target).unwrap();
        let dir = Directory::open(dst.path(), false).unwrap();
        let token = journal::nonce().unwrap();
        let mut tmp = dir
            .file(&format!("{PREFIX}{token}.part"), Mode::New)
            .unwrap();
        let copy = journal::CopyReceipt {
            token,
            identity: native::identity(&tmp).unwrap(),
        };
        log.started_copy(p.id(), 1, &copy).unwrap();
        let bytes = match stage {
            "bad-prefix" => b"BAD".as_slice(),
            "overlong" => b"second-extra".as_slice(),
            _ => b"second".as_slice(),
        };
        tmp.write_all(bytes).unwrap();
        if stage == "published-stream" {
            dir.rename(&tmp, name(&second.target)).unwrap();
        }
        tmp.sync_all().unwrap();
        drop(tmp);
        drop(log);
        // The user returned item 1 to its original location during the
        // interruption. A damaged second item must not move it again.
        fs::rename(&first.target, &first.source).unwrap();
        let target = if stage == "published-stream" {
            fs::write(dst.path().join("destination:extra"), b"keep").unwrap();
            second.target.clone()
        } else {
            dst.path().join(copy.name())
        };
        let resume = pending(&c.log).unwrap().pop().unwrap();
        let error = c.execute(resume).unwrap_err();
        assert!(
            first.source.exists() && !first.target.exists(),
            "{stage}: first item was moved before validating item 2: {error}"
        );
        assert_eq!(fs::read(&first.source).unwrap(), b"first");
        assert_eq!(fs::read(&second.source).unwrap(), b"second");
        assert_eq!(fs::read(&target).unwrap(), bytes);
        assert_eq!(pending(&c.log).unwrap().len(), 1);
        if stage == "bad-prefix" {
            // Simulate the user repairing the exact same staging file.
            // Inspecting or cancelling recovery must not resume it yet.
            fs::write(&target, b"sec").unwrap();
            let resume = pending(&c.log).unwrap().pop().unwrap();
            assert!(
                execute(&c.log, &c.grants, resume, |_| false)
                    .unwrap()
                    .cancelled
            );
            assert!(first.source.exists() && second.source.exists());
            let resume = pending(&c.log).unwrap().pop().unwrap();
            let report = c.execute(resume).unwrap();
            assert_eq!(report.moved, 2);
            assert_eq!(fs::read(&first.target).unwrap(), b"first");
            assert_eq!(fs::read(&second.target).unwrap(), b"second");
            assert!(!first.source.exists() && !second.source.exists());
            assert!(pending(&c.log).unwrap().is_empty());
        }
    }
}

#[test]
fn pending_does_not_hide_an_inconsistent_signed_receipt() {
    let c = Case::new();
    let item = c.files("original", "target");
    let p = c.preview(&item);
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
    assert!(
        pending(&c.log).is_err(),
        "invalid .done made a pending move disappear"
    );
    assert!(item.source.exists() && !item.target.exists());
}

#[test]
fn numbered_conflict_keeps_extension_on_a_full_length_unicode_name() {
    let c = Case::new();
    let filename = format!("{}.txt", "😀文".repeat(83) + "xy");
    assert_eq!(filename.encode_utf16().count(), 255);
    let item = c.files("data", &filename);
    fs::write(&item.target, b"existing").unwrap();
    let p = preview(&c.grants, std::slice::from_ref(&item), Conflict::Rename).unwrap();
    let selected = p.plan.items[0].target.clone();
    assert!(name(&selected).ends_with(" (2).txt"));
    assert_eq!(name(&selected).encode_utf16().count(), 254);
    c.execute(p).unwrap();
    assert_eq!(fs::read(&selected).unwrap(), b"data");
    assert_eq!(fs::read(&item.target).unwrap(), b"existing");
}

#[test]
fn claimed_numbered_destination_cancels_the_entire_batch_without_renumbering() {
    let c = Case::new();
    let first = c.files("one", "x");
    let second = c.files("two", "long-name.txt");
    fs::write(&second.target, b"existing").unwrap();
    let requests = [first.clone(), second.clone()];
    let p = preview(&c.grants, &requests, Conflict::Rename).unwrap();
    let numbered = c.b.join("long-name (2).txt");
    assert_eq!(p.plan.items[1].target, numbered);
    assert!(
        execute(&c.log, &c.grants, p, |_| {
            fs::write(&numbered, b"claimed").unwrap();
            true
        })
        .is_err()
    );
    assert_eq!(fs::read(&first.source).unwrap(), b"one");
    assert_eq!(fs::read(&second.source).unwrap(), b"two");
    assert!(!first.target.exists() && !c.b.join("long-name (3).txt").exists());
    let p = preview(&c.grants, &requests, Conflict::Rename).unwrap();
    assert_eq!(p.plan.items[1].target, c.b.join("long-name (3).txt"));
    c.execute(p).unwrap();
    assert_eq!(fs::read(numbered).unwrap(), b"claimed");
    assert_eq!(fs::read(&second.target).unwrap(), b"existing");
}

#[test]
#[ignore = "Requires TEMP and the test output on different local volumes"]
fn completed_cross_volume_requires_plan_and_copy_receipts_even_for_empty_files() {
    let exe = std::env::current_exe().unwrap();
    let other = tempfile::tempdir_in(exe.parent().unwrap()).unwrap();
    let mut c = Case::new();
    let grant = Grant::authorize(other.path()).unwrap();
    if grant.volume == c.grants[0].volume {
        eprintln!("Skipping cross-volume check. Set CARGO_TARGET_DIR on another local volume.");
        return;
    }
    c.grants.push(grant);
    let mut item = c.files("empty", "empty");
    fs::write(&item.source, b"").unwrap();
    item.target = other.path().join("empty");
    let report = c.execute(c.preview(&item)).unwrap();
    assert!(!item.source.exists());
    assert_eq!(fs::read(&item.target).unwrap(), b"");
    for suffix in [".plan", "-0.copy"] {
        let file = c.log.join(format!("{PREFIX}{}{suffix}", report.id));
        let kept = c.log.join("preserved");
        fs::rename(&file, &kept).unwrap();
        assert!(completed_relocations(&c.log, &c.grants).is_err());
        assert!(
            pending(&c.log).is_err(),
            "missing {suffix} silently ignored"
        );
        fs::rename(&kept, file).unwrap();
        assert!(pending(&c.log).unwrap().is_empty());
    }
}
