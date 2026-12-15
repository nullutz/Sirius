//! Manual release benchmark: cargo test --release -p sirius-index --test large -- --ignored --nocapture
use sirius_index::{Index, IndexEvent};
use std::{
    collections::BTreeSet,
    fs,
    sync::mpsc,
    time::{Duration, Instant},
};

#[test]
#[ignore = "overflows a 64 KiB NTFS change buffer with temporary files"]
fn change_overflow_reenumerates_and_keeps_watching() {
    let root = tempfile::tempdir().unwrap();
    let (entered, ready) = mpsc::sync_channel(1);
    let (events, rx) = mpsc::sync_channel(0);
    let _watch = Index::start(vec![root.path().to_owned()], move |event| {
        let _ = entered.try_send(());
        // No receiver until the burst finishes. The watcher has armed its
        // first read and the initial empty enumeration is already complete.
        let _ = events.send(event);
    });
    ready.recv_timeout(Duration::from_secs(10)).unwrap();
    let mut expected = BTreeSet::new();
    for i in 0..1200 {
        let name = format!("burst-{i:04}-{}-临时样本.txt", "x".repeat(48));
        fs::write(root.path().join(&name), b"unchanged").unwrap();
        expected.insert(name);
    }
    let deadline = Instant::now() + Duration::from_secs(15);
    let mut actual = BTreeSet::new();
    let mut rescan = false;
    let mut verified = false;
    loop {
        match rx
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .unwrap()
        {
            IndexEvent::Failed { error, .. } => panic!("unexpected watcher failure: {error}"),
            IndexEvent::Batch {
                first,
                last,
                entries,
                ..
            } => {
                if first {
                    actual.clear();
                    rescan |= !last;
                }
                actual.extend(entries.into_iter().map(|e| e.name));
                if last && actual == expected {
                    assert!(
                        rescan,
                        "expected a fresh multi-batch snapshot after overflow"
                    );
                    if verified {
                        break;
                    }
                    verified = true;
                    fs::write(root.path().join("after-overflow.txt"), b"after").unwrap();
                    expected.insert("after-overflow.txt".into());
                }
            }
        }
    }
    eprintln!(
        "restored_before_follow_up=1200 after_follow_up={}",
        actual.len()
    );
}

#[test]
#[ignore = "creates and removes 10,000 local test fixtures"]
fn large_directory_and_rename_burst() {
    let root = tempfile::tempdir().unwrap();
    let item = |i| root.path().join(format!("临时样本-{i:05}.txt"));
    let renamed = |i| root.path().join(format!("改名样本-{i:05}.txt"));
    for i in 0..10000 {
        fs::write(item(i), b"unchanged").unwrap();
    }
    let (tx, rx) = mpsc::channel();
    let start = Instant::now();
    let watch = Index::start(vec![root.path().to_owned()], move |event| {
        let _ = tx.send((Instant::now(), event));
    });
    let mut count = 0;
    let mut batches = 0;
    let mut first_ms = None;
    let mut first_id = None;
    loop {
        let (at, event) = rx.recv_timeout(Duration::from_secs(30)).unwrap();
        match event {
            IndexEvent::Failed { error, .. } => panic!("scan: {error}"),
            IndexEvent::Batch {
                entries,
                first,
                last,
                ..
            } => {
                assert_eq!(first, count == 0);
                first_ms.get_or_insert(at.duration_since(start).as_secs_f64() * 1000.0);
                batches += 1;
                assert!(entries.len() <= 256);
                count += entries.len();
                if let Some(entry) = entries.iter().find(|e| e.path == item(0)) {
                    first_id = entry.id.clone();
                }
                if last {
                    println!(
                        "first_batch_ms={:.2} full_scan_ms={:.2} batches={batches} entries={count}",
                        first_ms.unwrap(),
                        at.duration_since(start).as_secs_f64() * 1000.0
                    );
                    break;
                }
            }
        }
    }
    assert_eq!(count, 10000);
    assert_eq!(batches, 40);
    assert!(first_id.is_some());
    let burst = Instant::now();
    for i in 0..200 {
        fs::rename(item(i), renamed(i)).unwrap();
    }
    let submitted = Instant::now();
    let mut total = Vec::new();
    loop {
        let (at, event) = rx.recv_timeout(Duration::from_secs(30)).unwrap();
        match event {
            IndexEvent::Failed { error, .. } => panic!("watch: {error}"),
            IndexEvent::Batch {
                entries,
                first,
                last,
                ..
            } => {
                if first {
                    total.clear();
                }
                total.extend(entries);
                if last
                    && total
                        .iter()
                        .filter(|e| e.name.starts_with("改名样本"))
                        .count()
                        == 200
                {
                    assert_eq!(total.len(), 10000);
                    assert_eq!(
                        total.iter().find(|e| e.path == renamed(0)).unwrap().id,
                        first_id
                    );
                    println!(
                        "200_renames_ms={:.2} convergence_after_last_rename_ms={:.2}",
                        submitted.duration_since(burst).as_secs_f64() * 1000.0,
                        at.saturating_duration_since(submitted).as_secs_f64() * 1000.0
                    );
                    break;
                }
            }
        }
    }
    drop(watch);
    for i in 0..10000 {
        let p = if i < 200 { renamed(i) } else { item(i) };
        assert_eq!(fs::read(p).unwrap(), b"unchanged");
    }
}
