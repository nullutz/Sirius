//! Per-user DPAPI protection for local data, with all Windows prompts disabled.
use std::{io, ptr};
use windows_sys::Win32::{Foundation::LocalFree, Security::Cryptography::*};

// Part of the access preferences format. Keep this distinct from move receipts.
const ACCESS_V2: &[u8] = b"SiriusWorkspace local access v2";

/// Protect the local access preferences for the current Windows user.
pub fn protect_local_preferences(bytes: Vec<u8>) -> io::Result<Vec<u8>> {
    seal(bytes, true, Some(ACCESS_V2))
}

/// Recover preferences saved by [`protect_local_preferences`].
pub fn unprotect_local_preferences(bytes: Vec<u8>) -> io::Result<Vec<u8>> {
    seal(bytes, false, Some(ACCESS_V2))
}

fn blob(bytes: &[u8]) -> io::Result<CRYPT_INTEGER_BLOB> {
    Ok(CRYPT_INTEGER_BLOB {
        cbData: u32::try_from(bytes.len()).map_err(|_| io::ErrorKind::InvalidInput)?,
        // Both DPAPI calls treat the data and entropy blobs as read-only inputs.
        pbData: bytes.as_ptr().cast_mut(),
    })
}

pub(super) fn seal(bytes: Vec<u8>, encrypt: bool, entropy: Option<&[u8]>) -> io::Result<Vec<u8>> {
    let input = blob(&bytes)?;
    let entropy = entropy.map(blob).transpose()?;
    let extra = entropy.as_ref().map_or(ptr::null(), ptr::from_ref);
    let mut out = CRYPT_INTEGER_BLOB::default();
    unsafe {
        let ok = if encrypt {
            CryptProtectData(
                &input,
                ptr::null(),
                extra,
                ptr::null(),
                ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        } else {
            CryptUnprotectData(
                &input,
                ptr::null_mut(),
                extra,
                ptr::null(),
                ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        let result = if out.cbData == 0 {
            Vec::new()
        } else {
            std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec()
        };
        LocalFree(out.pbData.cast());
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_preferences_round_trip_separately_from_journal_records() {
        let bytes = b"local access settings".to_vec();
        let protected = protect_local_preferences(bytes.clone()).unwrap();
        let journal = seal(bytes.clone(), true, None).unwrap();
        assert!(seal(protected.clone(), false, None).is_err());
        assert!(unprotect_local_preferences(journal.clone()).is_err());
        assert_eq!(unprotect_local_preferences(protected).unwrap(), bytes);
        assert_eq!(seal(journal, false, None).unwrap(), bytes);
    }

    #[test]
    fn local_preferences_reject_tampering() {
        let mut protected = protect_local_preferences(b"settings".to_vec()).unwrap();
        *protected.last_mut().unwrap() ^= 1;
        assert!(unprotect_local_preferences(protected).is_err());
    }
}
