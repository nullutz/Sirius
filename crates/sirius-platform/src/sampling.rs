use sirius_core::{Layouts, Monitor, Rect, Topology};
use std::collections::BTreeSet;
use windows::{
    Win32::{
        Devices::Display::*,
        Foundation::{
            ERROR_INSUFFICIENT_BUFFER, ERROR_INVALID_PARAMETER, ERROR_SUCCESS, LPARAM, RECT,
        },
        Graphics::Gdi::*,
        System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_BINARY, RegGetValueW},
        UI::{HiDpi::*, WindowsAndMessaging::*},
    },
    core::{BOOL, PCWSTR, w},
};

pub fn sample(layouts: &Layouts) -> Result<Topology, String> {
    layouts.identify(candidates()?)
}

/// Enumerate active physical targets and pair them with current GDI work areas.
/// A snapshot may race a hotplug. Any partial association invalidates the sample.
pub fn candidates() -> Result<Vec<Monitor>, String> {
    let paths = paths()?;
    let views = views()?;
    let mut monitors = Vec::new();
    let mut seen = BTreeSet::new();
    let mut targets = BTreeSet::new();
    for (path, source_bounds) in paths {
        let mut source = DISPLAYCONFIG_SOURCE_DEVICE_NAME {
            header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
                size: size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32,
                adapterId: path.sourceInfo.adapterId,
                id: path.sourceInfo.id,
            },
            ..Default::default()
        };
        let dest = path.targetInfo;
        if !targets.insert((luid(dest.adapterId), dest.id)) {
            return Err(sirius_i18n::t("同一显示输出重复出现，已暂停保存布局。").into());
        }
        let mut target = DISPLAYCONFIG_TARGET_DEVICE_NAME {
            header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                r#type: DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
                size: size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>() as u32,
                adapterId: dest.adapterId,
                id: dest.id,
            },
            ..Default::default()
        };
        // SAFETY: Each header is the first field of the corresponding repr(C) packet.
        unsafe {
            if DisplayConfigGetDeviceInfo(&raw mut source.header) != 0
                || DisplayConfigGetDeviceInfo(&raw mut target.header) != 0
            {
                return Err(sirius_i18n::t("显示路径已发生变化，正在重新检测。").into());
            }
        }
        let gdi_name = decode(&source.viewGdiDeviceName);
        let mut m = match_view(&views, &gdi_name, source_bounds)?;
        seen.insert(m.name.clone());
        m.path = decode(&target.monitorDevicePath);
        let edid = read_edid(&m.path);
        apply_identity(&mut m, &target, edid.as_ref());
        m.adapter = luid(dest.adapterId);
        m.output = dest.id;
        if dest.refreshRate.Denominator != 0 && dest.refreshRate.Numerator != 0 {
            m.hz = f64::from(dest.refreshRate.Numerator) / f64::from(dest.refreshRate.Denominator);
        }
        if m.dpi == 0 || m.hz <= 1.0 {
            return Err(sirius_i18n::t("显示器缩放或刷新率不可用，已暂停保存布局。").into());
        }
        monitors.push(m);
    }
    if seen.len() != views.len() {
        return Err(sirius_i18n::t("检测到显示路径变化，已暂停保存布局。").into());
    }
    Ok(monitors)
}

fn apply_identity(
    m: &mut Monitor,
    target: &DISPLAYCONFIG_TARGET_DEVICE_NAME,
    edid: Option<&[u8; 128]>,
) {
    m.name = decode(&target.monitorFriendlyDeviceName);
    m.serial.clear();
    m.size_cm = (0, 0);
    m.identity_conflict = false;
    m.legacy_placeholder = None;
    // DISPLAYCONFIG_TARGET_DEVICE_NAME_FLAGS.edidIdsValid is bit 2.
    let edid_valid = unsafe { target.flags.Anonymous.value } & 4 != 0;
    let mut model = (edid_valid && target.edidManufactureId != 0)
        .then_some((target.edidManufactureId, target.edidProductCodeId));
    if let Some(block) = edid
        && let Some((serial, size_cm, legacy)) = parse_edid(block)
    {
        // QDC exposes the two EDID words in Windows byte order. During a
        // reconnect the device instance can already have changed while the
        // registry still holds the previous monitor's valid base block.
        let vendor = u16::from_le_bytes([block[8], block[9]]);
        let product = u16::from_le_bytes([block[10], block[11]]);
        // When the driver omits edidIdsValid, require the instance model
        // to corroborate the EDID before using its manufacturer/product.
        model = model.or_else(|| device_model(&m.path));
        if let Some(live) = model {
            if live != (vendor, product) {
                // Keep the physical path available in the binding picker.
                m.identity_conflict = true;
            } else {
                m.serial = serial;
                m.size_cm = size_cm;
                m.legacy_placeholder = legacy;
            }
        }
    }
    m.model = model.map_or_else(
        || m.name.clone(),
        |(vendor, product)| format!("{vendor:04X}-{product:04X}"),
    );
    if m.name.is_empty() {
        // A synthetic display label must not take the place of a hardware
        // model. An unnamed path can still be manually bound by the user.
        m.name.clone_from(&m.model);
    }
}

fn device_model(path: &str) -> Option<(u16, u16)> {
    // EDID stores the three PnP manufacturer letters as big-endian 5-bit
    // fields. Use the instance model as corroboration, never as a serial.
    let name = path.split('#').nth(1)?;
    if name.len() != 7 || !name.is_ascii() {
        return None;
    }
    let (letters, code) = name.split_at(3);
    if !letters.bytes().all(|c| c.is_ascii_alphabetic())
        || !code.bytes().all(|c| c.is_ascii_hexdigit())
    {
        return None;
    }
    let vendor = letters.bytes().fold(0u16, |packed, c| {
        (packed << 5) | u16::from(c.to_ascii_uppercase() - b'A' + 1)
    });
    Some((vendor.swap_bytes(), u16::from_str_radix(code, 16).ok()?))
}

fn match_view(views: &[Monitor], name: &str, bounds: Rect) -> Result<Monitor, String> {
    let mut matches = views.iter().filter(|m| m.name.eq_ignore_ascii_case(name));
    match (matches.next(), matches.next()) {
        (Some(view), None)
            if !name.is_empty()
                && view.bounds == bounds
                && view.primary == (bounds.x == 0 && bounds.y == 0)
                && views.iter().all(|m| {
                    m.name.eq_ignore_ascii_case(name)
                        || m.bounds.right() <= bounds.x
                        || m.bounds.x >= bounds.right()
                        || m.bounds.bottom() <= bounds.y
                        || m.bounds.y >= bounds.bottom()
                }) =>
        {
            Ok(view.clone())
        }
        _ => Err(sirius_i18n::t("显示路径与桌面区域不一致，已暂停保存布局。").into()),
    }
}

pub(crate) fn luid(id: windows::Win32::Foundation::LUID) -> i64 {
    ((id.HighPart as i64) << 32) | i64::from(id.LowPart)
}

/// Protected presentation, for example during RDP or a display driver reset.
/// Callers must keep writes frozen and retry sample() before committing positions.
pub fn fallback() -> Topology {
    let mut monitors = views().unwrap_or_default();
    monitors.retain(|m| m.bounds.valid() && m.work.valid());
    if !monitors.iter().any(|m| m.primary) {
        let work = unsafe {
            Rect {
                x: 0,
                y: 0,
                w: GetSystemMetrics(SM_CXSCREEN).max(1),
                h: GetSystemMetrics(SM_CYSCREEN).max(1),
            }
        };
        monitors = vec![Monitor {
            bounds: work,
            work,
            dpi: unsafe { GetDpiForSystem() },
            primary: true,
            ..Default::default()
        }];
    }
    for (n, m) in monitors.iter_mut().enumerate() {
        m.id = format!("protected-{n}");
        if m.dpi == 0 {
            m.dpi = 96;
        }
        if m.hz <= 1.0 {
            m.hz = 60.0;
        }
    }
    Topology { monitors }
}

/// A removed output may still be present in QDC_ONLY_ACTIVE_PATHS. Check
/// availability, and pair the source mode by adapter and source ID before
/// trusting a GDI device name that Windows can reuse during a mode change.
fn source_rect(path: &DISPLAYCONFIG_PATH_INFO, modes: &[DISPLAYCONFIG_MODE_INFO]) -> Option<Rect> {
    let source = path.sourceInfo;
    if path.flags & DISPLAYCONFIG_PATH_ACTIVE == 0
        || source.statusFlags & DISPLAYCONFIG_SOURCE_IN_USE == 0
        || path.targetInfo.statusFlags & DISPLAYCONFIG_TARGET_IN_USE == 0
        || !path.targetInfo.targetAvailable.as_bool()
    {
        return None;
    }
    // The virtual-mode union splits the DWORD into a low cloneGroupId and a
    // high sourceModeInfoIdx. Only the latter addresses the mode table.
    let packed = unsafe { source.Anonymous.modeInfoIdx };
    let index = if path.flags & DISPLAYCONFIG_PATH_SUPPORT_VIRTUAL_MODE != 0 {
        packed >> 16
    } else {
        packed
    };
    let mode = modes.get(index as usize)?;
    if mode.infoType != DISPLAYCONFIG_MODE_INFO_TYPE_SOURCE
        || mode.id != source.id
        || luid(mode.adapterId) != luid(source.adapterId)
    {
        return None;
    }
    // SAFETY: infoType selects the sourceMode member of the returned union.
    let source_mode = unsafe { mode.Anonymous.sourceMode };
    let rect = Rect {
        x: source_mode.position.x,
        y: source_mode.position.y,
        w: source_mode.width.try_into().ok()?,
        h: source_mode.height.try_into().ok()?,
    };
    rect.valid().then_some(rect)
}

fn paths() -> Result<Vec<(DISPLAYCONFIG_PATH_INFO, Rect)>, String> {
    let base_flags = QDC_ONLY_ACTIVE_PATHS | QDC_VIRTUAL_MODE_AWARE;
    let mut flags = base_flags | QDC_VIRTUAL_REFRESH_RATE_AWARE;
    for _ in 0..5 {
        let (mut count, mut n) = (0, 0);
        let result = unsafe { GetDisplayConfigBufferSizes(flags, &mut count, &mut n) };
        if result == ERROR_INVALID_PARAMETER && flags != base_flags {
            flags = base_flags;
            continue;
        }
        if result == ERROR_INSUFFICIENT_BUFFER {
            continue;
        }
        if result != ERROR_SUCCESS || !(1..=512).contains(&count) || !(1..=4096).contains(&n) {
            return Err(sirius_i18n::tf!("无法读取显示配置大小（{}）。", result.0));
        }
        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); count as usize];
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); n as usize];
        // SAFETY: QueryDisplayConfig accepts capacities in elements. On a concurrent
        // configuration change, discard both buffers and query their sizes again.
        let result = unsafe {
            QueryDisplayConfig(
                flags,
                &mut count,
                paths.as_mut_ptr(),
                &mut n,
                modes.as_mut_ptr(),
                None,
            )
        };
        if result == ERROR_INSUFFICIENT_BUFFER {
            continue;
        }
        if result == ERROR_INVALID_PARAMETER && flags != base_flags {
            flags = base_flags;
            continue;
        }
        if result != ERROR_SUCCESS
            || count == 0
            || n == 0
            || count as usize > paths.len()
            || n as usize > modes.len()
        {
            return Err(sirius_i18n::tf!("无法读取活动显示路径（{}）。", result.0));
        }
        paths.truncate(count as usize);
        modes.truncate(n as usize);
        return paths
            .into_iter()
            .map(|path| {
                let bounds = source_rect(&path, &modes).ok_or(sirius_i18n::t(
                    "活动显示路径暂不可用或模式不匹配，已暂停保存布局。",
                ))?;
                Ok((path, bounds))
            })
            .collect();
    }
    Err(sirius_i18n::t("显示配置仍在变化，将自动重试。").into())
}

fn views() -> Result<Vec<Monitor>, String> {
    let mut result: Vec<Monitor> = Vec::new();
    // SAFETY: the callback is synchronous. The vector lives until enumeration returns.
    unsafe { EnumDisplayMonitors(None, None, Some(visit), LPARAM((&raw mut result) as isize)) }
        .ok()
        .map_err(|_| sirius_i18n::t("无法枚举显示器工作区。"))?;
    Ok(result)
}

unsafe extern "system" fn visit(handle: HMONITOR, _: HDC, _: *mut RECT, param: LPARAM) -> BOOL {
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    if !unsafe { GetMonitorInfoW(handle, &raw mut info.monitorInfo) }.as_bool() {
        return BOOL(0);
    }
    let mut mode = DEVMODEW {
        dmSize: size_of::<DEVMODEW>() as u16,
        ..Default::default()
    };
    let mut dpi = 0;
    let mut y = 0;
    unsafe {
        let _ = GetDpiForMonitor(handle, MDT_EFFECTIVE_DPI, &mut dpi, &mut y);
        let _ = EnumDisplaySettingsW(
            PCWSTR(info.szDevice.as_ptr()),
            ENUM_CURRENT_SETTINGS,
            &mut mode,
        );
    }
    let rect = |r: RECT| Rect {
        x: r.left,
        y: r.top,
        w: r.right.saturating_sub(r.left),
        h: r.bottom.saturating_sub(r.top),
    };
    let views = unsafe { &mut *(param.0 as *mut Vec<Monitor>) };
    views.push(Monitor {
        name: decode(&info.szDevice),
        work: rect(info.monitorInfo.rcWork),
        bounds: rect(info.monitorInfo.rcMonitor),
        primary: info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0,
        hz: f64::from(mode.dmDisplayFrequency),
        dpi,
        ..Default::default()
    });
    BOOL(1)
}

fn decode(text: &[u16]) -> String {
    String::from_utf16_lossy(&text[..text.iter().position(|&u| u == 0).unwrap_or(text.len())])
}

fn read_edid(device: &str) -> Option<[u8; 128]> {
    let mut parts = device.split('#');
    if !parts.next()?.eq_ignore_ascii_case(r"\\?\DISPLAY") {
        return None;
    }
    let (model, instance) = (parts.next()?, parts.next()?);
    if [model, instance]
        .iter()
        .any(|s| s.is_empty() || s.contains('\\'))
    {
        return None;
    }
    let key = format!(
        "SYSTEM\\CurrentControlSet\\Enum\\DISPLAY\\{model}\\{instance}\\Device Parameters\0"
    );
    let key = key.encode_utf16().collect::<Vec<_>>();
    let mut data = [0u8; 4096];
    let mut len = data.len() as u32;
    let result = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            PCWSTR(key.as_ptr()),
            w!("EDID"),
            RRF_RT_REG_BINARY,
            None,
            Some(data.as_mut_ptr().cast()),
            Some(&mut len),
        )
    };
    if result != ERROR_SUCCESS {
        return None;
    }
    data.get(..len as usize)?.get(..128)?.try_into().ok()
}

type EdidInfo = (String, (u8, u8), Option<&'static str>);

fn parse_edid(data: &[u8]) -> Option<EdidInfo> {
    let block = data.get(..128)?;
    if block[..8] != [0, 255, 255, 255, 255, 255, 255, 0]
        || block.iter().fold(0u8, |sum, b| sum.wrapping_add(*b)) != 0
    {
        return None;
    }
    let size = (block[21], block[22]);
    let mut legacy = None;
    for d in block[54..126].as_chunks::<18>().0 {
        if d[..5] == [0, 0, 0, 0xff, 0] {
            let text = String::from_utf8_lossy(&d[5..]);
            let text = text
                .trim_matches(|c: char| c == '\0' || c.is_whitespace())
                .to_ascii_uppercase();
            if let Some(token) = [
                "SERIAL NUMBER",
                "SERIALNUMBER",
                "0X00000000",
                "0123456789",
                "0123456789012",
                "1234567890123",
            ]
            .into_iter()
            .find(|value| *value == text)
            {
                legacy.get_or_insert(token);
                continue;
            }
            if text.bytes().all(|b| b.is_ascii_graphic() || b == b' ')
                && text.bytes().any(|b| b.is_ascii_alphanumeric() && b != b'0')
                && !matches!(
                    text.as_str(),
                    "UNKNOWN"
                        | "DEFAULT"
                        | "NONE"
                        | "N/A"
                        | "NOT SPECIFIED"
                        | "FFFFFFFF"
                        | "123456"
                        | "1234567"
                        | "12345678"
                        | "123456789"
                        | "1234567890"
                )
            {
                return Some((text, size, legacy));
            }
        }
    }
    let n = u32::from_le_bytes(block[12..16].try_into().ok()?);
    Some((
        match n {
            0 | 1 | u32::MAX | 0x01010101 | 0x12345678 => String::new(),
            _ => format!("{n:08X}"),
        },
        size,
        legacy,
    ))
}

#[cfg(test)]
mod reconnect;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn active_path_requires_live_target_and_the_right_adapter_source_mode() {
        let mut path = DISPLAYCONFIG_PATH_INFO {
            flags: DISPLAYCONFIG_PATH_ACTIVE,
            ..Default::default()
        };
        path.sourceInfo.statusFlags = DISPLAYCONFIG_SOURCE_IN_USE;
        path.sourceInfo.id = 3;
        path.sourceInfo.adapterId.HighPart = -2;
        path.sourceInfo.adapterId.LowPart = 9;
        path.sourceInfo.Anonymous.modeInfoIdx = 1;
        path.targetInfo.statusFlags = DISPLAYCONFIG_TARGET_IN_USE;
        path.targetInfo.targetAvailable = BOOL(1);
        let mut source = DISPLAYCONFIG_SOURCE_MODE {
            width: 1920,
            height: 1080,
            ..Default::default()
        };
        source.position.x = -1920;
        let mut modes = [
            DISPLAYCONFIG_MODE_INFO::default(),
            DISPLAYCONFIG_MODE_INFO {
                infoType: DISPLAYCONFIG_MODE_INFO_TYPE_SOURCE,
                id: path.sourceInfo.id,
                adapterId: path.sourceInfo.adapterId,
                Anonymous: DISPLAYCONFIG_MODE_INFO_0 { sourceMode: source },
            },
        ];
        let expected = Rect {
            x: -1920,
            y: 0,
            w: 1920,
            h: 1080,
        };
        assert_eq!(source_rect(&path, &modes), Some(expected));
        path.flags |= DISPLAYCONFIG_PATH_SUPPORT_VIRTUAL_MODE;
        path.sourceInfo.Anonymous.modeInfoIdx = (1 << 16) | DISPLAYCONFIG_PATH_CLONE_GROUP_INVALID;
        assert_eq!(source_rect(&path, &modes), Some(expected));
        let active = path;
        for variant in 0..5 {
            let mut p = active;
            match variant {
                0 => p.targetInfo.targetAvailable = BOOL(0),
                1 => p.flags &= !DISPLAYCONFIG_PATH_ACTIVE,
                2 => p.sourceInfo.Anonymous.modeInfoIdx = u32::MAX,
                3 => p.sourceInfo.adapterId.LowPart += 1,
                _ => p.sourceInfo.id += 1,
            }
            assert!(source_rect(&p, &modes).is_none());
        }
        modes[1].infoType = DISPLAYCONFIG_MODE_INFO_TYPE_TARGET;
        assert!(source_rect(&active, &modes).is_none());
    }

    #[test]
    fn logical_view_can_be_cloned_but_not_reused_for_different_geometry() {
        let bounds = Rect {
            x: 0,
            y: 0,
            w: 1920,
            h: 1080,
        };
        let main = Monitor {
            name: "DISPLAY1".into(),
            bounds,
            primary: true,
            ..Default::default()
        };
        let peer = Monitor {
            name: "DISPLAY2".into(),
            bounds: Rect { x: -1920, ..bounds },
            ..Default::default()
        };
        let views = [main.clone(), peer.clone()];
        assert_eq!(match_view(&views, "display1", bounds).unwrap(), main);
        assert_eq!(match_view(&views, "DISPLAY1", bounds).unwrap(), main);
        assert!(match_view(&views, "DISPLAY1", peer.bounds).is_err());
        assert!(match_view(&views, "DISPLAY3", peer.bounds).is_err());
        let mut stale = views;
        stale[1].bounds.x = -1900;
        assert!(match_view(&stale, "DISPLAY1", bounds).is_err());
    }

    #[test]
    fn accepts_only_valid_edid_and_avoids_placeholder_serial() {
        let mut edid = [0u8; 128];
        edid[..8].copy_from_slice(&[0, 255, 255, 255, 255, 255, 255, 0]);
        edid[21..23].copy_from_slice(&[59, 34]);
        edid[57] = 0xff;
        edid[59..64].copy_from_slice(b"00000");
        let checksum = |block: &mut [u8; 128]| {
            block[127] = block[..127].iter().fold(0u8, |sum, b| sum.wrapping_sub(*b))
        };
        checksum(&mut edid);
        assert_eq!(parse_edid(&edid), Some((String::new(), (59, 34), None)));
        edid[59..64].copy_from_slice(b"AB912");
        assert!(parse_edid(&edid).is_none());
        checksum(&mut edid);
        assert_eq!(parse_edid(&edid), Some(("AB912".into(), (59, 34), None)));
        assert!(parse_edid(&edid[..126]).is_none());
    }

    #[test]
    fn placeholder_edid_values_cannot_become_strong_identity() {
        let mut edid = [0u8; 128];
        edid[..8].copy_from_slice(&[0, 255, 255, 255, 255, 255, 255, 0]);
        edid[57] = 0xff;
        for (text, number) in [
            ("N/A", 0u32),
            ("FFFFFFFF", 1),
            ("123456", 0x12345678),
            ("NOT SPECIFIED", 0),
        ] {
            edid[59..72].fill(0);
            edid[59..59 + text.len()].copy_from_slice(text.as_bytes());
            edid[12..16].copy_from_slice(&number.to_le_bytes());
            edid[127] = edid[..127].iter().fold(0u8, |sum, b| sum.wrapping_sub(*b));
            assert!(parse_edid(&edid).unwrap().0.is_empty(), "{text}");
        }
    }
}
