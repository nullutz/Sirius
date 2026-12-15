//! The only publication point is a successful same-directory rename. Never
//! recover by promoting an unacknowledged temporary file, even a valid one.
use super::{LIMIT, bad, history_revision};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{self, Read, Seek, Write},
    os::windows::{
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};
use windows::{
    Win32::{Foundation::HANDLE, Storage::FileSystem::*},
    core::HSTRING,
};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn blocked() -> io::Error {
    io::Error::new(
        io::ErrorKind::PermissionDenied,
        sirius_i18n::t("配置位置是链接或类型不匹配"),
    )
}

pub(super) fn folder(path: &Path) -> io::Result<()> {
    fs::create_dir_all(path)?;
    let m = fs::symlink_metadata(path)?;
    if !m.is_dir() || m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
        return Err(blocked());
    }
    Ok(())
}

// Deny in-place writers while validating the actual bytes.
fn reader(path: &Path) -> io::Result<File> {
    open_plain(
        path,
        FILE_GENERIC_READ.0,
        FILE_SHARE_READ.0 | FILE_SHARE_DELETE.0,
    )
}

fn open_plain(path: &Path, access: u32, share: u32) -> io::Result<File> {
    let file = File::options()
        .access_mode(access)
        .share_mode(share)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(path)?;
    let m = file.metadata()?;
    if !m.is_file() || m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
        return Err(blocked());
    }
    Ok(file)
}

fn bytes(file: &File) -> io::Result<Vec<u8>> {
    let mut data = vec![];
    file.take(LIMIT + 1).read_to_end(&mut data)?;
    if data.len() as u64 > LIMIT {
        return Err(bad(sirius_i18n::t("配置过大")));
    }
    Ok(data)
}

pub(super) fn read(path: &Path) -> io::Result<Vec<u8>> {
    bytes(&reader(path)?)
}

// Pin a verified predecessor across publication or retention. Readers are
// welcome, but the checked bytes cannot be overwritten or unlinked meanwhile.
pub(super) fn protect(path: &Path) -> io::Result<(File, Vec<u8>)> {
    let file = open_plain(path, FILE_GENERIC_READ.0, FILE_SHARE_READ.0)?;
    let data = bytes(&file)?;
    Ok((file, data))
}

// Remove exactly the opened file after checking its contents. A second
// pathname lookup could delete a replacement that we never inspected.
pub(super) fn remove_verified(path: &Path, expected: &[u8]) -> io::Result<()> {
    let file = open_plain(path, FILE_GENERIC_READ.0 | DELETE.0, FILE_SHARE_READ.0)?;
    if bytes(&file)? != expected {
        return Err(bad(sirius_i18n::t("待清理文件已变化，保留原件。")));
    }
    dispose(&file)
}

fn dispose(file: &File) -> io::Result<()> {
    let info = FILE_DISPOSITION_INFO { DeleteFile: 1 };
    // SAFETY: a live file handle and an initialized, correctly sized
    // FILE_DISPOSITION_INFO remain valid for this synchronous call.
    unsafe {
        SetFileInformationByHandle(
            HANDLE(file.as_raw_handle()),
            FileDispositionInfo,
            (&raw const info).cast(),
            size_of_val(&info) as u32,
        )
    }
    .map_err(|e| io::Error::from_raw_os_error(e.code().0 & 0xffff))
}

fn rename(from: &Path, to: &Path, replace: bool) -> io::Result<()> {
    let mut flags = MOVEFILE_WRITE_THROUGH;
    if replace {
        flags |= MOVEFILE_REPLACE_EXISTING;
    }
    unsafe { MoveFileExW(&HSTRING::from(from), &HSTRING::from(to), flags) }
        .map_err(|e| io::Error::from_raw_os_error(e.code().0 & 0xffff))
}

struct Temp {
    path: PathBuf,
    identity: Option<(u64, u128)>,
    cleanup: bool,
}

fn identity(file: &File) -> Option<(u64, u128)> {
    let mut info = FILE_ID_INFO::default();
    // SAFETY: the output packet is writable and the handle remains live.
    unsafe {
        GetFileInformationByHandleEx(
            HANDLE(file.as_raw_handle()),
            FileIdInfo,
            (&raw mut info).cast(),
            size_of_val(&info) as u32,
        )
        .ok()?;
    }
    let id = u128::from_le_bytes(info.FileId.Identifier);
    (info.VolumeSerialNumber != 0 && id != 0).then_some((info.VolumeSerialNumber, id))
}

impl Temp {
    fn new(path: &Path) -> io::Result<(Self, File)> {
        // A PID can be reused after a crash. Never overwrite or remove the
        // prior writer's pending bytes, including when exporting a snapshot.
        for _ in 0..128 {
            let tmp = path.with_extension(format!(
                "{}.{}.pending",
                std::process::id(),
                SEQ.fetch_add(1, Ordering::Relaxed)
            ));
            match File::options()
                .read(true)
                .write(true)
                .create_new(true)
                .share_mode(0)
                .open(&tmp)
            {
                Ok(file) => {
                    return Ok((
                        Self {
                            path: tmp,
                            identity: identity(&file),
                            cleanup: true,
                        },
                        file,
                    ));
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            }
        }
        Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            sirius_i18n::t("无法分配临时文件名"),
        ))
    }

    fn publish(
        &mut self,
        path: &Path,
        replace: bool,
        verify: impl FnOnce(&File) -> io::Result<bool>,
        preflight: impl FnOnce() -> io::Result<(Option<File>, Option<File>)>,
    ) -> io::Result<()> {
        // A provider may not supply persistent IDs, and an in-place edit
        // keeps its ID. Recheck the bytes after releasing exclusive access.
        self.cleanup = false;
        let staged = reader(&self.path)?;
        if (self.identity.is_some() && identity(&staged) != self.identity) || !verify(&staged)? {
            return Err(bad(sirius_i18n::t("临时文件已被替换，取消保存。")));
        }
        self.cleanup = true;
        // The last read of the staged file can take seconds. Check the
        // destination and history only after that read, holding the verified
        // predecessor until the rename completes.
        let (_predecessor, destination) = preflight()?;
        if let Some(id) = self.identity
            && identity(&reader(&self.path)?) != Some(id)
        {
            return Err(bad(sirius_i18n::t("发布期间临时文件已被替换，取消保存。")));
        }
        // MoveFileExW may reject an open destination even with delete sharing.
        drop(destination);
        rename(&self.path, path, replace)?;
        self.cleanup = false;
        #[cfg(test)]
        super::faults::probe(path, "published").unwrap();
        Ok(())
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        // A failed rename can leave someone else's file at the old name.
        // If the provider cannot prove identity, leave it for recovery.
        if self.cleanup
            && self.identity.is_some()
            && let Ok(file) = open_plain(&self.path, FILE_GENERIC_READ.0 | DELETE.0, 0)
            && identity(&file) == self.identity
        {
            let _ = dispose(&file);
        }
    }
}

pub(super) enum Target<'a> {
    New,
    Original(&'a [u8]),
    Damaged(&'a Path),
}

pub(super) fn atomic(path: &Path, data: &[u8], target: Target<'_>) -> io::Result<()> {
    checked(path, data, target, || Ok(None))
}

pub(super) fn checked(
    path: &Path,
    data: &[u8],
    target: Target<'_>,
    check_history: impl FnOnce() -> io::Result<Option<File>>,
) -> io::Result<()> {
    let (mut tmp, mut file) = Temp::new(path)?;
    let (first, last) = data.split_at(data.len() / 2);
    file.write_all(first)?;
    #[cfg(test)]
    super::faults::probe(path, "partial")?;
    file.write_all(last)?;
    #[cfg(test)]
    super::faults::probe(path, "before_flush")?;
    file.sync_all()?;
    #[cfg(test)]
    super::faults::probe(path, "flushed")?;
    file.rewind()?;
    if bytes(&file)? != data {
        return Err(bad(sirius_i18n::t("磁盘写入校验失败")));
    }
    #[cfg(test)]
    super::faults::probe(path, "verified")?;
    drop(file);
    #[cfg(test)]
    super::faults::probe(path, "before_publish")?;
    tmp.publish(
        path,
        !matches!(target, Target::New),
        |f| Ok(bytes(f)? == data),
        || Ok((check_history()?, verify_target(path, target)?)),
    )
}

fn verify_target(path: &Path, target: Target<'_>) -> io::Result<Option<File>> {
    match target {
        Target::New => Ok(None),
        Target::Original(expected) => {
            let f = reader(path)?;
            if bytes(&f)? != expected {
                return Err(bad(sirius_i18n::t("配置被其他程序修改，停止写入")));
            }
            Ok(Some(f))
        }
        Target::Damaged(copy) => {
            let f = reader(path)?;
            let hash = digest(&f)?;
            if copy.file_stem().and_then(|s| s.to_str()) != Some(&format!("damaged-{hash}"))
                || hash != digest(&reader(copy)?)?
            {
                return Err(bad(sirius_i18n::t("恢复期间配置被外部修改，已停止写入")));
            }
            Ok(Some(f))
        }
    }
}

fn digest(mut input: &File) -> io::Result<String> {
    let mut sha = Sha256::new();
    let mut buf = vec![0; 65536];
    loop {
        let n = input.read(&mut buf)?;
        if n == 0 {
            return Ok(super::hex(&sha.finalize()));
        }
        sha.update(&buf[..n]);
    }
}

pub(super) fn quarantine(root: &Path, path: &Path) -> io::Result<PathBuf> {
    // Content addressing avoids a full new copy on every failed restart.
    // Stream even oversized documents, without publishing a partial copy.
    let hash = digest(&reader(path)?)?;
    let copy = root.join("recovery").join(format!("damaged-{hash}.json"));
    if copy.try_exists()? {
        if digest(&reader(&copy)?)? != hash {
            return Err(bad(sirius_i18n::t("异常配置的保留副本已被修改")));
        }
        return Ok(copy);
    }
    let (mut temp, mut output) = Temp::new(&copy)?;
    io::copy(&mut reader(path)?, &mut output)?;
    #[cfg(test)]
    super::faults::probe(&copy, "before_flush")?;
    output.sync_all()?;
    output.rewind()?;
    if digest(&output)? != hash || digest(&reader(path)?)? != hash {
        return Err(bad(sirius_i18n::t("保留异常配置时源文件发生变化")));
    }
    drop(output);
    temp.publish(
        &copy,
        false,
        |f| Ok(digest(f)? == hash),
        || Ok((None, None)),
    )?;
    Ok(copy)
}

pub(super) fn interrupted(root: &Path) -> io::Result<bool> {
    let mut dirty = false;
    for dir in ["workspaces", "history", "recovery"] {
        for e in fs::read_dir(root.join(dir))? {
            let entry = e?;
            let file = entry.file_name();
            let Some(name) = file.to_str() else { continue };
            let mut parts = name.rsplitn(4, '.');
            if parts.next() != Some("pending")
                || parts.next().and_then(|s| s.parse::<u64>().ok()).is_none()
                || parts.next().and_then(|s| s.parse::<u32>().ok()).is_none()
            {
                continue;
            }
            let Some(stem) = parts.next() else { continue };
            let managed = match dir {
                "workspaces" => stem == "default",
                "history" => history_revision(stem).is_some(),
                _ => {
                    stem == "session"
                        || stem.strip_prefix("damaged-").is_some_and(|s| {
                            s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
                        })
                }
            };
            if !managed || !entry.file_type()?.is_file() {
                continue;
            }
            dirty = true;
            // Do not overwrite an earlier quarantine or replay a valid-looking
            // but uncommitted document. A locked file can be retried next start.
            for i in 0..128 {
                let dest = root
                    .join("recovery")
                    .join(format!("interrupted-{i}-{name}"));
                if !rename(&entry.path(), &dest, false)
                    .is_err_and(|e| e.kind() == io::ErrorKind::AlreadyExists)
                {
                    break;
                }
            }
        }
    }
    Ok(dirty)
}
