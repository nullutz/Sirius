//! Leave tracking, keyboard navigation and accessibility to the trackbar.
use super::*;
use rounded::{blend, raster};

pub(in crate::settings) fn draw(item: &NMCUSTOMDRAW) -> LRESULT {
    match item.dwDrawStage {
        CDDS_PREPAINT => return CDRF_NOTIFYPOSTPAINT as _,
        CDDS_POSTPAINT => {}
        _ => return CDRF_DODEFAULT as _,
    }
    // Use the actual thumb position during a drag. The preview snapshot can
    // still describe the previous position until WM_HSCROLL is dispatched.
    let Some(dpi) = CURRENT.with_borrow(|s| s.as_ref().map(|scene| scene.f.dpi)) else {
        return CDRF_DODEFAULT as _;
    };
    let h = item.hdr.hwndFrom;
    let mut client = RECT::default();
    let mut thumb = RECT::default();
    let mut channel = RECT::default();
    let mut cursor = POINT::default();
    let (enabled, pressed, focused, hot) = unsafe {
        if GetClientRect(h, &mut client) == 0 {
            return CDRF_DODEFAULT as _;
        }
        SendMessageW(h, TBM_GETTHUMBRECT, 0, (&raw mut thumb) as _);
        SendMessageW(h, TBM_GETCHANNELRECT, 0, (&raw mut channel) as _);
        (
            IsWindowEnabled(h) != 0,
            GetCapture() == h,
            GetFocus() == h,
            GetCursorPos(&mut cursor) != 0
                && ScreenToClient(h, &mut cursor) != 0
                && PtInRect(&thumb, cursor) != 0,
        )
    };
    if thumb.right <= thumb.left || thumb.bottom <= thumb.top || channel.right <= channel.left {
        return CDRF_DODEFAULT as _;
    }
    let scale = dpi as f32 / 96.0;
    let radius = 9.0 * scale;
    let left = (channel.left as f32).max(radius);
    let right = (channel.right as f32).min(client.right as f32 - radius);
    if left >= right || client.bottom as f32 <= 2.0 * radius {
        return CDRF_DODEFAULT as _;
    }
    let cx = ((thumb.left + thumb.right) as f32 * 0.5).clamp(left, right);
    let cy = ((thumb.top + thumb.bottom) as f32 * 0.5).clamp(radius, client.bottom as f32 - radius);
    let accent = if enabled { BLUE } else { 0xb0bfd1 };
    let track = if enabled { LINE } else { 0xeaf0f6 };
    let edge = if enabled && (focused || hot || pressed) {
        BLUE
    } else {
        0xc3d0e0
    };
    let dot = scale
        * if !enabled || pressed {
            4.0
        } else if hot {
            6.0
        } else {
            5.0
        };
    // Paint over the native frame only once it is complete. On a missing
    // geometry snapshot or failed blit, the original control stays usable.
    raster(item.hdc, client, |x, y| {
        let x = x as f32 + 0.5;
        let dy = y as f32 + 0.5 - cy;
        let dx = x - x.clamp(left, right);
        let rail = 2.5 * scale + 0.5 - (dx * dx + dy * dy).sqrt();
        let base = blend(WHITE, if x < cx { accent } else { track }, rail);
        if (x - cx).abs() > radius + 0.5 {
            return base;
        }
        let distance = ((x - cx).powi(2) + dy * dy).sqrt();
        let outer = blend(base, edge, radius + 0.5 - distance);
        let rim = blend(outer, WHITE, radius + 0.5 - scale.max(1.0) - distance);
        blend(rim, accent, dot + 0.5 - distance)
    });
    CDRF_DODEFAULT as _
}
