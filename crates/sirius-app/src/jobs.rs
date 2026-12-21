use crate::{model::*, pins, win::*};
use sirius_core::Topology;
use sirius_index::{Entry, Index, IndexEvent};
use sirius_storage::Store;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::{
    collections::BTreeSet,
    io::Write,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        mpsc::{self, Receiver, Sender},
    },
    thread,
    time::SystemTime,
};
pub enum Reply {
    Prepared,
    Finished(Box<dyn FnOnce(&mut crate::App) + Send>),
    Control(crate::control::Call),
    Search(
        Arc<std::sync::atomic::AtomicBool>,
        Vec<crate::search::ResultRow>,
        bool,
    ),
    TrayReady(u64, bool),
    TrayCommand(usize),
    TrayPanel(Id, bool),
    Scan {
        epoch: u64,
        views: Views,
        pins: Vec<Pin>,
        ready: bool,
        desktop: DesktopScan,
        failed: BTreeSet<PathBuf>,
    },
    Dropped(Id, Vec<PathBuf>, (i32, i32), u64),
    Pin(pins::Target, Vec<Entry>),
    Sample(u64, Result<Topology, String>),
    Integration(Result<(), String>),
    Alert(String),
    Saved(u64),
    SaveError(u64, String),
    Snapshot(Result<Snapshot, String>),
    Applet(crate::applets::AppletEvent),
}

pub enum Snapshot {
    Imported(Box<Workspace>, bool),
    Exported(PathBuf),
}
#[derive(Clone)]
pub struct Sink {
    window: isize,
    tx: Sender<Reply>,
    wake_pending: Arc<AtomicBool>,
    pin_generation: Arc<AtomicU64>,
}
impl Sink {
    pub fn new(h: HWND) -> (Self, Receiver<Reply>) {
        let (tx, rx) = mpsc::channel();
        (
            Self {
                window: h as _,
                tx,
                wake_pending: Arc::new(AtomicBool::new(false)),
                pin_generation: Arc::new(AtomicU64::new(0)),
            },
            rx,
        )
    }
    pub fn send(&self, msg: Reply) {
        if self.tx.send(msg).is_ok() {
            self.wake();
        }
    }

    // All producers share a single queued wake, not a single reply. Publish
    // the reply first. The UI clears the flag before trying to receive so a
    // racing sender is either in this batch or requests another turn.
    pub(super) fn wake(&self) -> bool {
        if self.window == 0 {
            return false;
        }
        if self.wake_pending.swap(true, Ordering::AcqRel) {
            return true;
        }
        let h = self.window as HWND;
        // Avoid waiting for the UI when the posted-message queue is full.
        if unsafe { PostMessageW(h, WAKE, 0, 0) != 0 || SendNotifyMessageW(h, WAKE, 0, 0) != 0 } {
            return true;
        }
        self.begin_batch();
        false
    }

    pub(super) fn begin_batch(&self) {
        self.wake_pending.swap(false, Ordering::AcqRel);
    }

    pub(super) fn wake_pending(&self) -> bool {
        self.wake_pending.load(Ordering::Acquire)
    }

    pub fn sample(&self, generation: u64, live: Arc<Workspace>) {
        let sink = self.clone();
        thread::spawn(move || {
            sink.send(Reply::Sample(
                generation,
                sirius_platform::sample(&live.layouts),
            ))
        });
    }
    pub fn pin_generation(&self) -> u64 {
        self.pin_generation.load(Ordering::Acquire)
    }
    pub fn invalidate_pins(&self) {
        self.pin_generation.fetch_add(1, Ordering::AcqRel);
    }
    pub fn dropped(&self, id: Id, paths: Vec<PathBuf>, point: (i32, i32)) {
        self.send(Reply::Dropped(id, paths, point, self.pin_generation()));
    }
    pub fn read_paths(&self, target: pins::Target, paths: Vec<PathBuf>) {
        let sink = self.clone();
        thread::spawn(move || {
            let entries: Result<Vec<_>, _> = paths.iter().map(|p| Entry::read(p)).collect();
            sink.send(match entries {
                Ok(items) => Reply::Pin(target, items),
                Err(_) => {
                    Reply::Alert(sirius_i18n::t("部分文件无法读取，已取消本次分组操作。").into())
                }
            });
        });
    }
}
pub enum Disk {
    Save(u64, Session),
    Log(&'static str, serde_json::Value),
    Timing(crate::input::DragTrace),
    Close,
}
pub fn stamp() -> u128 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
}
struct WriterCloser {
    tx: Sender<Disk>,
    join: thread::JoinHandle<Result<(), String>>,
}
#[derive(Clone)]
pub struct WriterShutdown {
    closer: Arc<Mutex<Option<WriterCloser>>>,
    closed: Arc<AtomicBool>,
}
impl WriterShutdown {
    pub fn close_with_log(&self, log_entry: Option<(&'static str, serde_json::Value)>) -> Result<(), String> {
        let Some(closer) = self.closer.lock().unwrap_or_else(|e| e.into_inner()).take() else {
            return Ok(());
        };
        self.closed.store(true, Ordering::Release);
        if let Some((name, value)) = log_entry {
            let _ = closer.tx.send(Disk::Log(name, value));
        }
        let _ = closer.tx.send(Disk::Close);
        closer
            .join
            .join()
            .map_err(|_| sirius_i18n::t("存储服务退出异常"))?
    }
}
pub struct Writer {
    tx: Sender<Disk>,
    snapshot_pending: bool,
    snapshot_sink: Sink,
    shutdown: WriterShutdown,
}
impl Writer {
    pub fn new(mut store: Store<Session>, sink: Sink) -> Self {
        let (tx, rx) = mpsc::channel();
        let snapshot_sink = sink.clone();
        let join = thread::spawn(move || {
            let mut pending = None;
            while let Ok(cmd) = rx.recv() {
                match cmd {
                    Disk::Save(rev, mut session) => {
                        // Keep the full undo chain in RAM while reducing only its
                        // persisted copy if the document exceeds the format limit.
                        let result = loop {
                            match store.save(rev, &session) {
                                Err(e)
                                    if e.kind() == std::io::ErrorKind::FileTooLarge
                                        && session.trim_oldest_half() =>
                                {
                                    continue;
                                }
                                result => break result,
                            }
                        };
                        if let Err(e) = result {
                            // Each save has its own control receipt and workflow barrier.
                            sink.send(Reply::SaveError(rev, e.to_string()));
                            pending = Some((rev, session));
                            log(
                                &store.root,
                                "save_error",
                                serde_json::json!({"revision":rev}),
                            );
                        } else {
                            pending = None;
                            sink.send(Reply::Saved(rev));
                        }
                    }
                    Disk::Log(name, v) => log(&store.root, name, v),
                    Disk::Timing(trace) => {
                        log(&store.root, "drag_samples", serde_json::json!(trace))
                    }
                    Disk::Close => {
                        if let Some((rev, v)) = pending {
                            store.save(rev, &v).map_err(|e| e.to_string())?;
                        }
                        return store.close().map_err(|e| e.to_string());
                    }
                }
            }
            Err(sirius_i18n::t("存储线程意外停止").into())
        });
        let shutdown = WriterShutdown {
            closer: Arc::new(Mutex::new(Some(WriterCloser {
                tx: tx.clone(),
                join,
            }))),
            closed: Arc::new(AtomicBool::new(false)),
        };
        Self {
            tx,
            shutdown,
            snapshot_sink,
            snapshot_pending: false,
        }
    }
    pub fn shutdown_handle(&self) -> WriterShutdown {
        self.shutdown.clone()
    }
    pub fn snapshot_pending(&self) -> bool {
        self.snapshot_pending
    }
    pub fn snapshot_received(&mut self) {
        self.snapshot_pending = false;
    }
    fn snapshot(
        &mut self,
        job: impl FnOnce() -> Result<Snapshot, String> + Send + 'static,
    ) -> Result<(), String> {
        if self.snapshot_pending {
            return Err(sirius_i18n::t("有快照正在读写，请稍后再试。").into());
        }
        // A user-selected path may stall on a network drive. Keep it out of
        // the ordered profile/receipt queue, without allocating a permanent
        // worker or retaining a backlog of entire workspaces. Only the UI
        // clears this flag, after receiving the (possibly failed) result.
        let sink = self.snapshot_sink.clone();
        thread::Builder::new()
            .name("snapshot".into())
            .spawn(move || {
                let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(job))
                    .unwrap_or_else(|_| {
                        Err(sirius_i18n::t("快照读写异常中止，请核对文件后重试。").into())
                    });
                sink.send(Reply::Snapshot(outcome));
            })
            .map_err(|e| sirius_i18n::tf!("无法启动快照读写。\n{e}"))?;
        self.snapshot_pending = true;
        Ok(())
    }
    pub fn import(&mut self, path: PathBuf, add: bool) -> Result<(), String> {
        self.snapshot(move || {
            let w = sirius_storage::import::<Workspace>(&path).map_err(|_| {
                sirius_i18n::t("无法打开快照，请检查文件类型、内容和校验码。").to_string()
            })?;
            Ok(Snapshot::Imported(Box::new(w), add))
        })
    }
    pub fn export(&mut self, rev: u64, live: Arc<Workspace>, path: PathBuf) -> Result<(), String> {
        self.snapshot(move || {
            sirius_storage::export(&path, rev, &*live)
                .map_err(|e| sirius_i18n::tf!("导出失败，未覆盖原文件。\n{e}"))?;
            Ok(Snapshot::Exported(path))
        })
    }
    pub fn send(&self, msg: Disk) {
        if self.tx.send(msg).is_err() && !self.shutdown.closed.load(Ordering::Acquire) {
            error(sirius_i18n::t("存储线程不可用，请尽快导出快照。"))
        }
    }
    pub fn close(self) -> Result<(), String> {
        self.shutdown.close_with_log(None)
    }
}
fn log(root: &Path, name: &'static str, metrics: serde_json::Value) {
    let file = root.join("logs/session.jsonl");
    if std::fs::metadata(&file).is_ok_and(|m| m.len() > 2 * 1024 * 1024) {
        let _ = std::fs::rename(&file, file.with_extension("previous.jsonl"));
    }
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(file)
    {
        let _ = writeln!(
            f,
            "{}",
            serde_json::json!({"at_ms":stamp(),"event":name,"data":metrics})
        );
    }
}
pub enum Request {
    Watch(u64, Arc<Workspace>),
    Refresh,
    CheckDesktop,
    Change(u64, IndexEvent),
    Quit,
}
fn index_views(
    live: &mut Arc<Workspace>,
    desktop: &[PathBuf],
    files: &Catalog,
    identities_ready: bool,
) -> (Views, Vec<Pin>) {
    let (views, pins) = classify(live, desktop, files, identities_ready);
    if pins != live.pins {
        // Watch is updated on user edits. A subsequent watcher event must also see a
        // previous identity-based rename when no intervening user edit took place.
        Arc::make_mut(live).pins.clone_from(&pins);
    }
    (views, pins)
}
pub fn watch(desktop: Vec<PathBuf>, sink: Sink) -> Sender<Request> {
    watch_sources(sink, move || Ok(desktop.clone()))
}

pub fn watch_system(sink: Sink) -> Sender<Request> {
    watch_sources(sink, || unsafe {
        use windows::Win32::System::Ole::{OleInitialize, OleUninitialize};
        OleInitialize(None).map_err(std::io::Error::other)?;
        let result = sirius_index::desktop_dirs();
        OleUninitialize();
        result
    })
}

#[derive(Clone, Copy, Debug, Default)]
pub struct DesktopScan {
    pub generation: u64,
    pub unavailable: bool,
}

fn watch_sources(
    sink: Sink,
    mut resolve: impl FnMut() -> std::io::Result<Vec<PathBuf>> + Send + 'static,
) -> Sender<Request> {
    use std::time::{Duration, Instant};
    let (tx, rx) = mpsc::channel();
    let events = tx.clone();
    thread::spawn(move || {
        let mut desktop = Vec::new();
        let mut generation = 0;
        let mut retry: Option<Instant> = None;
        let mut index: Option<Index> = None;
        let mut roots = BTreeSet::new();
        let mut complete = BTreeSet::new();
        let mut files = Catalog::new();
        let mut batches = Catalog::new();
        let mut epoch = 0;
        let mut sequence = 0;
        let mut live = Arc::new(Workspace::default());
        let mut failed = BTreeSet::new();
        loop {
            // No background polling for a healthy desktop. A failed folder
            // lookup has no directory handle that can announce its recovery.
            let req = if let Some(at) = retry {
                match rx.recv_timeout(at.saturating_duration_since(Instant::now())) {
                    Ok(r) => r,
                    Err(mpsc::RecvTimeoutError::Timeout) => Request::CheckDesktop,
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                }
            } else if let Ok(r) = rx.recv() {
                r
            } else {
                break;
            };
            let refresh = matches!(req, Request::Refresh);
            let check_only = matches!(req, Request::CheckDesktop);
            let mut recheck = refresh || check_only || generation == 0;
            let mut sources_changed = false;
            match req {
                Request::Quit => break,
                Request::Watch(n, workspace) => {
                    live = workspace;
                    epoch = n;
                    sources_changed = true;
                }
                Request::CheckDesktop | Request::Refresh => {}
                Request::Change(n, _) if n != sequence => continue,
                Request::Change(_, IndexEvent::Failed { root, .. }) => {
                    recheck |= desktop.contains(&root);
                    batches.remove(&root);
                    complete.remove(&root);
                    files.remove(&root);
                    failed.insert(root);
                }
                Request::Change(
                    _,
                    IndexEvent::Batch {
                        root,
                        entries,
                        first,
                        last,
                    },
                ) => {
                    let batch = batches.entry(root.clone()).or_default();
                    if first {
                        batch.clear();
                        complete.remove(&root);
                    }
                    batch.extend(entries.into_iter().map(Arc::new));
                    if !last {
                        continue;
                    }
                    failed.remove(&root);
                    complete.insert(root.clone());
                    files.insert(root.clone(), batches.remove(&root).unwrap_or_default());
                }
            }
            let mut redirected = false;
            if recheck {
                let current = resolve().unwrap_or_default();
                retry = current
                    .is_empty()
                    .then(|| Instant::now() + Duration::from_secs(15));
                if current != desktop || generation == 0 {
                    generation += 1;
                    desktop = current;
                    redirected = true;
                } else if check_only {
                    continue;
                }
            }
            if redirected || sources_changed || refresh {
                let target = live.roots(&desktop);
                if redirected || target != roots {
                    // A previous root may still be mapped by a Folder panel.
                    // Its watcher must not certify the new desktop before a
                    // complete, independent enumeration of the new sources.
                    sequence += 1;
                    let seq = sequence;
                    roots = target;
                    files.retain(|root, _| {
                        roots.contains(root) && !(redirected && desktop.contains(root))
                    });
                    batches.clear();
                    failed.clear();
                    complete.clear();
                    let events = events.clone();
                    index = (!roots.is_empty()).then(|| {
                        Index::start(
                            desktop.iter().chain(roots.iter()).cloned().collect(),
                            move |e| {
                                let _ = events.send(Request::Change(seq, e));
                            },
                        )
                    });
                } else if refresh {
                    complete.clear();
                    if let Some(i) = &index {
                        i.refresh();
                    }
                }
            }
            let unavailable = desktop.is_empty() || desktop.iter().any(|p| failed.contains(p));
            let ready = !unavailable && desktop.iter().all(|p| complete.contains(p));
            let (views, pins) =
                index_views(&mut live, &desktop, &files, ready && complete == roots);
            sink.send(Reply::Scan {
                epoch,
                views,
                pins,
                ready,
                desktop: DesktopScan {
                    generation,
                    unavailable,
                },
                failed: failed.clone(),
            });
        }
    });
    tx
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slow_snapshot_does_not_hold_up_profile_saves() {
        use std::time::Duration;
        let tmp = tempfile::tempdir().unwrap();
        let open = || Store::<Session>::open(tmp.path().to_owned()).unwrap();
        let (store, _) = open();
        let (sink, rx) = Sink::new(NONE);
        let mut writer = Writer::new(store, sink);
        let (begun, started) = mpsc::channel();
        let (unblock, wait) = mpsc::channel();
        let timeout = Duration::from_secs(4);
        writer
            .snapshot(move || {
                begun.send(()).unwrap();
                let _ = wait.recv_timeout(Duration::from_secs(12));
                Err("slow snapshot".into())
            })
            .unwrap();
        started.recv_timeout(timeout).unwrap();
        writer.send(Disk::Save(1, Session::default()));
        let first = rx.recv_timeout(timeout);
        unblock.send(()).unwrap();
        assert!(
            matches!(first, Ok(Reply::Saved(1))),
            "save never acknowledged while snapshot was waiting"
        );
        assert!(
            matches!(rx.recv_timeout(timeout), Ok(Reply::Snapshot(Err(e))) if e == "slow snapshot")
        );
        assert!(writer.snapshot_pending());
        assert!(writer.import(tmp.path().join("second"), true).is_err());
        writer.snapshot_received();
        assert!(!writer.snapshot_pending());
        writer.close().unwrap();
        assert_eq!(open().1.revision, 1);
    }

    #[test]
    fn snapshots_use_the_requested_revision_and_report_failures_before_retry() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("Workspace.json");
        let (store, _) = Store::<Session>::open(tmp.path().to_owned()).unwrap();
        let (sink, rx) = Sink::new(NONE);
        let mut writer = Writer::new(store, sink);
        let receipt = |w: &mut Writer| {
            let Reply::Snapshot(result) =
                rx.recv_timeout(std::time::Duration::from_secs(4)).unwrap()
            else {
                panic!("missing snapshot result");
            };
            assert!(w.snapshot_pending());
            w.snapshot_received();
            result
        };
        let mut current = Session::default();
        let old = current.live.clone();
        writer
            .export(17, current.live.clone(), file.clone())
            .unwrap();
        Arc::make_mut(&mut current.live).panels[0].title = "later".into();
        assert!(matches!(receipt(&mut writer), Ok(Snapshot::Exported(p)) if p == file));
        writer.export(18, current.live, file.clone()).unwrap();
        assert!(
            receipt(&mut writer).is_err(),
            "must not replace an existing snapshot"
        );
        for add in [true, false] {
            writer.import(file.clone(), add).unwrap();
            assert!(
                matches!(receipt(&mut writer), Ok(Snapshot::Imported(w, a)) if a == add && *w == *old)
            );
        }
        std::fs::write(&file, b"invalid").unwrap();
        writer.import(file, false).unwrap();
        assert!(receipt(&mut writer).is_err());
        writer.close().unwrap();
    }

    #[test]
    fn failed_saves_each_report_their_own_revision_then_recover() {
        use std::{fs::OpenOptions, os::windows::fs::OpenOptionsExt, time::Duration};
        let tmp = tempfile::tempdir().unwrap();
        let open = || Store::<Session>::open(tmp.path().to_owned()).unwrap();
        let (mut store, _) = open();
        let initial = Session::default();
        store.save(1, &initial).unwrap();
        let lock = OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(tmp.path().join("workspaces/default.json"))
            .unwrap();
        let (sink, rx) = Sink::new(NONE);
        let writer = Writer::new(store, sink);
        for r in [2, 3] {
            writer.send(Disk::Save(r, initial.clone()));
        }
        let receipt = || rx.recv_timeout(Duration::from_secs(4)).unwrap();
        for r in [2, 3] {
            assert!(matches!(receipt(), Reply::SaveError(failed,_) if failed == r));
        }
        drop(lock);
        writer.send(Disk::Save(4, initial));
        assert!(matches!(receipt(), Reply::Saved(4)));
        writer.close().unwrap();
        assert_eq!(open().1.revision, 4);
    }
    #[test]
    fn desktop_redirect_invalidates_same_roots_and_ignores_late_batches() {
        use std::{fs, sync::atomic::AtomicUsize, time::Duration};
        let tmp = tempfile::tempdir().unwrap();
        let [a, b, public] = ["A", "B", "Common"].map(|d| {
            let path = tmp.path().join(d);
            fs::create_dir(&path).unwrap();
            fs::write(path.join(format!("{d}.txt")), d).unwrap();
            path
        });
        // Keep both desktops as explicit folder panels. The watch set does
        // not change when the Known Folder points to another directory.
        let mut workspace = Workspace::default();
        let fa = workspace.add("A".into(), Kind::Folder(a.clone()));
        let fb = workspace.add("B".into(), Kind::Folder(b.clone()));
        let workspace = Arc::new(workspace);
        let selected = Arc::new(AtomicUsize::new(0));
        let (sink, rx) = Sink::new(NONE);
        let tx = watch_sources(sink, {
            let selected = selected.clone();
            let sources = [a.clone(), b.clone()];
            move || {
                let dir = sources
                    .get(selected.load(Ordering::Acquire))
                    .ok_or(std::io::ErrorKind::NotFound)?;
                Ok(vec![dir.clone(), public.clone()])
            }
        });
        let read = |epoch_expected: u64,
                    generation_expected: u64,
                    ready_expected: bool,
                    unavailable_expected: bool,
                    folders_ready: bool| {
            loop {
                let Reply::Scan {
                    epoch,
                    views,
                    ready,
                    desktop,
                    ..
                } = rx.recv_timeout(Duration::from_secs(5)).unwrap()
                else {
                    panic!()
                };
                if epoch != epoch_expected || desktop.generation < generation_expected {
                    continue;
                }
                assert_eq!(desktop.generation, generation_expected);
                assert_eq!(desktop.unavailable, unavailable_expected);
                if !ready_expected {
                    assert!(!ready);
                }
                if ready_expected != ready
                    || folders_ready
                        && (![fa, fb]
                            .iter()
                            .all(|p| views.get(p).is_some_and(|v| v.len() == 1)))
                {
                    continue;
                }
                let mut names: Vec<_> = views
                    .into_iter()
                    .filter(|(p, _)| ![fa, fb].contains(p))
                    .flat_map(|(_, rows)| rows.into_iter().map(|r| r.entry.name.clone()))
                    .collect();
                names.sort();
                return names;
            }
        };
        tx.send(Request::Watch(1, workspace.clone())).unwrap();
        assert_eq!(read(1, 1, true, false, true), ["A.txt", "Common.txt"]);
        selected.store(1, Ordering::Release);
        tx.send(Request::CheckDesktop).unwrap();
        assert!(read(1, 2, false, false, false).is_empty());
        assert_eq!(read(1, 2, true, false, true), ["B.txt", "Common.txt"]);
        tx.send(Request::Change(
            1,
            IndexEvent::Batch {
                root: b,
                entries: vec![Entry::read(&a.join("A.txt")).unwrap()],
                first: true,
                last: true,
            },
        ))
        .unwrap();
        tx.send(Request::Watch(2, workspace)).unwrap();
        assert_eq!(read(2, 2, true, false, true), ["B.txt", "Common.txt"]);
        selected.store(2, Ordering::Release);
        tx.send(Request::CheckDesktop).unwrap();
        assert!(read(2, 3, false, true, true).is_empty());
        selected.store(0, Ordering::Release);
        tx.send(Request::Refresh).unwrap();
        assert!(read(2, 4, false, false, false).is_empty());
        assert_eq!(read(2, 4, true, false, true), ["A.txt", "Common.txt"]);
        tx.send(Request::Quit).unwrap();
    }
    #[test]
    fn observed_aliases_make_an_existing_pin_path_bound_once() {
        use std::fs;
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_owned();
        let desktop = std::slice::from_ref(&root);
        let a = root.join("a.png");
        let b = root.join("b.bin");
        fs::write(&a, "intact").unwrap();
        let mut workspace = Workspace::default();
        workspace.pin(1, vec![Entry::read(&a).unwrap()]);
        let json = serde_json::to_string(&workspace).unwrap();
        assert!(!json.contains("path_bound"));
        let mut live: Arc<Workspace> = Arc::new(serde_json::from_str(&json).unwrap());
        assert_eq!(workspace, *live);
        fs::hard_link(&a, &b).unwrap();
        // The fast directory pages carry an identity but no link count.
        let entries = [&a, &b].map(|path| {
            let mut item = Entry::read(path).unwrap();
            item.path_bound = false;
            Arc::new(item)
        });
        let mut files = Catalog::from([(root.clone(), entries.to_vec())]);
        index_views(&mut live, desktop, &files, false);
        assert_eq!(workspace.pins, live.pins);
        let (_, marked) = index_views(&mut live, desktop, &files, true);
        assert!(marked[0].item.path_bound);
        assert_eq!(index_views(&mut live, desktop, &files, true).1, marked);
        let json = serde_json::to_string(&*live).unwrap();
        assert!(json.contains("path_bound"));
        let mut live: Arc<Workspace> = Arc::new(serde_json::from_str(&json).unwrap());
        fs::remove_file(&a).unwrap();
        files.get_mut(&root).unwrap().remove(0);
        let (views, pins) = index_views(&mut live, desktop, &files, true);
        assert_eq!(pins, marked);
        assert!(views[&1][0].missing);
        assert!(
            views
                .values()
                .flatten()
                .any(|row| !row.assigned && row.entry.path == b)
        );
    }

    #[test]
    fn an_unwatched_alias_or_replaced_destination_is_not_a_rename() {
        use std::fs;
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("desktop");
        fs::create_dir(&root).unwrap();
        let a = root.join("a.png");
        let b = root.join("b.bin");
        let outside = dir.path().join("unwatched");
        fs::write(&a, "intact").unwrap();
        let mut workspace = Workspace::default();
        workspace.pin(1, vec![Entry::read(&a).unwrap()]);
        let mut live = Arc::new(workspace);
        fs::rename(&a, &b).unwrap();
        let files = Catalog::from([(root.clone(), vec![Arc::new(Entry::read(&b).unwrap())])]);
        fs::hard_link(&b, &outside).unwrap();
        let check = |live: &mut Arc<Workspace>| {
            let (views, pins) = index_views(live, std::slice::from_ref(&root), &files, true);
            assert_eq!(pins[0].item.path, a);
            assert!(views[&1][0].missing);
        };
        check(&mut live);
        fs::remove_file(&b).unwrap();
        fs::write(&b, "replacement").unwrap();
        check(&mut live);
        assert_eq!(fs::read_to_string(outside).unwrap(), "intact");
    }

    #[test]
    fn incomplete_and_ambiguous_scans_never_steal_a_pin_and_rename_survives_removal() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_owned();
        let a = root.join("a.txt");
        let b = root.join("b.txt");
        let c = root.join("c.txt");
        std::fs::write(&a, "unchanged").unwrap();
        let mut workspace = Workspace::default();
        workspace.pin(1, vec![Entry::read(&a).unwrap()]);
        let mut live = Arc::new(workspace);
        std::fs::rename(&a, &b).unwrap();
        std::fs::hard_link(&b, &c).unwrap();
        let mut files = Catalog::from([(root.clone(), vec![Arc::new(Entry::read(&b).unwrap())])]);
        let check = |live: &mut Arc<Workspace>,
                     files: &Catalog,
                     ready: bool,
                     expected: &Path,
                     missing: bool| {
            let (views, pins) = index_views(live, std::slice::from_ref(&root), files, ready);
            assert_eq!(pins[0].item.path, expected);
            assert_eq!(views[&1][0].missing, missing);
            assert_eq!(live.pins, pins);
        };
        check(&mut live, &files, false, &a, true);
        files
            .get_mut(&root)
            .unwrap()
            .push(Arc::new(Entry::read(&c).unwrap()));
        check(&mut live, &files, true, &a, true);
        std::fs::remove_file(&c).unwrap();
        files.get_mut(&root).unwrap().pop();
        check(&mut live, &files, true, &b, false);
        std::fs::remove_file(&b).unwrap();
        files.get_mut(&root).unwrap().clear();
        check(&mut live, &files, true, &b, true);
    }
}
