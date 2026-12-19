use super::{helper, wide};
use lru::LruCache;
use sirius_core::IconPixels;
use sirius_index::IconRevision;
use std::{
    collections::{HashMap, VecDeque},
    ffi::OsString,
    io::{self, Read, Write},
    num::NonZeroUsize,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
    process::{Child, Stdio},
    sync::{
        Arc, Condvar, Mutex,
        mpsc::{self, Receiver, Sender, SyncSender},
    },
    thread,
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::SIZE,
        Graphics::Gdi::*,
        Storage::FileSystem::*,
        UI::{
            Shell::*,
            WindowsAndMessaging::{DestroyIcon, GetIconInfo, ICONINFO},
        },
    },
    core::PCWSTR,
};

const MAX: u32 = 192;
const BYTES: usize = 9 * 1024 * 1024;
const PREVIEW: u32 = 16;
const PREVIEW_COUNT: usize = 3072;
const HELPER_TIMEOUT: Duration = Duration::from_millis(2200);
const EXTRA_WORKER_IDLE: Duration = Duration::from_secs(20);
const REQUEST_CAPACITY: usize = 512;

#[derive(Debug)]
pub struct Icon {
    pub width: u32,
    pub height: u32,
    /// Top-down 32-bit premultiplied BGRA, width * 4 bytes per row.
    pub pixels: IconPixels,
}

impl Icon {
    // Keep a tiny fallback for working sets larger than the full-size cache. Without
    // it, every repaint of a crowded desktop evicts the next visibly needed icon.
    fn preview(&self) -> Self {
        let side = self.width.max(self.height);
        let width = (self.width * PREVIEW / side).clamp(1, self.width);
        let height = (self.height * PREVIEW / side).clamp(1, self.height);
        let mut pixels = Vec::with_capacity((width * height * 4) as usize);
        for y in 0..height {
            let row = (y * self.height / height) * self.width;
            for x in 0..width {
                let start = ((row + x * self.width / width) * 4) as usize;
                pixels.extend_from_slice(&self.pixels[start..start + 4]);
            }
        }
        Self {
            width,
            height,
            pixels: pixels.into(),
        }
    }
}

#[derive(Clone, Hash, PartialEq, Eq)]
struct Key {
    path: PathBuf,
    size: u32,
    revision: IconRevision,
}

enum Slot {
    Ready { icon: Arc<Icon>, generation: u64 },
    Failed(Instant),
}
impl Slot {
    fn bytes(&self) -> usize {
        match self {
            Self::Ready { icon, .. } => icon.pixels.len(),
            Self::Failed(_) => 0,
        }
    }
}

/// Completion tokens for one painted viewport. They keep neither paths nor
/// image data alive, even if a panel closes or scrolls past a slow request.
#[derive(Default)]
pub struct IconUpdates {
    pending: Vec<std::sync::Weak<()>>,
    full: bool,
}

impl IconUpdates {
    pub fn ready(&self) -> bool {
        self.full || self.pending.iter().any(|job| job.strong_count() == 0)
    }
    pub fn clear(&mut self) {
        self.pending.clear();
        self.full = false;
    }
}

struct Pending {
    seen: Instant,
    generation: u64,
    in_flight: bool,
    // The cache is the only strong owner. A completed, failed or stale
    // request releases this token before notifying the UI thread.
    live: Arc<()>,
}

enum Claim {
    Run(u64),
    Skip { notify: bool },
}

// Keep both ends of the request channel alive if the OS refuses the first
// thread creation. Only the worker takes ownership of the receiver.
struct Startup {
    rx: Receiver<Key>,
    notify: Box<dyn Fn() + Send>,
    retry_at: Option<Instant>,
}

struct WorkQueue {
    items: VecDeque<Key>,
    closed: bool,
}

fn worker_count() -> usize {
    thread::available_parallelism().map_or(4, |n| n.get().clamp(2, 4))
}

struct Cache {
    images: LruCache<Key, Slot>,
    previews: LruCache<Key, (Instant, Arc<Icon>, u64)>,
    bytes: usize,
    generation: u64,
    pending: HashMap<Key, Pending>,
    notify_dirty: bool,
    last_notify: Instant,
    startup: Option<Startup>,
}
impl Cache {
    fn new() -> Self {
        Self {
            images: LruCache::new(NonZeroUsize::new(1024).unwrap()),
            previews: LruCache::new(NonZeroUsize::new(PREVIEW_COUNT).unwrap()),
            bytes: 0,
            generation: 0,
            pending: HashMap::new(),
            notify_dirty: false,
            last_notify: Instant::now(),
            startup: None,
        }
    }
    // A stuck handler can make an entire viewport obsolete. Drop queued
    // work that wasn't requested again within one handler timeout. Dropping
    // a request is not a negative cache entry. A subsequent repaint can
    // immediately request it again if the row is still visible.
    #[cfg(test)]
    fn discard_stale(&mut self, key: &Key) -> bool {
        if self
            .pending
            .get(key)
            .is_some_and(|job| job.seen.elapsed() < HELPER_TIMEOUT)
        {
            return false;
        }
        self.pending.remove(key);
        true
    }
    fn claim_pending(&mut self, key: &Key) -> Claim {
        match self.pending.get_mut(key) {
            None => Claim::Skip { notify: false },
            Some(job) if job.in_flight => Claim::Skip { notify: false },
            Some(job) if job.seen.elapsed() >= HELPER_TIMEOUT => {
                self.pending.remove(key);
                let empty = self.pending.is_empty();
                if empty {
                    self.notify_dirty = false;
                    self.last_notify = Instant::now();
                }
                Claim::Skip { notify: empty }
            }
            Some(job) => {
                job.in_flight = true;
                Claim::Run(job.generation)
            }
        }
    }
    fn insert(&mut self, key: Key, icon: Option<Icon>) {
        self.pending.remove(&key);
        let generation = self.generation;
        let slot = icon.map_or_else(
            || Slot::Failed(Instant::now()),
            |icon| Slot::Ready {
                icon: Arc::new(icon),
                generation,
            },
        );
        self.bytes += slot.bytes();
        if let Some((key, old)) = self.images.push(key, slot) {
            self.evict(key, old);
        }
        while self.bytes > BYTES {
            let Some((key, old)) = self.images.pop_lru() else {
                break;
            };
            self.evict(key, old);
        }
    }
    fn finish(&mut self, key: Key, req_gen: u64, icon: Option<Icon>) -> bool {
        if self.generation != req_gen {
            return false;
        }
        self.notify_dirty |= icon.is_some();
        self.insert(key, icon);
        let empty = self.pending.is_empty();
        if empty || (self.notify_dirty && self.last_notify.elapsed() >= Duration::from_millis(24)) {
            self.notify_dirty = false;
            self.last_notify = Instant::now();
            true
        } else {
            false
        }
    }
    fn evict(&mut self, key: Key, old: Slot) {
        self.bytes -= old.bytes();
        if let Slot::Ready { icon, generation } = old {
            self.previews
                .put(key, (Instant::now(), Arc::new(icon.preview()), generation));
        }
    }
}

pub struct Icons {
    cache: Arc<Mutex<Cache>>,
    requests: SyncSender<Key>,
}

impl Icons {
    /// Pixel bytes at full size, retained preview count and outstanding work.
    pub fn stats(&self) -> (usize, usize, usize) {
        self.cache
            .lock()
            .map(|c| (c.bytes, c.previews.len(), c.pending.len()))
            .unwrap_or_default()
    }
    /// Mark cached icons stale so the next paint re-queries Shell thumbnails/icons
    /// in parallel while retaining prior bitmaps as stale-while-revalidate fallbacks
    /// (for example after an explicit desktop refresh or in-place app update).
    pub fn invalidate(&self) -> u64 {
        if let Ok(mut cache) = self.cache.lock() {
            cache.generation = cache.generation.wrapping_add(1);
            cache.pending.clear();
            cache.notify_dirty = false;
            let failed: Vec<Key> = cache
                .images
                .iter()
                .filter_map(|(k, v)| matches!(v, Slot::Failed(_)).then(|| k.clone()))
                .collect();
            for key in failed {
                cache.images.pop(&key);
            }
            cache.generation
        } else {
            0
        }
    }
    /// True once all pending icon jobs for `generation` have completed (or a newer
    /// refresh generation has superseded it).
    pub fn settled(&self, generation: u64) -> bool {
        self.cache
            .lock()
            .map(|c| c.generation != generation || c.pending.is_empty())
            .unwrap_or(true)
    }
    pub fn start(notify: impl Fn() + Send + 'static) -> Self {
        let (requests, rx) = mpsc::sync_channel::<Key>(REQUEST_CAPACITY);
        let mut initial = Cache::new();
        initial.startup = Some(Startup {
            rx,
            notify: Box::new(notify),
            retry_at: None,
        });
        let cache = Arc::new(Mutex::new(initial));
        Self::start_worker(&cache, &mut cache.lock().unwrap());
        Self { cache, requests }
    }

    fn process_key(
        weak: &std::sync::Weak<Mutex<Cache>>,
        session: &mut Option<Session>,
        notify: &Mutex<Box<dyn Fn() + Send>>,
        key: Key,
    ) -> bool {
        let req_gen = {
            let Some(shared) = weak.upgrade() else {
                return false;
            };
            let Ok(mut cache) = shared.lock() else {
                return false;
            };
            match cache.claim_pending(&key) {
                Claim::Run(generation) => generation,
                Claim::Skip { notify: should } => {
                    drop(cache);
                    if should && let Ok(cb) = notify.lock() {
                        cb();
                    }
                    return true;
                }
            }
        };
        if session.is_none() {
            *session = Session::start().ok();
        }
        let icon = match session.as_ref().and_then(|s| s.get(&key)) {
            Some(icon) => icon,
            None => {
                *session = None;
                None
            }
        };
        let Some(shared) = weak.upgrade() else {
            return false;
        };
        let should_notify = {
            let Ok(mut cache) = shared.lock() else {
                return false;
            };
            cache.finish(key, req_gen, icon)
        };
        if should_notify && let Ok(cb) = notify.lock() {
            cb();
        }
        true
    }

    fn start_worker(cache: &Arc<Mutex<Cache>>, locked: &mut Cache) -> bool {
        let weak = Arc::downgrade(cache);
        let result = thread::Builder::new()
            .name("shell-images".into())
            .spawn(move || {
                let Some(Startup { rx, notify, .. }) = weak
                    .upgrade()
                    .and_then(|shared| shared.lock().ok()?.startup.take())
                else {
                    return;
                };
                // Wait for the first real request before spawning parallel workers so
                // empty desktops or disconnected test channels spawn no extra threads.
                let Ok(first) = rx.recv() else {
                    return;
                };
                let queue = Arc::new((
                    Mutex::new(WorkQueue {
                        items: VecDeque::from([first]),
                        closed: false,
                    }),
                    Condvar::new(),
                ));
                let notify = Arc::new(Mutex::new(notify));
                let mut workers = Vec::new();
                for idx in 0..worker_count() {
                    let weak = weak.clone();
                    let queue = queue.clone();
                    let notify = notify.clone();
                    let primary = idx == 0;
                    if let Ok(handle) = thread::Builder::new()
                        .name(format!("shell-images-{idx}"))
                        .spawn(move || {
                            let mut session = None;
                            loop {
                                let key = {
                                    let (lock, cvar) = &*queue;
                                    let Ok(mut q) = lock.lock() else {
                                        break;
                                    };
                                    loop {
                                        if let Some(key) = q.items.pop_front() {
                                            break Some(key);
                                        }
                                        if q.closed {
                                            break None;
                                        }
                                        if !primary && session.is_some() {
                                            let Ok((guard, timeout)) =
                                                cvar.wait_timeout(q, EXTRA_WORKER_IDLE)
                                            else {
                                                break None;
                                            };
                                            q = guard;
                                            if timeout.timed_out() && q.items.is_empty() {
                                                // Reap extra idle helper processes while keeping
                                                // worker 0 warm for low steady-state overhead.
                                                session = None;
                                            }
                                        } else {
                                            let Ok(guard) = cvar.wait(q) else {
                                                break None;
                                            };
                                            q = guard;
                                        }
                                    }
                                };
                                let Some(key) = key else {
                                    break;
                                };
                                if !Self::process_key(&weak, &mut session, &notify, key) {
                                    break;
                                }
                            }
                        })
                    {
                        workers.push(handle);
                    }
                }
                if workers.is_empty() {
                    // Graceful fallback if the OS refused every sibling worker thread.
                    let mut session = None;
                    let first = queue.0.lock().ok().and_then(|mut q| q.items.pop_front());
                    if let Some(key) = first
                        && !Self::process_key(&weak, &mut session, &notify, key)
                    {
                        return;
                    }
                    while let Ok(key) = rx.recv() {
                        if !Self::process_key(&weak, &mut session, &notify, key) {
                            break;
                        }
                    }
                    return;
                }
                while let Ok(key) = rx.recv() {
                    let (lock, cvar) = &*queue;
                    if let Ok(mut q) = lock.lock() {
                        q.items.push_back(key);
                        cvar.notify_one();
                    }
                }
                let (lock, cvar) = &*queue;
                if let Ok(mut q) = lock.lock() {
                    q.closed = true;
                    cvar.notify_all();
                }
                for handle in workers {
                    let _ = handle.join();
                }
            });
        if let Some(startup) = &mut locked.startup {
            startup.retry_at = result
                .err()
                .map(|_| Instant::now() + Duration::from_secs(10));
            return startup.retry_at.is_none();
        }
        false
    }

    /// Reuse an earlier resolution until the new one is ready. A miss must not
    /// enqueue an image the user no longer needs.
    pub fn cached(
        &self,
        path: &Path,
        size: u32,
        revision: impl Into<IconRevision>,
    ) -> Option<Arc<Icon>> {
        self.cached_tracked(path, size, revision, &mut IconUpdates::default())
    }

    /// An earlier resolution may still be in flight after a size change.
    /// Subscribe to that job without queuing it or extending its lifetime.
    pub fn cached_tracked(
        &self,
        path: &Path,
        size: u32,
        revision: impl Into<IconRevision>,
        updates: &mut IconUpdates,
    ) -> Option<Arc<Icon>> {
        self.cached_sizes_tracked(path, &[size], revision, updates)
    }

    /// Probe a bounded history in one lock and with one path allocation. An
    /// earlier size can finish before the most recent request. Follow those
    /// completions only until a usable image has been found.
    pub fn cached_sizes_tracked(
        &self,
        path: &Path,
        sizes: &[u32],
        revision: impl Into<IconRevision>,
        updates: &mut IconUpdates,
    ) -> Option<Arc<Icon>> {
        if sizes.is_empty() {
            return None;
        }
        let mut key = Key {
            path: path.to_owned(),
            size: 0,
            revision: revision.into(),
        };
        let mut cache = self.cache.lock().ok()?;
        for &size in sizes {
            key.size = size.clamp(16, MAX);
            if let Some(job) = cache.pending.get(&key) {
                updates.pending.push(Arc::downgrade(&job.live));
            }
            if let Some(Slot::Ready { icon, .. }) = cache.images.get(&key) {
                return Some(icon.clone());
            }
            if let Some((_, icon, _)) = cache.previews.get(&key) {
                return Some(icon.clone());
            }
        }
        None
    }

    /// The UI calls this for visible items only. No file or pipe I/O occurs on the caller.
    pub fn get(
        &self,
        path: &Path,
        size: u32,
        revision: impl Into<IconRevision>,
    ) -> Option<Arc<Icon>> {
        self.get_tracked(path, size, revision, &mut IconUpdates::default())
    }

    /// Subscribe to precisely this version of the image while holding the
    /// same lock used to look it up. A fast completion cannot race registration.
    pub fn get_tracked(
        &self,
        path: &Path,
        size: u32,
        revision: impl Into<IconRevision>,
        updates: &mut IconUpdates,
    ) -> Option<Arc<Icon>> {
        let key = Key {
            path: path.to_owned(),
            size: size.clamp(16, MAX),
            revision: revision.into(),
        };
        let mut cache = self.cache.lock().ok()?;
        let current_gen = cache.generation;
        let mut stale_fallback = None;
        match cache.images.get(&key) {
            Some(Slot::Ready { icon, generation }) if *generation == current_gen => {
                return Some(icon.clone());
            }
            Some(Slot::Ready { icon, .. }) => {
                stale_fallback = Some(icon.clone());
            }
            Some(Slot::Failed(t)) if t.elapsed() < Duration::from_secs(60) => {
                return cache.previews.peek(&key).map(|(_, image, _)| image.clone());
            }
            _ => (),
        }
        let preview = if stale_fallback.is_none() {
            cache
                .previews
                .get(&key)
                .map(|(t, image, generation)| (*t, image.clone(), *generation))
        } else {
            None
        };
        if let Some((t, image, generation)) = &preview
            && *generation == current_gen
            && t.elapsed() < Duration::from_secs(30)
        {
            return Some(image.clone());
        }
        let fallback = stale_fallback.or_else(|| preview.map(|(_, image, _)| image));
        let now = Instant::now();
        // A transient resource shortage must not disable icons until restart.
        // Only a later visible miss can retry, never a timer or a busy loop.
        if let Some(retry_at) = cache.startup.as_ref().and_then(|job| job.retry_at)
            && (now < retry_at || !Self::start_worker(&self.cache, &mut cache))
        {
            return fallback;
        }
        if let Some(job) = cache.pending.get_mut(&key) {
            job.seen = now;
            updates.pending.push(Arc::downgrade(&job.live));
        } else {
            match self.requests.try_send(key.clone()) {
                Ok(()) => {
                    let live = Arc::new(());
                    updates.pending.push(Arc::downgrade(&live));
                    cache.pending.insert(
                        key,
                        Pending {
                            seen: now,
                            generation: current_gen,
                            in_flight: false,
                            live,
                        },
                    );
                }
                Err(mpsc::TrySendError::Full(_)) => updates.full = true,
                Err(mpsc::TrySendError::Disconnected(_)) => {}
            }
        }
        fallback
    }
}

struct Session {
    child: Child,
    send: Sender<Key>,
    receive: Receiver<Option<Icon>>,
}

impl Session {
    fn start() -> io::Result<Self> {
        let mut child = helper()?
            .arg("--icons")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        let mut writer = child.stdin.take().unwrap();
        let mut reader = child.stdout.take().unwrap();
        let (send, requests) = mpsc::channel::<Key>();
        let (results, receive) = mpsc::channel();
        thread::Builder::new()
            .name("shell-pipe".into())
            .spawn(move || {
                for key in requests {
                    let Ok(icon) = query(&mut writer, &mut reader, &key) else {
                        break;
                    };
                    if results.send(icon).is_err() {
                        break;
                    }
                }
            })?;
        Ok(Self {
            child,
            send,
            receive,
        })
    }
    /// Outer None denotes transport/handler failure. The next request starts a clean helper.
    fn get(&self, key: &Key) -> Option<Option<Icon>> {
        self.send.send(key.clone()).ok()?;
        self.receive.recv_timeout(HELPER_TIMEOUT).ok()
    }
}
impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn read_u32(input: &mut impl Read) -> io::Result<u32> {
    let mut buf = [0; 4];
    input.read_exact(&mut buf)?;
    Ok(u32::from_le_bytes(buf))
}

// The low word remains the requested pixel size. For placeholders the
// helper receives only a synthetic basename and the file/directory class.
const TYPE_FILE: u32 = 1 << 16;
const TYPE_DIRECTORY: u32 = 2 << 16;

fn association_name(path: &Path, directory: bool) -> OsString {
    let mut name = OsString::from("sirius-item");
    if !directory
        && let Some(ext) = path.extension().and_then(|s| s.to_str())
        && (1..=32).contains(&ext.len())
        && ext.bytes().all(|c| c.is_ascii_alphanumeric())
    {
        name.push(".");
        name.push(ext);
    }
    name
}

fn query(out: &mut impl Write, input: &mut impl Read, key: &Key) -> io::Result<Option<Icon>> {
    let mode = match (key.revision.type_icon_only, key.revision.is_dir) {
        (false, _) => 0,
        (true, false) => TYPE_FILE,
        (true, true) => TYPE_DIRECTORY,
    };
    let association = (mode != 0).then(|| association_name(&key.path, key.revision.is_dir));
    let bytes: Vec<u8> = association
        .as_deref()
        .unwrap_or(key.path.as_os_str())
        .encode_wide()
        .flat_map(u16::to_le_bytes)
        .collect();
    if bytes.len() > 65534 || bytes.is_empty() {
        return Ok(None);
    }
    out.write_all(&(key.size | mode).to_le_bytes())?;
    out.write_all(&(bytes.len() as u32).to_le_bytes())?;
    out.write_all(&bytes)?;
    out.flush()?;
    let width = read_u32(input)?;
    if width == 0 {
        return Ok(None);
    }
    let height = read_u32(input)?;
    if width > MAX || !(1..=MAX).contains(&height) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut pixels = vec![0; (width * height * 4) as usize];
    input.read_exact(&mut pixels)?;
    // Hash on the reader thread before taking the LRU lock. The helper only
    // sends bytes across the pipe and never supplies the trusted cache key.
    let pixels = IconPixels::from(pixels);
    pixels.fingerprint();
    Ok(Some(Icon {
        width,
        height,
        pixels,
    }))
}

pub(crate) fn serve() -> io::Result<()> {
    let mut input = io::stdin().lock();
    let mut output = io::stdout().lock();
    loop {
        let request = match read_u32(&mut input) {
            Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => break,
            value => value?,
        };
        let size = request & 0xffff;
        let class = match request & !0xffff {
            0 => None,
            TYPE_FILE => Some(false),
            TYPE_DIRECTORY => Some(true),
            _ => return Err(io::ErrorKind::InvalidData.into()),
        };
        let n = read_u32(&mut input)?;
        if !(16..=MAX).contains(&size) || !(2..=65534).contains(&n) || !n.is_multiple_of(2) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let mut bytes = vec![0; n as usize];
        input.read_exact(&mut bytes)?;
        let units: Vec<_> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|p| u16::from_le_bytes([p[0], p[1]]))
            .collect();
        let path = PathBuf::from(OsString::from_wide(&units));
        if let Some(icon) = load(&path, size, class) {
            output.write_all(&icon.width.to_le_bytes())?;
            output.write_all(&icon.height.to_le_bytes())?;
            output.write_all(&icon.pixels)?;
        } else {
            output.write_all(&0u32.to_le_bytes())?;
        }
        output.flush()?;
    }
    Ok(())
}

struct Bitmap(HBITMAP);
impl Drop for Bitmap {
    fn drop(&mut self) {
        unsafe {
            let _ = DeleteObject(HGDIOBJ(self.0.0));
        }
    }
}

fn type_bitmap(path: &Path, size: u32, directory: bool) -> Option<Bitmap> {
    let name: Vec<_> = association_name(path, directory)
        .encode_wide()
        .chain([0])
        .collect();
    let attributes = if directory {
        FILE_ATTRIBUTE_DIRECTORY
    } else {
        FILE_ATTRIBUTE_NORMAL
    };
    let scale = if size <= 16 {
        SHGFI_SMALLICON
    } else {
        SHGFI_LARGEICON
    };
    let mut data = SHFILEINFOW::default();
    unsafe {
        if SHGetFileInfoW(
            PCWSTR(name.as_ptr()),
            attributes,
            Some(&mut data),
            size_of::<SHFILEINFOW>() as u32,
            SHGFI_USEFILEATTRIBUTES | SHGFI_ICON | scale,
        ) == 0
        {
            return None;
        }
        let mut info = ICONINFO::default();
        let result = GetIconInfo(data.hIcon, &mut info);
        let _ = DestroyIcon(data.hIcon);
        result.ok()?;
        let _mask = Bitmap(info.hbmMask);
        (!info.hbmColor.is_invalid()).then_some(Bitmap(info.hbmColor))
    }
}

fn image_bitmap(path: &Path, size: u32, class: Option<bool>) -> Option<Bitmap> {
    if let Some(directory) = class {
        return type_bitmap(path, size, directory);
    }
    let wide = wide(path).ok()?;
    unsafe {
        let file = PCWSTR(wide.as_ptr());
        let attrs = GetFileAttributesW(file);
        if attrs == INVALID_FILE_ATTRIBUTES {
            return None;
        }
        // Files can go offline between the directory scan and this request.
        // INCACHEONLY alone would still parse the real path in the Shell.
        if sirius_index::needs_type_icon(attrs) {
            return type_bitmap(path, size, attrs & FILE_ATTRIBUTE_DIRECTORY.0 != 0);
        }
        let item: IShellItemImageFactory = SHCreateItemFromParsingName(file, None).ok()?;
        let dims = SIZE {
            cx: size as i32,
            cy: size as i32,
        };
        let current = GetFileAttributesW(file);
        if current == INVALID_FILE_ATTRIBUTES {
            return None;
        }
        if sirius_index::needs_type_icon(current) {
            return type_bitmap(path, size, current & FILE_ATTRIBUTE_DIRECTORY.0 != 0);
        }
        // A directory thumbnail could recursively sample cloud children.
        let bitmap = if current & FILE_ATTRIBUTE_DIRECTORY.0 != 0 {
            item.GetImage(dims, SIIGBF_ICONONLY)
        } else {
            item.GetImage(dims, SIIGBF_RESIZETOFIT)
                .or_else(|_| item.GetImage(dims, SIIGBF_ICONONLY))
        };
        bitmap.ok().map(Bitmap)
    }
}

fn load(path: &Path, size: u32, class: Option<bool>) -> Option<Icon> {
    let bitmap = image_bitmap(path, size, class)?;
    unsafe {
        let mut desc = BITMAP::default();
        if GetObjectW(
            HGDIOBJ(bitmap.0.0),
            size_of::<BITMAP>() as i32,
            Some((&raw mut desc).cast()),
        ) == 0
        {
            return None;
        }
        let (width, height) = (desc.bmWidth as u32, desc.bmHeight.unsigned_abs());
        if !(1..=MAX).contains(&width) || !(1..=MAX).contains(&height) {
            return None;
        }
        let mut info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width as i32,
                biHeight: -(height as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut pixels = vec![0; (width * height * 4) as usize];
        let dc = GetDC(None);
        if dc.is_invalid() {
            return None;
        }
        let lines = GetDIBits(
            dc,
            bitmap.0,
            0,
            height,
            Some(pixels.as_mut_ptr().cast()),
            &mut info,
            DIB_RGB_COLORS,
        );
        ReleaseDC(None, dc);
        if lines != height as i32 {
            return None;
        }
        normalize(&mut pixels);
        Some(Icon {
            width,
            height,
            pixels: pixels.into(),
        })
    }
}

fn normalize(pixels: &mut [u8]) {
    if pixels.as_chunks::<4>().0.iter().all(|p| p[3] == 0) {
        for p in pixels.as_chunks_mut::<4>().0 {
            p[3] = 255;
        }
    } else if pixels
        .as_chunks::<4>()
        .0
        .iter()
        .any(|p| p[..3].iter().any(|v| *v > p[3]))
    {
        for p in pixels.as_chunks_mut::<4>().0 {
            let alpha = p[3] as u16;
            for ch in &mut p[..3] {
                *ch = ((*ch as u16 * alpha + 127) / 255) as u8;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_synthetic_names_cross_the_pipe_for_placeholders() {
        for (path, directory, expected) in [
            (r"C:\private\family.png", false, "sirius-item.png"),
            (r"C:\private\folder.png", true, "sirius-item"),
            (r"C:\private\secret.α", false, "sirius-item"),
        ] {
            let entry = sirius_index::Entry {
                name: "private".into(),
                path: path.into(),
                id: None,
                is_dir: directory,
                modified: 1,
                size: 100,
                type_icon_only: true,
                path_bound: false,
            };
            let json = serde_json::to_string(&entry).unwrap();
            assert!(!json.contains("type_icon_only"));
            let restored: sirius_index::Entry = serde_json::from_str(&json).unwrap();
            assert_eq!(restored, entry);
            assert!(!restored.type_icon_only);
            let key = Key {
                path: path.into(),
                size: 32,
                revision: entry.icon_revision(),
            };
            let mut output = Vec::new();
            query(&mut output, &mut &[0; 4][..], &key).unwrap();
            let mut bytes = output.as_slice();
            let request = read_u32(&mut bytes).unwrap();
            assert_eq!(
                request,
                32 | if directory { TYPE_DIRECTORY } else { TYPE_FILE }
            );
            let n = read_u32(&mut bytes).unwrap();
            assert_eq!(n as usize, bytes.len());
            assert_eq!(
                bytes,
                expected
                    .encode_utf16()
                    .flat_map(u16::to_le_bytes)
                    .collect::<Vec<_>>()
            );
        }
    }

    #[test]
    fn completions_follow_the_exact_viewport_and_recover_a_saturated_queue() {
        let (requests, rx) = mpsc::sync_channel(1);
        let images = Icons {
            cache: Arc::new(Mutex::new(Cache::new())),
            requests,
        };
        let path = Path::new("same.png");
        let mut first = IconUpdates::default();
        let mut shared = IconUpdates::default();
        let mut second = IconUpdates::default();
        assert!(images.get_tracked(path, 32, 1, &mut first).is_none());
        assert!(images.get_tracked(path, 32, 1, &mut shared).is_none());
        // The only queue slot belongs to revision 1, not the newer revision.
        assert!(images.get_tracked(path, 32, 2, &mut second).is_none());
        assert!(!first.ready() && !shared.ready() && second.ready());
        let a = rx.try_recv().unwrap();
        second.clear();
        assert!(images.get_tracked(path, 32, 2, &mut second).is_none());
        let b = rx.try_recv().unwrap();
        let image = Icon {
            width: 1,
            height: 1,
            pixels: vec![255; 4].into(),
        };
        images.cache.lock().unwrap().insert(a, Some(image));
        assert!(first.ready() && shared.ready() && !second.ready());
        // The next viewport only contains the already cached image.
        first.clear();
        assert!(images.get_tracked(path, 32, 1, &mut first).is_some());
        images.cache.lock().unwrap().insert(b, None);
        assert!(!first.ready() && second.ready());
        second.clear();
        assert!(images.get_tracked(path, 32, 2, &mut second).is_none());
        assert!(!second.ready() && rx.try_recv().is_err());
    }

    #[test]
    fn startup_failure_waits_for_a_later_miss_without_queueing_phantom_work() {
        let (requests, queue) = mpsc::sync_channel(1);
        // The test worker sees EOF immediately. Actual requests stay in a
        // separate channel so this never starts the shell helper.
        let (end, rx) = mpsc::sync_channel(1);
        drop(end);
        let (done, finished) = mpsc::channel();
        let mut cache = Cache::new();
        cache.startup = Some(Startup {
            rx,
            notify: Box::new(move || {
                let _ = done.send(());
            }),
            retry_at: Some(Instant::now() + Duration::from_secs(10)),
        });
        let icons = Icons {
            cache: Arc::new(Mutex::new(cache)),
            requests,
        };
        let path = Path::new("recover.png");
        let mut updates = IconUpdates::default();
        for _ in 0..32 {
            assert!(icons.get_tracked(path, 32, 1, &mut updates).is_none());
        }
        assert!(!updates.ready() && queue.try_recv().is_err());
        assert_eq!(icons.stats().2, 0);
        icons
            .cache
            .lock()
            .unwrap()
            .startup
            .as_mut()
            .unwrap()
            .retry_at = Some(Instant::now());
        icons.get_tracked(path, 32, 1, &mut updates);
        assert!(queue.try_recv().is_ok());
        assert_eq!(
            finished.recv_timeout(Duration::from_secs(5)),
            Err(mpsc::RecvTimeoutError::Disconnected)
        );
        assert!(icons.cache.lock().unwrap().startup.is_none());
    }

    #[test]
    fn switching_back_to_a_failed_size_tracks_the_pending_fallback_only() {
        let (requests, rx) = mpsc::sync_channel(1);
        let images = Icons {
            cache: Arc::new(Mutex::new(Cache::new())),
            requests,
        };
        let path = Path::new("changing.png");
        images.get(path, 32, 1);
        images
            .cache
            .lock()
            .unwrap()
            .insert(rx.try_recv().unwrap(), None);
        images.get(path, 48, 1);
        let key = rx.try_recv().unwrap();
        let mut current = IconUpdates::default();
        let mut other = IconUpdates::default();
        assert!(images.get_tracked(path, 32, 1, &mut current).is_none());
        assert!(images.cached_tracked(path, 48, 1, &mut current).is_none());
        assert!(images.cached_tracked(path, 48, 2, &mut other).is_none());
        assert!(images.cached_tracked(path, 64, 1, &mut other).is_none());
        assert!(!current.ready() && !other.ready() && rx.try_recv().is_err());
        images.cache.lock().unwrap().insert(
            key,
            Some(Icon {
                width: 1,
                height: 1,
                pixels: vec![255; 4].into(),
            }),
        );
        assert!(current.ready() && !other.ready());
        current.clear();
        assert!(images.get_tracked(path, 32, 1, &mut current).is_none());
        assert!(images.cached_tracked(path, 48, 1, &mut current).is_some());
        assert!(!current.ready() && rx.try_recv().is_err());
    }

    #[test]
    fn consecutive_scale_changes_follow_pending_images_without_requeuing_old_sizes() {
        let (requests, rx) = mpsc::sync_channel(4);
        let images = Icons {
            cache: Arc::new(Mutex::new(Cache::new())),
            requests,
        };
        let path = Path::new("document.txt");
        let icon = |pixel| Icon {
            width: 1,
            height: 1,
            pixels: vec![pixel; 4].into(),
        };
        images.get(path, 32, 1);
        images
            .cache
            .lock()
            .unwrap()
            .insert(rx.try_recv().unwrap(), Some(icon(32)));
        for size in [48, 64] {
            images.get(path, size, 1);
        }
        let middle = rx.try_recv().unwrap();
        let latest = rx.try_recv().unwrap();
        let mut updates = IconUpdates::default();
        let mut changed = IconUpdates::default();
        let sizes = [64, 48, 32];
        assert_eq!(
            images
                .cached_sizes_tracked(path, &sizes, 1, &mut updates)
                .unwrap()
                .pixels[0],
            32
        );
        assert!(
            images
                .cached_sizes_tracked(path, &sizes, 2, &mut changed)
                .is_none()
        );
        assert!(!updates.ready());
        images.cache.lock().unwrap().insert(middle, Some(icon(48)));
        assert!(updates.ready() && !changed.ready());
        updates.clear();
        assert_eq!(
            images
                .cached_sizes_tracked(path, &sizes, 1, &mut updates)
                .unwrap()
                .pixels[0],
            48
        );
        assert!(!updates.ready());
        images.cache.lock().unwrap().insert(latest, Some(icon(64)));
        assert!(updates.ready() && !changed.ready());
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn dropping_stale_work_unblocks_only_its_own_subscribers() {
        let (requests, rx) = mpsc::sync_channel(1);
        let images = Icons {
            cache: Arc::new(Mutex::new(Cache::new())),
            requests,
        };
        let mut updates = IconUpdates::default();
        images.get_tracked(Path::new("old"), 32, 1, &mut updates);
        let key = rx.try_recv().unwrap();
        let mut cache = images.cache.lock().unwrap();
        assert!(!cache.discard_stale(&key) && !updates.ready());
        cache.pending.get_mut(&key).unwrap().seen -= HELPER_TIMEOUT;
        assert!(cache.discard_stale(&key) && updates.ready());
    }

    #[test]
    fn a_stalled_handler_cannot_keep_an_old_viewport_queued() {
        let (requests, rx) = mpsc::sync_channel(2);
        let images = Icons {
            cache: Arc::new(Mutex::new(Cache::new())),
            requests,
        };
        let old = Path::new("offscreen.png");
        let visible = Path::new("visible.png");
        assert!(images.get(old, 32, 1).is_none());
        assert!(images.get(visible, 32, 2).is_none());
        let a = rx.try_recv().unwrap();
        let b = rx.try_recv().unwrap();
        {
            let mut pending = images.cache.lock().unwrap();
            for seen in pending.pending.values_mut() {
                seen.seen = Instant::now() - HELPER_TIMEOUT;
            }
        }
        assert!(images.get(visible, 32, 2).is_none());
        assert!(rx.try_recv().is_err(), "must not enqueue a duplicate");
        {
            let mut cache = images.cache.lock().unwrap();
            assert!(cache.discard_stale(&a));
            assert!(!cache.discard_stale(&b));
            assert_eq!(cache.pending.len(), 1);
            assert!(cache.images.is_empty());
        }
        images.get(old, 32, 1);
        assert_eq!(rx.try_recv().unwrap().path, old);
    }

    #[test]
    fn failed_refresh_keeps_a_valid_preview_but_never_reuses_it_for_a_new_revision() {
        let mut cache = Cache::new();
        let key = Key {
            path: "file".into(),
            size: 32,
            revision: 1.into(),
        };
        let preview = Arc::new(Icon {
            width: 1,
            height: 1,
            pixels: vec![255; 4].into(),
        });
        cache
            .previews
            .put(key.clone(), (Instant::now(), preview.clone(), 0));
        cache.insert(key.clone(), None);
        let (requests, rx) = mpsc::sync_channel(1);
        let images = Icons {
            cache: Arc::new(Mutex::new(cache)),
            requests,
        };
        assert!(Arc::ptr_eq(
            &images.get(&key.path, 32, 1).unwrap(),
            &preview
        ));
        assert!(rx.try_recv().is_err());
        assert!(images.get(&key.path, 32, 2).is_none());
        assert!(images.get(&key.path, 32, 2).is_none());
        assert_eq!(images.stats().2, 1);
        assert_eq!(rx.try_recv().unwrap().revision.stamp, 2);
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn validates_length_before_allocating_image() {
        let key = Key {
            path: "test".into(),
            size: 64,
            revision: 0.into(),
        };
        let bytes = [255; 8];
        assert!(query(&mut Vec::new(), &mut &bytes[..], &key).is_err());
    }
    #[test]
    fn cache_caps_retained_bytes() {
        let mut cache = Cache::new();
        for i in 0..200 {
            cache.insert(
                Key {
                    path: "item".into(),
                    size: MAX,
                    revision: i.into(),
                },
                Some(Icon {
                    width: MAX,
                    height: MAX,
                    pixels: vec![0; (MAX * MAX * 4) as usize].into(),
                }),
            );
        }
        assert!(cache.bytes <= BYTES);
        assert!(cache.images.len() < 200);
        assert_eq!(cache.images.len() + cache.previews.len(), 200);
        assert!(
            cache
                .previews
                .iter()
                .all(|(_, (_, icon, _))| icon.pixels.len() <= 1024)
        );
    }
    #[test]
    fn transparent_and_opaque_bgra() {
        let mut opaque = [255, 128, 90, 0];
        normalize(&mut opaque);
        assert_eq!(opaque, [255, 128, 90, 255]);
        let mut partial = [255, 128, 0, 128];
        normalize(&mut partial);
        assert_eq!(partial, [128, 64, 0, 128]);
        normalize(&mut partial);
        assert_eq!(partial, [128, 64, 0, 128]);
    }

    #[test]
    fn stalled_worker_is_reaped_after_deadline() {
        use std::os::windows::io::{FromRawHandle, OwnedHandle};
        use windows::Win32::{Foundation::WAIT_OBJECT_0, System::Threading::*};
        // A disposable child of the test harness stands in for a blocked image handler.
        if std::env::var_os("SIRIUS_TEST_STALL").is_some() {
            thread::sleep(Duration::from_secs(15));
            return;
        }
        let child = std::process::Command::new(std::env::current_exe().unwrap())
            .arg("--exact")
            .arg("icons::tests::stalled_worker_is_reaped_after_deadline")
            .env("SIRIUS_TEST_STALL", "1")
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let process = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, child.id()).unwrap() };
        let _handle = unsafe { OwnedHandle::from_raw_handle(process.0) };
        let (send, _rx) = mpsc::channel();
        let (_tx, receive) = mpsc::channel();
        let session = Session {
            child,
            send,
            receive,
        };
        let started = Instant::now();
        let key = Key {
            path: "test".into(),
            size: 48,
            revision: 0.into(),
        };
        assert!(session.get(&key).is_none());
        assert_ne!(unsafe { WaitForSingleObject(process, 0) }, WAIT_OBJECT_0);
        drop(session);
        assert_eq!(unsafe { WaitForSingleObject(process, 0) }, WAIT_OBJECT_0);
        println!(
            "stalled_helper_reaped_ms={:.2}",
            started.elapsed().as_secs_f64() * 1000.0
        );
    }

    #[test]
    fn invalidate_retains_stale_fallback_and_tracks_generation_settlement() {
        let (requests, rx) = mpsc::sync_channel(8);
        let images = Icons {
            cache: Arc::new(Mutex::new(Cache::new())),
            requests,
        };
        let path = Path::new("app.lnk");
        let make = |v| Icon {
            width: 1,
            height: 1,
            pixels: vec![v; 4].into(),
        };
        let mut updates = IconUpdates::default();
        assert!(images.get_tracked(path, 48, 1, &mut updates).is_none());
        let first_key = rx.try_recv().unwrap();
        {
            let mut cache = images.cache.lock().unwrap();
            assert!(matches!(cache.claim_pending(&first_key), Claim::Run(0)));
            assert!(matches!(
                cache.claim_pending(&first_key),
                Claim::Skip { notify: false }
            ));
            assert!(cache.finish(first_key.clone(), 0, Some(make(10))));
        }
        assert!(updates.ready());
        updates.clear();
        assert_eq!(
            images.get_tracked(path, 48, 1, &mut updates).unwrap().pixels[0],
            10
        );
        assert!(rx.try_recv().is_err());

        // Invalidate bumps generation while keeping the prior icon as fallback.
        let gen1 = images.invalidate();
        assert_eq!(gen1, 1);
        assert!(images.settled(gen1));
        let fallback = images
            .get_tracked(path, 48, 1, &mut updates)
            .expect("stale-while-revalidate must keep old icon");
        assert_eq!(fallback.pixels[0], 10);
        assert!(!images.settled(gen1));
        assert!(!updates.ready());
        let refresh_key = rx.try_recv().unwrap();

        // A late completion from generation 0 must be ignored and not settle gen 1.
        {
            let mut cache = images.cache.lock().unwrap();
            assert!(!cache.finish(first_key, 0, Some(make(99))));
        }
        assert!(!images.settled(gen1));
        assert!(!updates.ready());

        // Completing generation 1 replaces the bitmap and settles the batch.
        {
            let mut cache = images.cache.lock().unwrap();
            assert!(matches!(cache.claim_pending(&refresh_key), Claim::Run(1)));
            assert!(cache.finish(refresh_key, 1, Some(make(42))));
        }
        assert!(images.settled(gen1));
        assert!(updates.ready());
        updates.clear();
        assert_eq!(
            images.get_tracked(path, 48, 1, &mut updates).unwrap().pixels[0],
            42
        );
        assert!(rx.try_recv().is_err());
    }
}
