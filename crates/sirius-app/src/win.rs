//! Win32 message routing. Never expose a mutable Rust reference to a window
//! procedure. COM, menus and modal dialogs can enter a nested message loop.
use std::{
    cell::RefCell,
    collections::VecDeque,
    ffi::OsString,
    os::windows::ffi::OsStringExt,
    path::PathBuf,
    ptr::{null, null_mut},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};
use windows::Win32::{
    System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree},
    UI::Shell as shell,
};
pub use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::LibraryLoader::GetModuleHandleW,
    UI::{HiDpi::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};
use windows_sys::core::w;
pub const WM_MOUSELEAVE: u32 = 0x2A3;
pub const WAKE: u32 = WM_APP + 1;
pub const TRAY: u32 = WM_APP + 2;
pub const FRAME: u32 = WM_APP + 3;
pub const ICONS: u32 = WM_APP + 4;
pub const DESKTOP_RETURN: u32 = WM_APP + 6;
pub const FORWARD: u32 = WM_APP + 7;
pub const WHEEL_PAINT: u32 = WM_APP + 8;
pub const LOWER_PANELS: u32 = WM_APP + 9;
pub const DESKTOP_REFRESH: u32 = WM_APP + 10;
pub const OWNER: *const u16 = w!("SiriusWorkspace.Broker.v1");
pub const PANEL: *const u16 = w!("SiriusWorkspace.Panel.v1");
pub const DRAG_IMAGE: *const u16 = w!("SiriusWorkspace.DragImage.v1");
pub const SETTINGS: *const u16 = w!("SiriusWorkspace.Settings.v1");
pub const TITLE: *const u16 = w!("Sirius Workspace");
pub const NONE: HWND = null_mut();
pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
pub fn error(s: &str) {
    unsafe {
        MessageBoxW(
            NONE,
            wide(s).as_ptr(),
            TITLE,
            MB_OK
                | MB_ICONWARNING
                | MB_SETFOREGROUND
                | if sirius_i18n::current() == sirius_i18n::Language::Ar {
                    MB_RTLREADING | MB_RIGHT
                } else {
                    0
                },
        );
    }
}
pub fn confirm(s: &str) -> bool {
    unsafe {
        MessageBoxW(
            NONE,
            wide(s).as_ptr(),
            TITLE,
            MB_YESNO
                | MB_ICONQUESTION
                | MB_DEFBUTTON2
                | MB_SETFOREGROUND
                | if sirius_i18n::current() == sirius_i18n::Language::Ar {
                    MB_RTLREADING | MB_RIGHT
                } else {
                    0
                },
        ) == IDYES
    }
}
pub fn key(k: VIRTUAL_KEY) -> bool {
    unsafe { GetKeyState(k as i32) < 0 }
}
pub fn cursor() -> POINT {
    unsafe {
        let mut p = POINT::default();
        GetCursorPos(&mut p);
        p
    }
}
pub fn point(l: LPARAM) -> (i32, i32) {
    (l as i16 as i32, (l >> 16) as i16 as i32)
}
pub fn repaint(h: HWND) {
    unsafe {
        InvalidateRect(h, null(), 0);
    }
}
pub fn post(h: HWND, m: u32, w: usize, l: isize) {
    unsafe {
        PostMessageW(h, m, w, l);
    }
}
pub fn timer(h: HWND, id: usize, ms: u32) {
    unsafe {
        SetTimer(h, id, ms, None);
    }
}
pub fn icon() -> HICON {
    unsafe { LoadIconW(GetModuleHandleW(null()), 101usize as _) }
}
pub fn native(h: HWND) -> windows::Win32::Foundation::HWND {
    windows::Win32::Foundation::HWND(h)
}

#[derive(Clone, Copy)]
pub struct Event(pub HWND, pub u32, pub usize, pub isize);
thread_local! {static QUEUE:RefCell<VecDeque<Event>>=const{RefCell::new(VecDeque::new())};}
pub fn pop() -> Option<Event> {
    QUEUE.with_borrow_mut(|q| q.pop_front())
}
/// Nested menu and dialog loops can dispatch display broadcasts before the
/// outer loop gets a chance to freeze layout writes. Leave the queue intact.
pub(crate) fn pending_display_change(owner: HWND, is_panel: impl Fn(HWND) -> bool) -> bool {
    QUEUE.with_borrow(|events| {
        events.iter().any(|&Event(h, m, ..)| match m {
            WM_DISPLAYCHANGE | WM_SETTINGCHANGE | WM_POWERBROADCAST => h == owner,
            WM_DPICHANGED => h == owner || is_panel(h),
            _ => false,
        })
    })
}

#[test]
fn pending_display_change_observes_only_deferred_environment_events_on_this_thread() {
    let owner: HWND = std::ptr::without_provenance_mut(100);
    let panel: HWND = std::ptr::without_provenance_mut(101);
    let dialog: HWND = std::ptr::without_provenance_mut(102);
    let pending = || pending_display_change(owner, |h| h == panel);
    let post = |h, msg| QUEUE.with_borrow_mut(|q| q.push_back(Event(h, msg, 0, 0)));
    post(dialog, WM_DPICHANGED);
    post(owner, WAKE);
    post(panel, WM_DISPLAYCHANGE);
    assert!(!pending());
    for (h, msg) in [
        (owner, WM_DISPLAYCHANGE),
        (owner, WM_SETTINGCHANGE),
        (owner, WM_POWERBROADCAST),
        (owner, WM_DPICHANGED),
        (panel, WM_DPICHANGED),
    ] {
        post(h, msg);
        assert!(pending());
        let Event(window, message, ..) = QUEUE.with_borrow_mut(|q| q.pop_back().unwrap());
        assert_eq!((window, message), (h, msg));
    }
    assert!(!pending());
    assert_eq!(pop().unwrap().1, WM_DPICHANGED);
    assert_eq!(pop().unwrap().1, WAKE);
    assert_eq!(pop().unwrap().1, WM_DISPLAYCHANGE);
}

#[test]
fn wm_endsession_runs_cleanup_synchronously_before_returning() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    let marker = root.join("recovery/session.lock");
    let (store, loaded) = sirius_storage::Store::<crate::model::Session>::open(root.clone()).unwrap();
    assert!(!loaded.unclean && marker.exists());
    let (sink, _rx) = crate::jobs::Sink::new(NONE);
    let writer = crate::jobs::Writer::new(store, sink);
    let shutdown = writer.shutdown_handle();
    let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let count = calls.clone();
    let guard = SessionEndGuard::register(move || {
        count.fetch_add(1, Ordering::AcqRel);
        shutdown
            .close_with_log(Some(("exit", serde_json::json!({"reason": "session_end"}))))
            .unwrap();
    });
    let owner: HWND = std::ptr::without_provenance_mut(200);
    let panel: HWND = std::ptr::without_provenance_mut(201);
    assert_eq!(unsafe { wnd(owner, WM_QUERYENDSESSION, 0, 0) }, 1);
    assert_eq!(unsafe { wnd(owner, WM_ENDSESSION, 0, 0) }, 0);
    assert!(!guard.triggered() && marker.exists());
    // Windows may terminate the process immediately once WM_ENDSESSION(1) returns.
    assert_eq!(unsafe { wnd(owner, WM_ENDSESSION, 1, 0) }, 0);
    assert!(guard.triggered());
    assert_eq!(calls.load(Ordering::Acquire), 1);
    assert!(!marker.exists(), "session.lock must be removed before WM_ENDSESSION returns");
    // Subsequent top-level windows receiving WM_ENDSESSION must be idempotent.
    assert_eq!(unsafe { wnd(panel, WM_ENDSESSION, 1, 0) }, 0);
    assert_eq!(calls.load(Ordering::Acquire), 1);
    writer.close().unwrap();
    drop(guard);
    while pop().is_some() {}
    let (reopened, next) = sirius_storage::Store::<crate::model::Session>::open(root).unwrap();
    assert!(!next.unclean && !next.recovered);
    reopened.close().unwrap();
}

#[test]
fn desktop_refresh_messages_coalesce_in_queue() {
    while pop().is_some() {}
    let owner: HWND = std::ptr::without_provenance_mut(300);
    for _ in 0..4 {
        assert_eq!(unsafe { wnd(owner, DESKTOP_REFRESH, 0, 0) }, 0);
    }
    let first = pop().expect("queued desktop refresh");
    assert_eq!((first.0, first.1), (owner, DESKTOP_REFRESH));
    assert!(pop().is_none(), "consecutive DESKTOP_REFRESH must coalesce");
}

struct SessionEnd {
    task: Mutex<Option<Box<dyn FnOnce() + Send>>>,
    done: AtomicBool,
}
static SESSION_END: Mutex<Option<Arc<SessionEnd>>> = Mutex::new(None);

pub struct SessionEndGuard(Arc<SessionEnd>);
impl SessionEndGuard {
    pub fn register(task: impl FnOnce() + Send + 'static) -> Self {
        let entry = Arc::new(SessionEnd {
            task: Mutex::new(Some(Box::new(task))),
            done: AtomicBool::new(false),
        });
        *SESSION_END.lock().unwrap_or_else(|e| e.into_inner()) = Some(entry.clone());
        Self(entry)
    }
    pub fn triggered(&self) -> bool {
        self.0.done.load(Ordering::Acquire)
    }
}
impl Drop for SessionEndGuard {
    fn drop(&mut self) {
        let mut slot = SESSION_END.lock().unwrap_or_else(|e| e.into_inner());
        if slot.as_ref().is_some_and(|cur| Arc::ptr_eq(cur, &self.0)) {
            *slot = None;
        }
    }
}

/// Run synchronously before returning from WM_ENDSESSION(wParam != 0).
/// Windows may terminate the process immediately once WM_ENDSESSION returns.
pub(crate) fn finish_session_end() {
    let entry = SESSION_END
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    if let Some(entry) = entry {
        let mut guard = entry.task.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(task) = guard.take() {
            task();
            entry.done.store(true, Ordering::Release);
        }
    }
}

pub(crate) unsafe extern "system" fn wnd(h: HWND, m: u32, w: usize, l: isize) -> LRESULT {
    unsafe {
        match m {
            WM_ACTIVATE if w as u16 == WA_CLICKACTIVE as u16 => {
                // Let Windows assign keyboard focus normally. Undo any
                // implicit raise only after the click has been dispatched.
                post(h, LOWER_PANELS, 0, 0);
                return DefWindowProcW(h, m, w, l);
            }
            WM_PAINT if GetWindowLongW(h, GWL_EXSTYLE) as u32 & WS_EX_LAYERED != 0 => {
                ValidateRect(h, null());
            }
            WM_DISPLAYCHANGE
            | WM_SETTINGCHANGE
            | WM_POWERBROADCAST
            | WM_THEMECHANGED
            | WM_DWMCOMPOSITIONCHANGED
            | WM_DPICHANGED
            | WM_CLOSE
            | WM_LBUTTONDOWN
            | WM_LBUTTONUP
            | WM_LBUTTONDBLCLK
            | WM_RBUTTONDOWN
            | WM_RBUTTONDBLCLK
            | WM_RBUTTONUP
            | WM_MOUSEMOVE
            | WM_MOUSEWHEEL
            | WM_CAPTURECHANGED
            | WM_KEYDOWN
            | WM_CHAR
            | WM_HSCROLL
            | WM_COMMAND
            | WM_HOTKEY
            | WM_TIMER
            | WM_CANCELMODE
            | WM_KILLFOCUS
            | WM_CONTEXTMENU
            | WM_MOUSELEAVE
            | FRAME
            | WHEEL_PAINT
            | ICONS
            | DESKTOP_RETURN
            | LOWER_PANELS
            | DESKTOP_REFRESH
            | FORWARD
            | WAKE
            | 0xC000..=0xFFFF => {}
            WM_ENDSESSION => {
                if w != 0 {
                    finish_session_end();
                    QUEUE.with_borrow_mut(|q| q.push_back(Event(h, m, w, l)));
                    if InSendMessage() != 0 {
                        post(h, WM_NULL, 0, 0);
                    }
                }
                return 0;
            }
            WM_QUERYENDSESSION => return 1,
            _ => return DefWindowProcW(h, m, w, l),
        }
        QUEUE.with_borrow_mut(|q| {
            if matches!(m, WM_MOUSEMOVE | ICONS | WM_PAINT | WAKE | DESKTOP_REFRESH)
                && q.back().is_some_and(|e| e.0 == h && e.1 == m)
            {
                q.pop_back();
            }
            q.push_back(Event(h, m, w, l));
        });
        // Sent broadcasts can enter this procedure inside GetMessage without
        // putting a message on the queue. Wake the deferred dispatcher too.
        if InSendMessage() != 0 {
            post(h, WM_NULL, 0, 0);
        }
        if m == WM_POWERBROADCAST { 1 } else { 0 }
    }
}

pub fn register() -> Result<(), String> {
    // Window classes belong to the process. Independent GUI threads on
    // non-input desktops create their own windows using these same classes.
    static CLASSES: std::sync::OnceLock<Result<(), String>> = std::sync::OnceLock::new();
    CLASSES.get_or_init(register_classes).clone()
}

unsafe extern "system" fn drag_image_proc(h: HWND, m: u32, w: usize, l: isize) -> LRESULT {
    // A preview is never an input target. In particular its DPI broadcasts
    // must not be routed into a panel's drag cancellation path.
    match m {
        WM_NCHITTEST => HTTRANSPARENT as LRESULT,
        WM_MOUSEACTIVATE => MA_NOACTIVATE as LRESULT,
        _ => unsafe { DefWindowProcW(h, m, w, l) },
    }
}

fn register_classes() -> Result<(), String> {
    unsafe {
        for class in [OWNER, PANEL, SETTINGS, crate::settings::CLASS, DRAG_IMAGE] {
            let wc = WNDCLASSW {
                style: CS_DBLCLKS,
                lpfnWndProc: Some(if class == crate::settings::CLASS {
                    crate::settings::window_proc
                } else if class == DRAG_IMAGE {
                    drag_image_proc
                } else {
                    wnd
                }),
                hInstance: GetModuleHandleW(null()),
                hIcon: icon(),
                hCursor: LoadCursorW(NONE, IDC_ARROW),
                lpszClassName: class,
                hbrBackground: if class == SETTINGS {
                    GetSysColorBrush(COLOR_BTNFACE)
                } else {
                    NONE
                },
                ..Default::default()
            };
            if RegisterClassW(&wc) == 0 {
                return Err(std::io::Error::last_os_error().to_string());
            }
        }
        Ok(())
    }
}
pub fn window(class: *const u16, style: u32, ex: u32) -> Result<HWND, String> {
    unsafe {
        let h = CreateWindowExW(
            ex,
            class,
            TITLE,
            style,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            320,
            240,
            NONE,
            NONE,
            GetModuleHandleW(null()),
            null(),
        );
        if h.is_null() {
            return Err(std::io::Error::last_os_error().to_string());
        }
        Ok(h)
    }
}

pub struct Menu(HMENU);
impl Menu {
    pub fn new() -> Self {
        unsafe { Self(CreatePopupMenu()) }
    }
    pub fn item(&self, id: usize, label: &str, enabled: bool, checked: bool) {
        let flags =
            if enabled { MF_STRING } else { MF_GRAYED } | if checked { MF_CHECKED } else { 0 };
        unsafe {
            AppendMenuW(self.0, flags, id, wide(&label.replace('&', "&&")).as_ptr());
        }
    }
    pub fn add(&self, id: usize, label: &str) {
        self.item(id, label, true, false);
    }
    pub fn line(&self) {
        unsafe {
            AppendMenuW(self.0, MF_SEPARATOR, 0, null());
        }
    }
    pub fn sub(&self, label: &str, menu: Menu) {
        if unsafe { AppendMenuW(self.0, MF_POPUP, menu.0 as _, wide(label).as_ptr()) } != 0 {
            std::mem::forget(menu);
        }
    }
    pub fn show(&self, h: HWND) -> usize {
        self.track(h, 0)
    }
    pub fn show_fast(&self, h: HWND) -> usize {
        self.track(h, TPM_NOANIMATION)
    }
    fn track(&self, h: HWND, extra: u32) -> usize {
        let p = cursor();
        let extra = extra
            | if sirius_i18n::current() == sirius_i18n::Language::Ar {
                TPM_LAYOUTRTL
            } else {
                0
            };
        unsafe {
            SetForegroundWindow(h);
            let id = TrackPopupMenu(
                self.0,
                TPM_RIGHTBUTTON | TPM_RETURNCMD | TPM_NONOTIFY | extra,
                p.x,
                p.y,
                0,
                h,
                null(),
            );
            PostMessageW(h, WM_NULL, 0, 0);
            id as usize
        }
    }
}
impl Drop for Menu {
    fn drop(&mut self) {
        unsafe {
            DestroyMenu(self.0);
        }
    }
}

pub fn pick(folder: bool) -> Option<PathBuf> {
    unsafe {
        let dialog: shell::IFileOpenDialog =
            CoCreateInstance(&shell::FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let mut options =
            dialog.GetOptions().ok()? | shell::FOS_FORCEFILESYSTEM | shell::FOS_NOCHANGEDIR;
        if folder {
            options |= shell::FOS_PICKFOLDERS;
        }
        dialog.SetOptions(options).ok()?;
        dialog.Show(None).ok()?;
        let raw = dialog
            .GetResult()
            .ok()?
            .GetDisplayName(shell::SIGDN_FILESYSPATH)
            .ok()?;
        let path = OsString::from_wide(raw.as_wide());
        CoTaskMemFree(Some(raw.0.cast()));
        Some(path.into())
    }
}

pub struct Form {
    pub h: HWND,
    pub dpi: i32,
    font: HFONT,
    pub controls: Vec<HWND>,
}
impl Form {
    pub fn new(title: &str, width: i32, height: i32) -> Result<Self, String> {
        unsafe {
            let h = window(
                SETTINGS,
                WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX,
                WS_EX_CONTROLPARENT
                    | if sirius_i18n::current() == sirius_i18n::Language::Ar {
                        WS_EX_LAYOUTRTL | WS_EX_RTLREADING
                    } else {
                        0
                    },
            )?;
            SetWindowTextW(h, wide(title).as_ptr());
            let mut area = RECT::default();
            SystemParametersInfoW(SPI_GETWORKAREA, 0, (&raw mut area).cast(), 0);
            let dpi = form_dpi(h, area, width, height);
            let (w, hgt) = (width * dpi / 96, height * dpi / 96);
            SetWindowPos(
                h,
                HWND_TOP,
                (area.left + area.right - w) / 2,
                (area.top + area.bottom - hgt) / 2,
                w,
                hgt,
                SWP_NOACTIVATE,
            );
            let font = CreateFontW(
                -15 * dpi / 96,
                0,
                0,
                0,
                400,
                0,
                0,
                0,
                DEFAULT_CHARSET as u32,
                0,
                0,
                CLEARTYPE_QUALITY as u32,
                0,
                match sirius_i18n::current() {
                    sirius_i18n::Language::ZhCn => w!("Microsoft YaHei UI"),
                    sirius_i18n::Language::ZhTw => w!("Microsoft JhengHei UI"),
                    sirius_i18n::Language::Ja => w!("Yu Gothic UI"),
                    _ => w!("Segoe UI"),
                },
            );
            Ok(Self {
                h,
                dpi,
                font,
                controls: vec![],
            })
        }
    }
    pub fn control(
        &mut self,
        kind: *const u16,
        text: &str,
        id: usize,
        style: u32,
        rect: [i32; 4],
    ) -> HWND {
        let [x, y, width, height] = rect.map(|v| v * self.dpi / 96);
        unsafe {
            let h = CreateWindowExW(
                0,
                kind,
                wide(text).as_ptr(),
                WS_CHILD | WS_VISIBLE | style,
                x,
                y,
                width,
                height,
                self.h,
                id as _,
                GetModuleHandleW(null()),
                null(),
            );
            SendMessageW(h, WM_SETFONT, self.font as _, 1);
            self.controls.push(h);
            h
        }
    }
    pub fn button(&mut self, id: usize, text: &str, rect: [i32; 4]) {
        self.control(w!("BUTTON"), text, id, WS_TABSTOP, rect);
    }
    pub fn label(&mut self, text: &str, rect: [i32; 4]) {
        self.control(w!("STATIC"), text, 0, 0x80, rect);
    }
    pub fn show(&self) {
        unsafe {
            ShowWindow(self.h, SW_RESTORE);
            SetForegroundWindow(self.h);
        }
    }
}
fn form_dpi(h: HWND, area: RECT, width: i32, height: i32) -> i32 {
    let native = unsafe { GetDpiForWindow(h) } as i32;
    let fit = ((area.right - area.left) * 96 / width).min((area.bottom - area.top) * 96 / height);
    native.min(fit).max(72)
}
impl Drop for Form {
    fn drop(&mut self) {
        unsafe {
            DestroyWindow(self.h);
            DeleteObject(self.font);
        }
    }
}
/// A scrollable, read-only local review. Enter never authorizes an operation.
pub fn details(title: &str, body: &str, approval: bool) -> bool {
    review(title, body, approval.then_some(sirius_i18n::t("确认移动")))
}
pub fn review(title: &str, body: &str, accept: Option<&str>) -> bool {
    let (form, edit) = match review_form(title, body, accept) {
        Ok(value) => value,
        Err(reason) => {
            error(&reason);
            return false;
        }
    };
    review_reply(form, edit, accept.is_some())
}
fn review_form(title: &str, body: &str, accept: Option<&str>) -> Result<(Form, HWND), String> {
    let approval = accept.is_some();
    let height = if approval { 522 } else { 208 };
    let mut form = Form::new(title, 724, height)?;
    let display = body.replace('\n', "\r\n");
    let edit = form.control(
        w!("EDIT"),
        &display,
        99,
        WS_BORDER | WS_TABSTOP | WS_VSCROLL | (ES_READONLY | ES_MULTILINE | ES_AUTOVSCROLL) as u32,
        [18, 16, 668, height - 134],
    );
    if edit.is_null()
        || (approval
            && unsafe { GetWindowTextLengthW(edit) } as usize != display.encode_utf16().count())
    {
        return Err(sirius_i18n::t("无法完整显示待确认内容，请缩小范围后重试。").into());
    }
    form.button(
        2,
        if approval {
            sirius_i18n::t("取消")
        } else {
            sirius_i18n::t("关闭")
        },
        [566, height - 100, 120, 34],
    );
    if let Some(label) = accept {
        form.button(1, label, [310, height - 100, 242, 34]);
    }
    if form.controls.iter().any(|h| h.is_null()) {
        return Err(sirius_i18n::t("无法创建确认控件。").into());
    }
    Ok((form, edit))
}

fn review_reply(form: Form, edit: HWND, approval: bool) -> bool {
    form.show();
    unsafe {
        SetFocus(edit);
        if !approval {
            SendMessageW(edit, 0xb1, 0, -1);
        }
        let mut msg = MSG::default();
        loop {
            if GetMessageW(&mut msg, NONE, 0, 0) <= 0 {
                PostQuitMessage(0);
                return false;
            }
            if msg.message == WM_KEYDOWN && msg.wParam == VK_ESCAPE as usize {
                return false;
            }
            if msg.message == WM_KEYDOWN && msg.wParam == VK_RETURN as usize {
                continue;
            }
            if IsDialogMessageW(form.h, &msg) == 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            let mut done = None;
            QUEUE.with_borrow_mut(|q| {
                q.retain(|e| {
                    if e.0 != form.h {
                        return true;
                    }
                    if e.1 == WM_CLOSE || e.1 == WM_COMMAND && e.2 == 2 {
                        done = Some(false)
                    }
                    if approval
                        && e.1 == WM_COMMAND
                        && e.2 == 1
                        && e.3 != 0
                        && e.3 as HWND == GetDlgItem(form.h, 1)
                    {
                        done = Some(true)
                    }
                    false
                })
            });
            if let Some(v) = done {
                return v;
            }
        }
    }
}

#[test]
#[ignore = "Native read-only review and buttons on a non-input desktop"]
fn isolated_workflow_and_move_review() -> Result<(), String> {
    crate::isolated::IsolatedDesktop::create()?.run(|| {
        register()?;
        for caption in ["套用模板", "确认移动"] {
            // Include multi-line Unicode and a body above 32K. Compare the
            // native edit control with the complete proposed review.
            let text = "开发项目 🌟\n第二行\n".repeat(3200);
            for accept in [false, true] {
                let (form, edit) = review_form("测试", &text, Some(caption))?;
                let expected = text.replace('\n', "\r\n");
                let read = |h: HWND| unsafe {
                    let n = GetWindowTextLengthW(h);
                    let mut buf = vec![0u16; n as usize + 1];
                    let length = GetWindowTextW(h, buf.as_mut_ptr(), n + 1);
                    String::from_utf16(&buf[..length as usize]).unwrap()
                };
                assert_eq!(read(edit), expected);
                let ok = unsafe { GetDlgItem(form.h, 1) };
                assert_eq!(read(ok), caption);
                post(edit, WM_KEYDOWN, VK_RETURN as _, 0);
                post(form.h, WM_COMMAND, 1, 0);
                if accept {
                    post(ok, BM_CLICK, 0, 0);
                }
                post(form.h, WM_CLOSE, 0, 0);
                assert_eq!(review_reply(form, edit, true), accept);
            }
        }
        assert!(review_form("测试", "可见内容\0不应截断", Some("确认移动")).is_err());
        Ok(())
    })
}
pub fn prompt(title: &str, initial: &str) -> Option<String> {
    let mut form = Form::new("Sirius Workspace", 424, 196).ok()?;
    form.label(title, [18, 14, 370, 26]);
    let edit = form.control(
        w!("EDIT"),
        initial,
        99,
        WS_BORDER | WS_TABSTOP | ES_AUTOHSCROLL as u32,
        [18, 46, 368, 30],
    );
    form.button(1, sirius_i18n::t("确定"), [180, 96, 100, 34]);
    form.button(2, sirius_i18n::t("取消"), [288, 96, 98, 34]);
    form.show();
    unsafe {
        SetFocus(edit);
        SendMessageW(edit, 0xB1, 0, -1);
        let mut msg = MSG::default();
        loop {
            if GetMessageW(&mut msg, NONE, 0, 0) <= 0 {
                PostQuitMessage(0);
                return None;
            }
            let mut done = 0;
            if msg.message == WM_KEYDOWN && msg.wParam == VK_ESCAPE as usize {
                done = 2;
            } else if msg.message == WM_KEYDOWN && msg.wParam == VK_RETURN as usize {
                done = 1;
            } else if IsDialogMessageW(form.h, &msg) == 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            QUEUE.with_borrow_mut(|q| {
                q.retain(|e| {
                    if e.0 != form.h {
                        return true;
                    }
                    if e.1 == WM_CLOSE {
                        done = 2;
                    }
                    if e.1 == WM_COMMAND && e.2 <= 2 {
                        done = e.2;
                    }
                    false
                })
            });
            match done {
                2 => return None,
                1 => {
                    let mut buf = vec![0u16; 4097];
                    let n = GetWindowTextW(edit, buf.as_mut_ptr(), 4097);
                    let text = String::from_utf16_lossy(&buf[..n as usize])
                        .trim()
                        .to_owned();
                    if !text.is_empty() {
                        return Some(text);
                    }
                }
                _ => {}
            }
        }
    }
}
