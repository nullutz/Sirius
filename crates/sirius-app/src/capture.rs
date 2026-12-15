//! Offscreen settings preview for tests. Never copies pixels from the desktop.
pub use crate::isolated::IsolatedDesktop;
use crate::win::*;
use std::{path::Path, ptr::null_mut};

pub fn save(h: HWND, path: &Path) -> Result<(), String> {
    let mut area = RECT::default();
    if unsafe { GetClientRect(h, &mut area) } == 0 {
        return Err("无法读取设置窗口客户区".into());
    }
    let (w, height) = (area.right, area.bottom);
    if !(1..=8192).contains(&w) || !(1..=8192).contains(&height) {
        return Err("预览尺寸无效".into());
    }
    let size = ((w * 3 + 3) & !3) * height;
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: 40,
            biWidth: w,
            biHeight: height,
            biPlanes: 1,
            biBitCount: 24,
            biCompression: BI_RGB,
            biSizeImage: size as u32,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut data = Vec::with_capacity((size + 54) as usize);
    data.extend(b"BM");
    data.extend((size + 54).to_le_bytes());
    data.extend([0; 4]);
    data.extend(54u32.to_le_bytes());
    // SAFETY: The 40-byte DIB header contains no padding. All rendering targets a
    // private memory DC. Copy its bottom-up, DWORD-aligned rows before releasing it.
    unsafe {
        data.extend_from_slice(std::slice::from_raw_parts(
            (&raw const info.bmiHeader).cast(),
            40,
        ));
        let dc = CreateCompatibleDC(NONE);
        if dc.is_null() {
            return Err("无法创建预览 DC".into());
        }
        let mut bits = null_mut();
        let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, NONE, 0);
        if !bitmap.is_null() && !bits.is_null() && !SelectObject(dc, bitmap).is_null() {
            bits.cast::<u8>().write_bytes(0, size as usize);
            let flags = PRF_CLIENT | PRF_ERASEBKGND;
            let state = SaveDC(dc);
            SendMessageW(h, WM_PRINTCLIENT, dc as usize, flags as isize);
            RestoreDC(dc, state);

            // Walk from back to front. IsWindowVisible would skip all children of
            // a hidden form. Exclude popups and clip drop-list extents at the client.
            let mut child = GetWindow(h, GW_CHILD);
            if !child.is_null() {
                child = GetWindow(child, GW_HWNDLAST);
            }
            while !child.is_null() {
                let mut r = RECT::default();
                if GetWindowLongW(child, GWL_STYLE) as u32 & WS_VISIBLE != 0
                    && GetWindowRect(child, &mut r) != 0
                {
                    let mut p = POINT {
                        x: r.left,
                        y: r.top,
                    };
                    ScreenToClient(h, &mut p);
                    let right = (p.x + r.right - r.left).min(w);
                    let bottom = (p.y + r.bottom - r.top).min(height);
                    if p.x.max(0) < right && p.y.max(0) < bottom {
                        let state = SaveDC(dc);
                        IntersectClipRect(dc, p.x.max(0), p.y.max(0), right, bottom);
                        SetViewportOrgEx(dc, p.x, p.y, null_mut());
                        SendMessageW(
                            child,
                            WM_PRINT,
                            dc as usize,
                            (flags | PRF_NONCLIENT) as isize,
                        );
                        RestoreDC(dc, state);
                    }
                }
                child = GetWindow(child, GW_HWNDPREV);
            }
            GdiFlush();
            data.extend_from_slice(std::slice::from_raw_parts(bits.cast(), size as usize));
        }
        DeleteDC(dc);
        if !bitmap.is_null() {
            DeleteObject(bitmap);
        }
    }
    if data.len() == 54 {
        return Err("无法生成预览位图".into());
    }
    std::fs::write(path, data).map_err(|e| e.to_string())
}
