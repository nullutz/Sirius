//! RC installers recorded a boolean for their sparse package. Ask the OS for
//! its actual external location before changing a registration or removing it.
use sirius_i18n::{t, tf};
use std::{ffi::OsString, os::windows::ffi::OsStringExt, path::PathBuf, ptr::null_mut};
use windows_sys::Win32::{Foundation::*, Storage::Packaging::Appx::*};

pub(super) struct Package {
    pub full_name: OsString,
    pub exe: PathBuf,
}

fn check(code: WIN32_ERROR) -> Result<(), String> {
    if code == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(tf!("无法核实菜单身份包的归属（{code}）"))
    }
}

fn family() -> Result<Vec<u16>, String> {
    let mut name = "SiriusWorkspace.Desktop\0"
        .encode_utf16()
        .collect::<Vec<_>>();
    let mut publisher = "CN=Sirius Workspace\0".encode_utf16().collect::<Vec<_>>();
    let id = PACKAGE_ID {
        name: name.as_mut_ptr(),
        publisher: publisher.as_mut_ptr(),
        processorArchitecture: 9, // AMD64, as in AppxManifest.xml
        ..Default::default()
    };
    let mut family = vec![0u16; 256];
    let mut len = family.len() as u32;
    check(unsafe { PackageFamilyNameFromId(&id, &mut len, family.as_mut_ptr()) })?;
    family.truncate(len as usize);
    Ok(family)
}

pub(super) fn registered() -> Result<Option<Package>, String> {
    let family = family()?;
    let mut count = 1;
    let mut name = null_mut();
    let mut buffer = [0u16; 512];
    let mut len = buffer.len() as u32;
    // A family with multiple registrations is ambiguous. The API returns
    // ERROR_INSUFFICIENT_BUFFER for more than one and we leave all untouched.
    check(unsafe {
        GetPackagesByPackageFamily(
            family.as_ptr(),
            &mut count,
            &mut name,
            &mut len,
            buffer.as_mut_ptr(),
        )
    })?;
    if count == 0 {
        return Ok(None);
    }
    if count != 1 || name.is_null() || name != buffer.as_mut_ptr() {
        return Err(t("无法唯一确定菜单身份包").into());
    }
    let n = buffer
        .iter()
        .position(|&c| c == 0)
        .ok_or(t("菜单包名无效"))?;
    let full_name = OsString::from_wide(&buffer[..n]);
    let mut path = vec![0u16; 32768];
    let mut len = path.len() as u32;
    check(unsafe {
        GetPackagePathByFullName2(
            name,
            PackagePathType_EffectiveExternal,
            &mut len,
            path.as_mut_ptr(),
        )
    })?;
    let n = path.iter().position(|&c| c == 0).ok_or(t("菜单路径无效"))?;
    let location = PathBuf::from(OsString::from_wide(&path[..n]));
    if !location.is_absolute() {
        return Err(t("无法定位菜单的外部安装目录").into());
    }
    Ok(Some(Package {
        full_name,
        exe: location.join("sirius-app.exe"),
    }))
}

#[test]
fn family_uses_the_expected_name_and_publisher() {
    // Pure ID construction. This does not look up installed apps.
    let id = family().unwrap();
    let name = String::from_utf16(&id[..id.len() - 1]).unwrap();
    assert!(name.starts_with("SiriusWorkspace.Desktop_"));
    assert_eq!(name.split_once('_').unwrap().1.len(), 13);
}
