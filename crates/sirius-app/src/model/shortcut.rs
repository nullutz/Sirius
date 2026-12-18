//! Read-only shortcut target inspection for cross-desktop deduplication.
//! Never resolves links, touches network targets, or recalls cloud files.
use sirius_index::Entry;
use std::{
    fs::File,
    io::Read,
    os::windows::fs::OpenOptionsExt,
    path::Path,
};
use windows::Win32::UI::Shell::{Common::ITEMIDLIST, GPFIDL_DEFAULT, SHGetPathFromIDListEx};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_FLAG_OPEN_NO_RECALL, FILE_FLAG_OPEN_REPARSE_POINT,
};

const MAX_SHORTCUT_BYTES: usize = 64 * 1024;
const LNK_MAGIC: [u8; 20] = [
    0x4C, 0x00, 0x00, 0x00, 0x01, 0x14, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0xC0, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x46,
];

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum TargetKey {
    Path { target: String, args: String },
    IdList { bytes: Vec<u8>, args: String },
    Url(String),
}

pub(crate) fn is_shortcut(entry: &Entry) -> bool {
    !entry.is_dir && shortcut_ext(&entry.path).is_some()
}

pub(crate) fn shortcut_name_key(entry: &Entry) -> Option<String> {
    is_shortcut(entry).then(|| entry.name.to_lowercase())
}

fn shortcut_ext(path: &Path) -> Option<bool> {
    let ext = path.extension()?.to_str()?;
    if ext.eq_ignore_ascii_case("lnk") {
        Some(true)
    } else if ext.eq_ignore_ascii_case("url") {
        Some(false)
    } else {
        None
    }
}

/// Extract a canonical target key from a local `.lnk` or `.url` file without
/// triggering cloud recall or Shell link resolution.
pub(crate) fn target_key(entry: &Entry) -> Option<TargetKey> {
    if entry.is_dir || entry.type_icon_only {
        return None;
    }
    let is_lnk = shortcut_ext(&entry.path)?;
    let bytes = read_local(&entry.path)?;
    if is_lnk {
        parse_lnk(&bytes)
    } else {
        parse_url(&bytes)
    }
}

fn read_local(path: &Path) -> Option<Vec<u8>> {
    let file = File::options()
        .read(true)
        .custom_flags(FILE_FLAG_OPEN_NO_RECALL | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .ok()?;
    let mut buf = Vec::new();
    file.take(MAX_SHORTCUT_BYTES as u64 + 1)
        .read_to_end(&mut buf)
        .ok()?;
    (buf.len() <= MAX_SHORTCUT_BYTES).then_some(buf)
}

fn parse_url(bytes: &[u8]) -> Option<TargetKey> {
    let text = String::from_utf8_lossy(bytes);
    for line in text.lines() {
        let trimmed = line.trim();
        if let Some((k, v)) = trimmed.split_once('=')
            && k.trim().eq_ignore_ascii_case("URL")
        {
            let value = v.trim();
            if !value.is_empty() {
                return Some(TargetKey::Url(value.to_lowercase()));
            }
        }
    }
    None
}

fn u16_le(bytes: &[u8], off: usize) -> Option<u16> {
    let slice = bytes.get(off..off + 2)?;
    Some(u16::from_le_bytes([slice[0], slice[1]]))
}

fn u32_le(bytes: &[u8], off: usize) -> Option<u32> {
    let slice = bytes.get(off..off + 4)?;
    Some(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn read_cstr_ansi(bytes: &[u8], off: usize) -> Option<String> {
    let tail = bytes.get(off..)?;
    let end = tail.iter().position(|&b| b == 0)?;
    Some(String::from_utf8_lossy(&tail[..end]).into_owned())
}

fn read_cstr_utf16(bytes: &[u8], off: usize) -> Option<String> {
    let tail = bytes.get(off..)?;
    let mut units = Vec::new();
    for chunk in tail.chunks_exact(2) {
        let u = u16::from_le_bytes([chunk[0], chunk[1]]);
        if u == 0 {
            return Some(String::from_utf16_lossy(&units));
        }
        units.push(u);
    }
    None
}

fn read_string_data(bytes: &[u8], off: &mut usize, unicode: bool) -> Option<String> {
    let count = usize::from(u16_le(bytes, *off)?);
    *off += 2;
    if unicode {
        let byte_len = count.checked_mul(2)?;
        let slice = bytes.get(*off..*off + byte_len)?;
        *off += byte_len;
        let units: Vec<u16> = slice
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        Some(String::from_utf16_lossy(&units))
    } else {
        let slice = bytes.get(*off..*off + count)?;
        *off += count;
        Some(String::from_utf8_lossy(slice).into_owned())
    }
}

fn parse_link_info(info: &[u8]) -> Option<String> {
    let header_size = u32_le(info, 4)? as usize;
    let flags = u32_le(info, 8)?;
    if flags & 0x01 == 0 {
        return None;
    }
    let (base, suffix) = if header_size >= 0x24 {
        let base_off = u32_le(info, 28)? as usize;
        let suffix_off = u32_le(info, 32)? as usize;
        (
            read_cstr_utf16(info, base_off).unwrap_or_default(),
            read_cstr_utf16(info, suffix_off).unwrap_or_default(),
        )
    } else {
        let base_off = u32_le(info, 16)? as usize;
        let suffix_off = u32_le(info, 24)? as usize;
        (
            read_cstr_ansi(info, base_off).unwrap_or_default(),
            read_cstr_ansi(info, suffix_off).unwrap_or_default(),
        )
    };
    let combined = format!("{base}{suffix}");
    let trimmed = combined.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_lowercase())
}

fn valid_id_list(bytes: &[u8]) -> bool {
    let mut off = 0;
    loop {
        let Some(size) = u16_le(bytes, off).map(usize::from) else {
            return false;
        };
        if size == 0 {
            return off + 2 <= bytes.len();
        }
        if size < 2 || off + size > bytes.len() {
            return false;
        }
        off += size;
    }
}

fn path_from_id_list(bytes: &[u8]) -> Option<String> {
    if !valid_id_list(bytes) {
        return None;
    }
    let mut buf = [0u16; 4096];
    let ok = unsafe {
        SHGetPathFromIDListEx(
            bytes.as_ptr().cast::<ITEMIDLIST>(),
            &mut buf,
            GPFIDL_DEFAULT,
        )
    };
    if !ok.as_bool() {
        return None;
    }
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    let path = String::from_utf16_lossy(&buf[..len]);
    let trimmed = path.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_lowercase())
}

fn parse_lnk(bytes: &[u8]) -> Option<TargetKey> {
    if bytes.len() < 76 || bytes[..20] != LNK_MAGIC {
        return None;
    }
    let flags = u32_le(bytes, 20)?;
    let unicode = flags & 0x80 != 0;
    let mut off = 76usize;

    let id_list = if flags & 0x01 != 0 {
        let size = usize::from(u16_le(bytes, off)?);
        off += 2;
        let slice = bytes.get(off..off + size)?;
        off += size;
        Some(slice)
    } else {
        None
    };

    let mut target = if flags & 0x02 != 0 {
        let size = u32_le(bytes, off)? as usize;
        if size < 4 {
            return None;
        }
        let info = bytes.get(off..off + size)?;
        off += size;
        parse_link_info(info)
    } else {
        None
    };

    if flags & 0x04 != 0 {
        let _ = read_string_data(bytes, &mut off, unicode)?;
    }
    if flags & 0x08 != 0 {
        let _ = read_string_data(bytes, &mut off, unicode)?;
    }
    if flags & 0x10 != 0 {
        let _ = read_string_data(bytes, &mut off, unicode)?;
    }
    let args = if flags & 0x20 != 0 {
        read_string_data(bytes, &mut off, unicode)?
            .trim()
            .to_lowercase()
    } else {
        String::new()
    };
    if flags & 0x40 != 0 {
        let _ = read_string_data(bytes, &mut off, unicode)?;
    }

    // ExtraData blocks: inspect EnvironmentVariableDataBlock (0xA0000001).
    while let Some(block_size) = u32_le(bytes, off).map(|v| v as usize) {
        if block_size < 4 {
            break;
        }
        let Some(block) = bytes.get(off..off + block_size) else {
            break;
        };
        off += block_size;
        if target.is_none()
            && block_size >= 788
            && u32_le(block, 4) == Some(0xA000_0001)
            && let Some(env_target) = read_cstr_utf16(block, 268)
            && !env_target.trim().is_empty()
        {
            target = Some(env_target.trim().to_lowercase());
        }
    }

    if target.is_none()
        && let Some(list) = id_list
    {
        target = path_from_id_list(list);
    }

    if let Some(target) = target {
        Some(TargetKey::Path { target, args })
    } else if let Some(list) = id_list
        && valid_id_list(list)
    {
        Some(TargetKey::IdList {
            bytes: list.to_vec(),
            args,
        })
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn synthetic_lnk(env_target: &str, args: &str) -> Vec<u8> {
        let mut buf = vec![0u8; 76];
        buf[..20].copy_from_slice(&LNK_MAGIC);
        let flags: u32 = 0x80 | if args.is_empty() { 0 } else { 0x20 };
        buf[20..24].copy_from_slice(&flags.to_le_bytes());
        if !args.is_empty() {
            let units: Vec<u16> = args.encode_utf16().collect();
            buf.extend_from_slice(&(units.len() as u16).to_le_bytes());
            for u in units {
                buf.extend_from_slice(&u.to_le_bytes());
            }
        }
        let mut block = vec![0u8; 788];
        block[0..4].copy_from_slice(&(788u32).to_le_bytes());
        block[4..8].copy_from_slice(&(0xA000_0001u32).to_le_bytes());
        for (i, u) in env_target.encode_utf16().enumerate() {
            let at = 268 + i * 2;
            block[at..at + 2].copy_from_slice(&u.to_le_bytes());
        }
        buf.extend_from_slice(&block);
        buf.extend_from_slice(&0u32.to_le_bytes());
        buf
    }

    #[test]
    fn parses_lnk_and_url_targets_and_rejects_dummy_files() {
        assert_eq!(parse_lnk(b"not a real lnk"), None);
        let a = synthetic_lnk(r"C:\Program Files\App\App.exe", "--profile=1");
        let b = synthetic_lnk(r"c:\program files\app\app.exe", "--PROFILE=1");
        let c = synthetic_lnk(r"C:\Program Files\App\App.exe", "--profile=2");
        assert_eq!(parse_lnk(&a), parse_lnk(&b));
        assert_ne!(parse_lnk(&a), parse_lnk(&c));
        assert_eq!(
            parse_url(b"[InternetShortcut]\r\nURL=https://Example.COM/app\r\n"),
            parse_url(b"[InternetShortcut]\nurl=https://example.com/app\n")
        );
        assert_eq!(parse_url(b"not a url file"), None);
    }
}
