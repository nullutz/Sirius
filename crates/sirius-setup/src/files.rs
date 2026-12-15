//! Stage on the destination volume, verify contents, then replace only owned
//! filenames. Roll back completed renames if a later step (including registry
//! integration) fails. Never recursively delete an installation or user folder.
use super::{
    APP, SHELL, UNINSTALL, VERSION,
    payload::{self, CLI, MCP, MODERN, REQUIRED},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
};
use tempfile::TempDir;
use windows::{Win32::Storage::FileSystem::MoveFileW, core::HSTRING};

pub const RECEIPT: &str = "sirius-install.json";
const REPARSE: u32 = 0x400;
const FORMAT: u8 = 1;

pub(crate) fn owned_names() -> impl Iterator<Item = &'static str> {
    payload::names().chain([UNINSTALL])
}

// A structural sanity check for the embedded PE files, not a trust signature.
fn executable(data: &[u8], dll: bool) -> bool {
    if data.len() < 64 || !data.starts_with(b"MZ") {
        return false;
    }
    let offset = u32::from_le_bytes(data[60..64].try_into().unwrap()) as usize;
    let Some(pe) = data.get(offset..) else {
        return false;
    };
    if pe.len() < 26 || !pe.starts_with(b"PE\0\0") {
        return false;
    }
    let flags = u16::from_le_bytes([pe[22], pe[23]]);
    let magic = u16::from_le_bytes([pe[24], pe[25]]);
    flags & 2 != 0 && (flags & 0x2000 != 0) == dll && matches!(magic, 0x10b | 0x20b)
}

pub fn validate_payload(payload: &[(&str, &[u8])]) -> io::Result<()> {
    let has = |required: &str| payload.iter().any(|(name, _)| *name == required);
    if REQUIRED.iter().any(|name| !has(name)) || has(MODERN[0]) != has(MODERN[1]) {
        return Err(io::Error::other(sirius_i18n::t(
            "缺少必需组件或现代菜单组件不完整。",
        )));
    }
    for (index, &(name, bytes)) in payload.iter().enumerate() {
        if !payload::names().any(|allowed| allowed == name)
            || payload[..index].iter().any(|(other, _)| *other == name)
            || bytes.is_empty()
            || (name.ends_with(".exe") || name.ends_with(".dll"))
                && !executable(bytes, name.ends_with(".dll"))
            || name.ends_with(".msix") && !bytes.starts_with(b"PK\x03\x04")
        {
            return Err(io::Error::other(sirius_i18n::tf!(
                "安装组件重复、无效或无法识别 {name}"
            )));
        }
    }
    Ok(())
}

// The destination is always on the same volume and must not already exist.
pub(crate) fn move_new(from: &Path, to: &Path) -> io::Result<()> {
    unsafe {
        MoveFileW(
            &HSTRING::from(from.as_os_str()),
            &HSTRING::from(to.as_os_str()),
        )
    }
    .map_err(io::Error::other)
}

#[derive(Serialize, Deserialize, PartialEq, Eq)]
pub struct Receipt {
    // Legacy RC installers did not include a format number or either tool.
    #[serde(default)]
    format: u8,
    pub version: String,
    pub size_kb: u32,
    pub files: BTreeMap<String, String>,
}

pub(crate) fn regular(path: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
        Ok(m) if m.file_attributes() & REPARSE == 0 && m.is_file() => Ok(true),
        Ok(_) => Err(io::Error::other(sirius_i18n::tf!(
            "拒绝覆盖链接或目录 {}",
            path.display()
        ))),
    }
}

pub(crate) fn hash(path: &Path) -> io::Result<String> {
    let mut digest = Sha256::new();
    let mut file = File::open(path)?;
    let mut buf = vec![0u8; 65536];
    loop {
        let count = file.read(&mut buf)?;
        if count == 0 {
            break;
        }
        digest.update(&buf[..count]);
    }
    Ok(hex(&digest.finalize()))
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        write!(out, "{byte:02x}").unwrap();
    }
    out
}

pub fn inspect(root: &Path) -> io::Result<Option<Receipt>> {
    if root.try_exists()? {
        let meta = fs::symlink_metadata(root)?;
        if !meta.is_dir() || meta.file_attributes() & REPARSE != 0 {
            return Err(io::Error::other(sirius_i18n::t(
                "目标目录是重解析点或文件，请确认安装位置。",
            )));
        }
    }
    let path = root.join(RECEIPT);
    if !regular(&path)? {
        return Ok(None);
    }
    let mut bytes = Vec::new();
    File::open(path)?.take(65537).read_to_end(&mut bytes)?;
    if bytes.len() > 65536 {
        return Err(io::Error::other(sirius_i18n::t("安装记录超出允许大小。")));
    }
    let record: Receipt = serde_json::from_slice(&bytes)?;
    let has = |name: &str| record.files.contains_key(name);
    if record.files.iter().any(|(key, hash)| {
        !owned_names().any(|allowed| key == allowed)
            || hash.len() != 64
            || !hash.bytes().all(|b| b.is_ascii_hexdigit())
    }) || [APP, SHELL, UNINSTALL].iter().any(|name| !has(name))
        || match record.format {
            0 => has(CLI) || has(MCP),
            FORMAT => REQUIRED.iter().any(|name| !has(name)) || has(MODERN[0]) != has(MODERN[1]),
            _ => true,
        }
    {
        return Err(io::Error::other(sirius_i18n::t(
            "安装记录无效。请手动检查安装目录。",
        )));
    }
    Ok(Some(record))
}

struct Operation {
    path: PathBuf,
    backup: PathBuf,
    old: bool,
    installed: Option<String>,
}

#[derive(Serialize, Deserialize, Clone)]
pub(crate) struct Planned {
    pub name: String,
    pub before: Option<String>,
    pub after: Option<String>,
}

pub struct Changes {
    root: PathBuf,
    scratch: Option<TempDir>,
    applied: Vec<Operation>,
    committed: bool,
    deferred: bool,
    armed: bool,
    pub(crate) planned: Vec<Planned>,
}

impl Changes {
    pub fn begin(root: &Path) -> io::Result<Self> {
        fs::create_dir_all(root)?;
        let meta = fs::symlink_metadata(root)?;
        if !meta.is_dir() || meta.file_attributes() & REPARSE != 0 {
            return Err(io::Error::other(sirius_i18n::t(
                "不支持将安装文件写入链接目录。",
            )));
        }
        let scratch = tempfile::Builder::new()
            .prefix(".sirius-stage-")
            .tempdir_in(root)?;
        fs::create_dir(scratch.path().join("old"))?;
        Ok(Self {
            root: root.into(),
            scratch: Some(scratch),
            applied: vec![],
            committed: false,
            deferred: false,
            armed: false,
            planned: Vec::new(),
        })
    }

    // A deployment spans two directories. Stage both sets of changes before
    // publishing their shared undo record, then apply the recorded changes.
    pub fn prepare(root: &Path) -> io::Result<Self> {
        let mut changes = Self::begin(root)?;
        changes.deferred = true;
        Ok(changes)
    }

    pub fn apply(&mut self) -> io::Result<()> {
        for change in std::mem::take(&mut self.planned) {
            self.publish(&change)?;
        }
        Ok(())
    }

    pub fn arm(&mut self) {
        self.armed = true;
    }

    pub fn retain(&mut self) {
        self.committed = true;
        if let Some(dir) = self.scratch.take() {
            let _ = dir.keep();
        }
    }

    pub fn staged(&self, name: &str) -> PathBuf {
        self.scratch
            .as_ref()
            .expect("active transaction")
            .path()
            .join(name)
    }

    fn stage(&self, name: &str, data: &[u8]) -> io::Result<String> {
        let path = self.staged(name);
        let mut file = OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&path)?;
        file.write_all(data)?;
        file.sync_all()?;
        drop(file);
        let checksum = hash(&path)?;
        if checksum != hex(&Sha256::digest(data)) {
            return Err(io::Error::other(sirius_i18n::t("安装文件校验失败。")));
        }
        Ok(checksum)
    }

    pub fn replace(&mut self, name: &str, install: bool) -> io::Result<()> {
        let path = self.root.join(name);
        let expected = regular(&path)?.then(|| hash(&path)).transpose()?;
        self.replace_owned(name, install, expected.as_deref())
    }

    fn receipt_hash(&self, old: Option<&Receipt>) -> io::Result<Option<String>> {
        if inspect(&self.root)?.as_ref() != old {
            return Err(io::Error::other(sirius_i18n::t(
                "安装记录已改变，已停止操作。",
            )));
        }
        old.map(|_| hash(&self.root.join(RECEIPT))).transpose()
    }

    fn replace_owned(
        &mut self,
        name: &str,
        install: bool,
        expected: Option<&str>,
    ) -> io::Result<()> {
        let path = self.root.join(name);
        let installed = install.then(|| hash(&self.staged(name))).transpose()?;
        let old = regular(&path)?;
        if old && expected.is_none() {
            return Err(io::Error::other(sirius_i18n::tf!(
                "目标已被占用，已停止操作 {}",
                path.display()
            )));
        }
        let change = Planned {
            name: name.into(),
            before: expected.filter(|_| old).map(String::from),
            after: installed,
        };
        if self.deferred {
            self.planned.push(change);
            Ok(())
        } else {
            self.publish(&change)
        }
    }

    fn publish(&mut self, change: &Planned) -> io::Result<()> {
        let name = &change.name;
        let path = self.root.join(name);
        let backup = self.staged("old").join(name);
        let old = change.before.is_some();
        if regular(&path)? != old {
            return Err(io::Error::other(sirius_i18n::tf!(
                "目标已变化 {}",
                path.display()
            )));
        }
        if old {
            move_new(&path, &backup)?;
        }
        self.applied.push(Operation {
            path: path.clone(),
            backup,
            old,
            installed: None,
        });
        // Recheck the actual bytes moved into our private staging directory.
        // A file that appeared after preflight must never become our property.
        if old {
            let backup = &self.applied.last().expect("recorded operation").backup;
            if !regular(backup)? || Some(hash(backup)?) != change.before {
                return Err(io::Error::other(sirius_i18n::tf!(
                    "安装文件已改变，已停止操作 {}",
                    path.display()
                )));
            }
        }
        if let Some(installed) = &change.after {
            move_new(&self.staged(name), &path)?;
            self.applied
                .last_mut()
                .expect("recorded operation")
                .installed = Some(installed.clone());
            if !regular(&path)? || &hash(&path)? != installed {
                return Err(io::Error::other(sirius_i18n::t(
                    "暂存文件在发布时发生变化。",
                )));
            }
        }
        Ok(())
    }

    pub fn install(
        &mut self,
        old: Option<&Receipt>,
        payload: &[(&str, &[u8])],
        source: &Path,
    ) -> io::Result<Receipt> {
        validate_payload(payload)?;
        let receipt_hash = self.receipt_hash(old)?;
        let mut record = Receipt {
            format: FORMAT,
            version: VERSION.into(),
            size_kb: 0,
            files: BTreeMap::new(),
        };
        let mut size = 0u64;
        for &(name, data) in payload {
            record
                .files
                .insert(name.to_owned(), self.stage(name, data)?);
            size += data.len() as u64;
        }
        let uninstaller = self.staged(UNINSTALL);
        let mut file = OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&uninstaller)?;
        size += io::copy(&mut File::open(source)?, &mut file)?;
        file.sync_all()?;
        drop(file);
        let checksum = hash(source)?;
        if checksum != hash(&uninstaller)? {
            return Err(io::Error::other(sirius_i18n::t("卸载程序校验失败。")));
        }
        record.files.insert(UNINSTALL.into(), checksum);
        record.size_kb = size.div_ceil(1024).min(u32::MAX as u64) as u32;
        self.stage(RECEIPT, &serde_json::to_vec_pretty(&record)?)?;

        for name in owned_names() {
            let existed = old.and_then(|r| r.files.get(name));
            let install = record.files.contains_key(name);
            if !install && existed.is_none() {
                continue;
            }
            let path = self.root.join(name);
            if regular(&path)? && Some(&hash(&path)?) != existed {
                return Err(io::Error::other(sirius_i18n::tf!(
                    "为保护现有文件，已停止安装。请先移走或备份 {}",
                    path.display()
                )));
            }
            self.replace_owned(name, install, existed.map(String::as_str))?;
        }
        self.replace_owned(RECEIPT, true, receipt_hash.as_deref())?;
        Ok(record)
    }

    pub fn uninstall(&mut self, old: &Receipt) -> io::Result<()> {
        let receipt_hash = self.receipt_hash(Some(old))?;
        // Use only the static allowlist. Paths in the on-disk record can never
        // expand the set of files this uninstaller can touch.
        for name in owned_names() {
            if let Some(expected) = old.files.get(name) {
                let path = self.root.join(name);
                if regular(&path)? && hash(&path)? == *expected {
                    self.replace_owned(name, false, Some(expected))?;
                }
            }
        }
        self.replace_owned(RECEIPT, false, receipt_hash.as_deref())
    }

    pub fn commit(&mut self) {
        self.committed = true;
    }
}
impl Drop for Changes {
    fn drop(&mut self) {
        if self.committed {
            return;
        }
        // Both stages are needed to recover a durable deployment on an unwind.
        if self.armed {
            self.retain();
            return;
        }
        let mut failed = false;
        for op in self.applied.iter().rev() {
            if let Some(expected) = &op.installed {
                match regular(&op.path) {
                    Ok(false) => {}
                    Ok(true)
                        if hash(&op.path)
                            .as_ref()
                            .is_ok_and(|digest| digest == expected) =>
                    {
                        if fs::remove_file(&op.path).is_err() {
                            failed = true;
                        }
                    }
                    _ => failed = true,
                }
            }
            if op.old && move_new(&op.backup, &op.path).is_err() {
                failed = true;
            }
        }
        if failed && let Some(scratch) = self.scratch.take() {
            // If the OS also denied rollback, retain the only copy for recovery.
            let _backup = scratch.keep();
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    const fn image(marker: u8) -> [u8; 96] {
        let mut bytes = [0u8; 96];
        bytes[0] = b'M';
        bytes[1] = b'Z';
        bytes[60] = 64;
        bytes[64] = b'P';
        bytes[65] = b'E';
        bytes[86] = 2;
        bytes[88] = 0x0b;
        bytes[89] = 2;
        bytes[95] = marker;
        bytes
    }
    pub(crate) const CURRENT: &[(&str, &[u8])] = &[
        (APP, &image(1)),
        (SHELL, &image(2)),
        (CLI, &image(3)),
        (MCP, &image(4)),
        ("README.md", b"current documentation"),
    ];

    fn legacy(root: &Path) -> io::Result<()> {
        fs::create_dir_all(root)?;
        let mut files = BTreeMap::new();
        for (name, bytes) in [
            (APP, b"main" as &[u8]),
            (SHELL, b"helper"),
            (UNINSTALL, b"previous setup"),
            ("README.md", b"old documentation"),
            (MODERN[0], b"menu"),
            (MODERN[1], b"msix"),
        ] {
            let path = root.join(name);
            fs::write(&path, bytes)?;
            files.insert(name, hash(&path)?);
        }
        fs::write(
            root.join(RECEIPT),
            serde_json::to_vec(&serde_json::json!({
                "version": "1.0.0-rc.4", "size_kb": 1, "files": files,
            }))?,
        )
    }

    #[test]
    fn install_rollback_upgrade_and_remove_in_isolation() -> io::Result<()> {
        let local = tempfile::tempdir()?;
        let root = local.path().join("Sirius 测试");
        let source = local.path().join("setup.exe");
        fs::write(&source, b"fixture executable")?;
        legacy(&root)?;
        fs::write(root.join("unrelated.txt"), b"user data")?;
        let previous = inspect(&root)?.unwrap();
        let previous_receipt = fs::read(root.join(RECEIPT))?;
        {
            let mut failed = Changes::begin(&root)?;
            failed.install(Some(&previous), CURRENT, &source)?;
            // Simulate e.g. shortcut or registry registration failing.
        }
        assert_eq!(fs::read(root.join(APP))?, b"main");
        assert_eq!(fs::read(root.join("SiriusMenu.dll"))?, b"menu");
        assert_eq!(fs::read(root.join(RECEIPT))?, previous_receipt);
        assert!(!root.join(CLI).exists() && !root.join(MCP).exists());
        let mut update = Changes::begin(&root)?;
        update.install(Some(&previous), CURRENT, &source)?;
        update.commit();
        drop(update);
        assert_eq!(fs::read(root.join(APP))?, image(1));
        assert!(!root.join("SiriusMenu.dll").exists());
        let current = inspect(&root)?.unwrap();
        {
            let mut rollback = Changes::begin(&root)?;
            rollback.uninstall(&current)?;
            assert!(!root.join(CLI).exists() && !root.join(MCP).exists());
        }
        for &(name, bytes) in CURRENT {
            assert_eq!(fs::read(root.join(name))?, bytes);
            assert_eq!(current.files[name], hash(&root.join(name))?);
        }
        fs::write(root.join(SHELL), b"user-changed")?;
        fs::write(root.join(CLI), b"user-managed cli")?;
        let mut remove = Changes::begin(&root)?;
        remove.uninstall(&inspect(&root)?.unwrap())?;
        remove.commit();
        drop(remove);
        assert!(!root.join(APP).exists());
        assert!(!root.join(MCP).exists());
        assert_eq!(fs::read(root.join(CLI))?, b"user-managed cli");
        assert!(!root.join(UNINSTALL).exists());
        assert!(inspect(&root)?.is_none());
        assert_eq!(fs::read(root.join(SHELL))?, b"user-changed");
        assert_eq!(fs::read(root.join("unrelated.txt"))?, b"user data");
        Ok(())
    }
    #[test]
    fn refuses_unowned_target_and_tampered_receipt() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        let source = root.join("source.exe");
        fs::write(&source, b"setup")?;
        fs::write(root.join(SHELL), b"keep")?;
        assert!(
            Changes::begin(root)?
                .install(None, CURRENT, &source)
                .is_err()
        );
        assert_eq!(fs::read(root.join(SHELL))?, b"keep");
        assert!(!root.join(APP).exists());
        fs::write(
            root.join(RECEIPT),
            br#"{"files":{"../unrelated":"a"},"version":"1","size_kb":1}"#,
        )?;
        assert!(inspect(root).is_err());
        Ok(())
    }

    #[test]
    fn strict_bundle_and_current_receipt_require_both_tools() -> io::Result<()> {
        for (i, _) in CURRENT.iter().enumerate() {
            let mut incomplete = CURRENT.to_vec();
            incomplete.remove(i);
            assert!(validate_payload(&incomplete).is_err());
        }
        for extra in [
            (CLI, &image(4) as &[u8]),
            ("../data", b"extra"),
            (MODERN[1], b"PK\x03\x04"),
        ] {
            let mut invalid = CURRENT.to_vec();
            invalid.push(extra);
            assert!(validate_payload(&invalid).is_err());
        }
        let mut invalid = CURRENT.to_vec();
        invalid[3].1 = b"MZ not a PE";
        assert!(validate_payload(&invalid).is_err());
        let mut dll = image(5);
        dll[87] = 0x20;
        let mut full = CURRENT.to_vec();
        full.extend([
            (MODERN[0], &dll as &[u8]),
            (MODERN[1], b"PK\x03\x04" as &[u8]),
        ]);
        crate::verify_bundle(&full)?;
        let temp = tempfile::tempdir()?;
        let source = temp.path().join("setup.exe");
        fs::write(&source, b"setup")?;
        let root = temp.path().join("program");
        let mut txn = Changes::begin(&root)?;
        let mut record = txn.install(None, CURRENT, &source)?;
        txn.commit();
        drop(txn);
        for name in [CLI, MCP] {
            record.files.remove(name);
            fs::write(root.join(RECEIPT), serde_json::to_vec(&record)?)?;
            assert!(inspect(&root).is_err());
        }
        Ok(())
    }

    #[test]
    fn unowned_tool_blocks_upgrade_without_losing_rc4() -> io::Result<()> {
        for tool in [CLI, MCP] {
            let temp = tempfile::tempdir()?;
            let root = temp.path().join("program");
            let source = temp.path().join("setup.exe");
            fs::write(&source, b"setup")?;
            legacy(&root)?;
            fs::write(root.join(tool), b"user-owned")?;
            let old = inspect(&root)?.unwrap();
            assert!(
                Changes::begin(&root)?
                    .install(Some(&old), CURRENT, &source)
                    .is_err()
            );
            assert_eq!(fs::read(root.join(tool))?, b"user-owned");
            for (name, digest) in old.files {
                assert_eq!(hash(&root.join(name))?, digest);
            }
            assert_eq!(inspect(&root)?.unwrap().version, "1.0.0-rc.4");
        }
        Ok(())
    }

    #[test]
    fn locked_component_rolls_back_upgrade_and_uninstall() -> io::Result<()> {
        use std::os::windows::fs::OpenOptionsExt;
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("program");
        let source = temp.path().join("setup.exe");
        fs::write(&source, b"setup")?;
        let mut txn = Changes::begin(&root)?;
        let old = txn.install(None, CURRENT, &source)?;
        txn.commit();
        drop(txn);
        let _locked = OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(root.join(MCP))?;
        let mut new = CURRENT.to_vec();
        let replacement = image(99);
        new[0].1 = &replacement;
        assert!(
            Changes::begin(&root)?
                .install(Some(&old), &new, &source)
                .is_err()
        );
        assert!(Changes::begin(&root)?.uninstall(&old).is_err());
        for (name, digest) in &old.files {
            assert_eq!(&hash(&root.join(name))?, digest);
        }
        assert!(inspect(&root)?.as_ref() == Some(&old));
        Ok(())
    }

    #[test]
    fn rollback_preserves_a_user_edit_and_its_previous_version() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("program");
        let source = temp.path().join("setup.exe");
        fs::write(&source, b"setup")?;
        legacy(&root)?;
        let previous = inspect(&root)?.unwrap();
        let original;
        {
            let mut txn = Changes::begin(&root)?;
            txn.install(Some(&previous), CURRENT, &source)?;
            original = txn.staged("old").join(APP);
            fs::write(root.join(APP), b"concurrent edit")?;
        }
        assert_eq!(fs::read(root.join(APP))?, b"concurrent edit");
        assert_eq!(fs::read(original)?, b"main");
        assert_eq!(fs::read(root.join(SHELL))?, b"helper");
        assert!(!root.join(CLI).exists() && !root.join(MCP).exists());
        Ok(())
    }
}
