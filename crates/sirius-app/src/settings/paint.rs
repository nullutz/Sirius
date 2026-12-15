//! GDI presentation layer. A single UI-thread window owns the snapshot. A
//! nested WM_DRAWITEM never borrows the application or a mutable RefCell.
use super::*;
use std::cell::RefCell;

const INK: u32 = 0x172637;
const MUTED: u32 = 0x516578;
const SURFACE: u32 = 0xf2f5f9;
const WHITE: u32 = 0xffffff;
const LINE: u32 = 0xdce4ed;
const BLUE: u32 = 0x145bd4;
const SOFT: u32 = 0xe7f0ff;
const ALERT: u32 = 0xb6442c;

pub(super) struct Fonts {
    pub dpi: i32,
    pub body: HFONT,
    heading: HFONT,
    brand: HFONT,
    note: HFONT,
    compact: HFONT,
}
impl Fonts {
    pub fn new(dpi: i32) -> Self {
        let font = |height: i32, weight: i32| unsafe {
            CreateFontW(
                -((height * dpi + 48) / 96),
                0,
                0,
                0,
                weight,
                0,
                0,
                0,
                DEFAULT_CHARSET as _,
                0,
                0,
                CLEARTYPE_QUALITY as _,
                0,
                match current() {
                    Language::ZhCn => w!("Microsoft YaHei UI"),
                    Language::ZhTw => w!("Microsoft JhengHei UI"),
                    Language::Ja => w!("Yu Gothic UI"),
                    _ => w!("Segoe UI"),
                },
            )
        };
        Self {
            dpi,
            body: font(14, 400),
            heading: font(15, 600),
            brand: font(19, 650),
            note: font(13, 400),
            compact: font(12, 400),
        }
    }
    pub fn scale(&self, v: i32) -> i32 {
        v * self.dpi / 96
    }
}
impl Drop for Fonts {
    fn drop(&mut self) {
        unsafe {
            for font in [self.body, self.heading, self.brand, self.note, self.compact] {
                DeleteObject(font);
            }
        }
    }
}
struct Snapshot {
    f: Rc<Fonts>,
    info: Info,
}
thread_local! {
    static CURRENT:RefCell<Option<Rc<Snapshot>>>=const{RefCell::new(None)};
}
pub(super) fn publish(info: &Info, f: Rc<Fonts>) {
    CURRENT.with_borrow_mut(|cur| {
        *cur = Some(Rc::new(Snapshot {
            info: info.clone(),
            f,
        }))
    });
}
pub(super) fn clear() {
    CURRENT.with_borrow_mut(|cur| *cur = None);
}
fn color(rgb: u32) -> u32 {
    (rgb & 0xff00) | ((rgb & 0xff) << 16) | ((rgb >> 16) & 255)
}
type BoxRect = [i32; 4];
struct Painter<'a> {
    dc: HDC,
    f: &'a Fonts,
}
impl Painter<'_> {
    fn rect(&self, [x, y, w, h]: BoxRect) -> RECT {
        let n = |v| self.f.scale(v);
        RECT {
            left: n(x),
            top: n(y),
            right: n(x + w),
            bottom: n(y + h),
        }
    }
    fn shape(&self, b: BoxRect, fill: u32, edge: u32, r: i32) {
        let rect = self.rect(b);
        let d = self.f.scale(r * 2);
        unsafe {
            let brush = SelectObject(self.dc, GetStockObject(DC_BRUSH));
            let pen = SelectObject(self.dc, GetStockObject(DC_PEN));
            SetDCBrushColor(self.dc, color(fill));
            SetDCPenColor(self.dc, color(edge));
            RoundRect(self.dc, rect.left, rect.top, rect.right, rect.bottom, d, d);
            SelectObject(self.dc, pen);
            SelectObject(self.dc, brush);
        }
    }
    fn text(&self, text: &str, mut bounds: RECT, font: HFONT, rgb: u32, align: u32) {
        let mut str = wide(text);
        let mut flags = DT_NOPREFIX | DT_END_ELLIPSIS | align;
        if current() == Language::Ar && !text.is_ascii() {
            flags |= DT_RTLREADING;
            if align & DT_CENTER == 0 {
                flags |= DT_RIGHT;
            }
        }
        unsafe {
            let old = SelectObject(self.dc, font);
            SetTextColor(self.dc, color(rgb));
            SetBkMode(self.dc, TRANSPARENT as _);
            // A translated label can need a second line. Measure with the
            // actual font and DPI, keeping common one-line labels centered.
            if flags & DT_WORDBREAK != 0 {
                let available = bounds.bottom - bounds.top;
                for candidate in [font, self.f.note, self.f.compact] {
                    SelectObject(self.dc, candidate);
                    let mut measured = bounds;
                    DrawTextW(
                        self.dc,
                        str.as_mut_ptr(),
                        -1,
                        &mut measured,
                        (flags & !DT_END_ELLIPSIS) | DT_CALCRECT,
                    );
                    let height = measured.bottom - measured.top;
                    if height <= available
                        && measured.right - measured.left <= bounds.right - bounds.left
                    {
                        bounds.top += (available - height) / 2;
                        break;
                    }
                }
            }
            DrawTextW(self.dc, str.as_mut_ptr(), -1, &mut bounds, flags);
            SelectObject(self.dc, old);
        }
    }
    fn line(&self, text: &str, b: BoxRect, font: HFONT, rgb: u32) {
        self.text(text, self.rect(b), font, rgb, DT_WORDBREAK);
    }
    fn note(&self, text: &str, b: BoxRect) {
        self.line(text, b, self.f.note, MUTED);
    }
    fn heading(&self, text: &str, x: i32, y: i32) {
        self.line(text, [x, y, 300, 28], self.f.heading, INK);
    }
    fn card(&self, b: BoxRect) {
        self.shape(b, WHITE, LINE, 13);
    }
    fn draw(&self, s: &Info) {
        let dc = self.dc;
        let f = self.f;
        self.shape([0, 0, WIDTH, HEIGHT], SURFACE, SURFACE, 0);
        self.shape([0, 0, WIDTH, 63], WHITE, WHITE, 0);
        self.shape([0, 62, WIDTH, 1], LINE, LINE, 0);
        unsafe {
            DrawIconEx(
                dc,
                f.scale(24),
                f.scale(15),
                icon(),
                f.scale(32),
                f.scale(32),
                0,
                NONE,
                DI_NORMAL,
            );
        }
        self.line("Sirius Workspace", [68, 10, 262, 42], f.brand, INK);
        match s.page {
            APPEARANCE => {
                self.line(t("当前面板"), [24, 80, 104, 38], f.body, INK);
                self.card([24, 134, 371, 300]);
                if s.hex_invalid {
                    self.line(t("请输入六位色值"), [44, 148, 178, 28], f.note, ALERT);
                } else {
                    self.line(t("主题色"), [44, 148, 178, 28], f.heading, INK);
                }
                if let Some(look) = s.look {
                    self.shape([227, 151, 27, 24], look.accent, LINE, 5);
                    let border = if s.hex_invalid {
                        ALERT
                    } else if s.hex_focus {
                        BLUE
                    } else {
                        0xc4d2e2
                    };
                    self.shape([264, 145, 115, 35], WHITE, border, 7);
                }
                self.card([413, 134, 379, 300]);
                let values = s.look.map_or([0; 3], Look::values);
                for (i, (title, n)) in [t("不透明度"), t("图标大小"), t("面板圆角")]
                    .into_iter()
                    .zip(values)
                    .enumerate()
                {
                    let y = 148 + i as i32 * 92;
                    self.line(title, [436, y, 132, 28], f.heading, INK);
                    let value = if i == 0 {
                        if s.power {
                            t("低功耗下固定为 100%").into()
                        } else {
                            format!("{n}%")
                        }
                    } else {
                        format!("{n} px")
                    };
                    self.text(
                        &value,
                        self.rect([572, y, 196, 28]),
                        f.heading,
                        if i == 0 && s.power { MUTED } else { BLUE },
                        DT_WORDBREAK | DT_RIGHT,
                    );
                    if i < 2 {
                        self.shape([436, y + 76, 333, 1], SURFACE, SURFACE, 0);
                    }
                }
            }
            SYSTEM => {
                self.card([24, 82, 768, 153]);
                self.line(t("渲染与性能"), [44, 94, 226, 28], f.heading, INK);
                self.text(
                    s.frosted,
                    self.rect([278, 87, 494, 42]),
                    f.note,
                    MUTED,
                    DT_RIGHT | DT_WORDBREAK,
                );
                self.text(
                    &s.backend,
                    self.rect([44, 182, 728, 44]),
                    f.note,
                    MUTED,
                    DT_WORDBREAK,
                );
                self.card([24, 251, 768, 183]);
                self.heading(t("系统集成"), 44, 264);
                self.note(&s.keys, [44, 348, 728, 26]);
                self.text(
                    s.desktop,
                    self.rect([44, 380, 590, 46]),
                    f.note,
                    MUTED,
                    DT_WORDBREAK,
                );
            }
            BACKUPS => {
                self.card([24, 82, 768, 133]);
                self.heading(t("工作区快照"), 44, 96);
                self.note(
                    t("快照包含分组、规则、布局和本地文件路径。请妥善保管。"),
                    [44, 178, 725, 28],
                );
                self.card([24, 230, 768, 204]);
                self.heading(t("显示器与分类"), 44, 244);
                self.text(
                    &s.status,
                    self.rect([44, 329, 728, 39]),
                    f.note,
                    MUTED,
                    DT_WORDBREAK,
                );
                self.text(
                    &s.screens,
                    self.rect([44, 368, 728, 54]),
                    f.note,
                    MUTED,
                    DT_WORDBREAK,
                );
            }
            _ => {}
        }
        let tip = if s.save_error {
            t("保存遇到问题，请在「布局与备份」中导出快照。").into()
        } else if s.page == APPEARANCE {
            if s.failed {
                t("面板暂时无法显示。可在「偏好与系统」中重试渲染。").into()
            } else if s.hex_focus {
                t("输入六位十六进制色值（如 #4177DD），按回车保存，按 Esc 还原。").into()
            } else if s.shown {
                t("拖动时实时预览，松开后自动保存。可直接输入六位色值。").into()
            } else {
                t("此面板当前未显示。更改会保存，在面板显示后生效。").into()
            }
        } else if s.page == SYSTEM {
            format!(
                "Sirius Workspace     {}",
                include_str!("../../../../VERSION").trim_ascii()
            )
        } else {
            t("自动整理只更新引用。原生菜单和外部拖放可更改文件。").into()
        };
        self.text(
            &tip,
            self.rect([26, 496, 764, 42]),
            f.note,
            if s.save_error { ALERT } else { MUTED },
            DT_WORDBREAK,
        );
    }
}
pub(super) fn background(h: HWND, dc: HDC) {
    let Some(scene) = CURRENT.with_borrow(Clone::clone) else {
        return;
    };
    unsafe {
        let mut clip = RECT::default();
        if GetClipBox(dc, &mut clip) == ERROR {
            GetClientRect(h, &mut clip);
        }
        buffered(dc, clip, |dc| Painter { dc, f: &scene.f }.draw(&scene.info));
    }
}
// Blit a complete control or invalidated region in one operation. No erase
// pass or visible delay between painting a background and its label.
fn buffered(dc: HDC, clip: RECT, draw: impl FnOnce(HDC)) {
    unsafe {
        let (w, h) = (clip.right - clip.left, clip.bottom - clip.top);
        if w <= 0 || h <= 0 {
            return;
        }
        let buffer = CreateCompatibleDC(dc);
        let bitmap = CreateCompatibleBitmap(dc, w, h);
        if buffer.is_null() || bitmap.is_null() {
            draw(dc);
        } else {
            let old = SelectObject(buffer, bitmap);
            SetViewportOrgEx(buffer, -clip.left, -clip.top, std::ptr::null_mut());
            draw(buffer);
            BitBlt(
                dc, clip.left, clip.top, w, h, buffer, clip.left, clip.top, SRCCOPY,
            );
            SelectObject(buffer, old);
        }
        DeleteObject(bitmap);
        DeleteDC(buffer);
    }
}
pub(super) fn option(item: &DRAWITEMSTRUCT) {
    let Some(scene) = CURRENT.with_borrow(Clone::clone) else {
        return;
    };
    if item.itemID == u32::MAX {
        return;
    }
    let id = item.itemID as usize;
    let list = item.hwndItem;
    unsafe {
        let len = SendMessageW(list, CB_GETLBTEXTLEN, id, 0);
        if !(0..=1024).contains(&len) {
            return;
        }
        let mut buf = vec![0u16; len as usize + 1];
        if SendMessageW(list, CB_GETLBTEXT, id, buf.as_mut_ptr() as _) < 0 {
            return;
        }
        let text = String::from_utf16_lossy(&buf[..len as usize]);
        let selected = item.itemState & ODS_SELECTED != 0;
        let dc = item.hDC;
        let mut r = item.rcItem;
        let bg = if selected { SOFT } else { WHITE };
        let old = SelectObject(dc, GetStockObject(DC_BRUSH));
        SetDCBrushColor(dc, color(bg));
        FillRect(dc, &r, GetStockObject(DC_BRUSH));
        SelectObject(dc, old);
        r.left += scene.f.scale(9);
        Painter { dc, f: &scene.f }.text(
            &text,
            r,
            scene.f.body,
            if selected { BLUE } else { INK },
            DT_VCENTER | DT_SINGLELINE,
        );
        if item.itemState & ODS_FOCUS != 0 && item.itemState & ODS_NOFOCUSRECT == 0 {
            let mut focus = item.rcItem;
            InflateRect(&mut focus, -2, -2);
            DrawFocusRect(dc, &focus);
        }
    }
}
pub(super) fn button(item: &DRAWITEMSTRUCT) {
    let Some(scene) = CURRENT.with_borrow(Clone::clone) else {
        return;
    };
    let id = item.CtlID as usize;
    let state = item.itemState;
    let tab = matches!(id, APPEARANCE..=BACKUPS);
    let chrome = if tab {
        WHITE
    } else if matches!(id, 6 | 26..=29 | RESET | APPLY | LOCAL_ACCESS) {
        SURFACE
    } else {
        WHITE
    };
    let mut buf = [0u16; 96];
    let len = unsafe { GetWindowTextW(item.hwndItem, buf.as_mut_ptr(), buf.len() as _) };
    let text = String::from_utf16_lossy(&buf[..len.max(0) as usize]);
    let switch = scene.info.switches.get(&id);
    let on = switch.is_some_and(|(_, on)| *on);
    let (bg, edge, ink) = if state & ODS_DISABLED != 0 {
        (SURFACE, LINE, 0x8b98a6)
    } else if id == 26 {
        let fill = if state & ODS_SELECTED != 0 {
            0x104ba8
        } else {
            BLUE
        };
        (fill, fill, WHITE)
    } else if state & ODS_SELECTED != 0 {
        (0xd2e3fa, 0xacc8f2, BLUE)
    } else if id == scene.info.page || on {
        (SOFT, SOFT, BLUE)
    } else if tab {
        (WHITE, WHITE, MUTED)
    } else {
        (WHITE, 0xd2dce8, if id == 10 { ALERT } else { INK })
    };
    let r = item.rcItem;
    buffered(item.hDC, r, |dc| {
        let p = Painter { dc, f: &scene.f };
        unsafe {
            let brush = SelectObject(dc, GetStockObject(DC_BRUSH));
            let pen = SelectObject(dc, GetStockObject(DC_PEN));
            SetDCBrushColor(dc, color(chrome));
            FillRect(dc, &r, GetStockObject(DC_BRUSH));
            SetDCBrushColor(dc, color(bg));
            SetDCPenColor(dc, color(edge));
            let d = scene.f.scale(15);
            RoundRect(dc, r.left, r.top, r.right, r.bottom, d, d);
            SelectObject(dc, brush);
            SelectObject(dc, pen);
            if let Some((title, _)) = switch {
                let mut bounds = r;
                bounds.left += scene.f.scale(7);
                bounds.right -= scene.f.scale(48);
                p.text(title, bounds, scene.f.body, ink, DT_LEFT | DT_WORDBREAK);
                let x = r.right * 96 / scene.f.dpi - 46;
                let toggle = if on && state & ODS_DISABLED == 0 {
                    BLUE
                } else {
                    0xa4b0bc
                };
                p.shape([x, 9, 36, 20], toggle, toggle, 10);
                p.shape([x + if on { 19 } else { 3 }, 12, 14, 14], WHITE, WHITE, 7);
            } else {
                p.text(
                    &text,
                    r,
                    if tab || id == 26 {
                        scene.f.heading
                    } else {
                        scene.f.body
                    },
                    ink,
                    DT_CENTER | DT_WORDBREAK,
                );
            }
            if state & ODS_FOCUS != 0 && state & ODS_NOFOCUSRECT == 0 {
                let mut focus = r;
                InflateRect(&mut focus, -4, -4);
                DrawFocusRect(dc, &focus);
            }
        }
    });
}
