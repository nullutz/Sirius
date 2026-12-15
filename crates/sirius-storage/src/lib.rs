//! One writer per profile. A rename is the commit point. No .pending file is ever
//! promoted on startup. Preserve a verified, immutable predecessor before replacing.
mod atomic;
#[cfg(test)]
mod faults;
use atomic::{
    Target, atomic, checked, folder, interrupted, protect, quarantine, read, remove_verified,
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io,
    marker::PhantomData,
    path::{Path, PathBuf},
};
const LIMIT: u64 = 32 * 1024 * 1024;
const KEEP: usize = 12;
const LAST_WRITABLE_REVISION: u64 = u64::MAX - 2;
const RUNNING: &[u8] = b"running";

pub fn home() -> io::Result<PathBuf> {
    std::env::var_os("LOCALAPPDATA")
        .map(|p| PathBuf::from(p).join("SiriusWorkspace"))
        .ok_or_else(|| bad(sirius_i18n::t("LOCALAPPDATA 不可用")))
}
fn bad(msg: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg)
}
#[derive(Serialize, Deserialize)]
struct Document {
    schema: u32,
    revision: u64,
    payload: String,
    digest: String,
}
fn checksum(schema: u32, rev: u64, s: &str) -> String {
    let mut h = Sha256::new();
    h.update(schema.to_le_bytes());
    h.update(rev.to_le_bytes());
    h.update(s);
    hex(&h.finalize())
}
fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    bytes.iter().fold(String::with_capacity(64), |mut s, b| {
        write!(&mut s, "{b:02x}").unwrap();
        s
    })
}
pub trait Validate: Serialize + DeserializeOwned {
    const SCHEMA: u32 = 1;
    fn valid(&self) -> bool;
}
fn encode<T: Validate>(rev: u64, v: &T) -> io::Result<Vec<u8>> {
    if rev > LAST_WRITABLE_REVISION {
        return Err(bad(sirius_i18n::t("修订号超出可用范围，暂停写入。")));
    }
    if !v.valid() {
        return Err(bad(sirius_i18n::t("数据验证失败")));
    }
    let payload = serde_json::to_string(v)?;
    let doc = Document {
        schema: T::SCHEMA,
        revision: rev,
        digest: checksum(T::SCHEMA, rev, &payload),
        payload,
    };
    let bytes = serde_json::to_vec(&doc)?;
    if bytes.len() as u64 > LIMIT {
        return Err(io::Error::new(
            io::ErrorKind::FileTooLarge,
            sirius_i18n::t("配置超过 32 MiB"),
        ));
    }
    // Every published form, including a manual rescue or export, must be
    // readable by this build before a destination can be replaced.
    decode::<T>(&bytes)?;
    Ok(bytes)
}
fn decode<T: Validate>(data: &[u8]) -> io::Result<(u64, T)> {
    let d: Document = serde_json::from_slice(data)?;
    if d.schema > T::SCHEMA {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            sirius_i18n::t("请升级 Sirius 后再打开此配置"),
        ));
    }
    if d.revision == u64::MAX || d.digest != checksum(d.schema, d.revision, &d.payload) {
        return Err(bad(sirius_i18n::t("校验失败")));
    }
    // Schema 0 used the same envelope. Missing fields migrate via serde defaults.
    let v: T = serde_json::from_str(&d.payload)?;
    if !v.valid() {
        return Err(bad(sirius_i18n::t("内容无效")));
    }
    Ok((d.revision, v))
}
pub fn import<T: Validate>(path: &Path) -> io::Result<T> {
    Ok(decode(&read(path)?)?.1)
}
pub fn export<T: Validate>(path: &Path, rev: u64, value: &T) -> io::Result<()> {
    atomic(path, &encode(rev, value)?, Target::New)
}
/// A session-scoped mutex cannot exclude a second interactive logon to the
/// same profile. Hold this file across Shell recovery and final writer drain.
pub fn lease(root: &Path) -> io::Result<File> {
    folder(root)?;
    folder(&root.join("recovery"))?;
    let file = File::options()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(root.join("recovery/profile.lock"))?;
    file.try_lock().map_err(|_| {
        io::Error::new(
            io::ErrorKind::WouldBlock,
            sirius_i18n::t("此配置已由另一个登录会话打开"),
        )
    })?;
    Ok(file)
}

fn history_revision(stem: &str) -> Option<u64> {
    if stem.len() != 20 || !stem.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    stem.parse().ok()
}
fn history_id(path: &Path) -> Option<u64> {
    // A Windows backup can restore the same filename with different
    // spelling. Directory enumeration preserves that spelling.
    if !path.extension()?.to_str()?.eq_ignore_ascii_case("json") {
        return None;
    }
    history_revision(path.file_stem()?.to_str()?)
}

fn backups(history: &Path) -> io::Result<Vec<PathBuf>> {
    let mut paths = Vec::new();
    for entry in fs::read_dir(history)? {
        let path = entry?.path();
        if history_id(&path).is_some() {
            paths.push(path);
        }
    }
    paths.sort();
    // A case-sensitive directory can actually contain both names. Never
    // pick one by extension order or count it twice during retention.
    if paths
        .windows(2)
        .any(|p| history_id(&p[0]) == history_id(&p[1]))
    {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            sirius_i18n::t("同一修订号有多份历史文件，请先确认备份。"),
        ));
    }
    Ok(paths)
}

fn invalid_document(e: &io::Error) -> bool {
    matches!(
        e.kind(),
        io::ErrorKind::InvalidData | io::ErrorKind::UnexpectedEof
    )
}

type Fingerprint = [u8; 32];
fn fingerprint(bytes: &[u8]) -> Fingerprint {
    Sha256::digest(bytes).into()
}

// Recheck after staging. If another complete history arrived, the next
// startup could otherwise silently supersede a just-acknowledged save.
fn history_guard<T: Validate>(
    history: &Path,
    previous: Option<(u64, Fingerprint)>,
    next: u64,
) -> io::Result<Option<File>> {
    let mut held = None;
    if let Some((revision, hash)) = previous {
        let canonical = history.join(format!("{revision:020}.json"));
        let (file, bytes) = match protect(&canonical) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                let restored = backups(history)?
                    .into_iter()
                    .find(|p| history_id(p) == Some(revision))
                    .ok_or(e)?;
                protect(&restored)?
            }
            result => result?,
        };
        if fingerprint(&bytes) != hash {
            return Err(bad(sirius_i18n::t("历史版本已变化，取消保存。")));
        }
        held = Some(file);
    }
    for file in backups(history)?.into_iter().rev() {
        let id = history_id(&file).expect("canonical history name");
        if previous.is_some_and(|(revision, _)| id <= revision) {
            break;
        }
        if id == next {
            return Err(bad(sirius_i18n::t("待写入的修订号已被占用，取消保存。")));
        }
        match read(&file).and_then(|data| decode::<T>(&data)) {
            Ok((revision, _)) if revision == id => {
                return Err(bad(sirius_i18n::t(
                    "检测到更新的历史版本，请重新打开配置。",
                )));
            }
            Ok(_) => {}
            Err(e) if invalid_document(&e) => {}
            Err(e) => return Err(e),
        }
    }
    Ok(held)
}

pub struct Store<T> {
    pub root: PathBuf,
    head: PathBuf,
    history: PathBuf,
    revision: u64,
    high_water: u64,
    verified: BTreeMap<u64, Fingerprint>,
    recovered_hash: Option<Fingerprint>,
    head_bytes: Option<Vec<u8>>,
    recovery_head: Option<PathBuf>,
    typ: PhantomData<T>,
}
pub struct Loaded<T> {
    pub value: Option<T>,
    pub recovered: bool,
    pub unclean: bool,
    pub revision: u64,
}
impl<T: Validate> Store<T> {
    pub fn open(root: PathBuf) -> io::Result<(Self, Loaded<T>)> {
        folder(&root)?;
        for dir in [
            "config",
            "workspaces",
            "snapshots",
            "history",
            "cache",
            "logs",
            "recovery",
        ] {
            folder(&root.join(dir))?;
        }
        let head = root.join("workspaces/default.json");
        let history = root.join("history");
        let candidates = backups(&history)?;
        let mut store = Self {
            root,
            head,
            history,
            revision: 0,
            // A broken file with an exhausted counter in its name must not
            // lock out an otherwise usable profile. Still decode it below:
            // a verified document or a future schema remains authoritative.
            high_water: candidates
                .iter()
                .rev()
                .filter_map(|p| history_id(p))
                .find(|&id| id < LAST_WRITABLE_REVISION)
                .unwrap_or(0),
            verified: BTreeMap::new(),
            recovered_hash: None,
            head_bytes: None,
            recovery_head: None,
            typ: PhantomData,
        };
        let orphaned = interrupted(&store.root)?;
        let marked = store.marker().try_exists()?;
        let unclean = marked || orphaned;
        let head_exists = store.head.try_exists()?;
        let existing = head_exists || !candidates.is_empty();
        let mut value = None;
        let mut recovered = false;
        if head_exists {
            match read(&store.head).and_then(|data| Ok((decode::<T>(&data)?, data))) {
                Ok(((revision, v), data)) => {
                    store.revision = revision;
                    store.head_bytes = Some(data);
                    value = Some(v);
                }
                Err(e) if invalid_document(&e) => {}
                Err(e) => return Err(e),
            }
        }
        // A rollback of just default.json must not silently discard a newer,
        // verified committed predecessor still present in the history.
        let mut damaged_history = 0;
        for file in candidates.into_iter().rev() {
            let id = history_id(&file).expect("canonical history name");
            if value.is_some() && id <= store.revision {
                break;
            }
            match read(&file).and_then(|data| Ok((decode::<T>(&data)?, data))) {
                Ok(((revision, v), data)) if id == revision => {
                    store.revision = revision;
                    store.recovered_hash = Some(fingerprint(&data));
                    value = Some(v);
                    recovered = true;
                    break;
                }
                Ok(_) => continue,
                Err(e) if invalid_document(&e) => {
                    // A truncated predecessor still leaves a clue to the
                    // lost head's revision. An intact but misnamed file
                    // above is not evidence of such a commit.
                    if id.saturating_add(1) < LAST_WRITABLE_REVISION {
                        damaged_history = damaged_history.max(id);
                    }
                }
                Err(e) => return Err(e),
            }
        }
        if existing && value.is_none() {
            return Err(bad(sirius_i18n::t(
                "找不到有效配置，已停止写入。请从 snapshots 恢复备份。",
            )));
        }
        store.high_water = store.high_water.max(store.revision);
        if recovered {
            // A missing or destroyed head normally held the next revision.
            // Never hand that identifier straight back to a fresh repair.
            store.high_water = store
                .high_water
                .max(store.revision.max(damaged_history).saturating_add(1));
            if head_exists {
                let copy = quarantine(&store.root, &store.head)?;
                if let Some(older) = store.head_bytes.take() {
                    if read(&copy)? != older {
                        return Err(bad(sirius_i18n::t("读取历史期间配置已变化，取消恢复")));
                    }
                } else {
                    store.high_water = store.high_water.max(damaged_revision::<T>(&copy)?);
                }
                store.recovery_head = Some(copy);
            }
        }
        if store.high_water > LAST_WRITABLE_REVISION {
            return Err(bad(sirius_i18n::t("修订号超出可用范围，暂停写入。")));
        }
        if !marked {
            atomic(&store.marker(), RUNNING, Target::New)?;
        } else if !read(&store.marker()).is_ok_and(|data| data == RUNNING) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                sirius_i18n::t("无法确认 recovery/session.lock 的内容，已保留该文件，未启动写入。"),
            ));
        }
        let revision = store.high_water;
        Ok((
            store,
            Loaded {
                value,
                recovered,
                unclean,
                revision,
            },
        ))
    }

    /// Invoked only after the user has selected and verified an external snapshot.
    /// Fail closed if a valid or newer-schema document reappeared in the meantime.
    pub fn rescue(root: &Path, value: &T) -> io::Result<()> {
        let head = root.join("workspaces/default.json");
        let history = root.join("history");
        let mut paths = backups(&history)?;
        // Reserve the missing head above the latest damaged historical
        // predecessor, whether the head was truncated or completely lost.
        let missing_head = paths
            .last()
            .and_then(|p| history_id(p))
            .map_or(0, |id| id.saturating_add(1));
        let present = head.try_exists()?;
        if present {
            paths.push(head.clone());
        }
        for path in paths {
            match read(&path).and_then(|data| decode::<T>(&data)) {
                Err(e) if invalid_document(&e) => {}
                _ => {
                    return Err(bad(sirius_i18n::t(
                        "配置已有有效版本或版本过新，取消手动恢复",
                    )));
                }
            }
        }
        let publish = |revision, target| {
            checked(&head, &encode(revision, value)?, target, || {
                history_guard::<T>(&history, None, revision)
            })
        };
        if present {
            let copy = quarantine(root, &head)?;
            // A valid document may have arrived since the scan above.
            let last = missing_head.max(1).max(damaged_revision::<T>(&copy)?);
            publish(last.saturating_add(1), Target::Damaged(&copy))
        } else {
            publish(missing_head.saturating_add(1), Target::New)
        }
    }

    fn backups(&self) -> io::Result<Vec<PathBuf>> {
        backups(&self.history)
    }

    fn trim_history(&mut self) -> io::Result<()> {
        let paths = self.backups()?;
        if paths.len() <= KEEP {
            return Ok(());
        }
        let mut held = Vec::with_capacity(KEEP);
        let mut valid = BTreeMap::new();
        for path in paths.iter().rev() {
            let id = history_id(path).expect("canonical history name");
            if id >= self.revision {
                // A concurrent restore is not ours to prune or count.
                continue;
            }
            if held.len() < KEEP {
                let Ok((file, data)) = protect(path) else {
                    continue;
                };
                // A restore can preserve the file length and both timestamps.
                // Only skip decoding when the actual bytes match a known revision.
                let hash = fingerprint(&data);
                if self.verified.get(&id) == Some(&hash)
                    || decode::<T>(&data).is_ok_and(|(r, _)| r == id)
                {
                    valid.insert(id, hash);
                    held.push(file);
                }
            // Read restored .JSON variants but trim only the exact naming
            // convention of files written by this store.
            } else if path.extension().is_some_and(|ext| ext == "json")
                && let Ok(data) = read(path)
                && decode::<T>(&data).is_ok_and(|(r, _)| r == id)
            {
                remove_verified(path, &data)?;
            }
        }
        self.verified = valid;
        Ok(())
    }
    fn marker(&self) -> PathBuf {
        self.root.join("recovery/session.lock")
    }
    pub fn close(self) -> io::Result<()> {
        remove_verified(&self.marker(), RUNNING)
    }
    pub fn save(&mut self, rev: u64, v: &T) -> io::Result<()> {
        if rev <= self.high_water {
            return Err(bad(sirius_i18n::t("过期修订")));
        }
        let data = encode(rev, v)?;
        if let Some(bytes) = &self.head_bytes {
            if read(&self.head)? != *bytes {
                return Err(bad(sirius_i18n::t("配置被其他程序修改，停止写入")));
            }
            if let Some(previous) = self
                .backups()?
                .into_iter()
                .find(|p| history_id(p) == Some(self.revision))
            {
                let existing = read(&previous)?;
                if existing != *bytes {
                    repair_predecessor::<T>(&self.root, &previous, &existing, bytes)?;
                }
            } else {
                let previous = self.history.join(format!("{:020}.json", self.revision));
                atomic(&previous, bytes, Target::New)?;
            }
        }
        let target = match (&self.head_bytes, &self.recovery_head) {
            (Some(bytes), _) => Target::Original(bytes),
            (None, Some(copy)) => Target::Damaged(copy),
            _ => Target::New,
        };
        let previous = self
            .head_bytes
            .as_deref()
            .map(fingerprint)
            .or(self.recovered_hash);
        checked(&self.head, &data, target, || {
            history_guard::<T>(&self.history, previous.map(|h| (self.revision, h)), rev)
        })?;
        self.recovery_head = None;
        self.recovered_hash = None;
        self.head_bytes = Some(data);
        self.revision = rev;
        self.high_water = rev;
        // No fallible bookkeeping can undo the acknowledged rename.
        let _ = self.trim_history();
        Ok(())
    }
}

// A crash after publishing history can leave a same-numbered predecessor.
// Replace only demonstrably damaged bytes. Preserve unknown JSON envelopes,
// future schemas and intact checksums even if this build rejects the payload.
fn repair_predecessor<T: Validate>(
    root: &Path,
    path: &Path,
    existing: &[u8],
    head: &[u8],
) -> io::Result<()> {
    let damaged = match serde_json::from_slice::<Document>(existing) {
        Ok(doc) => {
            doc.schema <= T::SCHEMA
                && doc.digest != checksum(doc.schema, doc.revision, &doc.payload)
        }
        Err(_) => {
            std::str::from_utf8(existing).is_ok()
                && serde_json::from_slice::<serde::de::IgnoredAny>(existing).is_err()
        }
    };
    if !damaged {
        return Err(bad(sirius_i18n::t("历史版本冲突")));
    }
    let copy = quarantine(root, path)?;
    if copy.file_stem().and_then(|s| s.to_str())
        != Some(&format!("damaged-{}", hex(&fingerprint(existing))))
    {
        return Err(bad(sirius_i18n::t("隔离期间历史版本已变化")));
    }
    atomic(path, head, Target::Damaged(&copy))
}

// A valid file must never be treated as corrupt if it reappeared during
// recovery. An intact revision field can reserve an ID even after a checksum
// failure (successive user edits can skip revision numbers after failed I/O).
fn damaged_revision<T: Validate>(path: &Path) -> io::Result<u64> {
    let data = match read(path) {
        Err(e) if invalid_document(&e) => return Ok(0),
        other => other?,
    };
    if !decode::<T>(&data).is_err_and(|e| invalid_document(&e)) {
        return Err(bad(sirius_i18n::t("配置已变化，取消恢复")));
    }
    Ok(serde_json::from_slice::<Document>(&data).map_or(0, |d| d.revision))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[derive(Debug, Serialize, Deserialize, PartialEq)]
    struct Test(u32);
    impl Validate for Test {
        fn valid(&self) -> bool {
            self.0 > 0
        }
    }
    #[test]
    fn missing_or_damaged_head_never_replaces_new_external_content() {
        let tmp = tempfile::tempdir().unwrap();
        let open = || Store::<Test>::open(tmp.path().to_owned()).unwrap();
        let (mut s, _) = open();
        export(&s.head, 4, &Test(4)).unwrap();
        assert!(s.save(1, &Test(1)).is_err());
        let (mut s, _) = open();
        s.save(5, &Test(5)).unwrap();
        File::create(&s.head).unwrap().set_len(LIMIT + 1).unwrap();
        let (mut s, l) = open();
        assert!(l.recovered);
        assert_eq!(l.value, Some(Test(4)));
        assert_eq!(
            fs::metadata(s.recovery_head.as_ref().unwrap())
                .unwrap()
                .len(),
            LIMIT + 1
        );
        fs::write(&s.head, encode(6, &Test(6)).unwrap()).unwrap();
        assert!(s.save(7, &Test(7)).is_err());
        assert_eq!(import::<Test>(&s.head).unwrap(), Test(6));
    }
    #[test]
    fn recovery_and_revisions() {
        let dir = tempfile::tempdir().unwrap();
        let open = || Store::<Test>::open(dir.path().to_owned()).unwrap();
        let (mut s, l) = open();
        assert!(l.value.is_none());
        assert!(!l.unclean);
        for n in 1..=25 {
            s.save(n, &Test(n as u32)).unwrap();
        }
        assert_eq!(s.backups().unwrap().len(), KEEP);
        assert!(s.save(25, &Test(1)).is_err());
        assert!(s.save(26, &Test(0)).is_err());
        fs::write(&s.head, b"corrupt").unwrap();
        drop(s);
        let (mut s, l) = open();
        assert!(l.unclean && l.recovered);
        assert_eq!(l.value, Some(Test(24)));
        s.save(26, &Test(26)).unwrap();
        s.close().unwrap();
        let (s, l) = open();
        assert!(!l.unclean);
        assert_eq!(l.value, Some(Test(26)));
        fs::remove_file(&s.head).unwrap();
        drop(s);
        assert_eq!(open().1.value, Some(Test(24)));
    }
    #[test]
    fn failed_save_and_interrupted_transaction_keep_last_commit() {
        let dir = tempfile::tempdir().unwrap();
        let open = || Store::<Test>::open(dir.path().to_owned()).unwrap();
        let (mut s, _) = open();
        s.save(1, &Test(1)).unwrap();
        fs::create_dir(s.history.join(format!("{:020}.json", 1))).unwrap();
        assert!(s.save(2, &Test(2)).is_err());
        fs::write(
            s.head.with_extension("x.pending"),
            encode(2, &Test(2)).unwrap(),
        )
        .unwrap();
        assert_eq!(open().1.value, Some(Test(1)));
        assert!(export(&s.head, 3, &Test(3)).is_err());
        assert_eq!(import::<Test>(&s.head).unwrap(), Test(1));
    }
    #[test]
    fn single_writer_and_manual_rescue() {
        let dir = tempfile::tempdir().unwrap();
        let first = lease(dir.path()).unwrap();
        assert!(lease(dir.path()).is_err());
        drop(first);
        let _second = lease(dir.path()).unwrap();
        let (mut s, _) = Store::<Test>::open(dir.path().to_owned()).unwrap();
        s.save(1, &Test(1)).unwrap();
        assert!(Store::rescue(dir.path(), &Test(2)).is_err());
        fs::write(&s.head, b"corrupt").unwrap();
        assert!(Store::rescue(dir.path(), &Test(0)).is_err());
        Store::rescue(dir.path(), &Test(2)).unwrap();
        assert_eq!(import::<Test>(&s.head).unwrap(), Test(2));
    }
    #[test]
    fn damaged_or_future_schema_never_reset() {
        let dir = tempfile::tempdir().unwrap();
        let (mut s, _) = Store::<Test>::open(dir.path().to_owned()).unwrap();
        s.save(1, &Test(1)).unwrap();
        s.save(2, &Test(2)).unwrap();
        let mut doc: Document = serde_json::from_slice(&read(&s.head).unwrap()).unwrap();
        doc.schema = 9;
        fs::write(&s.head, serde_json::to_vec(&doc).unwrap()).unwrap();
        assert!(Store::<Test>::open(dir.path().to_owned()).is_err());
        fs::write(&s.head, b"x").unwrap();
        fs::write(&s.backups().unwrap()[0], b"x").unwrap();
        assert!(Store::<Test>::open(dir.path().to_owned()).is_err());
    }
}
