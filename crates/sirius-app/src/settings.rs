//! Persistent controls for the lifetime of a settings window. Native notifications
//! go through the app queue. Painting only reads an immutable presentation snapshot.
mod color;
mod frosted;
mod paint;

use super::*;
use sirius_i18n::{Language, current, preference, t, tf};
use std::{ptr::null, rc::Rc};
use windows_sys::{
    Win32::UI::{
        Controls::*,
        Shell::{DefSubclassProc, SetWindowSubclass},
    },
    core::w,
};

pub const CLASS: *const u16 = w!("SiriusWorkspace.Preferences.v1");
const TBM_GETPOS: u32 = WM_USER;
const WIDTH: i32 = 960;
const HEIGHT: i32 = 592;
const SIDEBAR: i32 = 220;
const CONTENT: i32 = SIDEBAR + 28;
const COLUMN: i32 = 332;
const RIGHT: i32 = CONTENT + COLUMN + 20;
const FOOTER: i32 = 516;
const SLIDER_TOP: i32 = 184;
const SLIDER_STEP: i32 = 104;
const APPEARANCE: usize = 301;
const SYSTEM: usize = 302;
const BACKUPS: usize = 303;
const SELECT: usize = 304;
const COLOR: usize = 305;
const OPACITY: usize = 306;
const SIZE: usize = 307;
const RADIUS: usize = 308;
const RESET: usize = 309;
const APPLY: usize = 310;
const CANCEL_PREVIEW: usize = 311;
const AUTO: usize = 312;
const HEX: usize = 313;
const FROSTED: usize = 314;
const LOCAL_ACCESS: usize = 315;
const LANGUAGE: usize = 316;
const SLIDERS: [(usize, i32, i32); 3] = [(OPACITY, 25, 100), (SIZE, 16, 96), (RADIUS, 0, 64)];
const PAGES: [&str; 3] = ["面板外观", "偏好与系统", "布局与备份"];

fn language_options() -> impl Iterator<Item = Option<Language>> {
    std::iter::once(None).chain(Language::ALL.into_iter().map(Some))
}

fn content_dpi(native: u32, available_width: i32, available_height: i32) -> i32 {
    // The non-client frame remains at native DPI, even on a very short
    // work area. Keep all three tabs and the footer in the remaining space.
    (native as i32)
        .min(available_width * 96 / WIDTH)
        .min(available_height * 96 / HEIGHT)
        .max(48)
}

// Keyboard tracking ends on key-up. If Tab moves focus first, the trackbar
// never receives that key-up. Queue the same completion as native tracking.
// setting_event accepts it only for a matching preview and only once.
unsafe extern "system" fn slider_focus(
    h: HWND,
    m: u32,
    w: WPARAM,
    l: LPARAM,
    _: usize,
    _: usize,
) -> LRESULT {
    unsafe {
        if m == WM_KILLFOCUS && GetCapture() != h {
            SendMessageW(GetParent(h), WM_HSCROLL, TB_ENDTRACK as usize, h as isize);
        }
        let result = DefSubclassProc(h, m, w, l);
        if matches!(
            m,
            WM_SETFOCUS | WM_KILLFOCUS | WM_CAPTURECHANGED | WM_LBUTTONDOWN | WM_LBUTTONUP
        ) || (m == TBM_SETPOS && w != 0)
        {
            repaint(h);
        }
        result
    }
}

fn backend_label<'a>(panels: impl Iterator<Item = (bool, bool, Option<&'a str>)>) -> String {
    let (mut gpu, mut cpu, mut pending) = (0, 0, 0);
    let (mut fallback, mut failure) = (None, None);
    for (failed, hardware, reason) in panels {
        if failed {
            pending += 1;
            failure = failure.or(reason);
        } else {
            if hardware {
                gpu += 1
            } else {
                cpu += 1
            }
            fallback = fallback.or(reason);
        }
    }
    let mut mode = match (gpu, cpu) {
        (0, 0) if pending == 0 => return t("等待显示面板").into(),
        (0, 0) => String::new(),
        (_, 0) => t("当前使用 GPU 硬件加速").into(),
        (0, _) => t("当前使用 CPU 软件渲染").into(),
        _ => tf!("当前使用 GPU {gpu} · CPU {cpu}"),
    };
    if pending > 0 {
        if !mode.is_empty() {
            mode.push_str(" · ");
        }
        mode.push_str(&tf!("{pending} 个面板等待重试"));
    }
    if let Some(reason) = failure.or(fallback) {
        mode.push_str("    ");
        mode.push_str(reason);
    }
    mode
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Look {
    accent: u32,
    opacity: u8,
    size: u32,
    radius: u32,
}
impl From<&Panel> for Look {
    fn from(p: &Panel) -> Self {
        Self {
            accent: p.accent,
            opacity: p.opacity,
            size: p.icon_size,
            radius: p.radius,
        }
    }
}
impl Look {
    fn apply(self, p: &mut Panel) {
        p.accent = self.accent;
        p.opacity = self.opacity;
        p.icon_size = self.size;
        p.radius = self.radius;
    }
    fn percent(self) -> u32 {
        (u32::from(self.opacity) * 100 + 127) / 255
    }
    fn values(self) -> [u32; 3] {
        [self.percent(), self.size, self.radius]
    }
    fn set(&mut self, id: usize, n: u32) {
        match id {
            COLOR | HEX => self.accent = n & 0xffffff,
            OPACITY if self.percent() != n => {
                self.opacity = ((n * 255 + 50) / 100).clamp(64, 255) as u8
            }
            SIZE => self.size = n.clamp(16, 96),
            RADIUS => self.radius = n.min(64),
            _ => {}
        }
    }
}

#[derive(Clone, PartialEq, Eq, Default)]
struct Info {
    page: usize,
    look: Option<Look>,
    power: bool,
    shown: bool,
    failed: bool,
    hex_focus: bool,
    hex_invalid: bool,
    backend: String,
    requests_material: bool,
    frosted: &'static str,
    icon_key: bool,
    panel_key: bool,
    desktop: &'static str,
    status: String,
    screens: String,
    save_error: bool,
    switches: BTreeMap<usize, (String, bool)>,
}

struct Control {
    h: HWND,
    page: usize,
    rect: [i32; 4],
    label: String,
}
#[derive(Clone, Copy)]
struct Preview {
    panel: Id,
    control: usize,
    value: Look,
}
pub struct Settings {
    pub h: HWND,
    controls: BTreeMap<usize, Control>,
    fonts: Rc<paint::Fonts>,
    info: Info,
    page: usize,
    names: Vec<(Id, String)>,
    selected: Id,
    preview: Option<Preview>,
    color_draft: Option<Id>,
}
impl Drop for Settings {
    fn drop(&mut self) {
        unsafe {
            DestroyWindow(self.h);
        }
        paint::clear();
    }
}

pub unsafe extern "system" fn window_proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match m {
            WM_ERASEBKGND => 1,
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let dc = BeginPaint(h, &mut ps);
                paint::background(h, dc);
                EndPaint(h, &ps);
                0
            }
            WM_PRINTCLIENT => {
                paint::background(h, w as HDC);
                0
            }
            WM_NOTIFY
                if l != 0
                    && matches!(w, OPACITY | SIZE | RADIUS)
                    && (*(l as *const NMHDR)).code == NM_CUSTOMDRAW =>
            {
                paint::slider::draw(&*(l as *const NMCUSTOMDRAW))
            }
            WM_HSCROLL
                if l != 0
                    && matches!(GetDlgCtrlID(l as HWND) as usize, OPACITY | SIZE | RADIUS) =>
            {
                repaint(l as HWND);
                win::wnd(h, m, w, l)
            }
            WM_MEASUREITEM if w == SELECT && l != 0 => {
                (*(l as *mut MEASUREITEMSTRUCT)).itemHeight = 28 * GetDpiForWindow(h) / 96;
                1
            }
            WM_DRAWITEM if l != 0 => {
                let item = &*(l as *const DRAWITEMSTRUCT);
                if w == SELECT {
                    paint::option(item);
                } else {
                    paint::button(item);
                }
                1
            }
            WM_CTLCOLORSTATIC => {
                SetBkColor(w as HDC, 0xffffff);
                GetStockObject(WHITE_BRUSH) as isize
            }
            WM_DPICHANGED if l != 0 => {
                let rect = *(l as *const RECT);
                SetWindowPos(
                    h,
                    NONE,
                    rect.left,
                    rect.top,
                    rect.right - rect.left,
                    rect.bottom - rect.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
                win::wnd(h, m, w, 0)
            }
            WM_SETTINGCHANGE if w == SPI_SETWORKAREA as usize => {
                win::wnd(h, WM_DISPLAYCHANGE, 0, 0)
            }
            WM_COMMAND if color::synchronizing(w) => 0,
            WM_COMMAND | WM_CLOSE | WM_HSCROLL | WM_DISPLAYCHANGE => win::wnd(h, m, w, l),
            _ => DefWindowProcW(h, m, w, l),
        }
    }
}

impl Settings {
    fn new() -> Result<Self, String> {
        unsafe {
            let init = INITCOMMONCONTROLSEX {
                dwSize: size_of::<INITCOMMONCONTROLSEX>() as _,
                dwICC: ICC_BAR_CLASSES,
            };
            if InitCommonControlsEx(&init) == 0 {
                return Err(t("无法加载 Windows 滑块控件").into());
            }
        }
        let h = window(
            CLASS,
            WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_CLIPCHILDREN,
            WS_EX_CONTROLPARENT,
        )?;
        unsafe {
            SetWindowTextW(h, wide(t("Sirius Workspace  ·  设置")).as_ptr());
        }
        let mut form = Self {
            h,
            controls: BTreeMap::new(),
            fonts: Rc::new(paint::Fonts::new(96)),
            info: Info::default(),
            names: vec![],
            selected: 0,
            page: APPEARANCE,
            preview: None,
            color_draft: None,
        };
        form.resize(true);
        for (i, name) in PAGES.into_iter().enumerate() {
            form.button(
                0,
                APPEARANCE + i,
                t(name),
                [14, 88 + i as i32 * 52, SIDEBAR - 28, 46],
            )?;
        }
        for (i, (id, name)) in [
            (27, t("工作空间…")),
            (28, t("全局搜索…")),
            (29, t("控制与自动化…")),
        ]
        .into_iter()
        .enumerate()
        {
            form.button(0, id, name, [14, 302 + i as i32 * 48, SIDEBAR - 28, 44])?;
        }
        form.button(0, LOCAL_ACCESS, "CLI / MCP", [14, 490, SIDEBAR - 28, 44])?;
        form.button(APPEARANCE, RESET, t("恢复默认外观"), [546, 22, 198, 40])?;
        form.button(APPEARANCE, APPLY, t("应用到全部…"), [756, 22, 176, 40])?;
        let selector = form.add(
            APPEARANCE,
            SELECT,
            t("选择面板"),
            [444, 96, 468, 236],
            w!("COMBOBOX"),
            (CBS_DROPDOWNLIST | CBS_OWNERDRAWFIXED | CBS_HASSTRINGS) as u32 | WS_VSCROLL,
        )?;
        unsafe {
            SetWindowSubclass(selector, Some(paint::selector), 1, 0);
        }
        form.combo_height();
        let hex = form.add(
            APPEARANCE,
            HEX,
            "",
            [458, 188, 96, 24],
            w!("EDIT"),
            (ES_CENTER | ES_AUTOHSCROLL) as u32,
        )?;
        unsafe {
            SendMessageW(hex, EM_SETLIMITTEXT, 32, 0);
        }
        form.add(
            APPEARANCE,
            COLOR,
            t("主题色"),
            [CONTENT + 10, 223, COLUMN - 20, 256],
            null(),
            0,
        )?;
        for (i, (id, min, max)) in SLIDERS.iter().copied().enumerate() {
            let y = SLIDER_TOP + 38 + i as i32 * SLIDER_STEP;
            let h = form.add(
                APPEARANCE,
                id,
                [t("不透明度"), t("图标大小"), t("面板圆角")][i],
                [RIGHT + 12, y, COLUMN - 24, 34],
                TRACKBAR_CLASSW,
                TBS_NOTICKS | TBS_BOTH,
            )?;
            unsafe {
                if SetWindowSubclass(h, Some(slider_focus), 1, 0) == 0 {
                    return Err(t("无法初始化滑块键盘操作").into());
                }
                SendMessageW(h, TBM_SETRANGEMIN, 0, min as _);
                SendMessageW(h, TBM_SETRANGEMAX, 0, max as _);
                SendMessageW(h, TBM_SETPAGESIZE, 0, 5);
            }
        }
        let language = format!("{} · {}", t("语言"), current().name());
        form.button(SYSTEM, LANGUAGE, &language, [676, 22, 256, 40])?;
        for (column, rows, action) in [
            (
                CONTENT,
                &[
                    (11, t("硬件加速")),
                    (13, t("深色面板")),
                    (FROSTED, t("毛玻璃")),
                    (14, t("低功耗")),
                ][..],
                (12, t("重试渲染")),
            ),
            (
                RIGHT,
                &[
                    (15, t("登录时启动")),
                    (16, t("桌面右键菜单")),
                    (AUTO, t("启动时接管")),
                ][..],
                (17, t("立即接管…")),
            ),
        ] {
            for (row, &(id, title)) in rows.iter().enumerate() {
                form.button(
                    SYSTEM,
                    id,
                    title,
                    [column + 10, 136 + row as i32 * 38, COLUMN - 20, 38],
                )?;
            }
            form.button(
                SYSTEM,
                action.0,
                action.1,
                [column + 20, 358, COLUMN - 40, 36],
            )?;
        }
        form.button(SYSTEM, 10, t("退出程序"), [CONTENT, FOOTER + 18, 164, 40])?;
        for (i, (id, label)) in [
            (18, t("保存快照")),
            (19, t("导出快照…")),
            (20, t("导入快照…")),
            (21, t("打开备份目录")),
            (22, t("回退布局…")),
            (23, t("绑定显示器…")),
            (24, t("管理规则…")),
            (25, t("重新扫描")),
        ]
        .into_iter()
        .enumerate()
        {
            form.button(
                BACKUPS,
                id,
                label,
                [
                    CONTENT + 20 + (i % 4) as i32 * 164,
                    if i < 4 { 135 } else { 326 },
                    152,
                    84,
                ],
            )?;
        }
        form.button(0, 6, t("撤销上一步"), [672, FOOTER + 18, 138, 40])?;
        form.button(0, 26, t("完成"), [822, FOOTER + 18, 110, 40])?;
        Ok(form)
    }
    fn add(
        &mut self,
        page: usize,
        id: usize,
        label: &str,
        rect: [i32; 4],
        class: *const u16,
        style: u32,
    ) -> Result<HWND, String> {
        let [x, y, w, h] = rect.map(|n| self.fonts.scale(n));
        let hwnd = if id == COLOR {
            palette::create(self.h, id, x, y, w, h, 0x4177dd)?
        } else {
            unsafe {
                CreateWindowExW(
                    0,
                    class,
                    wide(label).as_ptr(),
                    WS_CHILD | WS_TABSTOP | style,
                    x,
                    y,
                    w,
                    h,
                    self.h,
                    id as _,
                    GetModuleHandleW(null()),
                    null(),
                )
            }
        };
        if hwnd.is_null() {
            return Err(std::io::Error::last_os_error().to_string());
        }
        unsafe {
            SendMessageW(hwnd, WM_SETFONT, self.fonts.body as _, 0);
        }
        self.controls.insert(
            id,
            Control {
                h: hwnd,
                page,
                rect,
                label: label.to_owned(),
            },
        );
        Ok(hwnd)
    }
    fn button(
        &mut self,
        page: usize,
        id: usize,
        label: &str,
        rect: [i32; 4],
    ) -> Result<(), String> {
        let h = self.add(page, id, label, rect, w!("BUTTON"), BS_OWNERDRAW as u32)?;
        unsafe {
            SetWindowSubclass(h, Some(paint::button_hover), 1, 0);
        }
        Ok(())
    }
    fn combo_height(&self) {
        if let Some(c) = self.controls.get(&SELECT) {
            let height = self.fonts.scale(28) as isize;
            unsafe {
                SendMessageW(c.h, CB_SETITEMHEIGHT, usize::MAX, height);
                SendMessageW(c.h, CB_SETITEMHEIGHT, 0, height);
            }
        }
    }
    fn resize(&mut self, center: bool) {
        unsafe {
            let mut mon = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as _,
                ..Default::default()
            };
            GetMonitorInfoW(
                MonitorFromWindow(self.h, MONITOR_DEFAULTTONEAREST),
                &mut mon,
            );
            let area = mon.rcWork;
            let native = GetDpiForWindow(self.h).max(96);
            let mut frame = RECT::default();
            AdjustWindowRectExForDpi(
                &mut frame,
                GetWindowLongW(self.h, GWL_STYLE) as _,
                0,
                WS_EX_CONTROLPARENT,
                native,
            );
            let (dw, dh) = (frame.right - frame.left, frame.bottom - frame.top);
            let dpi = content_dpi(
                native,
                area.right - area.left - dw,
                area.bottom - area.top - dh,
            );
            let mut r = RECT::default();
            GetWindowRect(self.h, &mut r);
            let (width, height) = (WIDTH * dpi / 96 + dw, HEIGHT * dpi / 96 + dh);
            let x = if center {
                area.left + (area.right - area.left - width).max(0) / 2
            } else {
                r.left.min(area.right - width).max(area.left)
            };
            let y = if center {
                area.top + (area.bottom - area.top - height).max(0) / 2
            } else {
                r.top.min(area.bottom - height).max(area.top)
            };
            SetWindowPos(
                self.h,
                NONE,
                x,
                y,
                width,
                height,
                SWP_NOACTIVATE | SWP_NOZORDER,
            );
            if dpi != self.fonts.dpi {
                let old = std::mem::replace(&mut self.fonts, Rc::new(paint::Fonts::new(dpi)));
                self.publish();
                for c in self.controls.values() {
                    let [x, y, w, h] = c.rect.map(|n| self.fonts.scale(n));
                    SendMessageW(c.h, WM_SETFONT, self.fonts.body as _, 0);
                    MoveWindow(c.h, x, y, w, h, 0);
                }
                self.combo_height();
                RedrawWindow(self.h, null(), NONE, RDW_INVALIDATE | RDW_ALLCHILDREN);
                drop(old);
            }
        }
    }
    fn get(&self, id: usize) -> HWND {
        self.controls[&id].h
    }
    fn label(&mut self, id: usize, text: String) {
        if let Some(c) = self.controls.get_mut(&id)
            && c.label != text
        {
            unsafe {
                SetWindowTextW(c.h, wide(&text).as_ptr());
            }
            c.label = text;
            repaint(c.h);
        }
    }
    fn enable(&self, id: usize, enabled: bool) {
        let h = self.get(id);
        unsafe {
            if (IsWindowEnabled(h) != 0) != enabled {
                if !enabled && GetFocus() == h {
                    SetFocus(self.get(self.page));
                }
                EnableWindow(h, enabled.into());
            }
        }
    }
    fn publish(&self) {
        paint::publish(&self.info, self.fonts.clone());
    }
    fn selection(&mut self, app: &App) {
        let panels = &app.state().panels;
        let select = self.get(SELECT);
        let changed = self.names.len() != panels.len()
            || self
                .names
                .iter()
                .zip(panels)
                .any(|((id, title), p)| *id != p.id || title != p.display_title());
        if changed {
            self.names = panels
                .iter()
                .map(|p| (p.id, p.display_title().to_owned()))
                .collect();
            unsafe {
                SendMessageW(select, WM_SETREDRAW, 0, 0);
                SendMessageW(select, CB_RESETCONTENT, 0, 0);
                for (id, name) in &self.names {
                    let dup = self
                        .names
                        .iter()
                        .filter(|(_, n)| n == name)
                        .nth(1)
                        .is_some();
                    let label = if dup {
                        format!("{name}  ·  #{id}")
                    } else {
                        name.clone()
                    };
                    SendMessageW(select, CB_ADDSTRING, 0, wide(&label).as_ptr() as _);
                }
                SendMessageW(select, WM_SETREDRAW, 1, 0);
                if self.page != APPEARANCE {
                    ShowWindow(select, SW_HIDE);
                }
                repaint(select);
            }
        }
        if !panels.iter().any(|p| p.id == self.selected) {
            self.selected = panels
                .iter()
                .find(|p| app.panels.get(&p.id).is_some_and(|p| p.shown))
                .or_else(|| panels.first())
                .map_or(0, |p| p.id);
            self.preview = None;
        }
        if let Some(i) = panels.iter().position(|p| p.id == self.selected) {
            unsafe {
                if SendMessageW(select, CB_GETDROPPEDSTATE, 0, 0) == 0
                    && SendMessageW(select, CB_GETCURSEL, 0, 0) != i as isize
                {
                    SendMessageW(select, CB_SETCURSEL, i, 0);
                }
            }
        }
    }
    pub fn apply_preview(&self, cfg: &mut Panel) {
        if let Some(p) = self.preview
            && p.panel == cfg.id
        {
            p.value.apply(cfg);
        }
    }
    pub fn previewing(&self) -> bool {
        self.preview.is_some()
    }
    pub fn valid_controls(&self) -> bool {
        self.controls
            .values()
            .all(|c| unsafe { IsWindow(c.h) != 0 })
    }
    // Keep visual state separate from the accessible label. Neither the
    // translated ON/OFF values nor user-selected menu names are state.
    fn switch(&mut self, info: &mut Info, id: usize, title: &str, on: bool) {
        let value = if on { t("开") } else { t("关") };
        self.label(id, format!("{title}   {value}"));
        info.switches.insert(id, (title.into(), on));
    }
    fn refresh(&mut self, app: &App) {
        self.selection(app);
        let s = app.state();
        let id = self.selected;
        let look = self
            .preview
            .map(|p| p.value)
            .or_else(|| s.panel(id).map(Look::from));
        let mut info = Info {
            page: self.page,
            look,
            shown: app.panels.get(&id).is_some_and(|p| p.shown),
            failed: app.panels.get(&id).is_some_and(|p| p.shown && p.failed),
            power: s.render.low_power,
            save_error: app.save_error,
            ..Default::default()
        };
        self.switch(
            &mut info,
            LOCAL_ACCESS,
            "CLI / MCP",
            app.control.connected(),
        );
        self.enable(LOCAL_ACCESS, !app.diagnostic);
        self.enable(6, app.session.can_undo());
        if self.page == APPEARANCE {
            let hex = self.get(HEX);
            info.hex_focus = unsafe { GetFocus() == hex };
            if self.color_draft != Some(id) {
                self.color_draft = None;
                color::sync(hex, look.map(|l| l.accent));
            } else {
                info.hex_invalid = color::read(hex).is_none();
            }
            if let Some(value) = look {
                let picker = self.get(COLOR);
                if palette::rgb(picker) != value.accent && unsafe { GetCapture() } != picker {
                    palette::set_rgb(picker, value.accent);
                }
                for ((id, _, _), n) in SLIDERS.into_iter().zip(value.values()) {
                    let n = if id == OPACITY && info.power { 100 } else { n };
                    let h = self.get(id);
                    unsafe {
                        if SendMessageW(h, TBM_GETPOS, 0, 0) != n as isize {
                            SendMessageW(h, TBM_SETPOS, 1, n as isize);
                        }
                    }
                }
            }
            self.enable(OPACITY, look.is_some() && !info.power);
            for id in [COLOR, HEX, RESET, APPLY, SIZE, RADIUS] {
                self.enable(id, look.is_some());
            }
        } else if self.page == SYSTEM {
            info.backend = backend_label(
                app.panels
                    .values()
                    .filter(|p| p.shown)
                    .map(|p| (p.failed, p.renderer.hardware(), p.renderer.failure())),
            );
            // The native material request runs in the next panel paint.
            // Recheck once even if Windows declines the request and the
            // renderer's status stays unchanged.
            info.requests_material =
                s.render.frosted && s.render.hardware_acceleration && !info.power;
            let activating =
                self.info.page == SYSTEM && !self.info.requests_material && info.requests_material;
            if activating {
                timer(app.owner, TIMER_SETTINGS, 180);
            }
            info.frosted = frosted::label(
                s.render.frosted,
                info.power,
                activating,
                app.panels
                    .values()
                    .filter(|p| p.shown && !p.failed)
                    .map(|p| (p.renderer.hardware(), p.frosted_applied())),
            );
            info.icon_key = app.hotkey;
            info.panel_key = app.toggle_key;
            info.desktop = app.desktop_status();
            for (cmd, title, on) in [
                (11, t("硬件加速"), s.render.hardware_acceleration),
                (13, t("深色面板"), s.render.dark),
                (FROSTED, t("毛玻璃"), s.render.frosted),
                (14, t("低功耗"), info.power),
                (15, t("登录时启动"), sirius_menu::starts()),
                (AUTO, t("启动时接管"), app.auto.enabled),
            ] {
                self.switch(&mut info, cmd, title, on);
            }
            let (mode, on) = if app.busy {
                (Some(t("正在应用…")), false)
            } else if sirius_menu::modern() {
                (Some(t("现代")), true)
            } else if sirius_menu::enabled() {
                (Some(t("经典")), true)
            } else {
                (None, false)
            };
            let menu = t("桌面右键菜单");
            let title = mode.map_or_else(|| menu.into(), |value| format!("{menu} · {value}"));
            self.switch(&mut info, 16, &title, on);
            self.label(
                17,
                if app.takeover.is_some() {
                    t("恢复并关闭接管")
                } else if app.auto.preparing() {
                    t("取消接管")
                } else {
                    t("立即接管…")
                }
                .into(),
            );
            self.enable(15, !app.busy);
            self.enable(16, !app.busy);
        } else {
            info.status = if let Some(e) = app.guard.error() {
                e.into()
            } else if app.guard.frozen() {
                t("显示配置变化中，暂停写入位置。").into()
            } else {
                t(sirius_platform::probe_host().reason()).into()
            };
            info.screens = app
                .topo
                .monitors
                .iter()
                .map(|m| {
                    format!(
                        "{} × {}   /   {:.1} Hz   /   {}%",
                        m.bounds.w,
                        m.bounds.h,
                        m.hz,
                        m.dpi * 100 / 96
                    )
                })
                .collect::<Vec<_>>()
                .join("        ");
        }
        let switch = self.info.page != self.page;
        // A switch label already invalidates its button. Publishing only
        // its state must not invalidate the entire form on every click.
        if info.switches != self.info.switches {
            self.info.switches.clone_from(&info.switches);
            self.publish();
        }
        if info != self.info {
            self.info = info;
            self.publish();
            if switch {
                for c in self.controls.values() {
                    let visible = c.page == 0 || c.page == self.page;
                    unsafe {
                        if (GetWindowLongW(c.h, GWL_STYLE) as u32 & WS_VISIBLE != 0) != visible {
                            if !visible && GetFocus() == c.h {
                                SetFocus(self.get(self.page));
                            }
                            ShowWindow(c.h, if visible { SW_SHOWNOACTIVATE } else { SW_HIDE });
                        }
                    }
                    if c.page == 0 {
                        repaint(c.h);
                    }
                }
            }
            repaint(self.h);
        }
    }
    pub fn key(&self, msg: &MSG) -> bool {
        if msg.message != WM_KEYDOWN
            || (msg.hwnd != self.h && unsafe { IsChild(self.h, msg.hwnd) } == 0)
        {
            return false;
        }
        if msg.hwnd == self.get(HEX) && color::handle_key(self, msg) {
            return true;
        }
        if msg.hwnd == self.get(HEX)
            && self.color_draft.is_some()
            && msg.wParam as u16 == VK_Z
            && key(VK_CONTROL)
        {
            return false;
        }
        if msg.wParam as u16 == VK_TAB && key(VK_CONTROL) && unsafe { GetCapture() }.is_null() {
            let delta = if key(VK_SHIFT) { 2 } else { 1 };
            let tab = APPEARANCE + (self.page - APPEARANCE + delta) % 3;
            unsafe {
                SetFocus(self.get(tab));
                SendMessageW(self.h, WM_COMMAND, tab, self.get(tab) as _);
            }
            return true;
        }
        match msg.wParam as u16 {
            VK_ESCAPE | VK_Z
                if self.preview.is_some()
                    && (msg.wParam as u16 == VK_ESCAPE || key(VK_CONTROL)) =>
            unsafe {
                SendMessageW(self.h, WM_COMMAND, CANCEL_PREVIEW, 0);
                SendMessageW(msg.hwnd, WM_CANCELMODE, 0, 0);
            },
            VK_ESCAPE if msg.hwnd == self.get(COLOR) && unsafe { GetCapture() } == msg.hwnd => {
                return false;
            }
            VK_ESCAPE
                if msg.hwnd == self.get(SELECT)
                    && unsafe { SendMessageW(msg.hwnd, CB_GETDROPPEDSTATE, 0, 0) } != 0 =>
            {
                return false;
            }
            VK_ESCAPE => post(self.h, WM_CLOSE, 0, 0),
            VK_Z if key(VK_CONTROL) => post(self.h, WM_COMMAND, 6, 0),
            VK_RETURN
                if self
                    .controls
                    .iter()
                    .any(|(&id, c)| c.h == msg.hwnd && !matches!(id, SELECT..=RADIUS)) =>
            unsafe {
                SendMessageW(msg.hwnd, BM_CLICK, 0, 0);
            },
            _ => return false,
        }
        true
    }
}

impl App {
    pub(super) fn reopen_settings(&mut self) {
        let Some(form) = self.settings.as_ref() else {
            return;
        };
        let selected = form.selected;
        self.close_settings();
        let mut form = match Settings::new() {
            Ok(form) => form,
            Err(e) => return error(&e),
        };
        form.page = SYSTEM;
        form.selected = selected;
        self.settings = Some(form);
        self.show_settings(true);
        if let Some(form) = &self.settings {
            unsafe {
                SetFocus(form.get(LANGUAGE));
            }
        }
    }

    fn language_menu(&mut self) {
        let Some(form) = self.settings.as_ref() else {
            return;
        };
        let selected = preference();
        let menu = Menu::new();
        for (i, choice) in language_options().enumerate() {
            let label = choice.map_or_else(|| t("跟随 Windows"), Language::name);
            menu.item(i + 1, label, true, selected == choice);
            if choice.is_none() {
                menu.line();
            }
        }
        if let Some(index) = menu.show(form.h).checked_sub(1)
            && let Some(chosen) = language_options().nth(index)
            && selected != chosen
        {
            self.change_language(chosen);
        }
    }
    pub fn show_settings(&mut self, open: bool) {
        let mut form = match self.settings.take().map(Ok).unwrap_or_else(Settings::new) {
            Ok(f) => f,
            Err(e) => return error(&e),
        };
        form.refresh(self);
        if open && !self.diagnostic {
            unsafe {
                if IsWindowVisible(form.h) == 0 || IsIconic(form.h) != 0 {
                    ShowWindow(form.h, SW_RESTORE);
                }
                SetForegroundWindow(form.h);
            }
        }
        self.settings = Some(form);
    }
    pub fn panel_settings(&mut self, id: Id) {
        self.cancel_look();
        if self.settings.is_none() {
            self.show_settings(false);
        }
        if let Some(form) = &mut self.settings {
            form.selected = id;
            form.page = APPEARANCE;
            self.show_settings(true);
        }
    }
    pub fn adapt_settings(&mut self) {
        if let Some(f) = &mut self.settings {
            f.resize(false);
        }
    }
    pub fn close_settings(&mut self) {
        self.cancel_look();
        self.settings = None;
    }
    pub(super) fn cancel_look(&mut self) {
        if let Some(s) = &mut self.settings {
            s.color_draft = None;
        }
        if let Some(p) = self.settings.as_mut().and_then(|s| s.preview.take())
            && let Some(cfg) = self.session.live.panel(p.panel)
            && let Some(canvas) = self.panels.get_mut(&p.panel)
        {
            Look::from(cfg).apply(&mut canvas.cfg);
            if canvas.shown {
                repaint(canvas.h);
            }
        }
    }
    fn adjust(&mut self, control: usize, n: u32, commit: bool) {
        let Some(s) = &self.settings else {
            return;
        };
        let id = s.selected;
        let Some(panel) = self.state().panel(id) else {
            return;
        };
        let mut value = Look::from(panel);
        value.set(control, n);
        let s = self.settings.as_mut().unwrap();
        if commit {
            self.cancel_look();
            self.panel_edit(id, |p| value.apply(p));
            self.show_settings(false);
        } else {
            s.preview = Some(Preview {
                panel: id,
                control,
                value,
            });
            if let Some(p) = self.panels.get_mut(&id) {
                value.apply(&mut p.cfg);
                if p.shown {
                    repaint(p.h);
                }
            }
            // During drag, only the edited canvas and its numeric label change.
            if s.info.look != Some(value) {
                if control == COLOR {
                    color::sync(s.get(HEX), Some(value.accent));
                }
                s.info.look = Some(value);
                s.publish();
                let index = (control.saturating_sub(OPACITY)) as i32;
                let [x, y, w, h] = if matches!(control, COLOR | HEX) {
                    [414, 176, 152, 46]
                } else {
                    [RIGHT + 194, SLIDER_TOP + index * SLIDER_STEP, 122, 32]
                };
                let rect = RECT {
                    left: s.fonts.scale(x),
                    top: s.fonts.scale(y),
                    right: s.fonts.scale(x + w),
                    bottom: s.fonts.scale(y + h),
                };
                unsafe {
                    InvalidateRect(s.h, &rect, 0);
                }
            }
        }
    }
    pub fn setting_event(&mut self, m: u32, w: usize, l: isize) {
        let Some(s) = &self.settings else {
            return;
        };
        let id = s.selected;
        if m == WM_HSCROLL {
            let Some((control, _, _)) = SLIDERS
                .into_iter()
                .find(|(id, _, _)| s.get(*id) == l as HWND)
            else {
                return;
            };
            if s.page != APPEARANCE || (control == OPACITY && self.state().render.low_power) {
                return;
            }
            let code = w as u16 as u32;
            let closing = matches!(code, TB_THUMBPOSITION | TB_ENDTRACK);
            if closing
                && !s
                    .preview
                    .is_some_and(|p| p.panel == id && p.control == control)
            {
                return;
            }
            let n = if matches!(code, TB_THUMBTRACK | TB_THUMBPOSITION) {
                (w >> 16) as u16 as u32
            } else {
                unsafe { SendMessageW(l as HWND, TBM_GETPOS, 0, 0) as u32 }
            };
            self.adjust(control, n, closing);
            return;
        }
        let (cmd, code) = (w & 0xffff, (w >> 16) as u16);
        if l != 0 && s.controls.get(&cmd).is_none_or(|c| c.h != l as HWND) {
            return;
        }
        if cmd == HEX && s.page == APPEARANCE && l != 0 {
            self.color_input(code as u32);
            return;
        }
        if cmd == COLOR && s.page == APPEARANCE {
            match code {
                palette::CANCEL => {
                    self.cancel_look();
                    self.show_settings(false);
                }
                palette::PREVIEW | palette::COMMIT => {
                    self.adjust(cmd, palette::rgb(s.get(COLOR)), code == palette::COMMIT)
                }
                _ => {}
            }
            return;
        }
        if cmd == SELECT && matches!(u32::from(code), CBN_SELCHANGE | CBN_CLOSEUP) {
            repaint(s.get(SELECT));
            if unsafe { SendMessageW(s.get(SELECT), CB_GETDROPPEDSTATE, 0, 0) } != 0 {
                return;
            }
            let i = unsafe { SendMessageW(s.get(SELECT), CB_GETCURSEL, 0, 0) } as usize;
            if let Some(&(selected, _)) = s.names.get(i) {
                self.cancel_look();
                self.settings.as_mut().unwrap().selected = selected;
                self.show_settings(false);
            }
            return;
        }
        if u32::from(code) != BN_CLICKED
            || (matches!(cmd, FROSTED | LANGUAGE) && (s.page != SYSTEM || l == 0))
        {
            return;
        }
        self.cancel_look();
        match cmd {
            APPEARANCE..=BACKUPS => self.settings.as_mut().unwrap().page = cmd,
            LANGUAGE if !self.diagnostic => self.language_menu(),
            FROSTED => self.edit(|s| s.render.frosted = !s.render.frosted),
            RESET => self.panel_edit(id, |p| {
                Look::from(&Panel::default()).apply(p);
                p.accent = Workspace::default_accent(&p.kind);
            }),
            APPLY => {
                if let Some(p) = self.state().panel(id) {
                    let look = Look::from(p);
                    if confirm(t(
                        "将当前面板的主题色、不透明度、图标大小和圆角应用到全部面板？这次操作可以撤销。",
                    )) {
                        self.edit(|s| {
                            for p in &mut s.panels {
                                look.apply(p)
                            }
                        });
                    }
                }
            }
            AUTO => self.toggle_auto(),
            LOCAL_ACCESS if l != 0 => self.toggle_access(),
            CANCEL_PREVIEW => {}
            6 | 10..=29 => self.command(cmd),
            _ => return,
        }
        if self.settings.is_some() {
            self.show_settings(false);
        }
    }
}

impl App {
    // Run only in the temporary diagnostic profile. This goes through the same
    // dispatch path as real native notifications, without sending system input.
    pub fn test_settings(&mut self, id: Id) -> Result<(), String> {
        self.panel_settings(id);
        let controls = |app: &App| {
            app.settings
                .as_ref()
                .unwrap()
                .controls
                .values()
                .map(|c| c.h)
                .collect::<Vec<_>>()
        };
        let initial = controls(self);
        let get = |app: &App, id| app.settings.as_ref().unwrap().get(id);
        let h = self.settings.as_ref().unwrap().h;
        let combo = get(self, SELECT);
        let validate = |app: &App, selected: Id| unsafe {
            let mut name = [0u16; 520];
            let len = GetWindowTextW(combo, name.as_mut_ptr(), name.len() as _);
            app.settings.as_ref().unwrap().selected == selected
                && len > 0
                && app.state().panel(selected).is_some_and(|p| {
                    p.display_title() == String::from_utf16_lossy(&name[..len as usize])
                })
        };
        for i in [0, 1] {
            unsafe {
                SendMessageW(combo, CB_SETCURSEL, i, 0);
            }
            self.event(Event(
                h,
                WM_COMMAND,
                SELECT | ((CBN_SELCHANGE as usize) << 16),
                combo as isize,
            ));
            if !validate(self, self.state().panels[i].id) {
                return Err("面板选择器名称未同步".into());
            }
        }
        self.panel_settings(id);
        if !validate(self, id) {
            return Err("面板菜单未选中来源分组".into());
        }
        let rev = self.revision;
        let epoch = self.epoch;
        let look = Look::from(self.state().panel(id).unwrap());
        #[cfg(test)]
        unsafe {
            ShowWindow(h, SW_SHOWNOACTIVATE);
            assert_ne!(IsWindowVisible(h), 0);
        }
        for tab in [APPEARANCE, SYSTEM, BACKUPS, APPEARANCE] {
            self.event(Event(h, WM_COMMAND, tab, get(self, tab) as _));
            #[cfg(test)]
            {
                let dir =
                    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/previews");
                std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
                unsafe {
                    UpdateWindow(h);
                }
                crate::capture::save(h, &dir.join(format!("settings-{tab}.bmp")))?;
            }
            if tab == SYSTEM {
                for _ in 0..2 {
                    let toggle = get(self, 13);
                    let previous = self.state().render.dark;
                    #[cfg(test)]
                    unsafe {
                        RedrawWindow(h, null(), NONE, RDW_UPDATENOW | RDW_ALLCHILDREN);
                        SendMessageW(toggle, BM_CLICK, 0, 0);
                        while let Some(event) = pop() {
                            self.event(event);
                        }
                    }
                    #[cfg(not(test))]
                    self.event(Event(h, WM_COMMAND, 13, toggle as _));
                    self.on_timer(TIMER_SETTINGS);
                    if previous == self.state().render.dark {
                        return Err("设置开关未响应".into());
                    }
                    #[cfg(test)]
                    unsafe {
                        // Neither the click nor the follow-up timer should invalidate the form.
                        if GetUpdateRect(h, std::ptr::null_mut(), 0) != 0 {
                            return Err("切换深色面板触发整窗重绘".into());
                        }
                    }
                }
            }
        }
        #[cfg(test)]
        unsafe {
            // Exercise actual notifications from the Win32 controls as well
            // as deterministic long pointer drags below.
            for (cmd, key) in [(RADIUS, VK_RIGHT), (COLOR, VK_DOWN)] {
                let child = get(self, cmd);
                let revision = self.revision;
                SendMessageW(child, WM_KEYDOWN, key as _, 0);
                while let Some(e) = pop() {
                    self.event(e);
                }
                if self.revision != revision || self.settings.as_ref().unwrap().preview.is_none() {
                    return Err(format!("控件 {cmd} 键盘预览失败"));
                }
                SendMessageW(child, WM_KEYUP, key as _, 0);
                while let Some(e) = pop() {
                    self.event(e);
                }
                if self.revision != revision + 1 {
                    return Err(format!("控件 {cmd} 键盘提交失败"));
                }
                self.command(6);
                self.show_settings(false);
            }
            ShowWindow(h, SW_HIDE);
        }
        if controls(self) != initial || self.epoch != epoch || unsafe { IsWindowVisible(h) } != 0 {
            return Err("设置刷新重建了控件、重扫了目录或显示了诊断窗口".into());
        }
        if self.revision != rev + if cfg!(test) { 6 } else { 2 } {
            return Err("设置开关或键盘写入次数不符".into());
        }
        let before_drags = self.revision;
        let slider = |app: &mut App, cmd, n: usize, code: u32| {
            let slider = get(app, cmd);
            unsafe {
                SendMessageW(slider, TBM_SETPOS, 1, n as isize);
            }
            app.event(Event(h, WM_HSCROLL, (n << 16) | code as usize, slider as _));
        };
        for (i, (cmd, n)) in [(OPACITY, 76), (SIZE, 91), (RADIUS, 21)]
            .into_iter()
            .enumerate()
        {
            let before = self.revision;
            for step in (n - 4)..=n {
                slider(self, cmd, step, TB_THUMBTRACK);
            }
            self.sync();
            self.on_timer(TIMER_SETTINGS);
            if self.revision != before || Look::from(&self.panels[&id].cfg).values()[i] != n as u32
            {
                return Err("预览被刷新覆盖或提前写盘".into());
            }
            slider(self, cmd, n, TB_THUMBPOSITION);
            slider(self, cmd, n, TB_ENDTRACK);
            if self.revision != before + 1
                || Look::from(self.state().panel(id).unwrap()).values()[i] != n as u32
            {
                return Err("滑条未按单次手势提交".into());
            }
        }
        // An end notification that arrives after Escape must not write the old value.
        let saved = self.revision;
        slider(self, RADIUS, 60, TB_THUMBTRACK);
        self.event(Event(h, WM_COMMAND, CANCEL_PREVIEW, 0));
        slider(self, RADIUS, 60, TB_THUMBPOSITION);
        self.show_settings(false);
        if self.revision != saved || self.panels[&id].cfg.radius != 21 {
            return Err("取消滑动后仍写入外观".into());
        }
        let picker = get(self, COLOR);
        let event = |code: u16| Event(h, WM_COMMAND, COLOR | ((code as usize) << 16), picker as _);
        for code in [palette::CANCEL, palette::COMMIT] {
            palette::set_rgb(picker, 0x51cc88);
            self.event(event(palette::PREVIEW));
            if self.panels[&id].cfg.accent != 0x51cc88
                || self.state().panel(id).unwrap().accent != look.accent
            {
                return Err("主题色未独立预览".into());
            }
            self.event(event(code));
            if code == palette::CANCEL && self.panels[&id].cfg.accent != look.accent {
                return Err("主题色取消未还原".into());
            }
        }
        if self.revision != before_drags + 4
            || self.epoch != epoch
            || self.state().panel(id).unwrap().accent != 0x51cc88
        {
            return Err("更改外观重复写入、重扫目录或未提交".into());
        }
        for _ in 0..6 {
            self.command(6);
        }
        self.show_settings(false);
        if look != Look::from(&self.panels[&id].cfg)
            || initial != controls(self)
            || self.epoch != epoch
        {
            return Err("设置撤销未还原或控件被重建".into());
        }
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn language_picker_starts_with_windows_and_includes_all_native_names() {
        let mut choices = language_options();
        assert_eq!(choices.next(), Some(None));
        assert_eq!(
            choices.flatten().map(Language::name).collect::<Vec<_>>(),
            [
                "简体中文",
                "English",
                "繁體中文",
                "日本語",
                "Français",
                "Deutsch",
                "Español",
                "العربية"
            ]
        );
        for language in Language::ALL {
            for label in ["偏好与系统", "语言", "跟随 Windows"] {
                let translation = sirius_i18n::translate(language, label);
                assert!(!translation.is_empty());
                if language != Language::ZhCn {
                    assert_ne!(translation, label);
                }
            }
        }
    }

    #[test]
    #[ignore = "Requires native controls on a private non-input desktop"]
    fn private_settings_languages() -> Result<(), String> {
        crate::isolated::IsolatedDesktop::create()?.run(|| {
            let root = tempfile::tempdir().map_err(|e| e.to_string())?;
            let desktop = root.path().join("desktop");
            std::fs::create_dir(&desktop).map_err(|e| e.to_string())?;
            let mut app = diagnostic::make_app(root.path().join("profile"), &desktop)?;
            // Deliberately use existing message IDs as user-entered names.
            // A custom group and a renamed built-in must both survive switching.
            let live = Arc::make_mut(&mut app.session.live);
            live.panels[1].title = "偏好与系统".into();
            let selected = live.add("语言".into(), Kind::Virtual);
            let baseline = app.session.live.clone();
            // Exercise the available shortcut captions without registering
            // global hotkeys or creating a live tray on this desktop.
            app.hotkey = true;
            app.toggle_key = true;
            app.panel_settings(selected);
            let label = |h: HWND| {
                let mut buf = [0u16; 256];
                let n = unsafe { GetWindowTextW(h, buf.as_mut_ptr(), buf.len() as _) };
                String::from_utf16_lossy(&buf[..n as usize])
            };
            for lang in Language::ALL {
                // Never call set_preference or modify desktop integration from a test.
                sirius_i18n::with_language(lang, || -> Result<(), String> {
                    app.reopen_settings();
                    let form = app.settings.as_ref().unwrap();
                    assert!(form.valid_controls());
                    assert_eq!(form.page, SYSTEM);
                    assert_eq!(form.selected, selected);
                    assert_eq!(label(form.h), t("Sirius Workspace  ·  设置"));
                    assert_eq!(label(form.get(SYSTEM)), t("偏好与系统"));
                    assert_eq!(label(form.get(BACKUPS)), t("布局与备份"));
                    assert_eq!(label(form.get(APPEARANCE)), t("面板外观"));
                    assert_eq!(
                        label(form.get(LANGUAGE)),
                        format!("{} · {}", t("语言"), lang.name())
                    );
                    assert!(form.info.switches[&11].1);
                    assert!(!form.info.switches[&FROSTED].1);
                    assert_eq!(form.names[0].1, t(&baseline.panels[0].title));
                    assert_eq!(form.names[1].1, "偏好与系统");
                    assert_eq!(form.names.last().unwrap().1, "语言");
                    assert_eq!(label(form.get(SELECT)), "语言");
                    // Paint each page into an isolated memory DC, never the desktop.
                    for page in [SYSTEM, APPEARANCE, BACKUPS] {
                        app.settings.as_mut().unwrap().page = page;
                        app.show_settings(false);
                        let form = app.settings.as_ref().unwrap();
                        assert_eq!(form.info.page, page);
                        assert_eq!(form.info.icon_key, page == SYSTEM);
                        assert_eq!(form.info.panel_key, page == SYSTEM);
                        for (&id, c) in &form.controls {
                            let visible =
                                unsafe { GetWindowLongW(c.h, GWL_STYLE) as u32 & WS_VISIBLE != 0 };
                            assert_eq!(visible, c.page == 0 || c.page == page, "control {id}");
                            if visible {
                                let [x, y, width, height] = c.rect;
                                assert!(
                                    x >= 0 && x + width <= WIDTH && y >= 0 && y + height <= HEIGHT,
                                    "control {id}"
                                );
                            }
                        }
                        let preview = if std::env::var_os("SIRIUS_SETTINGS_PREVIEW")
                            .is_some_and(|s| s == "1")
                        {
                            let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                                .join("../../target/previews");
                            std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
                            dir.join(format!("settings-{}-{page}.bmp", lang.code()))
                        } else {
                            root.path().join("preview.bmp")
                        };
                        crate::capture::save(form.h, &preview)?;
                    }
                    assert_eq!(app.state(), &*baseline);
                    assert_eq!((app.revision, app.epoch), (0, 0));
                    assert!(!app.session.can_undo());
                    Ok(())
                })?;
            }
            app.close_settings();
            app.shutdown()
        })
    }

    #[test]
    fn backend_report_does_not_count_unpainted_windows() {
        let pending = (true, false, Some("设备不可用"));
        let fallback = (false, false, Some("硬件切换失败"));
        let active = (false, true, None);
        assert_eq!(backend_label(std::iter::empty()), "等待显示面板");
        assert_eq!(
            backend_label([pending].into_iter()),
            "1 个面板等待重试    设备不可用"
        );
        assert_eq!(
            backend_label([fallback, pending, active].into_iter()),
            "当前使用 GPU 1 · CPU 1 · 1 个面板等待重试    设备不可用"
        );
        assert!(backend_label([active, fallback].into_iter()).contains("硬件切换失败"));
        assert_eq!(backend_label([active].into_iter()), "当前使用 GPU 硬件加速");
    }
    #[test]
    fn percent_round_trip_and_other_fields_unchanged() {
        let mut look = Look::from(&Panel::default());
        for v in 25..=100 {
            look.set(OPACITY, v);
            assert_eq!(look.percent(), v);
        }
        for n in 64..=255 {
            look.opacity = n;
            look.set(OPACITY, look.percent());
            look.set(COLOR, 0x8b10ff);
            assert_eq!(look.opacity, n);
        }
    }

    #[test]
    #[ignore = "Requires a Windows graphics session. Also writes offscreen previews under target."]
    fn offscreen_settings() {
        crate::capture::IsolatedDesktop::new()
            .run(|| diagnostic::run(false))
            .unwrap();
    }
}
