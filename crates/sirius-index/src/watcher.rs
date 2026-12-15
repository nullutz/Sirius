use super::{Entry, file_identity};
mod directory;
use std::{
    cell::UnsafeCell,
    collections::{BTreeMap, BTreeSet},
    ffi::OsString,
    fs::{self, File},
    io,
    os::windows::{
        ffi::OsStringExt,
        fs::{MetadataExt, OpenOptionsExt},
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
use windows::Win32::{
    Foundation::{ERROR_NOTIFY_ENUM_DIR, HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT},
    Storage::FileSystem::*,
    System::{
        IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED},
        Threading::*,
    },
};

#[derive(Debug)]
pub enum IndexEvent {
    /// Each root has its own sequence. Publish only complete sequences to takeover checks.
    Batch {
        root: PathBuf,
        entries: Vec<Entry>,
        first: bool,
        last: bool,
    },
    Failed {
        root: PathBuf,
        error: String,
    },
}

type Sink = dyn Fn(IndexEvent) + Send + Sync;
type Snapshot = BTreeMap<OsString, Entry>;
type Changes = BTreeMap<OsString, bool>;
const WATCH_LIMIT: usize = 64;
const CHECK_ROOT_MS: u32 = 2000;
const REOPEN_WITHOUT_ID: Duration = Duration::from_secs(60);

struct Signal {
    shutdown: AtomicBool,
    wake: OwnedHandle,
}

fn handle(h: &impl AsRawHandle) -> HANDLE {
    HANDLE(h.as_raw_handle())
}

fn event(manual_reset: bool) -> io::Result<OwnedHandle> {
    // SAFETY: event handle is returned owned with CloseHandle as its destructor.
    unsafe {
        let h = CreateEventW(None, manual_reset, false, None).map_err(io::Error::other)?;
        Ok(OwnedHandle::from_raw_handle(h.0))
    }
}

impl Signal {
    fn stopped(&self) -> bool {
        self.shutdown.load(Ordering::Acquire)
    }
    fn signal(&self) {
        unsafe {
            let _ = SetEvent(handle(&self.wake));
        }
    }
    fn wait(&self, ms: u32) -> bool {
        unsafe { WaitForSingleObject(handle(&self.wake), ms) != WAIT_TIMEOUT }
    }
}

pub struct Index(Vec<Arc<Signal>>);

impl Index {
    pub fn start(roots: Vec<PathBuf>, notify: impl Fn(IndexEvent) + Send + Sync + 'static) -> Self {
        let notify: Arc<Sink> = Arc::new(notify);
        let mut signals = Vec::new();
        let mut seen = BTreeSet::new();
        let mut roots = roots.into_iter().filter(|root| seen.insert(root.clone()));
        for root in roots.by_ref().take(WATCH_LIMIT) {
            let start = || -> io::Result<Arc<Signal>> {
                let signal = Arc::new(Signal {
                    shutdown: AtomicBool::new(false),
                    wake: event(false)?,
                });
                let (dir, stop, sink) = (root.clone(), signal.clone(), notify.clone());
                thread::Builder::new()
                    .name("directory".into())
                    .spawn(move || {
                        while !stop.stopped() {
                            if let Err(e) = watch(&dir, &stop, sink.as_ref())
                                && !stop.stopped()
                            {
                                sink(IndexEvent::Failed {
                                    root: dir.clone(),
                                    error: e.to_string(),
                                });
                                stop.wait(5000);
                            }
                        }
                    })?;
                Ok(signal)
            };
            match start() {
                Ok(signal) => signals.push(signal),
                Err(e) => notify(IndexEvent::Failed {
                    root,
                    error: e.to_string(),
                }),
            }
        }
        // Pins can span a very large number of parents. Bound thread count and outstanding
        // kernel buffers; excess roots share one low-frequency worker instead.
        let rest: Vec<_> = roots.collect();
        if !rest.is_empty() {
            let start = || -> io::Result<Arc<Signal>> {
                let signal = Arc::new(Signal {
                    shutdown: AtomicBool::new(false),
                    wake: event(false)?,
                });
                let (dirs, stop, sink) = (rest.clone(), signal.clone(), notify.clone());
                thread::Builder::new()
                    .name("extra-directories".into())
                    .spawn(move || {
                        while !stop.stopped() {
                            for root in &dirs {
                                if stop.stopped() {
                                    return;
                                }
                                if let Err(error) = scan(root, &stop, sink.as_ref(), None) {
                                    sink(IndexEvent::Failed {
                                        root: root.clone(),
                                        error: error.to_string(),
                                    });
                                }
                            }
                            stop.wait(60_000);
                        }
                    })?;
                Ok(signal)
            };
            match start() {
                Ok(signal) => signals.push(signal),
                Err(e) => {
                    for root in rest {
                        notify(IndexEvent::Failed {
                            root,
                            error: e.to_string(),
                        });
                    }
                }
            }
        }
        Self(signals)
    }
    pub fn refresh(&self) {
        for signal in &self.0 {
            signal.signal();
        }
    }
}

impl Drop for Index {
    fn drop(&mut self) {
        // Don't block the UI thread waiting for a removable / network drive.
        for signal in &self.0 {
            signal.shutdown.store(true, Ordering::Release);
            signal.signal();
        }
    }
}

struct Reader {
    dir: File,
    identity: Option<(u64, u128)>,
    observed: Option<(i64, i64)>,
    opened: Instant,
    ready: OwnedHandle,
    // Both addresses must remain stable while the kernel has an outstanding read.
    overlap: Box<UnsafeCell<OVERLAPPED>>,
    words: Vec<u32>,
    outstanding: bool,
}

impl Reader {
    // A redirector may silently lose a completion instead of reporting
    // overflow. The parent-directory times give us a cheap independent
    // signal for additions/removals without enumerating every idle root.
    fn stamp(dir: &File) -> Option<(i64, i64)> {
        let mut info = FILE_BASIC_INFO::default();
        // SAFETY: the directory handle is live for this metadata query.
        unsafe {
            GetFileInformationByHandleEx(
                handle(dir),
                FileBasicInfo,
                (&raw mut info).cast(),
                size_of::<FILE_BASIC_INFO>() as u32,
            )
            .ok()?;
        }
        Some((info.ChangeTime, info.LastWriteTime))
    }

    fn new(root: &Path) -> io::Result<Self> {
        let dir = File::options()
            .access_mode(FILE_LIST_DIRECTORY.0)
            .custom_flags(
                FILE_FLAG_BACKUP_SEMANTICS.0 | FILE_FLAG_OVERLAPPED.0 | FILE_FLAG_OPEN_NO_RECALL.0,
            )
            .open(root)?;
        Ok(Self {
            identity: file_identity(&dir),
            observed: Self::stamp(&dir),
            opened: Instant::now(),
            dir,
            ready: event(true)?,
            overlap: Box::default(),
            words: vec![0; 16384],
            outstanding: false,
        })
    }

    // A directory handle follows its object across a rename. The root's
    // *parent* receives that notification, so waiting on our handle alone
    // would keep us subscribed to the wrong tree forever. Follow the same
    // final junction as the directory reader, not the link's own identity.
    fn still_bound(&self, root: &Path, periodic: bool) -> io::Result<bool> {
        if let Some(id) = self.identity {
            let current = File::options()
                .access_mode(0)
                .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0 | FILE_FLAG_OPEN_NO_RECALL.0)
                .open(root)?;
            return Ok(file_identity(&current) == Some(id));
        }
        Ok(!periodic || self.opened.elapsed() < REOPEN_WITHOUT_ID)
    }

    fn arm(&mut self) -> io::Result<()> {
        assert!(!self.outstanding);
        let ev = handle(&self.ready);
        *self.overlap.get_mut() = OVERLAPPED {
            hEvent: ev,
            ..Default::default()
        };
        // SAFETY: aligned 64 KiB buffer, no access or resize until completion, even on unwind.
        unsafe {
            ResetEvent(ev).map_err(io::Error::other)?;
            ReadDirectoryChangesW(
                handle(&self.dir),
                self.words.as_mut_ptr().cast(),
                size_of_val(self.words.as_slice()) as u32,
                false,
                FILE_NOTIFY_CHANGE_FILE_NAME
                    | FILE_NOTIFY_CHANGE_DIR_NAME
                    | FILE_NOTIFY_CHANGE_SIZE
                    | FILE_NOTIFY_CHANGE_LAST_WRITE
                    | FILE_NOTIFY_CHANGE_ATTRIBUTES,
                None,
                Some(self.overlap.get()),
                None,
            )
            .map_err(io::Error::other)?;
        }
        self.outstanding = true;
        Ok(())
    }

    fn finish(&mut self) -> io::Result<Option<Changes>> {
        let mut len = 0;
        // SAFETY: self owns the directory, buffer, OVERLAPPED and event.
        let result =
            unsafe { GetOverlappedResult(handle(&self.dir), self.overlap.get(), &mut len, true) };
        self.outstanding = false;
        if let Err(error) = result {
            const FACILITY_WIN32: u32 = 7;
            if error.code()
                == windows::core::HRESULT::from_components(
                    1,
                    FACILITY_WIN32,
                    ERROR_NOTIFY_ENUM_DIR.0,
                )
            {
                return Ok(None);
            }
            return Err(io::Error::other(error));
        }
        Ok(parse_names(&self.words, len as usize))
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        if self.outstanding {
            // SAFETY: cancellation is asynchronous; always drain the completion before freeing.
            unsafe {
                let h = handle(&self.dir);
                let _ = CancelIoEx(h, Some(self.overlap.get()));
                let _ = GetOverlappedResult(h, self.overlap.get(), &mut 0, true);
            }
        }
    }
}

/// Unknown, malformed and overflow notifications all require a fresh snapshot.
fn parse_names(words: &[u32], bytes: usize) -> Option<Changes> {
    if bytes < 12 || bytes > size_of_val(words) {
        return None;
    }
    let mut names = Changes::new();
    let mut pos = 0;
    loop {
        let head = words.get(pos / 4..pos / 4 + 3)?;
        let next = head[0] as usize;
        let size = head[2] as usize;
        if pos + 12 + size > bytes || size == 0 || !size.is_multiple_of(2) {
            return None;
        }
        // SAFETY: name is a bounded sequence of 16-bit units in the kernel's DWORD buffer.
        let units = unsafe {
            std::slice::from_raw_parts(words.as_ptr().add(pos / 4 + 3).cast::<u16>(), size / 2)
        };
        let name = OsString::from_wide(units);
        if Path::new(&name).file_name() != Some(name.as_os_str()) {
            return None;
        }
        // Reopening the old spelling after a case-only rename is not reliable on NTFS.
        // Keep the last action for each spelling instead of probing removed entries.
        let removed = match FILE_ACTION(head[1]) {
            FILE_ACTION_REMOVED | FILE_ACTION_RENAMED_OLD_NAME => true,
            FILE_ACTION_ADDED | FILE_ACTION_MODIFIED | FILE_ACTION_RENAMED_NEW_NAME => false,
            _ => return None,
        };
        names.insert(name, removed);
        if next == 0 {
            break;
        }
        if next < 12 + size || !next.is_multiple_of(4) || pos + next + 12 > bytes {
            return None;
        }
        pos += next;
    }
    Some(names)
}

fn scan(root: &Path, stop: &Signal, sink: &Sink, reader: Option<&Reader>) -> io::Result<Snapshot> {
    scan_with(root, stop, sink, reader.and_then(|r| r.identity), true)
}

fn require_root(expected: Option<(u64, u128)>, actual: Option<(u64, u128)>) -> io::Result<()> {
    if expected.is_some() && expected != actual {
        return Err(io::Error::other(sirius_i18n::t(
            "扫描期间目录位置已变化，正在重新连接",
        )));
    }
    Ok(())
}

fn scan_with(
    root: &Path,
    stop: &Signal,
    sink: &Sink,
    expected: Option<(u64, u128)>,
    batched: bool,
) -> io::Result<Snapshot> {
    // Bind the actual enumeration handle to the notification handle. Merely
    // re-opening the path at the end misses a temporary A -> B -> A swap.
    // Keep this handle alive through any restart, even for polling roots.
    let dir = directory::open(root).ok();
    let identity = dir.as_ref().and_then(file_identity);
    require_root(expected, identity)?;
    let check_path = || -> io::Result<()> {
        if identity.is_some() {
            require_root(identity, file_identity(&directory::open(root)?))?;
        }
        Ok(())
    };
    let mut entries = Snapshot::new();
    let mut batch = Vec::new();
    let mut first = true;
    let mut push = |name, entry: Entry| {
        entries.insert(name, entry.clone());
        batch.push(entry);
        if batch.len() == 256 {
            sink(IndexEvent::Batch {
                root: root.to_owned(),
                entries: std::mem::take(&mut batch),
                first,
                last: false,
            });
            first = false;
        }
        !stop.stopped()
    };
    if batched && let (Some(dir), Some((volume, _))) = (&dir, identity) {
        if directory::visit(root, dir, volume, &mut push).is_err() && !stop.stopped() {
            // A network redirector can reject an extended query partway
            // through. Start a fresh sequence, never finish a partial one.
            drop(entries);
            return scan_with(root, stop, sink, identity, false);
        }
    } else {
        let items = fs::read_dir(root)?;
        check_path()?;
        for item in items {
            if stop.stopped() {
                return Ok(entries);
            }
            let item = item?;
            if item.file_name().eq_ignore_ascii_case("desktop.ini")
                && item.metadata()?.file_attributes() & FILE_ATTRIBUTE_DIRECTORY.0 == 0
            {
                continue;
            }
            let entry = match Entry::from_handle(&item.path()) {
                Ok(entry) => entry,
                Err(_) => Entry::with_meta(item.path(), item.metadata()?, None),
            };
            push(item.file_name(), entry);
        }
    }
    if stop.stopped() {
        return Ok(entries);
    }
    check_path()?;
    sink(IndexEvent::Batch {
        root: root.to_owned(),
        entries: batch,
        first,
        last: true,
    });
    Ok(entries)
}

fn poll_once(root: &Path, stop: &Signal, sink: &Sink) -> io::Result<()> {
    // Some servers accept the initial overlapped request but report a
    // notification error asynchronously. A readable snapshot is still valid.
    scan(root, stop, sink, None)?;
    stop.wait(15_000);
    Ok(())
}

fn watch(root: &Path, stop: &Signal, sink: &Sink) -> io::Result<()> {
    // Arm before initial enumeration, otherwise a concurrent change can be missed forever.
    let mut reader = match Reader::new(root).and_then(|mut r| {
        r.arm()?;
        Ok(r)
    }) {
        Ok(r) => r,
        // Some network servers do not implement directory change notifications.
        Err(_) => return poll_once(root, stop, sink),
    };
    let entries = scan(root, stop, sink, Some(&reader))?;
    reader.opened = Instant::now();
    follow(root, stop, sink, reader, entries)
}

// Reconcile once after a burst changes the directory timestamp. Avoid
// publishing a redundant scan (and invalidating selection and icon state)
// when every incremental completion has already been accounted for.
fn reconcile_quiet(
    root: &Path,
    stop: &Signal,
    sink: &Sink,
    reader: &Reader,
    entries: &mut Snapshot,
) -> io::Result<()> {
    let mut refreshed = scan(root, stop, &|_| {}, Some(reader))?;
    if stop.stopped() {
        return Ok(());
    }
    let mut dirty = refreshed.len() != entries.len();
    for (name, fresh) in &mut refreshed {
        let Some(old) = entries.get(name) else {
            dirty = true;
            continue;
        };
        // Extended directory pages include IDs but not link counts.
        if old.path_bound && old.id.is_some() && fresh.id == old.id {
            fresh.path_bound = true;
        }
        dirty |= !old.same_snapshot(fresh);
    }
    if dirty {
        *entries = refreshed;
        let mut remaining = entries.values().cloned().peekable();
        let mut first = true;
        loop {
            let batch = remaining.by_ref().take(256).collect();
            let last = remaining.peek().is_none();
            sink(IndexEvent::Batch {
                root: root.to_owned(),
                entries: batch,
                first,
                last,
            });
            if last || stop.stopped() {
                break;
            }
            first = false;
        }
    }
    Ok(())
}

fn follow(
    root: &Path,
    stop: &Signal,
    sink: &Sink,
    mut reader: Reader,
    mut entries: Snapshot,
) -> io::Result<()> {
    while !stop.stopped() {
        let handles = [handle(&stop.wake), handle(&reader.ready)];
        let event = unsafe { WaitForMultipleObjects(&handles, false, CHECK_ROOT_MS) };
        if event == WAIT_OBJECT_0 {
            break;
        }
        if event == WAIT_TIMEOUT {
            if !reader.still_bound(root, true)? {
                break;
            }
            if let Some(current) = Reader::stamp(&reader.dir)
                && Some(current) != reader.observed
            {
                reader.observed = Some(current);
                reconcile_quiet(root, stop, sink, &reader, &mut entries)?;
            }
            continue;
        }
        if event.0 != WAIT_OBJECT_0.0 + 1 {
            return Err(io::Error::last_os_error());
        }
        // Batch a burst of writes. Windows buffers subsequent changes on the directory handle.
        if stop.wait(65) {
            break;
        }
        if !reader.still_bound(root, true)? {
            break;
        }
        let changed = match reader.finish() {
            Ok(changed) if reader.arm().is_ok() => changed,
            _ => {
                drop(reader);
                return poll_once(root, stop, sink);
            }
        };
        // Only a full snapshot can certify the root timestamp. A newer
        // incremental notification may follow a silently dropped one.
        let Some(names) = changed else {
            reader.observed = Reader::stamp(&reader.dir);
            entries = scan(root, stop, sink, Some(&reader))?;
            continue;
        };
        let mut dirty = false;
        for (name, removed) in names {
            if stop.stopped() {
                return Ok(());
            }
            if removed {
                dirty |= entries.remove(&name).is_some();
                continue;
            }
            match Entry::read(&root.join(&name)) {
                Ok(entry) if !entry.is_dir && name.eq_ignore_ascii_case("desktop.ini") => {
                    dirty |= entries.remove(&name).is_some();
                }
                Ok(entry) => {
                    if !entries
                        .get(&name)
                        .is_some_and(|old| old.same_snapshot(&entry))
                    {
                        entries.insert(name, entry);
                        dirty = true;
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    dirty |= entries.remove(&name).is_some();
                }
                Err(e) => return Err(e),
            }
        }
        if dirty {
            if !reader.still_bound(root, false)? {
                break;
            }
            sink(IndexEvent::Batch {
                root: root.to_owned(),
                entries: entries.values().cloned().collect(),
                first: true,
                last: true,
            });
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quiet_root_recovers_after_a_lost_completion() {
        dropped_completion(false);
    }

    #[test]
    fn a_later_incremental_update_does_not_hide_a_lost_completion() {
        dropped_completion(true);
    }

    #[test]
    fn quiet_rescan_is_silent_when_current_and_republishes_complete_batches() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let stop = Signal {
            shutdown: AtomicBool::new(false),
            wake: event(false).unwrap(),
        };
        let reader = Reader::new(root).unwrap();
        let mut snapshot = Snapshot::new();
        for i in 0..257 {
            fs::write(root.join(format!("{i}.txt")), b"").unwrap();
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let sink = move |e| {
            tx.send(e).unwrap();
        };
        reconcile_quiet(root, &stop, &sink, &reader, &mut snapshot).unwrap();
        assert!(
            matches!(rx.try_recv().unwrap(), IndexEvent::Batch { first: true, last: false, entries, .. } if entries.len() == 256)
        );
        assert!(
            matches!(rx.try_recv().unwrap(), IndexEvent::Batch { first: false, last: true, entries, .. } if entries.len() == 1)
        );
        reconcile_quiet(root, &stop, &sink, &reader, &mut snapshot).unwrap();
        assert!(rx.try_recv().is_err());
    }

    fn dropped_completion(with_update: bool) {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let stop = Arc::new(Signal {
            shutdown: AtomicBool::new(false),
            wake: event(false).unwrap(),
        });
        let mut reader = Reader::new(root).unwrap();
        reader.arm().unwrap();
        let snapshot = scan(root, &stop, &|_| {}, Some(&reader)).unwrap();
        assert!(snapshot.is_empty());
        thread::sleep(Duration::from_millis(25));
        fs::create_dir(root.join("lost")).unwrap();
        assert_eq!(
            unsafe { WaitForSingleObject(handle(&reader.ready), 3000) },
            WAIT_OBJECT_0
        );
        // Deliberately drop one valid kernel completion, without reporting
        // overflow, just as a faulty provider might lose this change.
        let stale = reader.finish().unwrap().unwrap();
        assert_eq!(stale.get(std::ffi::OsStr::new("lost")), Some(&false));
        reader.arm().unwrap();
        if with_update {
            fs::create_dir(root.join("newer")).unwrap();
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let signal = stop.clone();
        let waiter = thread::spawn(move || {
            let result = rx.recv_timeout(Duration::from_secs(5));
            signal.signal();
            result
        });
        let start = Instant::now();
        follow(
            root,
            &stop,
            &move |e| {
                if matches!(&e, IndexEvent::Batch { entries, last: true, .. }
                    if entries.iter().any(|item| item.name == "lost"))
                {
                    let _ = tx.send(e);
                }
            },
            reader,
            snapshot,
        )
        .unwrap();
        let event = waiter.join().unwrap().expect("root content remained stale");
        assert!(
            matches!(event, IndexEvent::Batch { entries, first: true, last: true, .. } if entries.len() == 1 + usize::from(with_update) &&
                (!with_update || entries.iter().any(|item| item.name == "newer")))
        );
        eprintln!("lost-completion recovery after {:?}", start.elapsed());
    }

    #[test]
    fn desktop_ini_directory_is_a_user_item() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let folder = root.join("Desktop.ini");
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("用户文档.txt"), "user").unwrap();
        let stop = Signal {
            shutdown: AtomicBool::new(false),
            wake: event(false).unwrap(),
        };
        for batched in [true, false] {
            let snapshot = scan_with(root, &stop, &|_| {}, None, batched).unwrap();
            assert_eq!(snapshot.len(), 1, "batched={batched}");
            assert!(snapshot.values().next().unwrap().is_dir);
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let _index = Index::start(vec![root.into()], move |e| {
            let _ = tx.send(e);
        });
        let expect = |path: &Path| {
            let end = Instant::now() + Duration::from_secs(4);
            loop {
                let e = rx
                    .recv_timeout(end.saturating_duration_since(Instant::now()))
                    .unwrap();
                if let IndexEvent::Batch {
                    entries,
                    last: true,
                    ..
                } = e
                    && entries.len() == 1
                    && entries[0].is_dir
                    && entries[0].path == path
                {
                    break;
                }
            }
        };
        expect(&folder);
        let renamed = root.join("renamed");
        fs::rename(&folder, &renamed).unwrap();
        expect(&renamed);
        fs::rename(&renamed, &folder).unwrap();
        expect(&folder);
        assert_eq!(
            fs::read_to_string(folder.join("用户文档.txt")).unwrap(),
            "user"
        );
    }

    #[test]
    fn editing_a_hard_link_updates_every_visible_name() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let a = root.join("a.txt");
        let b = root.join("b.txt");
        fs::write(&a, "x").unwrap();
        fs::hard_link(&a, &b).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let _index = Index::start(vec![root.into()], move |e| {
            let _ = tx.send(e);
        });
        let expect = |size| {
            let end = Instant::now() + Duration::from_secs(4);
            let mut last = vec![];
            loop {
                match rx.recv_timeout(end.saturating_duration_since(Instant::now())) {
                    Ok(IndexEvent::Batch {
                        entries,
                        last: true,
                        ..
                    }) => {
                        if entries.len() == 2 && entries.iter().all(|item| item.size == size) {
                            return;
                        }
                        last = entries;
                    }
                    Ok(_) => (),
                    Err(e) => panic!("{e}; size={size}; snapshot={last:?}"),
                }
            }
        };
        expect(1);
        fs::write(&a, "content").unwrap();
        assert_eq!(Entry::read(&b).unwrap().size, 7);
        expect(7);
    }

    #[test]
    fn swapped_root_cannot_certify_an_unrelated_snapshot() {
        root_swap(true);
    }

    #[test]
    fn swapped_root_cannot_certify_an_unrelated_fallback_snapshot() {
        root_swap(false);
    }

    #[test]
    fn polling_root_replacement_cannot_publish_a_complete_batch() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("mapped");
        let old = dir.path().join("old");
        fs::create_dir(&root).unwrap();
        for i in 0..257 {
            fs::write(root.join(format!("row-{i}")), b"x").unwrap();
        }
        let stop = Signal {
            shutdown: AtomicBool::new(false),
            wake: event(false).unwrap(),
        };
        let sink = move |event| {
            if let IndexEvent::Batch {
                root, first, last, ..
            } = event
            {
                assert!(!last);
                if first {
                    fs::rename(&root, &old).unwrap();
                    fs::create_dir(&root).unwrap();
                }
            }
        };
        assert!(scan(&root, &stop, &sink, None).is_err());
        assert!(dir.path().join("old").exists());
        assert!(require_root(Some((55, 66)), None).is_err());
        assert!(require_root(Some((55, 66)), Some((56, 66))).is_err());
    }

    fn root_swap(batched: bool) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("mapped");
        let a = dir.path().join("A");
        let b = dir.path().join("B");
        fs::create_dir(&root).unwrap();
        fs::write(root.join("original"), b"a").unwrap();
        let reader = Reader::new(&root).unwrap();
        assert!(reader.identity.is_some());
        fs::rename(&root, &a).unwrap();
        fs::create_dir(&root).unwrap();
        for i in 0..257 {
            fs::write(root.join(format!("other-{i}")), b"b").unwrap();
        }
        let stop = Signal {
            shutdown: AtomicBool::new(false),
            wake: event(false).unwrap(),
        };
        let published = Arc::new(AtomicBool::new(false));
        let flag = published.clone();
        let sink = move |event| {
            if let IndexEvent::Batch {
                root, first, last, ..
            } = event
            {
                if first && !last && a.exists() {
                    fs::rename(&root, &b).unwrap();
                    fs::rename(&a, &root).unwrap();
                }
                if last {
                    flag.store(true, Ordering::Release);
                }
            }
        };
        let result = scan_with(&root, &stop, &sink, reader.identity, batched);
        assert!(
            !published.load(Ordering::Acquire),
            "published an unrelated directory"
        );
        assert!(result.is_err());
    }

    #[test]
    fn replacing_files_between_batches_does_not_mix_two_identities() {
        replacement_check(true);
        replacement_check(false);
    }

    fn replacement_check(batched: bool) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("files");
        let old = dir.path().join("old");
        fs::create_dir(&root).unwrap();
        fs::create_dir(&old).unwrap();
        let names: Vec<_> = (0..480).map(|i| format!("item-{i:04}.txt")).collect();
        for name in &names {
            fs::write(root.join(name), b"x").unwrap();
        }
        let stop = Signal {
            shutdown: AtomicBool::new(false),
            wake: event(false).unwrap(),
        };
        let reader = Reader::new(&root).unwrap();
        let dst = old.clone();
        let replace = move |event| {
            if let IndexEvent::Batch {
                first: true,
                last: false,
                entries,
                root,
            } = event
            {
                // Keep the originals alive so Windows cannot recycle the IDs.
                let seen: BTreeSet<_> = entries.iter().map(|e| &e.name).collect();
                for name in names.iter().filter(|n| !seen.contains(n)) {
                    fs::rename(root.join(name), dst.join(name)).unwrap();
                    fs::write(root.join(name), b"new item").unwrap();
                }
            }
        };
        let snapshot = scan_with(&root, &stop, &replace, reader.identity, batched).unwrap();
        let mut count = 0;
        for item in fs::read_dir(&old).unwrap() {
            let item = item.unwrap();
            let row = &snapshot[&item.file_name()];
            // A concurrent enumeration can return either object. Its ID,
            // attributes and size must always describe *that same* object.
            let original = Entry::read(&item.path()).unwrap();
            let current = Entry::read(&row.path).unwrap();
            assert!(original.id.is_some() && original.id != current.id);
            assert!(
                (row.id == original.id && row.size == original.size && row.verify().is_err())
                    || (row.id == current.id && row.size == current.size && row.verify().is_ok()),
                "mixed metadata and identity: row={row:?} old={original:?} new={current:?}"
            );
            count += 1;
        }
        assert_eq!(count, 480 - 256);
    }

    #[test]
    fn separate_desktops_continue_while_a_missing_mapping_retries() {
        use std::sync::mpsc;
        let dir = tempfile::tempdir().unwrap();
        let user = dir.path().join("redirected");
        let public = dir.path().join("public");
        let mapping = dir.path().join("absent");
        for root in [&user, &public] {
            fs::create_dir(root).unwrap();
            fs::write(root.join("同名.txt"), b"local").unwrap();
            fs::write(root.join("DeSkToP.iNi"), b"metadata").unwrap();
        }
        let (tx, rx) = mpsc::channel();
        let _index = Index::start(
            vec![user.clone(), public.clone(), mapping.clone(), user.clone()],
            move |e| {
                let _ = tx.send(e);
            },
        );
        let mut seen = BTreeSet::new();
        let mut failed = false;
        let deadline = Instant::now() + Duration::from_secs(12);
        while seen.len() < 3 {
            let event = rx
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .unwrap();
            match event {
                IndexEvent::Failed { root, .. } => {
                    assert_eq!(root, mapping);
                    assert!(!failed);
                    failed = true;
                    fs::create_dir(&mapping).unwrap();
                    fs::write(mapping.join("同名.txt"), b"new").unwrap();
                }
                IndexEvent::Batch {
                    root,
                    entries,
                    first,
                    last,
                } => {
                    assert!(first && last);
                    assert_eq!(entries.len(), 1);
                    assert_eq!(entries[0].path, root.join("同名.txt"));
                    assert!(seen.insert(root));
                }
            }
        }
        assert!(failed);
        assert_eq!(seen, BTreeSet::from([user, public, mapping]));
    }

    #[test]
    fn quiet_replaced_root_is_rebound_without_a_manual_refresh() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("mapped");
        let old = dir.path().join("previous");
        fs::create_dir(&root).unwrap();
        fs::write(root.join("before.txt"), "old").unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let _index = Index::start(vec![root.clone()], move |e| {
            let _ = tx.send(e);
        });
        let expect = |name: &str| {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(8);
            loop {
                let event = rx
                    .recv_timeout(deadline.saturating_duration_since(std::time::Instant::now()))
                    .unwrap();
                if let IndexEvent::Batch {
                    entries,
                    first: true,
                    last: true,
                    ..
                } = event
                    && entries.len() == 1
                    && entries[0].name == name
                {
                    assert_eq!(entries[0].path, root.join(name));
                    break;
                }
            }
        };
        expect("before.txt");
        fs::rename(&root, &old).unwrap();
        fs::create_dir(&root).unwrap();
        fs::write(root.join("after.txt"), "new").unwrap();
        expect("after.txt");
        fs::write(old.join("ignore.txt"), "old").unwrap();
        fs::rename(root.join("after.txt"), root.join("updated.txt")).unwrap();
        expect("updated.txt");
    }

    #[test]
    fn overflow_truncation_and_alignment_force_rescan() {
        let words = [0, 1, 2, 0x61];
        assert_eq!(
            parse_names(&words, 14).unwrap().pop_first(),
            Some(("a".into(), false))
        );
        for size in [0, 4, 12, 13, 17] {
            assert!(parse_names(&words, size).is_none());
        }
        assert!(parse_names(&[13, 1, 2, 0x61], 16).is_none());
        assert!(parse_names(&[0, 1, 4, 0x002e002e], 16).is_none());
        assert!(parse_names(&[0, 999, 2, 0x61], 16).is_none());
    }

    #[test]
    fn idle_to_create_rename_delete_and_refresh() {
        let temp = tempfile::tempdir().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let watcher = Index::start(vec![temp.path().into()], move |e| {
            let _ = tx.send(e);
        });
        let expect = |name: Option<&str>| {
            let end = std::time::Instant::now() + std::time::Duration::from_secs(6);
            loop {
                let event = rx
                    .recv_timeout(end.saturating_duration_since(std::time::Instant::now()))
                    .unwrap();
                if let IndexEvent::Batch {
                    entries,
                    last: true,
                    ..
                } = event
                    && entries.first().map(|x| x.name.as_str()) == name
                    && entries.len() == usize::from(name.is_some())
                {
                    break;
                }
            }
        };
        expect(None);
        let a = temp.path().join("目录.txt");
        let b = temp.path().join("renamed.png");
        fs::write(&a, "ok").unwrap();
        expect(Some("目录.txt"));
        fs::rename(a, &b).unwrap();
        expect(Some("renamed.png"));
        watcher.refresh();
        expect(Some("renamed.png"));
        let upper = temp.path().join("RENAMED.PNG");
        fs::rename(b, &upper).unwrap();
        expect(Some("RENAMED.PNG"));
        fs::remove_file(upper).unwrap();
        expect(None);
    }
}
