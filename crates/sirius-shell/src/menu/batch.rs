//! One native context menu for all selected children of the same folder.
//! No file paths in the command line, inherited environment or temporary files.
use super::*;
use crate::{Pidl, verify_selection};
use std::{
    collections::HashSet,
    ffi::OsString,
    io::{Read, Write},
    os::windows::ffi::OsStringExt,
    path::{Component, Prefix},
    sync::Arc,
    thread,
};
use windows::Win32::Storage::FileSystem::{FILE_TYPE_PIPE, GetFileType};
#[cfg(test)]
mod tests;

const MAX_PAYLOAD: usize = 1_048_576;

// Validate the pipe input before opening even a metadata handle. A rooted
// device path or alternate stream is not an ordinary child of a folder.
fn filesystem_path(path: &Path) -> bool {
    let mut components = path.components();
    let Some(Component::Prefix(prefix)) = components.next() else {
        return false;
    };
    let filesystem = match prefix.kind() {
        Prefix::Disk(_) | Prefix::VerbatimDisk(_) => true,
        Prefix::UNC(_, share) | Prefix::VerbatimUNC(_, share) => {
            !share.eq_ignore_ascii_case("pipe")
        }
        _ => false,
    };
    filesystem
        && path.is_absolute()
        && path.to_str().is_some_and(|s| !s.contains('\0'))
        && components.all(|part| match part {
            Component::RootDir => true,
            Component::Normal(name) => name.to_str().is_some_and(|s| !s.contains(':')),
            _ => false,
        })
}

/// A snapshot of the actual selected rows. Construction performs no I/O
/// and does not load Shell extensions into the application.
pub struct MenuSelection(Vec<Arc<Entry>>);

impl MenuSelection {
    pub const LIMIT: usize = 128;

    pub fn new(items: Vec<Arc<Entry>>) -> Result<Self, &'static str> {
        let first = items.first().ok_or("没有可用的选中项")?;
        if items.len() == 1 {
            return Ok(Self(items));
        }
        if items.len() > Self::LIMIT {
            return Err("最多支持 128 项");
        }
        let parent = first.path.parent().ok_or("无法确定所在目录")?;
        let mut unique = HashSet::new();
        for item in &items {
            if item.id.as_ref().is_none_or(String::is_empty) {
                return Err("部分文件身份未知，请刷新");
            }
            let path = &item.path;
            if !filesystem_path(path)
                || path.file_name().and_then(|n| n.to_str()) != Some(item.name.as_str())
            {
                return Err("选区包含无效路径");
            }
            if path.parent() != Some(parent) {
                return Err("请选择同一目录中的项目");
            }
            if !unique.insert(path) {
                return Err("选区包含重复路径");
            }
        }
        Ok(Self(items))
    }

    pub fn count(&self) -> usize {
        self.0.len()
    }

    /// Run on a Shell worker. A fallback receives exactly the same snapshot.
    pub fn show(&self, x: i32, y: i32) -> io::Result<()> {
        if self.count() == 1 {
            return context_menu(&self.0[0], x, y);
        }
        let message = self.encode()?;
        with_fallback(|basic| {
            let mut command = helper()?;
            command
                .arg(if basic {
                    "--basic-batch"
                } else {
                    "--menu-batch"
                })
                .arg(self.count().to_string())
                .arg(x.to_string())
                .arg(y.to_string())
                .stdin(send(message.clone())?);
            supervise(command, START_MS, true)
        })
    }

    pub(super) fn verify(&self) -> io::Result<()> {
        verify_selection(&self.0).map(drop)
    }

    fn encode(&self) -> io::Result<Arc<[u8]>> {
        let entries = self.0.iter().map(Arc::as_ref).collect::<Vec<_>>();
        let bytes = serde_json::to_vec(&entries)?;
        if bytes.len() > MAX_PAYLOAD {
            return Err(io::Error::other(sirius_i18n::t(
                "选区路径数据超过 1 MiB，请减少选中项。",
            )));
        }
        Ok(bytes.into())
    }

    fn decode(input: impl Read, count: usize) -> WinResult<Self> {
        if !(2..=Self::LIMIT).contains(&count) {
            return Err(E_INVALIDARG.into());
        }
        let mut bytes = Vec::new();
        input
            .take(MAX_PAYLOAD as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| E_INVALIDARG)?;
        if bytes.len() > MAX_PAYLOAD {
            return Err(E_INVALIDARG.into());
        }
        let entries: Vec<Entry> = serde_json::from_slice(&bytes).map_err(|_| E_INVALIDARG)?;
        // Only accept our own exact wire format. Reject extra fields or
        // trailing bytes as well as mismatched counts and partial lists.
        if entries.len() != count
            || serde_json::to_vec(&entries).map_err(|_| E_INVALIDARG)? != bytes
        {
            return Err(E_INVALIDARG.into());
        }
        Self::new(entries.into_iter().map(Arc::new).collect()).map_err(|_| E_INVALIDARG.into())
    }

    pub(super) fn receive(count: usize) -> WinResult<Self> {
        let input = io::stdin();
        let handle = HANDLE(input.as_raw_handle());
        // Only this helper needs the private pipe. A verb can itself launch
        // children; it must not hand them the selection input handle.
        unsafe {
            if GetFileType(handle) != FILE_TYPE_PIPE {
                return Err(E_INVALIDARG.into());
            }
            SetHandleInformation(handle, HANDLE_FLAG_INHERIT.0, HANDLE_FLAGS(0))?;
        }
        Self::decode(input.lock(), count)
    }
}

fn send(bytes: Arc<[u8]>) -> io::Result<io::PipeReader> {
    let (reader, mut writer) = io::pipe()?;
    // A payload may exceed the pipe buffer. Do not block startup supervision
    // waiting for a stalled helper to read. EOF is part of the protocol.
    thread::Builder::new()
        .name("menu-selection".into())
        .spawn(move || {
            let _ = writer.write_all(&bytes);
        })?;
    Ok(reader)
}

pub(super) struct Children {
    parent: Pidl,
    items: Vec<Pidl>,
}
impl Children {
    pub(super) fn bind(batch: &MenuSelection) -> WinResult<Self> {
        let parent = Pidl::parse(batch.0[0].path.parent().ok_or(E_INVALIDARG)?)?;
        let mut items = Vec::with_capacity(batch.count());
        let mut buffer = vec![0u16; 32_768];
        for entry in &batch.0 {
            let item = Pidl::parse(&entry.path)?;
            // Require the Shell's resolved spelling to denote this exact
            // child. In particular, never let an alias turn into a sibling.
            unsafe {
                if !ILIsParent(parent.0, item.0, true).as_bool()
                    || ILFindLastID(item.0).is_null()
                    || !SHGetPathFromIDListEx(item.0, &mut buffer, GPFIDL_DEFAULT).as_bool()
                {
                    return Err(E_INVALIDARG.into());
                }
            }
            let n = buffer
                .iter()
                .position(|&unit| unit == 0)
                .ok_or(E_INVALIDARG)?;
            if Path::new(&OsString::from_wide(&buffer[..n])) != entry.path {
                return Err(E_INVALIDARG.into());
            }
            items.push(item);
        }
        Ok(Self { parent, items })
    }

    // The final ID in each absolute PIDL is borrowed, not separately freed.
    fn relative(&self) -> Vec<*const Common::ITEMIDLIST> {
        self.items
            .iter()
            .map(|item| unsafe { ILFindLastID(item.0).cast_const() })
            .collect()
    }

    pub(super) fn object<T: Interface>(&self, owner: HWND) -> WinResult<T> {
        unsafe {
            let folder: IShellFolder = SHBindToParent(self.items[0].0, None)?;
            folder.GetUIObjectOf(owner, &self.relative(), None)
        }
    }

    pub(super) fn reveal(&self) -> WinResult<()> {
        unsafe { SHOpenFolderAndSelectItems(self.parent.0, Some(&self.relative()), 0) }
    }
}
