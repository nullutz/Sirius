//! Exercise the shipped GUI subsystem executable through its actual redirected handles.
use std::{
    io::Write,
    os::windows::ffi::OsStrExt,
    path::Path,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

fn query(data: &[u8]) -> std::process::Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_sirius-shell"))
        .arg("--icons")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(data).unwrap();
    let mut out = child.stdout.take().unwrap();
    let reader = thread::spawn(move || {
        let mut v = Vec::new();
        std::io::Read::read_to_end(&mut out, &mut v).unwrap();
        v
    });
    let until = Instant::now() + Duration::from_secs(10);
    while child.try_wait().unwrap().is_none() {
        if Instant::now() > until {
            let _ = child.kill();
            panic!("image helper timed out");
        }
        thread::sleep(Duration::from_millis(10));
    }
    let mut result = child.wait_with_output().unwrap();
    result.stdout = reader.join().unwrap();
    result
}

#[test]
fn type_only_request_works_without_a_real_input_path() {
    for (mode, name) in [(1u32, "sirius-item.png"), (2, "sirius-item")] {
        // Relative synthetic names cannot pass the real file loader. These
        // must use only the extension/folder and SHGFI_USEFILEATTRIBUTES.
        let name: Vec<u8> = name.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let mut request = (32u32 | mode << 16).to_le_bytes().to_vec();
        request.extend((name.len() as u32).to_le_bytes());
        request.extend(name);
        let output = query(&request);
        assert!(output.status.success());
        assert!(output.stdout.len() >= 12);
        let width = u32::from_le_bytes(output.stdout[..4].try_into().unwrap());
        let height = u32::from_le_bytes(output.stdout[4..8].try_into().unwrap());
        assert!((1..=192).contains(&width) && (1..=192).contains(&height));
        assert_eq!(output.stdout.len(), 8 + (width * height * 4) as usize);
        assert!(output.stdout[8..].iter().any(|v| *v != 0));
    }
    assert!(!query(&(32u32 | 3 << 16).to_le_bytes()).status.success());
}

#[test]
fn icon_helper_returns_pixels_and_rejects_oversize_messages() {
    let bad = query(&[255; 8]);
    assert!(!bad.status.success());
    let exe = Path::new(env!("CARGO_BIN_EXE_sirius-shell"));
    let name: Vec<_> = exe
        .as_os_str()
        .encode_wide()
        .flat_map(u16::to_le_bytes)
        .collect();
    let mut request = Vec::new();
    request.extend(32u32.to_le_bytes());
    request.extend((name.len() as u32).to_le_bytes());
    request.extend(name);
    let good = query(&request);
    assert!(good.status.success());
    assert!(
        good.stdout.len() >= 12,
        "{exe:?}: {} bytes",
        good.stdout.len()
    );
    let width = u32::from_le_bytes(good.stdout[..4].try_into().unwrap());
    let height = u32::from_le_bytes(good.stdout[4..8].try_into().unwrap());
    assert!((1..=32).contains(&width));
    assert!((1..=32).contains(&height));
    assert_eq!(good.stdout.len(), 8 + (width * height * 4) as usize);
    assert!(good.stdout[8..].iter().any(|v| *v != 0));
}
