//! Enumerate names, sizes, attributes and 128-bit file IDs together. On
//! supported volumes this avoids opening every item, including cloud files.
use super::*;
#[cfg(test)]
mod tests;
use std::mem::offset_of;
use windows::Win32::Foundation::ERROR_NO_MORE_FILES;

const NAME: usize = offset_of!(FILE_ID_EXTD_DIR_INFO, FileName);
const PAGE_BYTES: usize = 64 * 1024;

/// Keep enumeration independent of the outstanding overlapped notification.
pub(super) fn open(root: &Path) -> io::Result<File> {
    File::options()
        .access_mode(FILE_LIST_DIRECTORY.0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0 | FILE_FLAG_OPEN_NO_RECALL.0)
        .open(root)
}

pub(super) fn visit(
    root: &Path,
    dir: &File,
    volume: u64,
    mut emit: impl FnMut(OsString, Entry) -> bool,
) -> io::Result<()> {
    let mut page = vec![0u64; PAGE_BYTES / size_of::<u64>()];
    let mut class = FileIdExtdDirectoryRestartInfo;
    loop {
        // The API returns no byte count. Clear the buffer to avoid accepting
        // the previous batch's tail if a provider sends a short record.
        page.fill(0);
        // SAFETY: synchronous request into a writable, 8-byte aligned buffer.
        let result = unsafe {
            GetFileInformationByHandleEx(
                handle(dir),
                class,
                page.as_mut_ptr().cast(),
                PAGE_BYTES as u32,
            )
        };
        if let Err(e) = result {
            if e.code() == windows::core::HRESULT::from_components(1, 7, ERROR_NO_MORE_FILES.0) {
                return Ok(());
            }
            return Err(io::Error::other(e));
        }
        class = FileIdExtdDirectoryInfo;
        // SAFETY: the entire allocation is initialized and the read has completed.
        let bytes = unsafe { std::slice::from_raw_parts(page.as_ptr().cast(), PAGE_BYTES) };
        if !decode(bytes, root, volume, &mut emit)? {
            return Ok(());
        }
    }
}

fn decode(
    mut bytes: &[u8],
    root: &Path,
    volume: u64,
    emit: &mut impl FnMut(OsString, Entry) -> bool,
) -> io::Result<bool> {
    let invalid = io::ErrorKind::InvalidData;
    loop {
        if bytes.len() < size_of::<FILE_ID_EXTD_DIR_INFO>() {
            return Err(invalid.into());
        }
        // SAFETY: this header has only integer fields and is in bounds.
        let row = unsafe {
            bytes
                .as_ptr()
                .cast::<FILE_ID_EXTD_DIR_INFO>()
                .read_unaligned()
        };
        let next = row.NextEntryOffset as usize;
        let len = row.FileNameLength as usize;
        if len == 0
            || !len.is_multiple_of(2)
            || len > bytes.len() - NAME
            || (next != 0 && (!next.is_multiple_of(8) || next < NAME + len || next >= bytes.len()))
        {
            return Err(invalid.into());
        }
        let units: Vec<_> = bytes[NAME..NAME + len]
            .as_chunks::<2>()
            .0
            .iter()
            .copied()
            .map(u16::from_le_bytes)
            .collect();
        if units.contains(&0) {
            return Err(invalid.into());
        }
        let name = OsString::from_wide(&units);
        let metadata_file = row.FileAttributes & FILE_ATTRIBUTE_DIRECTORY.0 == 0
            && name.eq_ignore_ascii_case("desktop.ini");
        if name != "." && name != ".." && !metadata_file {
            if Path::new(&name).file_name() != Some(name.as_os_str()) {
                return Err(invalid.into());
            }
            let id = u128::from_le_bytes(row.FileId.Identifier);
            if id == 0 || row.EndOfFile < 0 {
                return Err(invalid.into());
            }
            let entry = Entry::from_attributes(
                root.join(&name),
                row.FileAttributes,
                row.EndOfFile as u64,
                row.LastWriteTime as u64,
                Some((volume, id)),
            );
            if !emit(name, entry) {
                return Ok(false);
            }
        }
        if next == 0 {
            return Ok(true);
        }
        bytes = &bytes[next..];
    }
}
