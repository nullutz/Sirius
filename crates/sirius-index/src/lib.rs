//! Read-only, non-recursive directory snapshots. Nobody here opens a data stream.
mod rules;
mod watcher;

pub use rules::*;
pub use watcher::{Index, IndexEvent};

use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File},
    hash::{DefaultHasher, Hash, Hasher},
    io,
    os::windows::{
        ffi::OsStringExt,
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::{Path, PathBuf},
};
use windows::Win32::{
    Foundation::HANDLE,
    Storage::FileSystem::*,
    System::Com::CoTaskMemFree,
    UI::Shell::{
        FOLDERID_Desktop, FOLDERID_PublicDesktop, KF_FLAG_DONT_VERIFY, SHGetKnownFolderPath,
    },
};

/// Returns the shell's *current* locations (including group-policy / OneDrive redirection).
/// Never substitute %USERPROFILE%\Desktop when one of the two queries fails.
pub fn desktop_dirs() -> io::Result<Vec<PathBuf>> {
    let mut result = Vec::with_capacity(2);
    for id in [FOLDERID_Desktop, FOLDERID_PublicDesktop] {
        // SAFETY: SHGetKnownFolderPath hands us a CoTaskMem-allocated UTF-16 string.
        let path = unsafe {
            let raw =
                SHGetKnownFolderPath(&id, KF_FLAG_DONT_VERIFY, None).map_err(io::Error::other)?;
            let path = PathBuf::from(std::ffi::OsString::from_wide(raw.as_wide()));
            CoTaskMemFree(Some(raw.0.cast()));
            path
        };
        if !result.contains(&path) {
            result.push(path);
        }
    }
    Ok(result)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Entry {
    pub path: PathBuf,
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
    /// FILETIME ticks. Useful as a thumbnail cache key even for fast successive edits.
    pub modified: u64,
    pub id: Option<String>,
    /// Multiple names were observed for this file. When pinned, keep the
    /// path even after a restart or after all other links disappear.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub path_bound: bool,
    /// Transient presentation hint. It must not participate in identity
    /// checks, saved pins, snapshots or file operation authorization.
    #[serde(skip)]
    pub type_icon_only: bool,
}

// Presentation changes must refresh the watcher without invalidating a
// selection, making a saved pin dirty, or changing snapshot round trips.
impl PartialEq for Entry {
    fn eq(&self, other: &Self) -> bool {
        self.path == other.path
            && self.name == other.name
            && self.is_dir == other.is_dir
            && self.size == other.size
            && self.modified == other.modified
            && self.id == other.id
            && self.path_bound == other.path_bound
    }
}
impl Eq for Entry {}

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub struct IconRevision {
    pub stamp: u64,
    pub type_icon_only: bool,
    pub is_dir: bool,
}
impl From<u64> for IconRevision {
    fn from(stamp: u64) -> Self {
        Self {
            stamp,
            type_icon_only: false,
            is_dir: false,
        }
    }
}

/// Resolving a reparse point can also reach an offline target. The image
/// helper must use an association icon without passing its path to handlers.
pub fn needs_type_icon(attributes: u32) -> bool {
    attributes
        & (FILE_ATTRIBUTE_OFFLINE.0
            | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS.0
            | FILE_ATTRIBUTE_RECALL_ON_OPEN.0
            | FILE_ATTRIBUTE_UNPINNED.0
            | FILE_ATTRIBUTE_REPARSE_POINT.0)
        != 0
}

/// Compact identity sent to the Shell helper together with the original path.
/// Filesystems without a usable file ID require an unchanged metadata snapshot.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Identity {
    id: Option<String>,
    directory: bool,
    size: u64,
    modified: u64,
}

impl Identity {
    fn matches(&self, candidate: &Entry) -> bool {
        self.directory == candidate.is_dir
            && match (&self.id, &candidate.id) {
                (Some(a), Some(b)) => a == b,
                (None, None) => self.size == candidate.size && self.modified == candidate.modified,
                _ => false,
            }
    }

    /// The UI's cached row can outlive a rename or a watcher event. Re-open
    /// the literal path at the point of use and fail the entire operation if
    /// the original item can no longer be identified there.
    pub fn verify(&self, path: &Path) -> io::Result<Entry> {
        Entry::read(path)
            .ok()
            .filter(|e| self.matches(e))
            .ok_or_else(|| {
                io::Error::other(sirius_i18n::t(
                    "文件已移走、被替换或暂时无法确认身份，已取消操作。请刷新并重新选择。",
                ))
            })
    }
}

impl Entry {
    /// An in-memory cache key, never persisted. Copies may inherit a file's
    /// timestamps, and changes in cloud availability need not change its size.
    pub fn icon_revision(&self) -> IconRevision {
        let mut hash = DefaultHasher::new();
        (self.id.as_deref(), self.size, self.modified).hash(&mut hash);
        IconRevision {
            stamp: hash.finish(),
            type_icon_only: self.type_icon_only,
            is_dir: self.is_dir,
        }
    }

    fn same_snapshot(&self, other: &Self) -> bool {
        self == other && self.type_icon_only == other.type_icon_only
    }

    pub fn identity(&self) -> Identity {
        Identity {
            id: self.id.clone(),
            directory: self.is_dir,
            size: self.size,
            modified: self.modified,
        }
    }

    pub fn verify(&self) -> io::Result<Self> {
        self.identity().verify(&self.path)
    }

    pub fn read(path: &Path) -> io::Result<Self> {
        // Attributes and file ID must describe the *same* object, even if
        // a sync client atomically replaces the path between system calls.
        match Self::from_handle(path) {
            Ok(item) => Ok(item),
            Err(_) => Ok(Self::with_meta(
                path.to_owned(),
                fs::symlink_metadata(path)?,
                None,
            )),
        }
    }

    fn from_handle(path: &Path) -> io::Result<Self> {
        Self::inspect(path).map(|(entry, _)| entry)
    }

    /// For a proposed change of path only. A snapshot can be stale or
    /// cover just one of several hard links. Never follow a link target
    /// or read a stream to decide which entry to display.
    pub fn unambiguous_name(&self) -> bool {
        self.id.is_some()
            && Self::inspect(&self.path).is_ok_and(|(current, count)| {
                current.id == self.id
                    && current.is_dir == self.is_dir
                    && (current.is_dir || count == Some(1))
            })
    }

    fn inspect(path: &Path) -> io::Result<(Self, Option<u32>)> {
        let file = File::options()
            .access_mode(0)
            .custom_flags(
                FILE_FLAG_BACKUP_SEMANTICS.0
                    | FILE_FLAG_OPEN_REPARSE_POINT.0
                    | FILE_FLAG_OPEN_NO_RECALL.0,
            )
            .open(path)?;
        let meta = file.metadata()?;
        let mut entry = Self::with_meta(path.to_owned(), meta, file_identity(&file));
        let links = if entry.is_dir || entry.id.is_none() {
            None
        } else {
            let mut info = FILE_STANDARD_INFO::default();
            // SAFETY: the same open handle supplies the identity and link count.
            unsafe {
                GetFileInformationByHandleEx(
                    HANDLE(file.as_raw_handle()),
                    FileStandardInfo,
                    (&raw mut info).cast(),
                    size_of::<FILE_STANDARD_INFO>() as u32,
                )
                .ok()
                .map(|()| info.NumberOfLinks)
            }
        };
        entry.path_bound = links.is_some_and(|count| count > 1);
        Ok((entry, links))
    }

    fn with_meta(path: PathBuf, meta: fs::Metadata, id: Option<(u64, u128)>) -> Self {
        Self::from_attributes(
            path,
            meta.file_attributes(),
            meta.file_size(),
            meta.last_write_time(),
            id,
        )
    }

    fn from_attributes(
        path: PathBuf,
        flags: u32,
        size: u64,
        modified: u64,
        id: Option<(u64, u128)>,
    ) -> Self {
        Self {
            name: path
                .file_name()
                .unwrap_or_else(|| path.as_os_str())
                .to_string_lossy()
                .into_owned(),
            id: id.map(|(volume, id)| format!("{volume:016x}-{id:032x}")),
            path,
            path_bound: false,
            is_dir: flags & FILE_ATTRIBUTE_DIRECTORY.0 != 0,
            size,
            modified,
            type_icon_only: needs_type_icon(flags),
        }
    }
}

fn file_identity(file: &File) -> Option<(u64, u128)> {
    let mut info = FILE_ID_INFO::default();
    // SAFETY: file remains open until this synchronous call has returned.
    unsafe {
        GetFileInformationByHandleEx(
            HANDLE(file.as_raw_handle()),
            FileIdInfo,
            (&raw mut info).cast(),
            size_of::<FILE_ID_INFO>() as u32,
        )
        .ok()?;
    }
    let id = u128::from_le_bytes(info.FileId.Identifier);
    if id == 0 || info.VolumeSerialNumber == 0 {
        return None;
    }
    Some((info.VolumeSerialNumber, id))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icon_revision_tracks_identity_and_local_availability_only_for_display() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("item.png");
        fs::write(&path, b"same").unwrap();
        let before = Entry::read(&path).unwrap();
        let time = fs::metadata(&path).unwrap().modified().unwrap();
        fs::rename(&path, dir.path().join("old.png")).unwrap();
        let mut file = File::create(&path).unwrap();
        std::io::Write::write_all(&mut file, b"same").unwrap();
        file.set_modified(time).unwrap();
        drop(file);
        let mut current = Entry::read(&path).unwrap();
        assert_eq!(current.modified, before.modified);
        assert_eq!(current.size, before.size);
        assert_ne!(current.id, before.id);
        assert_ne!(current.icon_revision(), before.icon_revision());
        for id in [current.id.clone(), None] {
            current.id = id;
            let mut cloud = current.clone();
            cloud.type_icon_only = true;
            assert_eq!(cloud, current);
            assert!(current.identity().matches(&cloud));
            assert!(!current.same_snapshot(&cloud));
            assert_ne!(cloud.icon_revision(), current.icon_revision());
        }
    }

    #[test]
    fn all_recall_and_redirect_attributes_bypass_thumbnail_handlers() {
        for flag in [
            FILE_ATTRIBUTE_RECALL_ON_OPEN,
            FILE_ATTRIBUTE_OFFLINE,
            FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS,
            FILE_ATTRIBUTE_UNPINNED,
            FILE_ATTRIBUTE_REPARSE_POINT,
        ] {
            assert!(needs_type_icon(flag.0));
            assert!(needs_type_icon(flag.0 | FILE_ATTRIBUTE_DIRECTORY.0));
            assert!(needs_type_icon(flag.0 | FILE_ATTRIBUTE_PINNED.0));
        }
        assert!(!needs_type_icon(FILE_ATTRIBUTE_NORMAL.0));
        assert!(!needs_type_icon(FILE_ATTRIBUTE_ARCHIVE.0));
    }

    #[test]
    fn identity_survives_a_rename_and_distinguishes_a_replacement() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.bin");
        fs::write(&path, "first").unwrap();
        let a = Entry::read(&path).unwrap();
        assert!(a.id.is_some());
        let other = dir.path().join("b.png");
        fs::rename(&path, &other).unwrap();
        fs::write(&path, "second").unwrap();
        assert_eq!(a.id, Entry::read(&other).unwrap().id);
        assert_ne!(a.id, Entry::read(&path).unwrap().id);
        assert_eq!(fs::read_to_string(other).unwrap(), "first");
    }

    #[test]
    fn preflight_rejects_reused_paths_and_missing_ids() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("doc.txt");
        let old = dir.path().join("old.txt");
        fs::write(&path, "a").unwrap();
        let item = Entry::read(&path).unwrap();
        fs::write(&path, "same file, edited").unwrap();
        let fresh = item.verify().unwrap();
        assert_eq!(fresh.size, 17);
        fs::rename(&path, &old).unwrap();
        assert!(item.verify().is_err());
        fs::hard_link(&old, &path).unwrap();
        assert!(item.verify().is_ok());
        fs::remove_file(&path).unwrap();
        fs::write(&path, "same file, edited").unwrap();
        assert!(item.verify().is_err());
        let mut fallback = fresh.clone();
        fallback.id = None;
        assert!(!fresh.identity().matches(&fallback));
        assert!(!fallback.identity().matches(&fresh));
        let stamp = fallback.identity();
        assert!(stamp.matches(&fallback));
        fallback.modified += 1;
        assert!(!stamp.matches(&fallback));
        assert_eq!(fs::read_to_string(path).unwrap(), "same file, edited");
    }
}
