//! A native single-line EDIT in an owned, borderless window. It stays above
//! both the DirectComposition visual and the software layered bitmap. No nested
//! message loop and no borrowed App pointer are passed to a window procedure.
use super::*;
use sirius_i18n::t as tr;
use std::{cell::Cell, ptr::null, rc::Rc};
use windows_sys::{
    Win32::UI::{
        Controls::{EM_SCROLLCARET, EM_SETLIMITTEXT, EM_SETMARGINS, EM_SETSEL},
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
    },
    core::w,
};

const FINISH: usize = 0x5a31;
const MAX_NAME: usize = 512;

#[derive(Clone, Copy, Debug, PartialEq)]
enum End {
    Enter,
    Blur,
    Cancel,
    Collapse,
}

fn title(value: &str, old: &str) -> Option<String> {
    let trimmed = value.trim();
    (!trimmed.is_empty()
        && trimmed != old
        && trimmed.len() <= MAX_NAME
        && !trimmed.chars().any(char::is_control))
    .then(|| trimmed.to_owned())
}

fn color(rgb: u32) -> u32 {
    (rgb & 0xff) << 16 | (rgb & 0xff00) | (rgb >> 16) & 0xff
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Slot {
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    dpi: u32,
}

impl Slot {
    fn px(self, dip: i32) -> i32 {
        (dip * self.dpi.clamp(48, 768) as i32 + 48) / 96
    }

    fn fitted(self, text_width: i32, composing: bool, previous: i32) -> i32 {
        // Leave a gap before the badge / lock / search and room inside for
        // both text margins, the caret, and one more ideograph.
        let limit = (self.width - self.px(4)).max(1).min(self.px(320));
        let normal = (text_width + self.px(22)).max(self.px(72));
        // IMEs can temporarily replace a selection with an empty string.
        // Give the candidate text room without shrinking under the caret.
        let preferred = if composing {
            (normal + self.px(24)).max(previous)
        } else {
            normal
        };
        preferred.min(limit)
    }
}

struct Events {
    panel: HWND,
    edit: HWND,
    composing: Cell<bool>,
    done: Cell<Option<End>>,
    first: Cell<Option<(POINT, u32)>>,
    background: u32,
    text: u32,
    brush: HBRUSH,
    accent: HBRUSH,
    slot: Cell<Option<Slot>>,
    width: Cell<i32>,
    resizing: Cell<bool>,
}

impl Events {
    /// Read the native EDIT's actual font, including the current DPI and GDI
    /// font fallback. A count of UTF-16 code units cannot predict ink width.
    fn measure(&self) -> (i32, i32) {
        unsafe {
            let dc = GetDC(self.edit);
            if dc.is_null() {
                return (0, 0);
            }
            let font = SendMessageW(self.edit, WM_GETFONT, 0, 0) as HFONT;
            let previous = SelectObject(dc, font);
            let mut metrics = TEXTMETRICW::default();
            GetTextMetricsW(dc, &mut metrics);
            let mut buf = [0u16; MAX_NAME + 2];
            let n = GetWindowTextW(self.edit, buf.as_mut_ptr(), buf.len() as i32);
            let mut text = RECT::default();
            if n > 0 {
                DrawTextW(
                    dc,
                    buf.as_ptr(),
                    n,
                    &mut text,
                    DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX | DT_EDITCONTROL,
                );
            }
            if !previous.is_null() {
                SelectObject(dc, previous);
            }
            ReleaseDC(self.edit, dc);
            (text.right - text.left, metrics.tmHeight)
        }
    }

    fn fit(&self, host: HWND, realign: bool) {
        let Some(slot) = self.slot.get() else {
            return;
        };
        // WM_COMMAND can be sent synchronously while an EDIT is resizing.
        if self.resizing.replace(true) {
            return;
        }
        let (ink, line) = self.measure();
        let composing = self.composing.get();
        let width = slot.fitted(ink, composing, self.width.get());
        if realign || width != self.width.get() {
            self.width.set(width);
            let height = slot.height;
            let flags = SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER;
            unsafe {
                SetWindowPos(host, NONE, slot.x, slot.y, width, height, flags);
                let radius = slot.px(10);
                let round = CreateRoundRectRgn(0, 0, width + 1, height + 1, radius, radius);
                if !round.is_null() && SetWindowRgn(host, round, 1) == 0 {
                    DeleteObject(round);
                }
                let line = line.max(slot.px(17)).min(height);
                SetWindowPos(
                    self.edit,
                    NONE,
                    slot.px(4),
                    (height - line) / 2,
                    (width - slot.px(8)).max(1),
                    line,
                    flags,
                );
                // Keep the existing selection, undo buffer and IME context.
                // The native single-line edit scrolls once the cap is reached.
                if !composing && GetFocus() == self.edit {
                    SendMessageW(self.edit, EM_SCROLLCARET, 0, 0);
                }
            }
            repaint(host);
        }
        self.resizing.set(false);
    }

    fn finish(&self, how: End) {
        if self.done.get().is_none() {
            self.done.set(Some(how));
            post(self.panel, WM_COMMAND, FINISH, self.edit as isize);
        }
    }

    fn second_click(&self, h: HWND, l: LPARAM) -> bool {
        let Some((first, time)) = self.first.take() else {
            return false;
        };
        unsafe {
            let (x, y) = point(l);
            let mut here = POINT { x, y };
            ClientToScreen(h, &mut here) != 0
                && (GetMessageTime() as u32).wrapping_sub(time) <= GetDoubleClickTime()
                && here.x.abs_diff(first.x) <= GetSystemMetrics(SM_CXDOUBLECLK).max(2) as u32 / 2
                && here.y.abs_diff(first.y) <= GetSystemMetrics(SM_CYDOUBLECLK).max(2) as u32 / 2
        }
    }
}

// Events is held by the editor's Rc until both subclasses have been removed.
// These callbacks post to the panel so destruction and persistence happen only
// after the original input message (and IME processing) has returned.
unsafe extern "system" fn subclass(
    h: HWND,
    m: u32,
    w: WPARAM,
    l: LPARAM,
    _: usize,
    data: usize,
) -> LRESULT {
    unsafe {
        let events = &*(data as *const Events);
        match m {
            // STATIC would otherwise pass through clicks in the rounded
            // margins to the panel underneath the edit control.
            WM_NCHITTEST if h != events.edit => return HTCLIENT as LRESULT,
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK if events.second_click(h, l) => {
                events.finish(End::Collapse);
                return 0;
            }
            WM_CLOSE => {
                events.finish(End::Cancel);
                return 0;
            }
            WM_COMMAND
                if h != events.edit
                    && l == events.edit as isize
                    && (w >> 16) as u32 == EN_CHANGE =>
            {
                events.fit(h, false);
                return 0;
            }
            WM_IME_STARTCOMPOSITION | WM_IME_ENDCOMPOSITION if h == events.edit => {
                if m == WM_IME_STARTCOMPOSITION {
                    events.composing.set(true);
                }
                let result = DefSubclassProc(h, m, w, l);
                if m == WM_IME_ENDCOMPOSITION {
                    events.composing.set(false);
                }
                events.fit(GetParent(h), false);
                return result;
            }
            WM_KEYDOWN if h == events.edit && !events.composing.get() => {
                events.first.set(None);
                match w as u16 {
                    VK_ESCAPE => {
                        events.finish(End::Cancel);
                        return 0;
                    }
                    VK_RETURN | VK_TAB => {
                        events.finish(End::Enter);
                        return 0;
                    }
                    VK_A if key(VK_CONTROL) => {
                        SendMessageW(h, EM_SETSEL, 0, -1);
                        return 0;
                    }
                    _ => {}
                }
            }
            WM_CHAR if !events.composing.get() && matches!(w, 1 | 9 | 13 | 27) => return 0,
            WM_KILLFOCUS if h == events.edit => {
                let result = DefSubclassProc(h, m, w, l);
                events.finish(End::Blur);
                return result;
            }
            WM_CTLCOLOREDIT if l == events.edit as isize => {
                SetBkColor(w as HDC, events.background);
                SetTextColor(w as HDC, events.text);
                return events.brush as isize;
            }
            WM_ERASEBKGND if h != events.edit => return 1,
            WM_PAINT | WM_PRINTCLIENT if h != events.edit => {
                let mut paint = PAINTSTRUCT::default();
                let dc = if m == WM_PAINT {
                    BeginPaint(h, &mut paint)
                } else {
                    w as HDC
                };
                let mut rect = RECT::default();
                GetClientRect(h, &mut rect);
                FillRect(dc, &rect, events.brush);
                rect.top = rect.bottom - events.slot.get().map_or(2, |s| s.px(2).max(1));
                FillRect(dc, &rect, events.accent);
                if m == WM_PAINT {
                    EndPaint(h, &paint);
                }
                return 0;
            }
            WM_LBUTTONDOWN if h != events.edit => {
                SetFocus(events.edit);
                return 0;
            }
            _ => {}
        }
        DefSubclassProc(h, m, w, l)
    }
}

pub struct Editor {
    host: HWND,
    events: Rc<Events>,
    font: HFONT,
}
impl Editor {
    fn new(p: &Canvas, click: Option<POINT>, diagnostic: bool) -> Result<Self, String> {
        unsafe {
            let module = GetModuleHandleW(null());
            let host = CreateWindowExW(
                WS_EX_TOOLWINDOW,
                w!("STATIC"),
                null(),
                WS_POPUP | WS_CLIPCHILDREN,
                p.rect.x,
                p.rect.y,
                1,
                1,
                p.h,
                NONE,
                module,
                null(),
            );
            if host.is_null() {
                return Err(std::io::Error::last_os_error().to_string());
            }
            let edit = CreateWindowExW(
                0,
                w!("EDIT"),
                wide(p.cfg.display_title()).as_ptr(),
                WS_VISIBLE | WS_CHILD | ES_AUTOHSCROLL as u32,
                0,
                0,
                1,
                1,
                host,
                NONE,
                module,
                null(),
            );
            if edit.is_null() {
                let err = std::io::Error::last_os_error().to_string();
                DestroyWindow(host);
                return Err(err);
            }
            let (bg, fg) = if p.theme.dark {
                (0x252a33, 0xf7f9fd)
            } else {
                (0xffffff, 0x172333)
            };
            let events = Rc::new(Events {
                panel: p.h,
                edit,
                done: Cell::new(None),
                composing: Cell::new(false),
                first: Cell::new(click.map(|pt| (pt, GetMessageTime() as u32))),
                background: color(bg),
                text: color(fg),
                brush: CreateSolidBrush(color(bg)),
                accent: CreateSolidBrush(color(p.cfg.accent)),
                slot: Cell::new(None),
                width: Cell::new(0),
                resizing: Cell::new(false),
            });
            let data = Rc::as_ptr(&events) as usize;
            let mut editor = Self {
                host,
                events,
                font: NONE,
            };
            if editor.events.brush.is_null()
                || editor.events.accent.is_null()
                || SetWindowSubclass(host, Some(subclass), 1, data) == 0
                || SetWindowSubclass(edit, Some(subclass), 1, data) == 0
            {
                return Err(tr("无法初始化标题编辑框").into());
            }
            SendMessageW(edit, EM_SETLIMITTEXT, MAX_NAME, 0);
            SendMessageW(
                edit,
                EM_SETMARGINS,
                (EC_LEFTMARGIN | EC_RIGHTMARGIN) as usize,
                0,
            );
            editor.align(p.layout().title_editor, p.dpi);
            if !diagnostic {
                ShowWindow(host, SW_SHOWNOACTIVATE);
                SetForegroundWindow(host);
                SetFocus(edit);
                if GetFocus() != edit {
                    return Err(tr("无法获得标题输入焦点").into());
                }
            }
            SendMessageW(edit, EM_SETSEL, 0, -1);
            Ok(editor)
        }
    }
    pub fn align(&mut self, bounds: [i32; 4], dpi: u32) {
        let [x, y, right, bottom] = bounds;
        let (width, height) = ((right - x).max(1), (bottom - y).max(1));
        let mut origin = POINT { x, y };
        unsafe {
            if ClientToScreen(self.events.panel, &mut origin) == 0 {
                return;
            }
            let slot = Slot {
                x: origin.x,
                y: origin.y,
                width,
                height,
                dpi,
            };
            if self.events.slot.get() == Some(slot) {
                return;
            }
            if self.events.slot.get().is_none_or(|s| s.dpi != dpi) {
                let font = CreateFontW(
                    -slot.px(14),
                    0,
                    0,
                    0,
                    FW_SEMIBOLD as i32,
                    0,
                    0,
                    0,
                    DEFAULT_CHARSET as u32,
                    0,
                    0,
                    CLEARTYPE_QUALITY as u32,
                    0,
                    w!("Segoe UI Variable Text"),
                );
                if !font.is_null() {
                    SendMessageW(self.events.edit, WM_SETFONT, font as usize, 0);
                    if !self.font.is_null() {
                        DeleteObject(self.font);
                    }
                    self.font = font;
                }
            }
            self.events.slot.set(Some(slot));
            self.events.fit(self.host, true);
        }
    }
    pub fn blur(&self) {
        self.events.finish(End::Blur);
    }
    fn value(&self) -> Option<String> {
        let mut buf = [0u16; MAX_NAME + 2];
        let n = unsafe { GetWindowTextW(self.events.edit, buf.as_mut_ptr(), buf.len() as i32) };
        String::from_utf16(&buf[..n.max(0) as usize]).ok()
    }
}
impl Drop for Editor {
    fn drop(&mut self) {
        unsafe {
            RemoveWindowSubclass(self.events.edit, Some(subclass), 1);
            RemoveWindowSubclass(self.host, Some(subclass), 1);
            DestroyWindow(self.host);
            for object in [self.events.brush, self.events.accent, self.font] {
                if !object.is_null() {
                    DeleteObject(object);
                }
            }
        }
    }
}

impl App {
    /// Exercise the native editor in the disposable diagnostic profile.
    /// Uses only the process's own hidden windows and local message handlers.
    pub fn test_rename(&mut self, id: Id) -> Result<(), String> {
        if !self.diagnostic {
            return Err(tr("重命名检查需要诊断模式").into());
        }
        let editor = |app: &App| {
            app.panels[&id]
                .editor
                .as_ref()
                .map(|e| e.events.edit)
                .ok_or_else(|| tr("未创建原地编辑框").to_owned())
        };
        let original = self.panels[&id].cfg.title.clone();
        let rect = self.panels[&id].rect;
        let rev = self.revision;
        let [x, y, u, v] = self.panels[&id].layout().title_text;
        let click = (((x + u) / 2) as u32 | (((y + v) / 2) as u32) << 16) as isize;
        // A title drag followed by cancellation must never open the editor.
        self.input(id, WM_LBUTTONDOWN, 0, click);
        self.input(id, WM_MOUSEMOVE, 0, click + 48);
        self.frame();
        self.input(id, WM_KEYDOWN, VK_ESCAPE as usize, 0);
        if self.panels[&id].rect != rect
            || self.revision != rev
            || self.panels[&id].editor.is_some()
        {
            return Err(tr("取消标题拖动不应进入编辑或更改布局").into());
        }
        self.input(id, WM_LBUTTONDOWN, 0, click);
        self.input(id, WM_LBUTTONUP, 0, click + 1);
        let edit = editor(self)?;
        unsafe {
            if IsWindowVisible(edit) != 0 {
                return Err(tr("诊断编辑框不应可见").into());
            }
            SetWindowTextW(edit, wide("  项目文档🌟  ").as_ptr());
            #[cfg(test)]
            {
                let dir =
                    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/previews");
                std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
                crate::capture::save(GetParent(edit), &dir.join("title-editor.bmp"))?;
            }
            SendMessageW(edit, WM_KEYDOWN, VK_RETURN as usize, 0);
        }
        self.rename_command(id, FINISH, edit as isize);
        if self.panels[&id].cfg.title != "项目文档🌟"
            || self.revision != rev + 1
            || self.panels[&id].rect != rect
        {
            return Err(tr("单击标题或中文提交检查失败").into());
        }
        self.command(6);
        let rev = self.revision;
        for (name, key) in [("取消的名称", VK_ESCAPE), ("　", VK_RETURN)] {
            self.input(id, WM_KEYDOWN, VK_F2 as usize, 0);
            let edit = editor(self)?;
            unsafe {
                SetWindowTextW(edit, wide(name).as_ptr());
                SendMessageW(edit, WM_KEYDOWN, key as usize, 0);
            }
            self.rename_command(id, FINISH, edit as isize);
            if self.panels[&id].cfg.title != original
                || self.revision != rev
                || self.panels[&id].editor.is_some()
            {
                return Err(tr("取消或空标题不应修改分组").into());
            }
        }
        self.begin_rename(id);
        let edit = editor(self)?;
        unsafe {
            SetWindowTextW(edit, wide("失焦提交").as_ptr());
            SendMessageW(edit, WM_KILLFOCUS, 0, 0);
        }
        self.rename_command(id, FINISH, edit as isize);
        if self.panels[&id].cfg.title != "失焦提交" {
            return Err(tr("标题失焦提交失败").into());
        }
        self.command(6);
        Ok(())
    }

    pub fn begin_rename(&mut self, id: Id) {
        self.open_editor(id, None);
    }
    pub fn rename_click(&mut self, id: Id, pt: POINT) {
        self.open_editor(id, Some(pt));
    }
    fn open_editor(&mut self, id: Id, click: Option<POINT>) {
        if self.drag.is_some() {
            return;
        }
        self.commit_rename();
        let Some(panel) = self.panels.get_mut(&id).filter(|p| p.shown) else {
            return;
        };
        match Editor::new(panel, click, self.diagnostic) {
            Ok(editor) => {
                panel.editor = Some(editor);
                panel.hover = None;
                repaint(panel.h);
            }
            Err(e) if self.diagnostic => eprintln!("{e}"),
            Err(e) => error(&e),
        }
    }

    pub fn rename_command(&mut self, id: Id, command: usize, token: isize) {
        if command == FINISH
            && let Some(editor) = self.panels.get(&id).and_then(|p| p.editor.as_ref())
            && editor.events.edit as isize == token
            && editor.events.done.get().is_some()
        {
            self.commit_rename();
        }
    }

    pub fn commit_rename(&mut self) {
        let Some((&id, panel)) = self.panels.iter_mut().find(|(_, p)| p.editor.is_some()) else {
            return;
        };
        let Some(editor) = panel.editor.take() else {
            return;
        };
        let how = editor.events.done.get().unwrap_or(End::Blur);
        let update = if matches!(how, End::Enter | End::Blur) {
            editor
                .value()
                .and_then(|v| title(&v, panel.cfg.display_title()))
        } else {
            None
        };
        let refocus =
            how != End::Blur && !self.diagnostic && unsafe { GetFocus() == editor.events.edit };
        drop(editor);
        if refocus {
            unsafe {
                SetFocus(panel.h);
            }
        }
        repaint(panel.h);
        if let Some(name) = update {
            self.panel_edit(id, |p| p.title = name);
        } else if how == End::Collapse {
            self.panel_edit(id, |p| p.collapsed = !p.collapsed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hidden_native_editor_selection_ime_and_single_completion() -> Result<(), String> {
        use windows_sys::Win32::UI::Controls::EM_GETSEL;
        let cfg = Panel {
            title: "我的文档".into(),
            ..Default::default()
        };
        let mut p = Canvas::hidden_test_panel(&cfg)?;
        p.position(
            sirius_core::Rect {
                x: 25,
                y: 25,
                w: 495,
                h: 411,
            },
            144,
            false,
        );
        let editor = Editor::new(&p, None, true)?;
        let edit = editor.events.edit;
        unsafe {
            assert_eq!(IsWindowVisible(editor.host), 0);
            assert_eq!(SendMessageW(edit, EM_GETSEL, 0, 0) as u32 >> 16, 4);
            let [x, y, right, bottom] = p.layout().title_editor;
            let mut at = POINT { x, y };
            ClientToScreen(p.h, &mut at);
            let mut actual = RECT::default();
            GetWindowRect(editor.host, &mut actual);
            assert_eq!((actual.left, actual.top), (at.x, at.y));
            assert_eq!(actual.bottom - actual.top, bottom - y);
            assert!((108..=160).contains(&(actual.right - actual.left)));
            assert!(actual.right - actual.left < right - x);
            SendMessageW(edit, WM_IME_STARTCOMPOSITION, 0, 0);
            SendMessageW(edit, WM_KEYDOWN, VK_RETURN as usize, 0);
            assert_eq!(editor.events.done.get(), None);
            SendMessageW(edit, WM_IME_ENDCOMPOSITION, 0, 0);
            SetWindowTextW(edit, wide("文档 🌟").as_ptr());
            assert_eq!(editor.value().as_deref(), Some("文档 🌟"));
            SendMessageW(edit, WM_KEYDOWN, VK_ESCAPE as usize, 0);
            SendMessageW(edit, WM_KILLFOCUS, 0, 0);
            assert_eq!(editor.events.done.get(), Some(End::Cancel));
            let mut msg = MSG::default();
            assert_ne!(
                PeekMessageW(&mut msg, p.h, WM_COMMAND, WM_COMMAND, PM_REMOVE),
                0
            );
            assert_eq!((msg.wParam, msg.lParam), (FINISH, edit as isize));
            assert_eq!(
                PeekMessageW(&mut msg, p.h, WM_COMMAND, WM_COMMAND, PM_REMOVE),
                0
            );
        }
        drop(editor);
        assert_eq!(unsafe { IsWindow(edit) }, 0);
        Ok(())
    }
    #[test]
    fn edit_width_tracks_text_without_replacing_the_control() -> Result<(), String> {
        use windows_sys::Win32::UI::Controls::{EM_GETSEL, EM_REPLACESEL, EM_UNDO};
        let cfg = Panel {
            title: "应用程序".into(),
            ..Default::default()
        };
        let mut panel = Canvas::hidden_test_panel(&cfg)?;
        panel.position(
            sirius_core::Rect {
                x: 30,
                y: 15,
                w: 1100,
                h: 300,
            },
            96,
            false,
        );
        let mut editor = Editor::new(&panel, None, true)?;
        let edit = editor.events.edit;
        let host = editor.host;
        let width = || unsafe {
            let mut rect = RECT::default();
            assert_ne!(GetWindowRect(host, &mut rect), 0);
            rect.right - rect.left
        };
        let set = |value: &str| unsafe {
            assert_ne!(SetWindowTextW(edit, wide(value).as_ptr()), 0);
        };
        eprintln!("1100px panel / 96dpi / 应用程序: {}px", width());
        assert!((72..=100).contains(&width()), "initial width={}", width());
        set("iiiiiiiiiiii");
        let narrow = width();
        set("WWWWWWWWWWWW");
        assert!(
            width() > narrow,
            "equal character counts must not imply equal widths"
        );
        let long = "项目文档".repeat(35);
        set(&long);
        assert_eq!(width(), 320);
        unsafe {
            SendMessageW(edit, EM_SETSEL, 2, 12);
            editor.align([50, 8, 140, 36], 96);
            assert_eq!(width(), 86);
            assert_eq!(SendMessageW(edit, EM_GETSEL, 0, 0), 2 | (12 << 16));
            editor.align([60, 16, 1570, 72], 192);
            assert_eq!(width(), 640);
            assert_eq!(SendMessageW(edit, EM_GETSEL, 0, 0), 2 | (12 << 16));
            SendMessageW(edit, EM_SETSEL, 0, -1);
            SendMessageW(edit, EM_REPLACESEL, 1, wide("中文").as_ptr() as isize);
            assert_eq!(width(), 144);
            assert_eq!(editor.value().as_deref(), Some("中文"));
            assert_ne!(SendMessageW(edit, EM_UNDO, 0, 0), 0);
            assert_eq!(editor.value().as_deref(), Some(long.as_str()));
            assert_eq!(width(), 640);
            SendMessageW(edit, WM_IME_STARTCOMPOSITION, 0, 0);
            set("");
            assert_eq!(width(), 640);
            SendMessageW(edit, WM_IME_ENDCOMPOSITION, 0, 0);
            assert_eq!(width(), 144);
            assert_eq!(editor.events.done.get(), None);
            assert_eq!(IsWindowVisible(host), 0);
        }
        Ok(())
    }
    #[test]
    fn trims_unicode_and_rejects_empty_unchanged_or_invalid_titles() {
        assert_eq!(
            title("   临时项目🌟  ", "草稿").as_deref(),
            Some("临时项目🌟")
        );
        for s in ["", "  ", "　", " 草稿 ", "坏\n名", "坏\0名"] {
            assert_eq!(title(s, "草稿"), None);
        }
        assert!(title(&"中".repeat(170), "a").is_some());
        assert!(title(&"中".repeat(171), "a").is_none());
    }
}
