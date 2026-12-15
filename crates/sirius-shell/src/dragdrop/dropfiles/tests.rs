use super::*;
use std::{ffi::OsString, os::windows::ffi::OsStringExt, time::Instant};
use windows::Win32::{
    Foundation::GlobalFree,
    System::Memory::{GMEM_MOVEABLE, GlobalAlloc},
    UI::Shell::{DragQueryFileW, HDROP},
};

fn batch(wide: bool, list: &str) -> Vec<u8> {
    let mut bytes = vec![0u8; size_of::<DROPFILES>()];
    bytes[..4].copy_from_slice(&(size_of::<DROPFILES>() as u32).to_le_bytes());
    bytes[16] = u8::from(wide);
    if wide {
        bytes.extend(list.encode_utf16().flat_map(u16::to_le_bytes));
    } else {
        bytes.extend(list.as_bytes());
    }
    bytes
}

#[test]
fn both_encodings_and_padding() {
    let ansi = batch(false, "C:\\first.txt\0D:\\second.txt\0\0");
    let padded = [&ansi[..], &[0x3f; 12]].concat();
    let files = parse(&padded).unwrap();
    assert_eq!(
        files,
        [
            PathBuf::from(r"C:\first.txt"),
            PathBuf::from(r"D:\second.txt")
        ]
    );
    let mut wide = batch(true, "C:\\路径 😀.txt\0\\\\server\\share\\文件\0\0");
    wide.splice(20..20, [0u8; 12]);
    wide[..4].copy_from_slice(&32u32.to_le_bytes());
    assert_eq!(
        parse(&wide).unwrap(),
        [
            PathBuf::from(r"C:\路径 😀.txt"),
            PathBuf::from(r"\\server\share\文件")
        ]
    );
}

#[test]
fn malformed_tail_and_excessive_batches_are_atomic_errors() {
    let bytes = batch(true, "C:\\first.txt\0D:\\second.txt\0\0");
    for i in 0..bytes.len() {
        assert!(parse(&bytes[..i]).is_err());
    }
    for offset in [0u32, 1, 18, u32::MAX] {
        let mut malformed = bytes.clone();
        malformed[..4].copy_from_slice(&offset.to_le_bytes());
        assert!(parse(&malformed).is_err());
    }
    for wide in [true, false] {
        assert!(parse(&batch(wide, "\0\0")).is_err());
        assert!(parse(&batch(wide, "C:\\ok\0relative\0\0")).is_err());
        assert!(parse(&batch(wide, "C:\\ok\0\\\\.\\pipe\\test\0\0")).is_err());
        let long = format!("C:\\{}\0\0", "x".repeat(MAX_PATH_UNITS));
        assert!(parse(&batch(wide, &long)).is_err());
    }
    let mut invalid = batch(true, "C:\\x\0\0");
    invalid[26..28].copy_from_slice(&0xd800u16.to_le_bytes());
    assert!(parse(&invalid).is_err());
    let many = "C:\\ok\0".repeat(MAX_ITEMS + 1) + "\0";
    assert!(parse(&batch(true, &many)).is_err());
    assert!(parse(&vec![0; MAX_BYTES + 1]).is_err());
}

struct Buffer(HGLOBAL);
impl Buffer {
    fn make(count: usize) -> Self {
        let mut names = String::new();
        for i in 0..count {
            names.push_str(&format!("C:\\Sirius synthetic\\Sample {i:06}.txt\0"));
        }
        names.push('\0');
        let bytes = batch(true, &names);
        unsafe {
            let h = GlobalAlloc(GMEM_MOVEABLE, bytes.len()).unwrap();
            let ptr = GlobalLock(h);
            assert!(!ptr.is_null());
            let lock = Locked(h);
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr.cast::<u8>(), bytes.len());
            drop(lock);
            Self(h)
        }
    }
}
impl Drop for Buffer {
    fn drop(&mut self) {
        unsafe {
            let _ = GlobalFree(Some(self.0));
        }
    }
}

#[test]
#[ignore = "Compare a real HGLOBAL and Win32 DragQueryFileW in release mode. No filesystem access."]
fn bounded_list_latency() {
    for count in [1_000, 4_000, MAX_ITEMS] {
        let buffer = Buffer::make(count);
        let start = Instant::now();
        let items = unsafe { read(buffer.0) }.unwrap();
        let elapsed = start.elapsed();
        assert_eq!(items.len(), count);
        assert!(
            items
                .last()
                .unwrap()
                .ends_with(format!("Sample {:06}.txt", count - 1))
        );
        eprintln!("CF_HDROP {count} files parsed in {elapsed:?}");
        if count > 4000 {
            continue;
        }
        let start = Instant::now();
        unsafe {
            let h = HDROP(buffer.0.0);
            assert_eq!(DragQueryFileW(h, u32::MAX, None) as usize, count);
            for (i, item) in items.iter().enumerate() {
                let n = DragQueryFileW(h, i as u32, None);
                let mut units = vec![0; n as usize + 1];
                assert_eq!(DragQueryFileW(h, i as u32, Some(&mut units)), n);
                assert_eq!(
                    OsString::from_wide(&units[..n as usize]).as_os_str(),
                    item.as_os_str()
                );
            }
        }
        eprintln!(
            "DragQueryFileW per index and equality check {count} files in {:?}",
            start.elapsed()
        );
    }
}
