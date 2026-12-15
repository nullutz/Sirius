//! GDI presentation layer. A single UI-thread window owns the snapshot. A
//! nested WM_DRAWITEM never borrows the application or a mutable RefCell.
mod rounded;
pub(super) mod slider;
use super::*;
use crate::win::WM_MOUSELEAVE;
use rounded::rounded;
use std::cell::RefCell;

const INK: u32 = 0x17253c;
const MUTED: u32 = 0x546783;
const SURFACE: u32 = 0xf4f7fc;
const WHITE: u32 = 0xffffff;
const LINE: u32 = 0xe1e7f1;
const BLUE: u32 = 0x285bdd;
const SOFT: u32 = 0xeaf1ff;
const ALERT: u32 = 0xb03936;
const BORDER: u32 = 0xccd6e5;

pub(super) struct Fonts {
    pub dpi: i32,
    pub body: HFONT,
    heading: HFONT,
    brand: HFONT,
    note: HFONT,
    compact: HFONT,
    symbol: HFONT,
    large_symbol: HFONT,
}
impl Fonts {
    pub fn new(dpi: i32) -> Self {
        let face = match current() {
            Language::ZhCn => w!("Microsoft YaHei UI"),
            Language::ZhTw => w!("Microsoft JhengHei UI"),
            Language::Ja => w!("Yu Gothic UI"),
            _ => w!("Segoe UI"),
        };
        let font = |height: i32, weight: i32, face| unsafe {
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
                face,
            )
        };
        Self {
            dpi,
            body: font(15, 400, face),
            heading: font(16, 600, face),
            brand: font(23, 650, face),
            note: font(13, 400, face),
            compact: font(12, 400, face),
            symbol: font(17, 400, w!("Segoe MDL2 Assets")),
            large_symbol: font(22, 400, w!("Segoe MDL2 Assets")),
        }
    }
    pub fn scale(&self, v: i32) -> i32 {
        v * self.dpi / 96
    }
}
impl Drop for Fonts {
    fn drop(&mut self) {
        unsafe {
            for font in [
                self.body,
                self.heading,
                self.brand,
                self.note,
                self.compact,
                self.symbol,
                self.large_symbol,
            ] {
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
        if current() == Language::Ar && text.chars().any(|c| ('\u{0600}'..='\u{06ff}').contains(&c))
        {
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
    fn measure(&self, text: &str, font: HFONT) -> i32 {
        let mut size = windows_sys::Win32::Foundation::SIZE::default();
        let label = wide(text);
        unsafe {
            let old = SelectObject(self.dc, font);
            GetTextExtentPoint32W(self.dc, label.as_ptr(), label.len() as i32 - 1, &mut size);
            SelectObject(self.dc, old);
        }
        size.cx
    }
    // On a CJK system DrawText can split a Latin word at the right edge.
    // Prefer two balanced lines at a space for longer button captions.
    fn caption(&self, label: &str, bounds: RECT, font: HFONT, ink: u32, align: u32) {
        let width = bounds.right - bounds.left;
        if self.measure(label, font) > width
            && let Some((_, head, tail)) = label
                .match_indices(' ')
                .map(|(i, _)| {
                    let (head, tail) = (&label[..i], &label[i + 1..]);
                    (
                        self.measure(head, font).max(self.measure(tail, font)),
                        head,
                        tail,
                    )
                })
                .filter(|(len, _, _)| *len <= width)
                .min_by_key(|(len, _, _)| *len)
        {
            return self.text(
                &format!("{head}\n{tail}"),
                bounds,
                font,
                ink,
                align | DT_WORDBREAK,
            );
        }
        self.text(label, bounds, font, ink, align | DT_WORDBREAK);
    }
    fn line(&self, text: &str, b: BoxRect, font: HFONT, rgb: u32) {
        self.text(text, self.rect(b), font, rgb, DT_WORDBREAK);
    }
    fn note(&self, text: &str, b: BoxRect) {
        self.line(text, b, self.f.note, MUTED);
    }
    fn glyph(&self, icon: &str, b: BoxRect, rgb: u32) {
        self.text(
            icon,
            self.rect(b),
            self.f.symbol,
            rgb,
            DT_SINGLELINE | DT_CENTER | DT_VCENTER,
        );
    }
    fn heading(&self, icon: &str, title: &str, x: i32, y: i32, w: i32) {
        self.glyph(icon, [x, y, 20, 32], BLUE);
        self.line(title, [x + 30, y, w - 30, 32], self.f.heading, INK);
    }
    fn card(&self, b: BoxRect) {
        self.shape(b, WHITE, LINE, 14);
    }
    fn draw(&self, s: &Info) {
        let f = self.f;
        self.shape([0, 0, WIDTH, HEIGHT], SURFACE, SURFACE, 0);
        self.shape([0, 0, SIDEBAR, HEIGHT], WHITE, WHITE, 0);
        self.shape([SIDEBAR - 1, 0, 1, HEIGHT], LINE, LINE, 0);
        self.shape([24, 256, SIDEBAR - 48, 1], LINE, LINE, 0);
        self.shape([24, 478, SIDEBAR - 48, 1], LINE, LINE, 0);
        unsafe {
            DrawIconEx(
                self.dc,
                f.scale(26),
                f.scale(25),
                icon(),
                f.scale(36),
                f.scale(36),
                0,
                NONE,
                DI_NORMAL,
            );
        }
        self.text(
            "Sirius",
            self.rect([74, 12, 136, 36]),
            f.brand,
            INK,
            DT_VCENTER | DT_SINGLELINE,
        );
        self.line("Workspace", [75, 44, 136, 22], f.note, MUTED);
        self.note(t("快捷入口"), [28, 266, 166, 30]);
        self.note(
            concat!("v", include_str!("../../../../VERSION")).trim_ascii(),
            [28, 544, 166, 26],
        );
        self.shape(
            [SIDEBAR, FOOTER, WIDTH - SIDEBAR, HEIGHT - FOOTER],
            WHITE,
            WHITE,
            0,
        );
        self.shape([SIDEBAR, FOOTER, WIDTH - SIDEBAR, 1], LINE, LINE, 0);
        let Some(&page) = PAGES.get(s.page.wrapping_sub(APPEARANCE)) else {
            return;
        };
        self.line(
            t(page),
            [
                CONTENT,
                16,
                if s.page == APPEARANCE { 286 } else { 412 },
                52,
            ],
            f.brand,
            INK,
        );
        match s.page {
            APPEARANCE => self.appearance(s),
            SYSTEM => self.system(s),
            BACKUPS => self.backups(s),
            _ => return,
        }
        let tip = if s.save_error {
            t("保存遇到问题，请在「布局与备份」中导出快照。")
        } else if s.page == APPEARANCE {
            if s.failed {
                t("面板暂时无法显示。可在「偏好与系统」中重试渲染。")
            } else if s.hex_focus {
                t("输入六位十六进制色值（如 #4177DD），按回车保存，按 Esc 还原。")
            } else if s.shown {
                t("拖动时实时预览，松开后自动保存。可直接输入六位色值。")
            } else {
                t("此面板当前未显示。更改会保存，在面板显示后生效。")
            }
        } else if s.page == SYSTEM {
            return;
        } else {
            t("自动整理只更新引用。原生菜单和外部拖放可更改文件。")
        };
        let ink = if s.save_error || s.failed {
            ALERT
        } else {
            MUTED
        };
        let x = if s.page == SYSTEM { 424 } else { CONTENT };
        self.glyph("\u{E946}", [x, FOOTER + 18, 20, 40], ink);
        self.line(tip, [x + 30, FOOTER + 8, 626 - x, 60], f.note, ink);
    }
    fn appearance(&self, s: &Info) {
        let f = self.f;
        self.card([CONTENT, 82, 684, 62]);
        self.heading("\u{ECA5}", t("当前面板"), CONTENT + 20, 97, 166);
        self.card([CONTENT, 164, COLUMN, 332]);
        if s.hex_invalid {
            self.line(
                t("请输入六位色值"),
                [CONTENT + 20, 182, 146, 34],
                f.note,
                ALERT,
            );
        } else {
            self.heading("\u{E790}", t("主题色"), CONTENT + 20, 183, 144);
        }
        if let Some(look) = s.look {
            rounded(
                self.dc,
                self.rect([416, 187, 24, 24]),
                f.scale(12),
                look.accent,
                LINE,
                WHITE,
            );
            let border = if s.hex_invalid {
                ALERT
            } else if s.hex_focus {
                BLUE
            } else {
                BORDER
            };
            rounded(
                self.dc,
                self.rect([450, 181, 112, 36]),
                f.scale(8),
                WHITE,
                border,
                WHITE,
            );
        }
        self.card([RIGHT, 164, COLUMN, 332]);
        let values = s.look.map_or([0; 3], Look::values);
        for (i, ((icon, title), n)) in [
            ("\u{E793}", t("不透明度")),
            ("\u{ECA5}", t("图标大小")),
            ("", t("面板圆角")),
        ]
        .into_iter()
        .zip(values)
        .enumerate()
        {
            let y = SLIDER_TOP + i as i32 * SLIDER_STEP;
            if i == 2 {
                rounded(
                    self.dc,
                    self.rect([RIGHT + 22, y + 8, 16, 16]),
                    f.scale(5),
                    WHITE,
                    BLUE,
                    WHITE,
                );
            }
            self.heading(icon, title, RIGHT + 20, y, 174);
            if i == 0 && s.power {
                self.text(
                    t("低功耗下固定为 100%"),
                    self.rect([RIGHT + 196, y - 2, 116, 36]),
                    f.note,
                    MUTED,
                    DT_WORDBREAK | DT_RIGHT,
                );
            } else if s.look.is_some() {
                let label = if i == 0 {
                    format!("{n}%")
                } else {
                    format!("{n} px")
                };
                let value = self.rect([RIGHT + 244, y + 2, 68, 28]);
                rounded(self.dc, value, f.scale(7), SOFT, SOFT, WHITE);
                self.text(
                    &label,
                    value,
                    f.heading,
                    BLUE,
                    DT_SINGLELINE | DT_CENTER | DT_VCENTER,
                );
            }
            if i < 2 {
                self.shape([RIGHT + 20, y + 88, COLUMN - 40, 1], LINE, LINE, 0);
            }
        }
    }
    fn system(&self, s: &Info) {
        for (x, icon, title) in [
            (CONTENT, "\u{E9D9}", t("渲染与性能")),
            (RIGHT, "\u{E713}", t("系统集成")),
        ] {
            self.card([x, 82, COLUMN, 328]);
            self.heading(icon, title, x + 20, 94, COLUMN - 40);
            self.shape([x + 20, 131, COLUMN - 40, 1], LINE, LINE, 0);
        }
        let details = format!("{}\n{}", s.backend, s.frosted);
        self.note(&details, [CONTENT + 20, 288, COLUMN - 40, 66]);
        self.note(s.desktop, [RIGHT + 20, 258, COLUMN - 40, 90]);
        self.card([CONTENT, 426, 684, 70]);
        self.shape([590, 440, 1, 42], LINE, LINE, 0);
        for (x, keys, label, enabled) in [
            (
                CONTENT + 20,
                t("Ctrl + Alt + 空格"),
                if s.panel_key {
                    t("显隐面板")
                } else {
                    t("显隐热键不可用")
                },
                s.panel_key,
            ),
            (
                RIGHT + 10,
                t("Ctrl + Alt + R"),
                if s.icon_key {
                    t("显隐系统图标")
                } else {
                    t("图标热键已被占用，接管不可用")
                },
                s.icon_key,
            ),
        ] {
            let key = self.rect([x, 446, 142, 30]);
            rounded(self.dc, key, self.f.scale(7), SURFACE, LINE, WHITE);
            self.text(
                keys,
                key,
                self.f.note,
                if enabled { INK } else { MUTED },
                DT_SINGLELINE | DT_VCENTER | DT_CENTER,
            );
            self.line(
                label,
                [x + 154, 430, 148, 62],
                self.f.note,
                if enabled { INK } else { ALERT },
            );
        }
    }
    fn backups(&self, s: &Info) {
        self.card([CONTENT, 82, 684, 184]);
        self.heading("\u{E74E}", t("工作区快照"), CONTENT + 20, 94, 644);
        self.note(
            t("快照包含分组、规则、布局和本地文件路径。请妥善保管。"),
            [CONTENT + 20, 222, 644, 40],
        );
        self.card([CONTENT, 278, 684, 218]);
        self.heading("\u{E7F4}", t("显示器与分类"), CONTENT + 20, 287, 644);
        self.note(&s.status, [CONTENT + 20, 413, 644, 42]);
        self.line(&s.screens, [CONTENT + 20, 455, 644, 36], self.f.note, INK);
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
// Only paint the closed face. Windows owns the list, focus, hit testing
// and keyboard selection of the native combo box.
pub(super) unsafe extern "system" fn selector(
    h: HWND,
    m: u32,
    w: WPARAM,
    l: LPARAM,
    _: usize,
    _: usize,
) -> LRESULT {
    unsafe {
        if m == WM_ERASEBKGND {
            return 1;
        }
        if matches!(m, WM_PRINT | WM_PRINTCLIENT | WM_PAINT)
            && let Some(scene) = CURRENT.with_borrow(Clone::clone)
        {
            let mut ps = PAINTSTRUCT::default();
            let dc = if m == WM_PAINT {
                BeginPaint(h, &mut ps)
            } else {
                w as HDC
            };
            let mut r = RECT::default();
            GetClientRect(h, &mut r);
            let focus = GetFocus() == h;
            let mut name = [0u16; 1024];
            let len = GetWindowTextW(h, name.as_mut_ptr(), name.len() as _);
            let label = String::from_utf16_lossy(&name[..len.max(0) as usize]);
            buffered(dc, r, |dc| {
                let f = &scene.f;
                let p = Painter { dc, f };
                rounded(
                    dc,
                    r,
                    f.scale(8),
                    WHITE,
                    if focus { BLUE } else { BORDER },
                    WHITE,
                );
                let mut arrow = r;
                arrow.left = r.right - f.scale(38);
                p.text(
                    "\u{E70D}",
                    arrow,
                    f.symbol,
                    MUTED,
                    DT_CENTER | DT_SINGLELINE | DT_VCENTER,
                );
                let mut text = r;
                text.left += f.scale(12);
                text.right = arrow.left;
                p.text(&label, text, f.body, INK, DT_VCENTER | DT_SINGLELINE);
            });
            if m == WM_PAINT {
                EndPaint(h, &ps);
            }
            return 0;
        }
        let result = DefSubclassProc(h, m, w, l);
        if matches!(
            m,
            WM_SETFOCUS
                | WM_KILLFOCUS
                | CB_SETCURSEL
                | CB_SHOWDROPDOWN
                | WM_KEYDOWN
                | WM_LBUTTONUP
                | WM_CAPTURECHANGED
        ) {
            repaint(h);
        }
        result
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
thread_local! {
    static HOVER: std::cell::Cell<HWND> = const {std::cell::Cell::new(NONE)};
}

pub(super) unsafe extern "system" fn button_hover(
    h: HWND,
    m: u32,
    w: WPARAM,
    l: LPARAM,
    _: usize,
    _: usize,
) -> LRESULT {
    unsafe {
        if m == WM_MOUSEMOVE && HOVER.get() != h {
            let mut track = TRACKMOUSEEVENT {
                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: h,
                ..Default::default()
            };
            if TrackMouseEvent(&mut track) != 0 {
                HOVER.set(h);
                repaint(h);
            }
        } else if HOVER.get() == h
            && (matches!(m, WM_MOUSELEAVE | WM_NCDESTROY) || (m == WM_SHOWWINDOW && w == 0))
        {
            HOVER.set(NONE);
            if m == WM_MOUSELEAVE {
                repaint(h);
            }
        }
        DefSubclassProc(h, m, w, l)
    }
}

fn button_icon(id: usize) -> &'static str {
    // Segoe MDL2 Assets is available on both Windows 10 and Windows 11.
    match id {
        APPEARANCE => "\u{E790}", // Color
        SYSTEM => "\u{E713}",     // Settings
        BACKUPS => "\u{E81C}",    // History
        RESET => "\u{E72C}",
        APPLY => "\u{E8C8}",
        LANGUAGE => "\u{E774}",
        LOCAL_ACCESS => "\u{E756}",
        6 => "\u{E7A7}",  // Undo
        10 => "\u{E7E8}", // Power
        12 | 25 => "\u{E72C}",
        17 => "\u{E7F4}",
        18 => "\u{E74E}", // Save
        19 => "\u{E898}", // Upload
        20 => "\u{E896}", // Download
        21 => "\u{E8B7}", // Folder
        22 => "\u{E81C}",
        23 => "\u{E7F4}",
        24 => "\u{E71C}", // Filter
        26 => "\u{E73E}",
        27 => "\u{E81E}", // Task view
        28 => "\u{E721}",
        29 => "\u{E90F}", // Tools
        _ => "",
    }
}

pub(super) fn button(item: &DRAWITEMSTRUCT) {
    let Some(scene) = CURRENT.with_borrow(Clone::clone) else {
        return;
    };
    let id = item.CtlID as usize;
    let state = item.itemState;
    let disabled = state & ODS_DISABLED != 0;
    let pressed = state & ODS_SELECTED != 0;
    let hover = HOVER.get() == item.hwndItem;
    let focus = state & ODS_FOCUS != 0 && state & ODS_NOFOCUSRECT == 0;
    let nav = matches!(id, APPEARANCE..=BACKUPS | 27..=29 | LOCAL_ACCESS);
    let tile = matches!(id, 18..=25);
    let primary = id == 26 || id == scene.info.page;
    let canvas = if matches!(id, RESET | APPLY | LANGUAGE) {
        SURFACE
    } else {
        WHITE
    };
    let mut buf = [0u16; 128];
    let len = unsafe { GetWindowTextW(item.hwndItem, buf.as_mut_ptr(), buf.len() as _) };
    let text = String::from_utf16_lossy(&buf[..len.max(0) as usize]);
    let switch = scene.info.switches.get(&id);
    let (bg, edge, ink) = if disabled {
        (
            canvas,
            if nav || switch.is_some() {
                canvas
            } else {
                LINE
            },
            0x8795ab,
        )
    } else if primary {
        let fill = if pressed {
            0x163ea6
        } else if hover {
            0x194bce
        } else {
            BLUE
        };
        (fill, fill, WHITE)
    } else if id == 10 {
        (
            if pressed || hover { 0xffeded } else { WHITE },
            if pressed || hover { 0xf1bdba } else { WHITE },
            ALERT,
        )
    } else if pressed {
        (0xd5e4ff, 0xb2caff, BLUE)
    } else if hover {
        (
            SOFT,
            if nav || switch.is_some() {
                SOFT
            } else {
                0xb2caff
            },
            BLUE,
        )
    } else if nav || switch.is_some() {
        (WHITE, WHITE, INK)
    } else if id == APPLY || id == 18 {
        (SOFT, 0xd7e4ff, BLUE)
    } else if tile {
        (0xf8fafe, LINE, INK)
    } else {
        (WHITE, BORDER, INK)
    };
    let r = item.rcItem;
    buffered(item.hDC, r, |dc| {
        let f = &scene.f;
        let p = Painter { dc, f };
        let n = |v| f.scale(v);
        let width = (r.right - r.left) * 96 / f.dpi;
        let height = (r.bottom - r.top) * 96 / f.dpi;
        let symbol = button_icon(id);
        rounded(
            dc,
            r,
            n(if nav || tile { 10 } else { 8 }),
            bg,
            if focus && !primary { BLUE } else { edge },
            canvas,
        );
        if focus && primary {
            let mut inset = r;
            unsafe {
                InflateRect(&mut inset, -n(3), -n(3));
            }
            rounded(dc, inset, n(6), bg, 0xb8d6ff, bg);
        }
        if tile {
            p.text(
                symbol,
                p.rect([0, 10, width, 24]),
                f.large_symbol,
                if disabled { ink } else { BLUE },
                DT_CENTER | DT_SINGLELINE | DT_VCENTER,
            );
            p.caption(
                &text,
                p.rect([6, 36, width - 12, 44]),
                f.body,
                ink,
                DT_CENTER,
            );
        } else if nav || switch.is_some() {
            let mut bounds = r;
            if nav {
                p.glyph(
                    symbol,
                    [12, 0, 22, height],
                    if primary || disabled || hover {
                        ink
                    } else {
                        MUTED
                    },
                );
                bounds.left += n(46);
            } else {
                bounds.left += n(10);
            }
            bounds.right -= n(10);
            if let Some((title, on)) = switch {
                bounds.right -= n(50);
                p.text(title, bounds, f.body, ink, DT_WORDBREAK);
                let (x, y) = (width - 48, (height - 20) / 2);
                let track = if disabled {
                    LINE
                } else if *on {
                    BLUE
                } else {
                    0x95a3b7
                };
                rounded(dc, p.rect([x, y, 38, 20]), n(10), track, track, bg);
                rounded(
                    dc,
                    p.rect([x + if *on { 21 } else { 3 }, y + 3, 14, 14]),
                    n(7),
                    WHITE,
                    WHITE,
                    track,
                );
            } else {
                p.caption(
                    text.trim_end_matches('…'),
                    bounds,
                    if primary && p.measure(&text, f.heading) <= bounds.right - bounds.left {
                        f.heading
                    } else {
                        f.body
                    },
                    ink,
                    DT_LEFT,
                );
            }
        } else {
            let font = if id == 26 { f.heading } else { f.body };
            let mut bounds = r;
            bounds.left += n(8);
            bounds.right -= n(8);
            if id == LANGUAGE {
                p.glyph("\u{E70D}", [width - 30, 0, 18, height], MUTED);
                bounds.right -= n(22);
            }
            // Center the icon and label together. Keep room for a second line
            // when a translated caption is wider than the available space.
            let available = bounds.right - bounds.left - n(26);
            let pad = ((available - p.measure(&text, font)) / 2).max(0);
            let mut glyph = bounds;
            glyph.left += pad;
            glyph.right = glyph.left + n(18);
            p.text(
                symbol,
                glyph,
                f.symbol,
                if ink == INK { MUTED } else { ink },
                DT_CENTER | DT_SINGLELINE | DT_VCENTER,
            );
            bounds.left = glyph.right + n(8);
            bounds.right -= pad;
            p.caption(&text, bounds, font, ink, DT_CENTER);
        }
    });
}
