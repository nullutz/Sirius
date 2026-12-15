//! Final batch verification on a worker, immediately before releasing an
//! OLE drag or posting a pin request. Never hold a file against a MOVE.
use super::wide;
use sirius_index::Entry;
use std::{collections::HashMap, io, path::Path, sync::Arc};
use windows::{
    Win32::{
        Foundation::{HANDLE, WAIT_TIMEOUT},
        Storage::FileSystem::{
            FILE_NOTIFY_CHANGE_DIR_NAME, FILE_NOTIFY_CHANGE_FILE_NAME, FindCloseChangeNotification,
            FindFirstChangeNotificationW,
        },
        System::Threading::WaitForSingleObject,
    },
    core::PCWSTR,
};

struct Names(HANDLE);
impl Names {
    fn watch(parent: &Path) -> Option<Self> {
        let path = wide(parent).ok()?;
        unsafe {
            FindFirstChangeNotificationW(
                PCWSTR(path.as_ptr()),
                false,
                FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_DIR_NAME,
            )
            .ok()
            .map(Self)
        }
    }
    fn quiet(&self) -> bool {
        unsafe { WaitForSingleObject(self.0, 0) == WAIT_TIMEOUT }
    }
}
impl Drop for Names {
    fn drop(&mut self) {
        unsafe {
            let _ = FindCloseChangeNotification(self.0);
        }
    }
}

struct Directory {
    original: Option<Entry>,
    names: Option<Names>,
}
impl Directory {
    fn watch(parent: &Path) -> Self {
        Self {
            original: Entry::read(parent).ok(),
            names: Names::watch(parent),
        }
    }
    fn changed(&self) -> bool {
        // A directory notification follows its handle, including when the
        // directory itself was renamed. Reopen the original spelling too.
        self.original.as_ref().is_some_and(|original| {
            !Entry::read(&original.path).is_ok_and(|current| current == *original)
        })
    }
}

/// Recheck every item, including previously checked names that may have
/// changed while waiting for another directory. Worker threads only.
pub fn verify_selection(entries: &[Arc<Entry>]) -> io::Result<Vec<Entry>> {
    verify_batch(entries.iter().map(Arc::as_ref), Directory::watch)
}

fn verify_batch<'a>(
    entries: impl ExactSizeIterator<Item = &'a Entry> + Clone,
    watch: impl Fn(&Path) -> Directory,
) -> io::Result<Vec<Entry>> {
    if entries.len() == 0 {
        return Err(io::Error::other(sirius_i18n::t(
            "选中项包含失效引用，请重新选择。",
        )));
    }
    if entries.len() == 1 {
        return entries.map(Entry::verify).collect();
    }
    // Retry once for unrelated sibling activity. A replacement still has
    // to match the original selection, never the first pass's new metadata.
    for _ in 0..2 {
        let mut watched = HashMap::new();
        let mut verified = Vec::with_capacity(entries.len());
        for entry in entries.clone() {
            if let Some(parent) = entry.path.parent() {
                watched.entry(parent).or_insert_with(|| watch(parent));
            }
            verified.push(entry.verify()?);
        }
        // Some network providers do not support notifications. Keep these
        // paths usable, but check them again after the rest of the batch.
        for entry in &mut verified {
            if entry
                .path
                .parent()
                .and_then(|p| watched.get(p))
                .is_none_or(|d| d.names.is_none() || d.original.is_none())
            {
                *entry = entry.verify()?;
            }
        }
        if !watched.values().any(Directory::changed)
            && watched
                .values()
                .all(|d| d.names.as_ref().is_none_or(Names::quiet))
        {
            return Ok(verified);
        }
    }
    Err(io::Error::other(sirius_i18n::t(
        "选中项所在目录持续变化，已取消操作。请刷新并重新选择。",
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::Cell, fs};

    #[test]
    fn replacing_a_checked_item_while_a_later_one_is_pending_cannot_authorize_a_drop() {
        for unsupported in [false, true] {
            let root = tempfile::tempdir().unwrap();
            let first = root.path().join("first.txt");
            let last = root.path().join("last.txt");
            let original = root.path().join("original.txt");
            fs::write(&first, "original").unwrap();
            fs::write(&last, "last").unwrap();
            let entries = [&first, &last].map(|path| Entry::read(path).unwrap());
            let accepted = verify_batch(
                entries.iter().inspect(|entry| {
                    if entry.path == last && !original.exists() {
                        fs::rename(&first, &original).unwrap();
                        fs::write(&first, "replaced").unwrap();
                    }
                }),
                |path| {
                    let mut d = Directory::watch(path);
                    if unsupported {
                        d.names = None;
                        d.original = None;
                    } else {
                        assert!(d.names.is_some());
                    }
                    d
                },
            );
            assert!(accepted.is_err(), "the replacement was accepted");
            assert_eq!(fs::read_to_string(original).unwrap(), "original");
            assert_eq!(fs::read_to_string(first).unwrap(), "replaced");
        }
    }

    #[test]
    fn sibling_noise_gets_one_retry_and_no_file_is_locked() {
        let root = tempfile::tempdir().unwrap();
        let first = root.path().join("first");
        let last = root.path().join("last");
        fs::write(&first, "original").unwrap();
        fs::create_dir(&last).unwrap();
        let entries = [&first, &last].map(|path| Entry::read(path).unwrap());
        let passes = Cell::new(0);
        let result = verify_batch(
            entries.iter().inspect(|entry| {
                if entry.path == last {
                    passes.set(passes.get() + 1);
                    if passes.get() == 1 {
                        fs::write(root.path().join("sibling"), "other").unwrap();
                    }
                }
            }),
            Directory::watch,
        )
        .unwrap();
        assert_eq!(result, entries);
        assert_eq!(passes.get(), 2);
        fs::rename(first, root.path().join("moved")).unwrap();
    }

    #[test]
    fn moving_a_parent_away_and_reusing_its_name_invalidates_the_batch() {
        let root = tempfile::tempdir().unwrap();
        let parent = root.path().join("mapped");
        let moved = root.path().join("moved");
        fs::create_dir(&parent).unwrap();
        let first = parent.join("sample");
        let last = root.path().join("other");
        fs::write(&first, "original").unwrap();
        fs::write(&last, "other").unwrap();
        let entries = [&first, &last].map(|path| Entry::read(path).unwrap());
        let result = verify_batch(
            entries.iter().inspect(|entry| {
                if entry.path == last && !moved.exists() {
                    fs::rename(&parent, &moved).unwrap();
                    fs::create_dir(&parent).unwrap();
                    fs::write(&first, "replaced").unwrap();
                }
            }),
            Directory::watch,
        );
        assert!(result.is_err());
        assert_eq!(
            fs::read_to_string(moved.join("sample")).unwrap(),
            "original"
        );
        assert_eq!(fs::read_to_string(first).unwrap(), "replaced");
    }

    #[test]
    fn single_selection_does_not_watch_and_churn_never_loops() {
        let root = tempfile::tempdir().unwrap();
        let entries = ["one", "two"].map(|name| {
            let path = root.path().join(name);
            fs::write(&path, name).unwrap();
            Entry::read(&path).unwrap()
        });
        let single = verify_batch(entries[..1].iter(), |_| {
            panic!("single item opened a watch")
        });
        assert_eq!(single.unwrap(), entries[..1]);
        let passes = Cell::new(0);
        let result = verify_batch(
            entries.iter().inspect(|entry| {
                if entry.path == entries[1].path {
                    passes.set(passes.get() + 1);
                    fs::write(root.path().join(format!("noise-{}", passes.get())), "other")
                        .unwrap();
                }
            }),
            Directory::watch,
        );
        assert_eq!(passes.get(), 2);
        assert!(result.is_err());
    }
}
