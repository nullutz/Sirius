//! Desktop-background clicks. A mouse-only message sink leaves
//! normal input delivery untouched. No hook, keyboard input, polling or logs.
use crate::{
    App,
    jobs::{Reply, Sink},
    win::*,
};
use std::{
    ptr::{null, null_mut},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};
use windows::Win32::{
    Foundation as native,
    System::{
        Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize},
        Variant::{VARIANT, VT_I4},
    },
    UI::Accessibility::{AccessibleObjectFromPoint, ROLE_SYSTEM_LIST, WindowFromAccessibleObject},
};
use windows_sys::{Win32::UI::Input::*, core::w};

pub struct DesktopClick {
    live: Arc<AtomicBool>,
    sink: HWND,
    watch: Watch,
}

// Accessibility results can arrive after a new selection or a menu change.
// Compare Windows message times (including the 32-bit tick counter wrap).
#[derive(Clone, Copy, Default)]
struct Watch {
    selection: Option<u32>,
    double: Option<u32>,
}

impl Watch {
    fn active(self) -> bool {
        self.selection.is_some() || self.double.is_some()
    }

    fn actions(self, press: u32, first: Option<u32>, delivered: u32) -> (bool, bool) {
        // A coalesced wake can predate the click. Compare unsigned ages at
        // delivery so a watch older than 2^31 ms still accepts new clicks.
        let now = if (delivered.wrapping_sub(press) as i32) < 0 {
            press
        } else {
            delivered
        };
        let current = |(time, since): (u32, u32)| now.wrapping_sub(time) <= now.wrapping_sub(since);
        (
            self.selection.is_some_and(|since| current((press, since))),
            first.zip(self.double).is_some_and(current),
        )
    }
}

impl App {
    fn watch(&self) -> Watch {
        self.desktop_click
            .as_ref()
            .map_or(Watch::default(), |d| d.watch)
    }

    pub(super) fn desktop_double_click_enabled(&self) -> bool {
        self.watch().double.is_some()
    }

    pub(super) fn toggle_desktop_double_click(&mut self) {
        let mut watch = self.watch();
        watch.double = watch
            .double
            .is_none()
            .then(|| unsafe { GetMessageTime() as u32 });
        if let Err(e) = self.set_watch(watch) {
            error(&e);
        }
    }

    pub(super) fn sync_desktop_selection(&mut self, changed: bool) {
        if self.diagnostic {
            return;
        }
        let mut watch = self.watch();
        if !self
            .panels
            .values()
            .any(|p| p.shown && (!p.selected.is_empty() || p.focus.is_some()))
        {
            watch.selection = None;
        } else if changed || watch.selection.is_none() {
            watch.selection = Some(unsafe { GetMessageTime() } as u32);
        }
        // Unavailable raw input should never interrupt ordinary panel input.
        let _ = self.set_watch(watch);
    }

    fn set_watch(&mut self, watch: Watch) -> Result<(), String> {
        if let Some(d) = &mut self.desktop_click {
            if watch.active() != d.watch.active() {
                // Keep the worker warm between selections, but unregister the
                // mouse whenever neither action is needed.
                raw_mouse(if watch.active() { d.sink } else { null_mut() })?;
                post(d.sink, WM_APP, 0, 0);
            }
            d.watch = watch;
        } else if watch.active() {
            self.desktop_click = Some(DesktopClick::start(self.sink.clone(), watch)?);
        }
        Ok(())
    }

    pub(super) fn desktop_blank_click(&mut self, clear: bool, toggle: bool) {
        if self.drag.is_some() || self.context_press.is_some() {
            return;
        }
        if clear {
            self.clear_icon_selection(None);
            self.sync_desktop_selection(false);
        }
        if toggle {
            self.menu_action(sirius_menu::Action::new(1).unwrap());
        }
    }
}

fn raw_mouse(target: HWND) -> Result<(), String> {
    let device = RAWINPUTDEVICE {
        usUsagePage: 1,
        usUsage: 2,
        dwFlags: if target.is_null() {
            RIDEV_REMOVE
        } else {
            RIDEV_INPUTSINK
        },
        hwndTarget: target,
    };
    if unsafe { RegisterRawInputDevices(&device, 1, size_of::<RAWINPUTDEVICE>() as u32) } == 0 {
        return Err(sirius_i18n::tf!(
            "桌面点击监听不可用，{}",
            std::io::Error::last_os_error()
        ));
    }
    Ok(())
}

impl DesktopClick {
    fn start(owner: Sink, watch: Watch) -> Result<Self, String> {
        let live = Arc::new(AtomicBool::new(true));
        let enabled = live.clone();
        let (tx, rx) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("desktop-click".into())
            .spawn(move || {
                let result = run(owner, &enabled, &tx);
                if let Err(e) = result {
                    let _ = tx.try_send(Err(e));
                }
            })
            .map_err(|e| e.to_string())?;
        match rx.recv_timeout(Duration::from_secs(2)) {
            Ok(result) => {
                let sink = result? as HWND;
                if let Err(error) = raw_mouse(sink) {
                    live.store(false, Ordering::Release);
                    post(sink, WM_NULL, 0, 0);
                    return Err(error);
                }
                Ok(Self { live, sink, watch })
            }
            Err(_) => {
                live.store(false, Ordering::Release);
                Err(sirius_i18n::t("桌面点击监听未能启动").into())
            }
        }
    }
}

impl Drop for DesktopClick {
    fn drop(&mut self) {
        // Unregister synchronously before a replacement sink can be enabled.
        // Never wait for an accessibility call in Explorer on the UI thread.
        if self.live.swap(false, Ordering::AcqRel) {
            if self.watch.active() {
                let _ = raw_mouse(null_mut());
            }
            post(self.sink, WM_NULL, 0, 0);
        }
    }
}

fn run(
    owner: Sink,
    live: &Arc<AtomicBool>,
    ready: &mpsc::SyncSender<Result<isize, String>>,
) -> Result<(), String> {
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED)
            .ok()
            .map_err(|e| e.to_string())?;
        let sink = CreateWindowExW(
            0,
            w!("STATIC"),
            null(),
            0,
            0,
            0,
            0,
            0,
            HWND_MESSAGE,
            null_mut(),
            GetModuleHandleW(null()),
            null(),
        );
        if sink.is_null() {
            let err = std::io::Error::last_os_error();
            CoUninitialize();
            return Err(err.to_string());
        }
        if ready.send(Ok(sink as isize)).is_ok() {
            let mut clicks = Clicks::default();
            let mut m = MSG::default();
            while live.load(Ordering::Acquire) && GetMessageW(&mut m, null_mut(), 0, 0) > 0 {
                if m.hwnd == sink && m.message == WM_INPUT {
                    let flags = mouse_flags(m.lParam);
                    // WM_INPUT requires default processing for foreground
                    // packets. Release their storage before querying Explorer.
                    DefWindowProcW(sink, m.message, m.wParam, m.lParam);
                    if let Some((click, first)) = clicks.input(flags, m.pt, m.time) {
                        let since = Instant::now();
                        if blank(click)
                            && since.elapsed() < Duration::from_millis(400)
                            && live.load(Ordering::Acquire)
                            && surface(click.point()) == Some(click.surface)
                        {
                            let active = live.clone();
                            let press = click.time;
                            owner.send(Reply::Finished(Box::new(move |app| {
                                if active.load(Ordering::Acquire) {
                                    let (clear, toggle) =
                                        app.watch().actions(press, first, GetMessageTime() as u32);
                                    app.desktop_blank_click(clear, toggle);
                                }
                            })));
                        } else {
                            // Only a confirmed blank click may start a pair.
                            clicks = Clicks::default();
                        }
                    }
                } else if m.hwnd == sink && m.message == WM_APP {
                    clicks = Clicks::default();
                } else {
                    DispatchMessageW(&m);
                }
            }
            if live.swap(false, Ordering::AcqRel) {
                let _ = raw_mouse(null_mut());
            }
        }
        DestroyWindow(sink);
        CoUninitialize();
        Ok(())
    }
}

fn mouse_flags(raw: LPARAM) -> Option<u32> {
    let mut packet = RAWINPUT::default();
    let mut bytes = size_of::<RAWINPUT>() as u32;
    unsafe {
        let got = GetRawInputData(
            raw as HRAWINPUT,
            RID_INPUT,
            (&raw mut packet).cast(),
            &mut bytes,
            size_of::<RAWINPUTHEADER>() as u32,
        );
        if got == u32::MAX
            || (got as usize) < size_of::<RAWINPUTHEADER>() + size_of::<RAWMOUSE>()
            || packet.header.dwType != RIM_TYPEMOUSE
        {
            return None;
        }
        Some(packet.data.mouse.Anonymous.Anonymous.usButtonFlags as u32)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Surface {
    window: HWND,
    icons: bool,
}

fn surface(point: POINT) -> Option<Surface> {
    unsafe {
        let h = WindowFromPoint(point);
        let shell = GetShellWindow();
        if h.is_null() || shell.is_null() {
            return None;
        }
        desktop_surface(h, pid(shell))
    }
}

pub(super) fn pid(window: HWND) -> u32 {
    let mut id = 0;
    unsafe {
        GetWindowThreadProcessId(window, &mut id);
    }
    id
}

pub(super) fn class_is(window: HWND, name: &str) -> bool {
    let mut class = [0u16; 32];
    let n = unsafe { GetClassNameW(window, class.as_mut_ptr(), class.len() as i32) };
    n > 0 && class[..n as usize].iter().copied().eq(name.encode_utf16())
}

// Require the observed branch itself to be a desktop branch. In particular,
// don't accept a SysListView32 in another Explorer window or on an overlay.
fn desktop_surface(h: HWND, explorer: u32) -> Option<Surface> {
    unsafe {
        if explorer == 0 || pid(h) != explorer {
            return None;
        }
        let root = GetAncestor(h, GA_ROOT);
        if root.is_null() || pid(root) != explorer {
            return None;
        }
        if !class_is(root, "Progman") && !class_is(root, "WorkerW") {
            return None;
        }
        let view = if class_is(h, "SysListView32") {
            GetAncestor(h, GA_PARENT)
        } else if class_is(h, "SHELLDLL_DefView") {
            h
        } else {
            FindWindowExW(h, null_mut(), w!("SHELLDLL_DefView"), null())
        };
        if view.is_null() || pid(view) != explorer || !class_is(view, "SHELLDLL_DefView") {
            return None;
        }
        let host = GetAncestor(view, GA_PARENT);
        let mut node = host;
        for _ in 0..4 {
            if node == root {
                break;
            }
            if node.is_null() || pid(node) != explorer || !class_is(node, "WorkerW") {
                return None;
            }
            node = GetAncestor(node, GA_PARENT);
        }
        if node != root {
            return None;
        }
        let list = FindWindowExW(view, null_mut(), w!("SysListView32"), null());
        if list.is_null() || pid(list) != explorer {
            return None;
        }
        let icons = IsWindowVisible(list) != 0;
        // In takeover mode the list may be hidden. Only its actual desktop
        // parent or root is eligible, never an unrelated WorkerW or overlay.
        if (icons && h == list) || (!icons && (h == view || h == host)) {
            Some(Surface { window: h, icons })
        } else {
            None
        }
    }
}

#[cfg(test)]
pub(crate) fn accepts_test_surface(h: HWND) -> bool {
    desktop_surface(h, pid(h)).is_some()
}

fn integer(v: &VARIANT) -> Option<i32> {
    // Do not coerce VT_EMPTY, strings or unknown accessibility objects to zero.
    unsafe {
        if v.Anonymous.Anonymous.vt == VT_I4 {
            Some(v.Anonymous.Anonymous.Anonymous.lVal)
        } else {
            None
        }
    }
}

fn list_background(child: &VARIANT, role: &VARIANT) -> bool {
    integer(child) == Some(CHILDID_SELF as i32) && integer(role) == Some(ROLE_SYSTEM_LIST as i32)
}

fn blank(click: Click) -> bool {
    if surface(click.point()) != Some(click.surface) {
        return false;
    }
    if !click.surface.icons {
        return true;
    }
    unsafe {
        let point = native::POINT {
            x: click.pos.0,
            y: click.pos.1,
        };
        let mut object = None;
        let mut child = VARIANT::default();
        if AccessibleObjectFromPoint(point, &mut object, &mut child).is_err() {
            return false;
        }
        let Some(object) = object else { return false };
        let mut window = native::HWND::default();
        if WindowFromAccessibleObject(&object, Some(&mut window)).is_err()
            || window.0 != click.surface.window
        {
            return false;
        }
        object
            .get_accRole(&child)
            .is_ok_and(|role| list_background(&child, &role))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Click {
    surface: Surface,
    pos: (i32, i32),
    time: u32,
}

impl Click {
    fn point(self) -> POINT {
        POINT {
            x: self.pos.0,
            y: self.pos.1,
        }
    }
    fn near(self, point: POINT, limits: (u32, u32)) -> bool {
        self.pos.0.abs_diff(point.x) <= limits.0 && self.pos.1.abs_diff(point.y) <= limits.1
    }
}

#[derive(Default)]
struct Clicks {
    down: Option<Click>,
    first: Option<Click>,
    radius: (u32, u32),
}

impl Clicks {
    fn input(
        &mut self,
        flags: Option<u32>,
        point: POINT,
        time: u32,
    ) -> Option<(Click, Option<u32>)> {
        if flags == Some(0) {
            // Suppress dragged selections even when returning to the origin.
            if self.down.is_some_and(|c| !c.near(point, self.radius)) {
                *self = Self::default();
            }
            return None;
        }
        let (down, up) = if unsafe { GetSystemMetrics(SM_SWAPBUTTON) } != 0 {
            (RI_MOUSE_RIGHT_BUTTON_DOWN, RI_MOUSE_RIGHT_BUTTON_UP)
        } else {
            (RI_MOUSE_LEFT_BUTTON_DOWN, RI_MOUSE_LEFT_BUTTON_UP)
        };
        if flags == Some(down)
            && self.down.is_none()
            && let Some(surface) = surface(point)
        {
            let dpi = unsafe { GetDpiForWindow(surface.window) }.max(96);
            let half = |metric| unsafe { (GetSystemMetricsForDpi(metric, dpi).max(2) / 2) as u32 };
            self.radius = (half(SM_CXDOUBLECLK), half(SM_CYDOUBLECLK));
            self.down = Some(Click {
                surface,
                pos: (point.x, point.y),
                time,
            });
        } else if flags == Some(up)
            && let Some(click) = self.down.take()
            && click.near(point, self.radius)
            && surface(point) == Some(click.surface)
        {
            return self.complete(click, time, unsafe { GetDoubleClickTime() });
        } else {
            *self = Self::default();
        }
        None
    }
    fn complete(
        &mut self,
        click: Click,
        release: u32,
        timeout: u32,
    ) -> Option<(Click, Option<u32>)> {
        let first = self.first.take();
        if release.wrapping_sub(click.time) > timeout {
            return None;
        }
        if let Some(prev) = first
            && prev.surface == click.surface
            && prev.near(click.point(), self.radius)
            && click.time.wrapping_sub(prev.time) <= timeout
        {
            return Some((click, Some(prev.time)));
        }
        self.first = Some(click);
        Some((click, None))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::Accessibility::ROLE_SYSTEM_LISTITEM;

    fn click(time: u32) -> Click {
        Click {
            surface: Surface {
                window: null_mut(),
                icons: true,
            },
            pos: (-72, 416),
            time,
        }
    }
    #[test]
    fn desktop_pair_uses_system_bounds_and_consumes_both_clicks() {
        let mut c = Clicks {
            radius: (2, 2),
            ..Default::default()
        };
        let first = click(u32::MAX - 50);
        assert_eq!(c.complete(first, 0, 500), Some((first, None)));
        let second = Click {
            pos: (-70, 417),
            ..click(120)
        };
        assert_eq!(
            c.complete(second, 160, 500),
            Some((second, Some(first.time)))
        );
        assert_eq!(c.complete(second, 160, 500), Some((second, None)));
        assert_eq!(c.complete(click(800), 900, 500), Some((click(800), None)));
        assert!(
            c.complete(
                Click {
                    pos: (-68, 416),
                    ..click(900)
                },
                950,
                500
            )
            .is_some_and(|(_, first)| first.is_none())
        );
        assert!(c.complete(click(1000), 1800, 500).is_none());
    }

    #[test]
    fn desktop_drag_or_visibility_change_cancels_a_pair() {
        let mut c = Clicks {
            radius: (2, 2),
            down: Some(click(50)),
            first: Some(click(0)),
        };
        assert!(c.input(Some(0), POINT { x: -69, y: 416 }, 60).is_none());
        assert!(c.down.is_none() && c.first.is_none());
        c.first = Some(click(100));
        let mut hidden = click(175);
        hidden.surface.icons = false;
        assert_eq!(c.complete(hidden, 200, 500), Some((hidden, None)));
    }

    #[test]
    fn desktop_selection_and_double_click_have_independent_lifetimes() {
        let mut watch = Watch::default();
        assert!(!watch.active());
        watch.selection = Some(25);
        assert!(watch.active());
        assert_eq!(watch.actions(20, None, 30), (false, false));
        assert_eq!(watch.actions(30, None, 29), (true, false));
        assert_eq!(watch.actions(35, Some(30), 36), (true, false));
        watch.double = Some(32);
        assert_eq!(watch.actions(35, Some(30), 36), (true, false));
        assert_eq!(watch.actions(50, Some(35), 52), (true, true));
        watch.selection = None;
        assert!(watch.active());
        assert_eq!(watch.actions(50, None, 52), (false, false));
        assert_eq!(watch.actions(50, Some(35), 52), (false, true));
        let later = i32::MAX as u32 + 100;
        assert_eq!(
            watch.actions(later, Some(later - 20), later + 5),
            (false, true)
        );
        watch.selection = Some(u32::MAX - 10);
        assert_eq!(watch.actions(5, None, 10), (true, false));
    }

    #[test]
    fn desktop_rejects_icon_children_and_inconclusive_accessibility_results() {
        let list = VARIANT::from(ROLE_SYSTEM_LIST as i32);
        let own = VARIANT::from(0i32);
        assert!(list_background(&own, &list));
        assert!(!list_background(&VARIANT::from(3i32), &list));
        assert!(!list_background(
            &own,
            &VARIANT::from(ROLE_SYSTEM_LISTITEM as i32)
        ));
        assert!(!list_background(&VARIANT::default(), &list));
        assert!(!list_background(&own, &VARIANT::default()));
    }
}
