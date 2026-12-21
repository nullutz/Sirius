//! Per-user Windows DPAPI protection for applet credentials and private sync URLs.
//! Isolated from move journals and CLI/MCP access grants by dedicated entropy.
use std::path::Path;
use windows::Win32::{
    Foundation::LocalFree,
    Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
    },
};

pub const CALENDAR_ENTROPY: &[u8] = b"SiriusWorkspace.Applet.Calendar.v1";

pub fn seal(entropy: &[u8], plain: &[u8]) -> Result<Vec<u8>, String> {
    let input = CRYPT_INTEGER_BLOB {
        cbData: u32::try_from(plain.len()).map_err(|_| "凭据数据过大".to_owned())?,
        pbData: plain.as_ptr().cast_mut(),
    };
    let mut salt = CRYPT_INTEGER_BLOB {
        cbData: entropy.len() as u32,
        pbData: entropy.as_ptr().cast_mut(),
    };
    let mut out = CRYPT_INTEGER_BLOB::default();
    unsafe {
        CryptProtectData(
            &input,
            None,
            Some(&mut salt),
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out,
        )
        .map_err(|e| e.to_string())?;
        let bytes = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        let _ = LocalFree(Some(windows::Win32::Foundation::HLOCAL(out.pbData.cast())));
        Ok(bytes)
    }
}

pub fn unseal(entropy: &[u8], cipher: &[u8]) -> Result<Vec<u8>, String> {
    let input = CRYPT_INTEGER_BLOB {
        cbData: u32::try_from(cipher.len()).map_err(|_| "密文数据过大".to_owned())?,
        pbData: cipher.as_ptr().cast_mut(),
    };
    let mut salt = CRYPT_INTEGER_BLOB {
        cbData: entropy.len() as u32,
        pbData: entropy.as_ptr().cast_mut(),
    };
    let mut out = CRYPT_INTEGER_BLOB::default();
    unsafe {
        CryptUnprotectData(
            &input,
            None,
            Some(&mut salt),
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out,
        )
        .map_err(|e| e.to_string())?;
        let bytes = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        let _ = LocalFree(Some(windows::Win32::Foundation::HLOCAL(out.pbData.cast())));
        Ok(bytes)
    }
}

pub fn write_sealed(path: &Path, entropy: &[u8], plain: &[u8]) -> Result<(), String> {
    let sealed = seal(entropy, plain)?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, &sealed).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        e.to_string()
    })
}

pub fn read_sealed(path: &Path, entropy: &[u8]) -> Result<Option<Vec<u8>>, String> {
    match std::fs::read(path) {
        Ok(bytes) => {
            if bytes.len() > 4 * 1024 * 1024 {
                return Err("加密凭据文件超过大小上限".into());
            }
            unseal(entropy, &bytes).map(Some)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dpapi_round_trip_and_domain_isolation() {
        let msg = br#"{"url":"https://example.com/secret.ics"}"#;
        let cipher = seal(CALENDAR_ENTROPY, msg).unwrap();
        assert_ne!(cipher, msg);
        assert_eq!(unseal(CALENDAR_ENTROPY, &cipher).unwrap(), msg);
        assert!(unseal(b"Other.Entropy", &cipher).is_err());

        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("creds/subs.bin");
        write_sealed(&file, CALENDAR_ENTROPY, msg).unwrap();
        assert_eq!(read_sealed(&file, CALENDAR_ENTROPY).unwrap().as_deref(), Some(msg.as_slice()));
    }
}
