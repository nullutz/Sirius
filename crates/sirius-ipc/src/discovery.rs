//! Opt-in rendezvous for sibling CLI and stdio binaries. The only publisher
//! handle belongs to the pipe worker. Readers never retain it between calls.
use crate::{hex, local, valid};
use sha2::{Digest, Sha256};
use std::{
    io,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    path::Path,
    sync::atomic::{AtomicU8, Ordering},
};
use windows_sys::Win32::{
    Foundation::{ERROR_ALREADY_EXISTS, GetLastError, INVALID_HANDLE_VALUE},
    System::Memory::{
        CreateFileMappingW, FILE_MAP_READ, FILE_MAP_WRITE, MapViewOfFile, OpenFileMappingW,
        PAGE_READWRITE, UnmapViewOfFile,
    },
};

const LEN: usize = 64;

fn name(directory: &Path, sid: &str) -> io::Result<Vec<u16>> {
    // Use the executable directory, independent of the harness's cwd and env.
    let folder = directory.canonicalize()?;
    let id = Sha256::digest(folder.as_os_str().as_encoded_bytes());
    Ok(
        format!("Local\\SiriusWorkspace-stdio-v1-{sid}-{}\0", hex(&id[..16]))
            .encode_utf16()
            .collect(),
    )
}

pub(super) fn publish(directory: &Path, token: &str) -> io::Result<OwnedHandle> {
    let sid = local::logon_sid()?;
    let name = name(directory, &sid)?;
    let security = local::Security::new(&sid, &format!("{FILE_MAP_READ:#x}"))?;
    // SAFETY: the name and descriptor outlive creation. The new section is
    // pagefile-backed and zeroed. Never write to a pre-existing object.
    unsafe {
        let raw = CreateFileMappingW(
            INVALID_HANDLE_VALUE,
            &security.attributes(),
            PAGE_READWRITE,
            0,
            LEN as u32,
            name.as_ptr(),
        );
        if raw.is_null() {
            return Err(io::Error::last_os_error());
        }
        let exists = GetLastError() == ERROR_ALREADY_EXISTS;
        let handle = OwnedHandle::from_raw_handle(raw);
        if exists {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                sirius_i18n::t("本机接入已被占用"),
            ));
        }
        let view = MapViewOfFile(raw, FILE_MAP_WRITE, 0, 0, LEN);
        if view.Value.is_null() {
            return Err(io::Error::last_os_error());
        }
        // A racing reader rejects any not-yet-written NUL. Auth::from has
        // already checked that the key is exactly LEN hex characters.
        for (i, byte) in token.bytes().take(LEN).enumerate() {
            (*view.Value.cast::<AtomicU8>().add(i)).store(byte, Ordering::Relaxed);
        }
        UnmapViewOfFile(view);
        Ok(handle)
    }
}

pub(super) fn read(directory: &Path) -> io::Result<String> {
    let name = name(directory, &local::logon_sid()?)?;
    // SAFETY: require the full fixed size, copy only bytes from a read-only
    // view, then unmap before closing the non-inheritable handle.
    let bytes: [u8; LEN] = unsafe {
        let raw = OpenFileMappingW(FILE_MAP_READ, 0, name.as_ptr());
        if raw.is_null() {
            return Err(io::Error::last_os_error());
        }
        let handle = OwnedHandle::from_raw_handle(raw);
        let view = MapViewOfFile(handle.as_raw_handle(), FILE_MAP_READ, 0, 0, LEN);
        if view.Value.is_null() {
            return Err(io::Error::last_os_error());
        }
        let bytes = std::array::from_fn(|i| {
            (*view.Value.cast::<AtomicU8>().add(i)).load(Ordering::Relaxed)
        });
        UnmapViewOfFile(view);
        bytes
    };
    std::str::from_utf8(&bytes)
        .ok()
        .filter(|s| valid(s))
        .map(str::to_owned)
        .ok_or_else(|| io::Error::other(sirius_i18n::t("本机接入尚未就绪")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{generate_token, request, serve, serve_local};
    use serde_json::json;

    #[test]
    fn publication_is_scoped_read_only_and_bound_to_the_server() {
        let first = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        let dir = first.path();
        let token = generate_token().unwrap();
        let private = serve(&token, |v| v).unwrap();
        assert!(read(dir).is_err());
        drop(private);
        let server = serve_local(&token, dir, |v| v).unwrap();
        assert!(read(other.path()).is_err());
        let next = generate_token().unwrap();
        assert!(serve_local(&next, dir, |v| v).is_err());
        let name = name(dir, &local::logon_sid().unwrap()).unwrap();
        // SAFETY: the mapping name is NUL-terminated and lives across the call.
        let writable = unsafe { OpenFileMappingW(FILE_MAP_WRITE, 0, name.as_ptr()) };
        assert!(writable.is_null());
        assert_eq!(request(&read(dir).unwrap(), &json!(42)).unwrap(), 42);
        drop(server);
        assert!(read(dir).is_err());
        let _new = serve_local(&next, dir, |v| v).unwrap();
        assert!(request(&token, &json!(0)).is_err());
        assert_eq!(request(&read(dir).unwrap(), &json!(7)).unwrap(), 7);
    }
}
