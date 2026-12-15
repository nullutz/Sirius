//! One undo record covers both volumes and current-user integration. Publish
//! it before the first rename. Removing it is the sole commit point.
use super::*;
use files::{Planned, RECEIPT, hash, move_new, regular};
use registry::Snapshot;
use serde::{Deserialize, Serialize};
use std::{
    fs::File,
    io::{Read, Write},
    os::windows::fs::MetadataExt,
};
use windows::Win32::Security::Cryptography::*;
use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;

pub(super) use sirius_menu::SETUP_PENDING as PENDING;
const REGISTERING: &str = "registering";
const MAX_UNDO: u64 = 1024 * 1024;

fn invalid() -> io::Error {
    io::Error::other(sirius_i18n::t(
        "安装事务或相关文件已变化。已保留原始备份，请检查安装目录。",
    ))
}

fn directory(path: &Path) -> io::Result<()> {
    let m = fs::symlink_metadata(path)?;
    if !m.is_dir() || m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
        return Err(invalid());
    }
    Ok(())
}

fn protect(mut bytes: Vec<u8>, encrypt: bool) -> io::Result<Vec<u8>> {
    if bytes.is_empty() || bytes.len() as u64 > MAX_UNDO {
        return Err(invalid());
    }
    let input = CRYPT_INTEGER_BLOB {
        cbData: bytes.len() as u32,
        pbData: bytes.as_mut_ptr(),
    };
    let mut out = CRYPT_INTEGER_BLOB::default();
    unsafe {
        if encrypt {
            CryptProtectData(
                &input,
                None,
                None,
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        } else {
            CryptUnprotectData(
                &input,
                None,
                None,
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        }
        .map_err(io::Error::other)?;
        let result = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        let _ = LocalFree(Some(HLOCAL(out.pbData.cast())));
        if result.is_empty() || result.len() as u64 > MAX_UNDO {
            return Err(invalid());
        }
        Ok(result)
    }
}

#[derive(Serialize, Deserialize)]
struct Batch {
    root: PathBuf,
    stage: PathBuf,
    changes: Vec<Planned>,
}

fn digest(path: &Path) -> io::Result<Option<String>> {
    regular(path)?.then(|| hash(path)).transpose()
}

impl Batch {
    fn new(root: &Path, txn: &Changes) -> Self {
        Self {
            root: root.into(),
            stage: txn.staged(""),
            changes: txn.planned.clone(),
        }
    }

    fn check(&self, root: &Path, names: &[&str]) -> io::Result<()> {
        if self.root != root
            || self.stage.parent() != Some(root)
            || !self
                .stage
                .file_name()
                .and_then(|s| s.to_str())
                .is_some_and(|s| {
                    s.strip_prefix(".sirius-stage-").is_some_and(|id| {
                        !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric())
                    })
                })
            || self.changes.len() > names.len()
        {
            return Err(invalid());
        }
        for dir in [root, &self.stage, &self.stage.join("old")] {
            directory(dir)?;
        }
        for (i, action) in self.changes.iter().enumerate() {
            if !names.contains(&action.name.as_str())
                || self.changes[..i].iter().any(|x| x.name == action.name)
            {
                return Err(invalid());
            }
            let backup = digest(&self.stage.join("old").join(&action.name))?;
            let current = digest(&root.join(&action.name))?;
            let staged = digest(&self.stage.join(&action.name))?;
            // Already restored or never reached. A new version can be moved
            // back only when its slot in the private stage is empty.
            if backup.is_none() && current == action.before {
                continue;
            }
            if backup != action.before
                || (current.is_some() && (current != action.after || staged.is_some()))
            {
                return Err(invalid());
            }
        }
        Ok(())
    }

    fn undo(&self) -> io::Result<()> {
        for action in self.changes.iter().rev() {
            let public = self.root.join(&action.name);
            let backup = self.stage.join("old").join(&action.name);
            let staged = self.stage.join(&action.name);
            let old = digest(&backup)?;
            let current = digest(&public)?;
            if old.is_none() && current == action.before {
                continue;
            }
            if old != action.before {
                return Err(invalid());
            }
            if current.is_some() {
                if current != action.after {
                    return Err(invalid());
                }
                move_new(&public, &staged)?;
                if digest(&staged)? != action.after {
                    let _ = move_new(&staged, &public);
                    return Err(invalid());
                }
            }
            if old.is_some() {
                move_new(&backup, &public)?;
            }
        }
        Ok(())
    }

    fn cleanup(&self) {
        // Never recursively delete an existing stage discovered at startup.
        for action in &self.changes {
            let staged = self.stage.join(&action.name);
            if action.after.is_some() && digest(&staged).is_ok_and(|v| v == action.after) {
                let _ = fs::remove_file(staged);
            }
        }
        let _ = fs::remove_dir(self.stage.join("old"));
        let _ = fs::remove_dir(&self.stage);
    }
}

#[derive(Serialize, Deserialize)]
pub(super) struct Pending {
    files: Batch,
    links: Batch,
    registry: Snapshot,
}

impl Pending {
    pub(super) fn before_registration(&self, paths: &Paths) -> io::Result<()> {
        self.registry.recheck(&paths.program)?;
        let file = File::create_new(self.files.stage.join(REGISTERING))?;
        file.sync_all()
    }

    pub(super) fn finish(&self, paths: &Paths) -> io::Result<()> {
        if read_record(paths)? != serde_json::to_vec(self)? {
            return Err(invalid());
        }
        fs::remove_file(paths.program.join(PENDING))
    }
}

pub(super) fn pending(paths: &Paths) -> io::Result<bool> {
    regular(&paths.program.join(PENDING))
}

pub(super) fn begin(
    paths: &Paths,
    files: &Changes,
    links: &Changes,
    registry: Snapshot,
) -> io::Result<Pending> {
    let intent = Pending {
        files: Batch::new(&paths.program, files),
        links: Batch::new(&paths.links, links),
        registry,
    };
    let bytes = protect(serde_json::to_vec(&intent)?, true)?;
    let staged = files.staged("undo");
    let mut f = File::create_new(&staged)?;
    f.write_all(&bytes)?;
    f.sync_all()?;
    drop(f);
    move_new(&staged, &paths.program.join(PENDING))?;
    Ok(intent)
}

pub(super) fn recover(paths: &Paths) -> io::Result<()> {
    if !pending(paths)? {
        return Ok(());
    }
    directory(&paths.program)?;
    let intent: Pending = serde_json::from_slice(&read_record(paths)?)?;
    intent.files.check(
        &paths.program,
        &files::owned_names().chain([RECEIPT]).collect::<Vec<_>>(),
    )?;
    intent.links.check(&paths.links, &shortcut_names())?;
    let marker = intent.files.stage.join(REGISTERING);
    let registered = regular(&marker)?;
    intent.links.undo()?;
    intent.files.undo()?;
    if registered {
        intent.registry.restore(&paths.program)?;
    }
    intent.finish(paths)?;
    if registered {
        let _ = fs::remove_file(marker);
    }
    intent.links.cleanup();
    intent.files.cleanup();
    Ok(())
}

fn read_record(paths: &Paths) -> io::Result<Vec<u8>> {
    if !pending(paths)? {
        return Err(invalid());
    }
    let mut bytes = Vec::new();
    File::open(paths.program.join(PENDING))?
        .take(MAX_UNDO + 1)
        .read_to_end(&mut bytes)?;
    protect(bytes, false)
}
