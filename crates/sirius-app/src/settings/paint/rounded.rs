//! Small opaque controls. Paint edges at pixel centres and transfer the
//! completed image once, including the background outside rounded corners.
use super::*;

pub(super) fn blend(base: u32, paint: u32, coverage: f32) -> u32 {
    if coverage <= 0.0 {
        return base;
    }
    if coverage >= 1.0 {
        return paint;
    }
    let weight = (coverage * 256.0).round() as u32;
    let pair = |mask: u32| {
        (((base & mask) * (256 - weight) + (paint & mask) * weight + ((mask & 0x010101) << 7)) >> 8)
            & mask
    };
    pair(0xff00ff) | pair(0xff00)
}

pub(super) fn raster(dc: HDC, r: RECT, pixel: impl Fn(i32, i32) -> u32) -> bool {
    let width = r.right.saturating_sub(r.left);
    let height = r.bottom.saturating_sub(r.top);
    if dc.is_null() || width <= 0 || height <= 0 || width.saturating_mul(height) > 1_048_576 {
        return false;
    }
    let mut pixels = Vec::new();
    if pixels.try_reserve_exact((width * height) as usize).is_err() {
        return false;
    }
    for y in r.top..r.bottom {
        for x in r.left..r.right {
            pixels.push(pixel(x, y));
        }
    }
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            biHeight: -height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..Default::default()
        },
        ..Default::default()
    };
    // SAFETY: a top-down 32-bit DIB consumes exactly width × height u32s.
    unsafe {
        SetDIBitsToDevice(
            dc,
            r.left,
            r.top,
            width as u32,
            height as u32,
            0,
            0,
            0,
            height as u32,
            pixels.as_ptr().cast(),
            &info,
            DIB_RGB_COLORS,
        ) != 0
    }
}

pub(super) fn rounded(dc: HDC, r: RECT, radius: i32, fill: u32, edge: u32, background: u32) {
    if dc.is_null() || r.right <= r.left || r.bottom <= r.top {
        return;
    }
    let short = r
        .right
        .saturating_sub(r.left)
        .min(r.bottom.saturating_sub(r.top));
    let radius = radius.clamp(0, short / 2);
    if raster(dc, r, |x, y| {
        let dx = (x - r.left).min(r.right - 1 - x);
        let dy = (y - r.top).min(r.bottom - 1 - y);
        if dx >= radius || dy >= radius {
            return if dx.min(dy) == 0 { edge } else { fill };
        }
        let a = (radius - dx) as f32 - 0.5;
        let b = (radius - dy) as f32 - 0.5;
        let coverage = radius as f32 + 0.5 - (a * a + b * b).sqrt();
        let outer = blend(background, edge, coverage);
        blend(outer, fill, coverage - 1.0)
    }) {
        return;
    }
    // A printer DC or a failed allocation can still use regular GDI.
    unsafe {
        let saved = SaveDC(dc);
        if saved != 0 {
            let brush = GetStockObject(DC_BRUSH);
            SelectObject(dc, brush);
            SelectObject(dc, GetStockObject(DC_PEN));
            SetDCBrushColor(dc, color(background));
            FillRect(dc, &r, brush);
            SetDCBrushColor(dc, color(fill));
            SetDCPenColor(dc, color(edge));
            RoundRect(dc, r.left, r.top, r.right, r.bottom, radius * 2, radius * 2);
            RestoreDC(dc, saved);
        }
    }
}
