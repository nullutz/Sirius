//! Native HSV picker. All public access is on the owning UI thread. WM_COMMAND
//! carries the control ID, notification code and child HWND. Read rgb() in the
//! parent, preview without persistence, and commit once per completed gesture.
use std::{
    cell::RefCell,
    collections::HashMap,
    ptr::{null, null_mut},
    sync::OnceLock,
};
use windows_sys::{
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM},
        Graphics::Gdi::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::{HiDpi::GetDpiForWindow, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
    core::w,
};

pub const PREVIEW: u16 = 0x701;
pub const COMMIT: u16 = 0x702;
pub const CANCEL: u16 = 0x703;
const CLASS: *const u16 = w!("SiriusWorkspace.HsvPicker.v1");

/// Coordinates and dimensions are client pixels. Recommended size 320×176 DIP.
pub(crate) fn create(
    parent: HWND,
    id: usize,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    rgb: u32,
) -> Result<HWND, String> {
    static REGISTER: OnceLock<Result<(), String>> = OnceLock::new();
    if parent.is_null() || id > u16::MAX as usize || width <= 0 || height <= 0 {
        return Err(sirius_i18n::t("色板的窗口、控件编号或尺寸无效。").into());
    }
    unsafe {
        REGISTER
            .get_or_init(|| {
                let class = WNDCLASSW {
                    style: CS_HREDRAW | CS_VREDRAW,
                    lpfnWndProc: Some(proc),
                    hInstance: GetModuleHandleW(null()),
                    hCursor: LoadCursorW(null_mut(), IDC_CROSS),
                    lpszClassName: CLASS,
                    ..Default::default()
                };
                if RegisterClassW(&class) == 0 {
                    Err(std::io::Error::last_os_error().to_string())
                } else {
                    Ok(())
                }
            })
            .clone()?;
        let h = CreateWindowExW(
            0,
            CLASS,
            crate::win::wide(sirius_i18n::t(
                "颜色 · 方向键调节饱和度和明度，翻页键调节色相",
            ))
            .as_ptr(),
            WS_CHILD | WS_TABSTOP,
            x,
            y,
            width,
            height,
            parent,
            id as _,
            GetModuleHandleW(null()),
            null(),
        );
        if h.is_null() {
            return Err(std::io::Error::last_os_error().to_string());
        }
        set_rgb(h, rgb);
        ShowWindow(h, SW_SHOWNOACTIVATE);
        Ok(h)
    }
}

pub fn rgb(h: HWND) -> u32 {
    state(h, |s| s.color.rgb()).unwrap_or_default()
}

/// Synchronize a preset or an RGB edit without sending WM_COMMAND. Ignore
/// round trips from the parent so gray/black retain the last hue and position.
pub fn set_rgb(h: HWND, rgb: u32) {
    let rgb = rgb & 0xffffff;
    if state(h, |s| {
        if s.color.rgb() == rgb {
            return false;
        }
        s.gesture = None;
        s.color = Hsv::from_rgb(rgb, s.color);
        true
    }) == Some(true)
    {
        release(h);
        invalidate(h);
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Hsv {
    h: f32,
    s: f32,
    v: f32,
}

impl Hsv {
    fn from_rgb(rgb: u32, previous: Self) -> Self {
        let [_, r, g, b] = rgb.to_be_bytes();
        let [r, g, b] = [r, g, b].map(|x| x as f32 / 255.);
        let v = r.max(g).max(b);
        let delta = v - r.min(g).min(b);
        let h = if delta == 0. {
            previous.h
        } else if v == r {
            ((g - b) / delta).rem_euclid(6.) / 6.
        } else if v == g {
            ((b - r) / delta + 2.) / 6.
        } else {
            ((r - g) / delta + 4.) / 6.
        };
        let s = if v == 0. { previous.s } else { delta / v };
        Self { h, s, v }
    }
    fn rgb(self) -> u32 {
        let hue = self.h * 6.;
        let channel = |offset: f32| {
            let k = (hue + offset) % 6.;
            (255. * self.v * (1. - self.s * k.min(4. - k).clamp(0., 1.))).round() as u8
        };
        u32::from_be_bytes([0, channel(5.), channel(3.), channel(1.)])
    }
    fn pure(self) -> u32 {
        Self {
            h: self.h,
            s: 1.,
            v: 1.,
        }
        .rgb()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Zone {
    Sv,
    Hue,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Geometry {
    width: i32,
    height: i32,
    left: i32,
    right: i32,
    top: i32,
    bottom: i32,
    hue_y: i32,
    radius: i32,
    bar: i32,
}
impl Geometry {
    fn new(width: i32, height: i32, dpi: u32) -> Option<Self> {
        if width < 16 || height < 24 || i64::from(width) * i64::from(height) > 8_388_608 {
            return None;
        }
        let dip = |v: i32| (v * dpi.clamp(72, 768) as i32 + 48) / 96;
        let radius = dip(8).min(width / 6).min(height / 8);
        let margin = radius + dip(2).min(radius / 2);
        let hue_y = height - 1 - margin;
        let bottom = hue_y - 3 * radius;
        Some(Self {
            width,
            height,
            left: margin,
            right: width - 1 - margin,
            top: margin,
            bottom,
            hue_y,
            radius,
            bar: (radius * 3 / 4).max(1),
        })
    }
    fn from_hwnd(h: HWND) -> Option<Self> {
        let mut r = RECT::default();
        unsafe {
            GetClientRect(h, &mut r);
            Self::new(r.right, r.bottom, GetDpiForWindow(h))
        }
    }
    fn zone(self, y: i32) -> Zone {
        if y >= self.hue_y - self.radius * 3 / 2 {
            Zone::Hue
        } else {
            Zone::Sv
        }
    }
    fn pick(self, current: Hsv, zone: Zone, x: i32, y: i32) -> Hsv {
        let u =
            (x.clamp(self.left, self.right) - self.left) as f32 / (self.right - self.left) as f32;
        let v =
            (self.bottom - y.clamp(self.top, self.bottom)) as f32 / (self.bottom - self.top) as f32;
        match zone {
            Zone::Sv => Hsv { s: u, v, ..current },
            Zone::Hue => Hsv { h: u, ..current },
        }
    }
    fn marker(self, color: Hsv, zone: Zone) -> (i32, i32) {
        let at = |u: f32| self.left + ((self.right - self.left) as f32 * u).round() as i32;
        match zone {
            Zone::Sv => (
                at(color.s),
                self.bottom - ((self.bottom - self.top) as f32 * color.v).round() as i32,
            ),
            Zone::Hue => (at(color.h), self.hue_y),
        }
    }
}

#[derive(Clone, Copy)]
enum Mode {
    Pointer(Zone),
    Keys(u16),
}
#[derive(Clone, Copy)]
struct Gesture {
    original: Hsv,
    mode: Mode,
}

#[derive(Default)]
struct Picker {
    color: Hsv,
    gesture: Option<Gesture>,
    keyboard_focus: bool,
    image: Image,
}

impl Picker {
    fn dragging(&self) -> bool {
        matches!(
            self.gesture,
            Some(Gesture {
                mode: Mode::Pointer(_),
                ..
            })
        )
    }
    fn update(&mut self, next: Hsv) -> bool {
        if self.color == next {
            return false;
        }
        self.color = next;
        true
    }
    fn begin(&mut self, geometry: Geometry, x: i32, y: i32) -> bool {
        let zone = geometry.zone(y);
        self.keyboard_focus = false;
        self.gesture = Some(Gesture {
            original: self.color,
            mode: Mode::Pointer(zone),
        });
        self.update(geometry.pick(self.color, zone, x, y))
    }
    fn motion(&mut self, geometry: Geometry, x: i32, y: i32) -> bool {
        let Some(Gesture {
            mode: Mode::Pointer(zone),
            ..
        }) = self.gesture
        else {
            return false;
        };
        self.update(geometry.pick(self.color, zone, x, y))
    }
    fn press(&mut self, key: u16, shift: bool) -> bool {
        let Some(mask) = key_mask(key) else {
            return false;
        };
        let held = match self.gesture {
            Some(Gesture {
                mode: Mode::Pointer(_),
                ..
            }) => return false,
            Some(Gesture {
                mode: Mode::Keys(bits),
                ..
            }) => bits,
            None => 0,
        };
        let step = if shift { 10. } else { 1. };
        let mut next = self.color;
        match key {
            VK_LEFT => next.s -= step / 255.,
            VK_RIGHT => next.s += step / 255.,
            VK_UP => next.v += step / 255.,
            VK_DOWN => next.v -= step / 255.,
            VK_PRIOR => next.h = (next.h + step / 360.).rem_euclid(1.),
            VK_NEXT => next.h = (next.h - step / 360.).rem_euclid(1.),
            VK_HOME => next.s = 0.,
            VK_END => next.s = 1.,
            _ => return false,
        }
        next.s = next.s.clamp(0., 1.);
        next.v = next.v.clamp(0., 1.);
        self.keyboard_focus = true;
        self.gesture = Some(Gesture {
            original: self.gesture.map_or(self.color, |g| g.original),
            mode: Mode::Keys(held | mask),
        });
        self.update(next)
    }
    fn released_last(&mut self, key: u16) -> bool {
        let Some(mask) = key_mask(key) else {
            return false;
        };
        let Some(Gesture {
            mode: Mode::Keys(keys),
            ..
        }) = &mut self.gesture
        else {
            return false;
        };
        *keys &= !mask;
        *keys == 0
    }
    fn finish(&mut self, cancel: bool) -> Option<u16> {
        let g = self.gesture.take()?;
        if cancel {
            self.color = g.original;
            Some(CANCEL)
        } else {
            Some(COMMIT)
        }
    }
}

fn key_mask(key: u16) -> Option<u16> {
    [
        VK_LEFT, VK_RIGHT, VK_UP, VK_DOWN, VK_PRIOR, VK_NEXT, VK_HOME, VK_END,
    ]
    .iter()
    .position(|&k| k == key)
    .map(|i| 1 << i)
}

// Windows can synchronously re-enter a window procedure on capture or focus
// changes. Borrow only across pure computations; make Win32 calls afterwards.
thread_local! {static PICKERS:RefCell<HashMap<HWND,Picker>>=RefCell::new(HashMap::new());}
fn state<R>(h: HWND, f: impl FnOnce(&mut Picker) -> R) -> Option<R> {
    PICKERS.with_borrow_mut(|instances| instances.get_mut(&h).map(f))
}
fn invalidate(h: HWND) {
    unsafe {
        InvalidateRect(h, null(), 0);
    }
}
fn release(h: HWND) {
    unsafe {
        if GetCapture() == h {
            ReleaseCapture();
        }
    }
}
fn notify(h: HWND, code: u16) {
    unsafe {
        let parent = GetParent(h);
        if !parent.is_null() {
            let w = (GetDlgCtrlID(h) as usize & 0xffff) | ((code as usize) << 16);
            // The parent only queues a value event. Dispatch before the next
            // message so a pending settings refresh cannot cancel this gesture.
            SendMessageW(parent, WM_COMMAND, w, h as isize);
        }
    }
}
fn preview(h: HWND, changed: Option<bool>) {
    if changed == Some(true) {
        invalidate(h);
        notify(h, PREVIEW);
    }
}
fn finish(h: HWND, cancel: bool) {
    if let Some(Some(code)) = state(h, |s| s.finish(cancel)) {
        release(h);
        invalidate(h);
        notify(h, code);
    }
}

unsafe extern "system" fn proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let key = w as u16;
    let (x, y) = (l as i16 as i32, (l >> 16) as i16 as i32);
    let dragging = || state(h, |s| s.dragging()) == Some(true);
    let active = || state(h, |s| s.gesture.is_some()) == Some(true);
    unsafe {
        match m {
            WM_CREATE => {
                PICKERS.with_borrow_mut(|p| p.insert(h, Picker::default()));
            }
            WM_NCDESTROY => {
                PICKERS.with_borrow_mut(|p| p.remove(&h));
                return DefWindowProcW(h, m, w, l);
            }
            WM_ERASEBKGND => return 1,
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let dc = BeginPaint(h, &mut ps);
                paint(h, dc);
                EndPaint(h, &ps);
            }
            WM_PRINTCLIENT => paint(h, w as HDC),
            WM_SIZE | WM_DPICHANGED_AFTERPARENT => invalidate(h),
            WM_GETDLGCODE => {
                let wants =
                    key_mask(key).is_some() || (matches!(key, VK_ESCAPE | VK_RETURN) && active());
                return (DLGC_WANTARROWS | if wants { DLGC_WANTMESSAGE } else { 0 }) as isize;
            }
            WM_SETFOCUS => {
                state(h, |s| s.keyboard_focus = true);
                invalidate(h);
            }
            WM_KILLFOCUS => {
                finish(h, dragging());
                invalidate(h);
            }
            WM_LBUTTONDOWN => {
                let Some(g) = Geometry::from_hwnd(h) else {
                    return 0;
                };
                finish(h, false);
                SetFocus(h);
                SetCapture(h);
                if GetCapture() == h {
                    preview(h, state(h, |s| s.begin(g, x, y)));
                    invalidate(h);
                }
            }
            WM_MOUSEMOVE if dragging() => {
                if GetCapture() != h || w & 1 == 0 {
                    finish(h, true);
                } else if let Some(g) = Geometry::from_hwnd(h) {
                    preview(h, state(h, |s| s.motion(g, x, y)));
                }
            }
            WM_LBUTTONUP if dragging() => {
                if let Some(g) = Geometry::from_hwnd(h) {
                    state(h, |s| s.motion(g, x, y));
                }
                finish(h, false);
            }
            WM_CAPTURECHANGED if dragging() => finish(h, true),
            WM_CANCELMODE => finish(h, true),
            WM_ENABLE | WM_SHOWWINDOW if w == 0 => {
                finish(h, true);
                return DefWindowProcW(h, m, w, l);
            }
            WM_KEYDOWN if key == VK_ESCAPE => finish(h, true),
            WM_KEYDOWN if key == VK_RETURN => finish(h, false),
            WM_KEYDOWN if key_mask(key).is_some() => {
                let shift = GetKeyState(VK_SHIFT as i32) < 0;
                preview(h, state(h, |s| s.press(key, shift)));
                invalidate(h);
            }
            WM_KEYUP if key_mask(key).is_some() => {
                if state(h, |s| s.released_last(key)) == Some(true) {
                    finish(h, false);
                }
            }
            _ => return DefWindowProcW(h, m, w, l),
        }
    }
    0
}

// A top-down 32-bit DIB has the same byte order as a little-endian 0xRRGGBB.
// Interpolate red/blue in parallel; all weights are in the range 0..=256.
fn blend(a: u32, b: u32, weight: u32) -> u32 {
    let pair = |mask: u32| {
        (((a & mask) * (256 - weight) + (b & mask) * weight + ((mask & 0x010101) << 7)) >> 8) & mask
    };
    pair(0xff00ff) | pair(0xff00)
}
fn alpha(distance: f32) -> u32 {
    ((distance + 0.5).clamp(0., 1.) * 256.).round() as u32
}

#[derive(Default)]
struct Image {
    key: Option<(Geometry, u32)>,
    base: Vec<u32>,
    frame: Vec<u32>,
}
impl Image {
    fn render(&mut self, g: Geometry, color: Hsv, keyboard: bool) -> &[u32] {
        let hue = color.pure();
        if self.key != Some((g, hue)) {
            self.base.resize((g.width * g.height) as usize, 0xffffff);
            self.base.fill(0xffffff);
            self.gradient(g, hue);
            self.key = Some((g, hue));
        }
        self.frame.clone_from(&self.base);
        self.marker(g, g.marker(color, Zone::Sv), color.rgb(), keyboard);
        self.marker(g, g.marker(color, Zone::Hue), hue, keyboard);
        &self.frame
    }
    fn gradient(&mut self, g: Geometry, hue: u32) {
        let width = g.right - g.left;
        let height = g.bottom - g.top;
        let index = |x: i32, y: i32| (y * g.width + x) as usize;
        // Reuse the first row for value interpolation and the first hue row for
        // the remaining bar scanlines. The gradient is cached for SV changes.
        let hue_top = g.hue_y - g.bar;
        for x in g.left..=g.right {
            let u = (x - g.left) as f32 / width as f32;
            self.base[index(x, g.top)] = blend(0xffffff, hue, (u * 256.).round() as u32);
            self.base[index(x, hue_top)] = Hsv { h: u, s: 1., v: 1. }.rgb();
        }
        for y in g.top + 1..=g.bottom {
            let brightness = ((g.bottom - y) * 256 + height / 2) as u32 / height as u32;
            for x in g.left..=g.right {
                self.base[index(x, y)] = blend(0, self.base[index(x, g.top)], brightness);
            }
        }
        let bar_start = index(g.left, hue_top);
        for y in hue_top + 1..=g.hue_y + g.bar {
            self.base
                .copy_within(bar_start..bar_start + width as usize + 1, index(g.left, y));
        }
        // A subtle inner border keeps white against white legible. Compute
        // antialiasing only at the perimeter and rounded corners.
        for (top, bottom, r) in [
            (g.top, g.bottom, g.radius),
            (hue_top, g.hue_y + g.bar, g.bar),
        ] {
            for y in top..=bottom {
                let dy = (y - top).min(bottom - y);
                let edge = if dy < r { (width + 2) / 2 } else { 1 };
                for ix in 0..edge {
                    let inside = if ix < r && dy < r {
                        let d = ((r - ix).pow(2) + (r - dy).pow(2)) as f32;
                        r as f32 + 0.5 - d.sqrt()
                    } else {
                        ix.min(dy) as f32 + 0.5
                    };
                    if inside >= 1.5 {
                        continue;
                    }
                    for x in [g.left + ix, g.right - ix] {
                        let i = index(x, y);
                        let outlined = blend(self.base[i], 0x18273c, alpha(1. - inside) / 7);
                        self.base[i] = blend(0xffffff, outlined, alpha(inside));
                    }
                }
            }
        }
    }
    fn marker(&mut self, g: Geometry, (cx, cy): (i32, i32), fill: u32, keyboard: bool) {
        let r = g.radius as f32;
        let stroke = (r * 0.25).max(1.5);
        let edge = (r * 0.10).max(0.85);
        let spread = g.radius * 3 / 2 + 1;
        for y in (cy - spread).max(0)..=(cy + spread).min(g.height - 1) {
            for x in (cx - spread).max(0)..=(cx + spread).min(g.width - 1) {
                let (dx, dy) = ((x - cx) as f32, (y - cy) as f32);
                let distance = (dx * dx + dy * dy).sqrt();
                let shadow = (dx * dx + (dy - edge).powi(2)).sqrt();
                let p = &mut self.frame[(y * g.width + x) as usize];
                let weight = ((r + edge * 2. - shadow) / (2. * edge)).clamp(0., 1.);
                *p = blend(*p, 0x091b30, (weight * 64.) as u32);
                if keyboard {
                    *p = blend(*p, 0x0067c0, alpha(r + edge - distance));
                } else {
                    *p = blend(*p, 0x182536, alpha(r - distance) * 3 / 4);
                }
                *p = blend(*p, 0xffffff, alpha(r - edge - distance));
                *p = blend(
                    *p,
                    blend(fill, 0x162134, 64),
                    alpha(r - edge - stroke - distance),
                );
                *p = blend(*p, fill, alpha(r - 1.7 * edge - stroke - distance));
            }
        }
    }
}

fn dib_info(g: Geometry) -> BITMAPINFO {
    BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: g.width,
            biHeight: -g.height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..Default::default()
        },
        ..Default::default()
    }
}

fn paint(h: HWND, dc: HDC) {
    if dc.is_null() {
        return;
    }
    let Some(g) = Geometry::from_hwnd(h) else {
        return;
    };
    let Some((mut image, color, keyboard)) = state(h, |s| {
        (std::mem::take(&mut s.image), s.color, s.keyboard_focus)
    }) else {
        return;
    };
    let keyboard = keyboard && unsafe { GetFocus() } == h;
    let pixels = image.render(g, color, keyboard);
    // SAFETY: pixels contains exactly width × height contiguous 32-bit pixels.
    // The DIB and BITMAPINFO live through this synchronous blit.
    unsafe {
        SetDIBitsToDevice(
            dc,
            0,
            0,
            g.width as u32,
            g.height as u32,
            0,
            0,
            0,
            g.height as u32,
            pixels.as_ptr().cast(),
            &dib_info(g),
            DIB_RGB_COLORS,
        );
    }
    state(h, |s| s.image = image);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rgb_hsv_roundtrip_and_retained_hue() {
        for r in (0u32..=255).step_by(15) {
            for g in (0u32..=255).step_by(15) {
                for b in (0u32..=255).step_by(15) {
                    let rgb = r << 16 | g << 8 | b;
                    assert_eq!(Hsv::from_rgb(rgb, Hsv::default()).rgb(), rgb);
                }
            }
        }
        let blue = Hsv::from_rgb(0x0000ff, Hsv::default());
        let gray = Hsv::from_rgb(0x999999, blue);
        assert_eq!(gray.h, blue.h);
        let mut black = Hsv::from_rgb(0, blue);
        black.v = 1.;
        assert_eq!(black.rgb(), 0x0000ff);
    }

    #[test]
    fn drag_stays_on_selected_axis_and_esc_restores_original() {
        let g = Geometry::new(320, 176, 96).unwrap();
        let mut p = Picker {
            color: Hsv::from_rgb(0xff0000, Hsv::default()),
            ..Default::default()
        };
        assert!(p.begin(g, g.left + 20, g.hue_y));
        assert!(p.motion(g, g.right + 50, -30));
        assert_eq!(
            p.color,
            Hsv {
                h: 1.,
                s: 1.,
                v: 1.
            }
        );
        assert!(p.motion(g, g.left + 100, g.bottom));
        assert_eq!(p.finish(true), Some(CANCEL));
        assert_eq!(p.color.rgb(), 0xff0000);
        assert!(p.begin(g, g.left - 30, g.top));
        assert_eq!(p.color.rgb(), 0xffffff);
        assert!(p.motion(g, g.right, g.hue_y));
        assert_eq!(p.color.rgb(), 0);
        assert_eq!(p.finish(false), Some(COMMIT));
        assert_eq!(p.finish(true), None);
    }

    #[test]
    fn keyboard_autorepeat_is_one_gesture() {
        let mut p = Picker {
            color: Hsv::from_rgb(0xcc4400, Hsv::default()),
            ..Default::default()
        };
        for _ in 0..5 {
            assert!(p.press(VK_DOWN, false));
        }
        assert!(p.press(VK_LEFT, true));
        assert!(!p.released_last(VK_DOWN));
        assert!(p.released_last(VK_LEFT));
        assert_eq!(p.finish(true), Some(CANCEL));
        assert_eq!(p.color.rgb(), 0xcc4400);
        assert!(p.press(VK_PRIOR, true));
        assert!(p.released_last(VK_PRIOR));
        assert_eq!(p.finish(false), Some(COMMIT));
        assert_ne!(p.color.rgb(), 0xcc4400);
    }

    #[test]
    fn scaled_gradient_handles_and_cache() {
        let mut image = Image::default();
        let color = Hsv::from_rgb(0x3075ed, Hsv::default());
        for (w, h, dpi) in [
            (16, 24, 768),
            (180, 115, 96),
            (320, 176, 96),
            (480, 264, 144),
            (640, 352, 192),
        ] {
            let g = Geometry::new(w, h, dpi).unwrap();
            let (x, y) = g.marker(color, Zone::Sv);
            let frame = image.render(g, color, false);
            assert_eq!(frame.len(), (w * h) as usize);
            assert_eq!(frame[0], 0xffffff);
            if w >= 180 {
                assert_eq!(frame[(y * w + x) as usize], color.rgb());
                let (hx, hy) = g.marker(color, Zone::Hue);
                assert_eq!(frame[(hy * w + hx) as usize], color.pure());
                let center = frame[(g.hue_y * w + w / 2) as usize];
                assert!(center >> 16 < 8 && center & 255 >= 248 && (center >> 8) & 255 >= 248);
                let old_key = image.key;
                let old = image.base.clone();
                image.render(g, Hsv { s: 0.25, ..color }, true);
                assert_eq!(image.key, old_key);
                assert_eq!(old, image.base);
                image.render(g, Hsv { h: 0.1, ..color }, false);
                assert_ne!(image.key, old_key);
            }
        }
    }

    #[test]
    fn hidden_win32_control_notifies_and_paints_to_memory() {
        // No visible window, global mouse capture or real keyboard input.
        unsafe {
            let class = WNDCLASSW {
                lpfnWndProc: Some(crate::win::wnd),
                hInstance: GetModuleHandleW(null()),
                lpszClassName: w!("SiriusWorkspace.TestPickerOwner"),
                ..Default::default()
            };
            assert_ne!(RegisterClassW(&class), 0);
            let parent = CreateWindowExW(
                0,
                class.lpszClassName,
                null(),
                WS_POPUP,
                0,
                0,
                320,
                176,
                HWND_MESSAGE,
                null_mut(),
                GetModuleHandleW(null()),
                null(),
            );
            assert!(!parent.is_null());
            let h = create(parent, 73, 0, 0, 320, 176, 0x336699).unwrap();
            let next = || {
                let crate::win::Event(_, _, w, l) = std::iter::from_fn(crate::win::pop)
                    .find(|e| e.0 == parent && e.1 == WM_COMMAND)?;
                assert_eq!(l, h as isize);
                assert_eq!(w & 0xffff, 73);
                Some((w >> 16) as u16)
            };
            assert_eq!(rgb(h), 0x336699);
            assert_eq!(next(), None);
            SendMessageW(h, WM_KEYDOWN, VK_UP as usize, 0);
            assert_ne!(rgb(h), 0x336699);
            assert_eq!(next(), Some(PREVIEW));
            set_rgb(h, rgb(h));
            SendMessageW(h, WM_KEYDOWN, VK_ESCAPE as usize, 0);
            assert_eq!(rgb(h), 0x336699);
            assert_eq!(next(), Some(CANCEL));
            SendMessageW(h, WM_KEYDOWN, VK_DOWN as usize, 0);
            SendMessageW(h, WM_KEYUP, VK_DOWN as usize, 0);
            assert_eq!(next(), Some(PREVIEW));
            assert_eq!(next(), Some(COMMIT));
            set_rgb(h, 0x3075ed);
            let g = Geometry::from_hwnd(h).unwrap();
            state(h, |p| p.begin(g, g.right, g.bottom));
            SendMessageW(h, WM_CAPTURECHANGED, 0, 0);
            assert_eq!(rgb(h), 0x3075ed);
            assert_eq!(next(), Some(CANCEL));
            assert_eq!(next(), None);

            let dc = CreateCompatibleDC(null_mut());
            assert!(!dc.is_null());
            let mut bits = null_mut();
            let bitmap =
                CreateDIBSection(dc, &dib_info(g), DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            assert!(!bitmap.is_null());
            let old = SelectObject(dc, bitmap);
            SendMessageW(h, WM_PRINTCLIENT, dc as usize, 0);
            let (x, y) = g.marker(Hsv::from_rgb(0x3075ed, Hsv::default()), Zone::Sv);
            let selected = GetPixel(dc, x, y);
            SelectObject(dc, old);
            DeleteObject(bitmap);
            DeleteDC(dc);
            DestroyWindow(parent);
            assert_eq!(selected, 0xed7530); // GDI COLORREF byte order
            assert!(state(h, |_| ()).is_none());
        }
    }
}
