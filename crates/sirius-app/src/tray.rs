//! Separate message pump for Explorer callbacks. Explorer may send, rather than
//! post, a callback while GetMessageW is waiting. Always post a real message to
//! wake the pump, returning to Explorer before entering the native menu loop.
//! Never wait on the main STA for rendering, file work or desktop recovery.
use super::*;
use sirius_i18n::t as tr;
mod notify;
use std::{
    ptr::null,
    sync::{
        Mutex, Weak,
        atomic::{AtomicU64, Ordering},
    },
    thread,
};
use windows_sys::{
    Win32::UI::Shell::{
        NIF_GUID, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW,
        Shell_NotifyIconW,
    },
    core::{GUID, w},
};

const CLASS: *const u16 = w!("SiriusWorkspace.Tray.v1");
const OPEN: u32 = WM_APP + 32;
const REFRESH: u32 = WM_APP + 33;
const NOTIFIED: u32 = WM_APP + 34;
const RETRY: usize = 1;
const STALLED: usize = 2;
const ICON_ID: u32 = 1;
const ICON_GUID: GUID = GUID::from_u128(0x933edb99_900a_4208_a3cc_1db0d8a81ca5);

// A popup outlives its snapshot when another entry point edits or switches
// the workspace. Check this on execution, even after a topology wait.
#[derive(Default, Clone)]
pub(super) struct Scope {
    document: Option<u32>,
    space: Id,
    workspace: Weak<Workspace>,
}
impl Scope {
    pub(super) fn applies(self, app: &App, cmd: usize) -> bool {
        if !matches!(cmd, 2..=6 | 100..) {
            return true;
        }
        let spaces = &app.state().spaces;
        self.document == spaces.document
            && self.space == spaces.id
            // Check the transaction the user saw, not the disk revision:
            // history-only writes do not replace the current workspace.
            && (cmd < 6 || self.workspace.ptr_eq(&Arc::downgrade(&app.session.live)))
    }
}

#[derive(Default)]
struct Snapshot {
    scope: Scope,
    hidden: bool,
    locked: bool,
    undo: bool,
    frozen: bool,
    panels: Vec<(Id, String, bool)>,
}
#[cfg(test)]
pub(super) fn selection(app: &App, id: usize) -> Reply {
    Snapshot::from_app(app).selected(id).unwrap()
}
impl Snapshot {
    fn from_app(app: &App) -> Self {
        Self {
            scope: Scope {
                document: app.state().spaces.document,
                space: app.state().spaces.id,
                workspace: Arc::downgrade(&app.session.live),
            },
            hidden: app.hidden || app.shell_hid_panels(),
            locked: app.state().locked,
            undo: app.session.can_undo(),
            frozen: app.guard.frozen(),
            panels: app
                .state()
                .panels
                .iter()
                .map(|p| {
                    (
                        p.id,
                        p.display_title().to_owned(),
                        app.panels.get(&p.id).is_some_and(|p| p.shown),
                    )
                })
                .collect(),
        }
    }
    fn menu(&self) -> Menu {
        let menu = Menu::new();
        for (i, label) in sirius_menu::labels(self.hidden, self.locked)
            .iter()
            .enumerate()
        {
            if i == 2 || i == 6 {
                menu.line();
            }
            menu.item(
                match sirius_menu::IDS[i] {
                    8 => 27,
                    id => id,
                },
                label,
                match i {
                    2 => !self.frozen,
                    5 => self.undo,
                    _ => true,
                },
                false,
            );
        }
        menu.add(28, tr("全局搜索…"));
        menu.add(29, tr("控制与自动化…"));
        menu.item(30, tr("新建音乐播放器"), !self.frozen, false);
        menu.item(31, tr("新建日程表"), !self.frozen, false);
        let panels = Menu::new();
        for (i, (_, name, shown)) in self.panels.iter().enumerate() {
            panels.item(100 + i, name, !self.frozen, *shown);
        }
        menu.sub(tr("面板可见性"), panels);
        menu.add(8, tr("召回离线面板"));
        menu.add(9, tr("恢复 Windows 图标并关闭自动接管"));
        menu.line();
        menu.add(10, tr("退出 Sirius Workspace"));
        menu
    }
    fn panel(&self, cmd: usize) -> Option<(Id, bool)> {
        self.panels
            .get(cmd.checked_sub(100)?)
            .map(|(id, _, shown)| (*id, !shown))
    }
    fn selected(&self, cmd: usize) -> Option<Reply> {
        let scope = self.scope.clone();
        match cmd {
            1..=7 | 27 => {
                let id = if cmd == 27 { 8 } else { cmd };
                let action = sirius_menu::Action::selected(id, self.hidden, self.locked)?;
                Some(Reply::Finished(Box::new(move |app| {
                    app.tray_action(action, scope)
                })))
            }
            8..=10 | 28..=31 => Some(Reply::TrayCommand(cmd)),
            100.. => {
                let (id, show) = self.panel(cmd)?;
                Some(Reply::Finished(Box::new(move |app| {
                    if scope.applies(app, cmd)
                        && app.panels.get(&id).is_some_and(|panel| panel.shown) != show
                    {
                        app.reply(Reply::TrayPanel(id, show));
                    }
                })))
            }
            _ => None,
        }
    }
}
pub struct Tray {
    handle: HWND,
    snapshot: Arc<Mutex<Arc<Snapshot>>>,
    requested: Arc<AtomicU64>,
    worker: Option<thread::JoinHandle<()>>,
}
unsafe extern "system" fn callback(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match m {
            // The native popup runs a nested pump. It can dispatch REFRESH
            // before the outer GetMessage sees it. The durable generation
            // will be checked as soon as the menu returns.
            REFRESH => {
                EndMenu();
                0
            }
            TRAY if w == ICON_ID as usize => {
                if l as u32 == WM_LBUTTONUP {
                    post(h, OPEN, 0, l);
                } else if matches!(l as u32, WM_RBUTTONUP | WM_CONTEXTMENU)
                    && GetWindowLongPtrW(h, GWLP_USERDATA) == 0
                    && PostMessageW(h, OPEN, 0, l) != 0
                {
                    // Coalesce paired callbacks while queued or inside the
                    // native loop. No time debounce on the next real click.
                    SetWindowLongPtrW(h, GWLP_USERDATA, 1);
                }
                0
            }
            #[cfg(test)]
            WM_ENTERIDLE if w == MSGF_MENU as usize => {
                tests::OPENED.with(|value| value.set(true));
                tests::OPENED_AT.set(Some(Instant::now()));
                if let Some(generation) = tests::RESTART.take() {
                    request(h, &generation);
                } else {
                    EndMenu();
                }
                0
            }
            #[cfg(test)]
            WM_TIMER => {
                EndMenu();
                0
            }
            WM_QUERYENDSESSION => 1,
            WM_ENDSESSION => {
                if w != 0 {
                    crate::win::finish_session_end();
                    EndMenu();
                    PostQuitMessage(0);
                }
                0
            }
            WM_CLOSE => {
                EndMenu();
                PostQuitMessage(0);
                0
            }
            _ => DefWindowProcW(h, m, w, l),
        }
    }
}
fn create() -> Result<HWND, String> {
    unsafe {
        let class = WNDCLASSW {
            lpfnWndProc: Some(callback),
            hInstance: GetModuleHandleW(null()),
            lpszClassName: CLASS,
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            return Err(std::io::Error::last_os_error().to_string());
        }
    }
    window(CLASS, WS_POPUP, WS_EX_TOOLWINDOW)
}
fn request(h: HWND, requested: &AtomicU64) {
    requested.fetch_add(1, Ordering::Release);
    post(h, REFRESH, 0, 0);
}

fn pump(
    h: HWND,
    state: &Mutex<Arc<Snapshot>>,
    requested: &AtomicU64,
    notify: impl FnMut(u32, &NOTIFYICONDATAW) -> bool + Send + 'static,
    mut send: impl FnMut(Reply),
) {
    use std::sync::mpsc::TryRecvError;
    let Ok(worker) = notify::Worker::start(h, notify) else {
        return;
    };
    let mut seen = 0;
    let mut busy = false;
    let mut registered = false;
    let mut retry = false;
    let mut msg = MSG::default();
    loop {
        // The nested menu loop can consume our wake-up message. Check the
        // durable result separately, and never queue more than one job.
        match worker.results.try_recv() {
            Ok(ok) => {
                busy = false;
                registered = ok;
                unsafe {
                    KillTimer(h, STALLED);
                }
                if requested.load(Ordering::Acquire) == seen {
                    send(Reply::TrayReady(seen, ok));
                    if !ok {
                        timer(h, RETRY, 1500);
                    }
                }
            }
            Err(TryRecvError::Disconnected) => break,
            Err(TryRecvError::Empty) => {}
        }
        let target = requested.load(Ordering::Acquire);
        if !busy && (target != seen || retry) {
            unsafe {
                KillTimer(h, RETRY);
            }
            seen = target;
            retry = false;
            if worker.requests.send(()).is_err() {
                break;
            }
            busy = true;
            timer(h, STALLED, 2500);
        }
        if unsafe { GetMessageW(&mut msg, NONE, 0, 0) } <= 0 {
            break;
        }
        match msg.message {
            #[cfg(test)]
            WM_TIMER if msg.hwnd == h && msg.wParam == tests::TIMEOUT => break,
            REFRESH | NOTIFIED if msg.hwnd == h => {}
            WM_TIMER if msg.hwnd == h && msg.wParam == STALLED => {
                unsafe {
                    KillTimer(h, STALLED);
                }
                if busy {
                    // An unconfirmed tray is not a safe takeover recovery path.
                    send(Reply::TrayReady(requested.load(Ordering::Acquire), false));
                }
            }
            WM_TIMER if msg.hwnd == h && msg.wParam == RETRY => {
                retry = !busy && !registered && seen != 0;
            }
            OPEN if msg.hwnd == h && msg.lParam as u32 == WM_LBUTTONUP => {
                if registered || busy {
                    send(Reply::TrayCommand(1));
                }
            }
            OPEN if msg.hwnd == h && matches!(msg.lParam as u32, WM_RBUTTONUP | WM_CONTEXTMENU) => {
                if registered || busy {
                    let snapshot = state.lock().unwrap().clone();
                    let generation = requested.load(Ordering::Acquire);
                    let id = snapshot.menu().show_fast(h);
                    if requested.load(Ordering::Acquire) == generation
                        && let Some(reply) = snapshot.selected(id)
                    {
                        send(reply);
                    }
                }
                unsafe {
                    SetWindowLongPtrW(h, GWLP_USERDATA, 0);
                }
            }
            _ => unsafe {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            },
        }
    }
    worker.close();
}

impl Tray {
    pub fn start(sink: Sink) -> Result<Self, String> {
        let current = Arc::new(Mutex::new(Arc::new(Snapshot::default())));
        let state = current.clone();
        let requested = Arc::new(AtomicU64::new(0));
        let generation = requested.clone();
        let (send, recv) = std::sync::mpsc::sync_channel(1);
        let worker = thread::Builder::new()
            .name("sirius-tray".into())
            .spawn(move || {
                let h = match create() {
                    Ok(h) => h,
                    Err(e) => {
                        let _ = send.send(Err(e));
                        return;
                    }
                };
                if send.send(Ok(h as isize)).is_err() {
                    unsafe {
                        DestroyWindow(h);
                    }
                    return;
                }
                pump(
                    h,
                    &state,
                    &generation,
                    |op, data| unsafe { Shell_NotifyIconW(op, data) != 0 },
                    |reply| sink.send(reply),
                );
                // If the tray pump exits first, withdraw its recovery path.
                // During normal shutdown the UI has already restored icons.
                sink.send(Reply::TrayReady(generation.load(Ordering::Acquire), false));
                unsafe {
                    DestroyWindow(h);
                }
            })
            .map_err(|e| e.to_string())?;
        let handle = recv.recv().map_err(|e| e.to_string())?? as HWND;
        Ok(Self {
            handle,
            snapshot: current,
            requested,
            worker: Some(worker),
        })
    }
    pub fn update(&self, app: &App) {
        let snapshot = Arc::new(Snapshot::from_app(app));
        *self.snapshot.lock().unwrap() = snapshot;
    }
    pub fn register(&self) {
        if self.running() {
            request(self.handle, &self.requested);
        }
    }
    pub fn running(&self) -> bool {
        self.worker
            .as_ref()
            .is_some_and(|worker| !worker.is_finished())
    }
    pub fn current(&self, generation: u64) -> bool {
        self.requested.load(Ordering::Acquire) == generation
    }
}
impl Drop for Tray {
    fn drop(&mut self) {
        if self.running() {
            unsafe {
                SendNotifyMessageW(self.handle, WM_CLOSE, 0, 0);
            }
        }
        if let Some(worker) = self.worker.take() {
            notify::finish(worker, 650);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    thread_local! {
        pub(super) static OPENED_AT:std::cell::Cell<Option<Instant>>=const{std::cell::Cell::new(None)};
        pub(super) static OPENED:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};
        pub(super) static RESTART:std::cell::Cell<Option<Arc<AtomicU64>>>=const{std::cell::Cell::new(None)};
    }
    pub(super) const TIMEOUT: usize = 9;

    #[test]
    #[ignore = "Private non-input desktop, stalled Explorer substitute"]
    fn isolated_stalled_refresh_withdraws_recovery_and_bounds_exit() {
        crate::isolated::IsolatedDesktop::new()
            .run(|| unsafe {
                let h = create()?;
                let state = Mutex::new(Arc::new(Snapshot::default()));
                let requested = AtomicU64::new(0);
                let (release, hold) = std::sync::mpsc::channel();
                let (sent, calls) = std::sync::mpsc::channel();
                let mut closing = None;
                timer(h, TIMEOUT, 5000);
                request(h, &requested);
                pump(
                    h,
                    &state,
                    &requested,
                    move |op, _| {
                        sent.send(op).unwrap();
                        if op == NIM_MODIFY {
                            let _ = hold.recv_timeout(Duration::from_secs(7));
                            return false;
                        }
                        true
                    },
                    |reply| match reply {
                        Reply::TrayReady(1, true) => request(h, &requested),
                        Reply::TrayReady(2, false) => {
                            closing = Some(Instant::now());
                            post(h, WM_CLOSE, 0, 0);
                        }
                        _ => panic!("unexpected tray reply"),
                    },
                );
                let elapsed = closing
                    .expect("stalled registration was not reported")
                    .elapsed();
                release.send(()).unwrap();
                assert_eq!(calls.try_recv(), Ok(NIM_ADD));
                assert_eq!(calls.try_recv(), Ok(NIM_MODIFY));
                assert_eq!(
                    calls.recv_timeout(Duration::from_secs(1)),
                    Err(std::sync::mpsc::RecvTimeoutError::Disconnected),
                    "late fallback/deletion after owner exit"
                );
                DestroyWindow(h);
                eprintln!("shutdown while notification is stalled: {elapsed:?}");
                assert!(elapsed < Duration::from_millis(850));
                Ok(())
            })
            .unwrap();
    }

    #[test]
    #[ignore = "Private non-input desktop, delayed Explorer substitute"]
    fn isolated_slow_refresh_allows_clicks() {
        crate::isolated::IsolatedDesktop::new()
            .run(|| unsafe {
                let h = create()?;
                let state = Mutex::new(Arc::new(Snapshot::default()));
                let requested = AtomicU64::new(0);
                let (send, queued) = std::sync::mpsc::channel();
                timer(h, TIMEOUT, 3500);
                request(h, &requested);
                pump(
                    h,
                    &state,
                    &requested,
                    move |op, data| {
                        if op == NIM_MODIFY {
                            send.send(Instant::now()).unwrap();
                            post(data.hWnd, TRAY, 1, WM_RBUTTONUP as _);
                            thread::sleep(Duration::from_millis(800));
                        }
                        true
                    },
                    |reply| match reply {
                        Reply::TrayReady(1, true) => request(h, &requested),
                        Reply::TrayReady(2, true) => timer(h, TIMEOUT, 150),
                        _ => panic!("unexpected tray reply"),
                    },
                );
                DestroyWindow(h);
                let latency = OPENED_AT
                    .take()
                    .expect("no popup")
                    .duration_since(queued.try_recv().unwrap());
                eprintln!("callback during 800 ms Explorer delay to first idle: {latency:?}");
                assert!(latency < Duration::from_millis(400));
                Ok(())
            })
            .unwrap();
    }

    #[test]
    #[ignore = "Private non-input desktop, synthetic paired context callbacks"]
    fn isolated_paired_callbacks_open_once() {
        crate::isolated::IsolatedDesktop::new()
            .run(|| unsafe {
                let h = create()?;
                SendMessageW(h, TRAY, 1, WM_RBUTTONUP as _);
                SendMessageW(h, TRAY, 1, WM_CONTEXTMENU as _);
                let mut msg = MSG::default();
                let mut count = 0;
                while PeekMessageW(&mut msg, h, OPEN, OPEN, PM_REMOVE) != 0 {
                    count += 1;
                }
                DestroyWindow(h);
                assert_eq!(count, 1);
                Ok(())
            })
            .unwrap();
    }

    #[test]
    #[ignore = "Real popup and notification window on a private non-input desktop, fake Shell_NotifyIconW"]
    fn isolated_tray_rebuild_during_popup_and_retry() {
        use std::sync::atomic::AtomicBool;
        crate::capture::IsolatedDesktop::new()
            .run(|| unsafe {
                let h = create()?;
                let state = Mutex::new(Arc::new(Snapshot::default()));
                let requested = Arc::new(AtomicU64::new(0));
                RESTART.set(Some(requested.clone()));
                timer(h, TIMEOUT, 8000);
                for _ in 0..3 {
                    request(h, &requested);
                }
                let mut ready = vec![];
                let mut clicks = 0;
                let calls = Arc::new(Mutex::new(Vec::new()));
                let online = Arc::new(AtomicBool::new(true));
                let present = Arc::new(AtomicBool::new(false));
                let record = calls.clone();
                let registered = present.clone();
                let available = online.clone();
                let generation = requested.clone();
                let hwnd = h as usize;
                pump(
                    h,
                    &state,
                    &requested,
                    move |op, data| {
                        assert_eq!(data.hWnd as usize, hwnd);
                        assert_eq!(data.uID, 1);
                        assert_eq!(data.uCallbackMessage, TRAY);
                        assert_eq!(data.uFlags & NIF_GUID, NIF_GUID);
                        let id = data.guidItem;
                        assert_eq!(
                            (id.data1, id.data2, id.data3, id.data4),
                            (
                                0x933edb99,
                                0x900a,
                                0x4208,
                                [0xa3, 0xcc, 0x1d, 0xb0, 0xd8, 0xa8, 0x1c, 0xa5]
                            )
                        );
                        record.lock().unwrap().push(op);
                        match op {
                            NIM_ADD if available.load(Ordering::Acquire) => {
                                assert!(
                                    !registered.swap(true, Ordering::AcqRel),
                                    "duplicate tray icon"
                                );
                                true
                            }
                            NIM_MODIFY => {
                                // A newer broadcast races with a successful native call.
                                // Only the latest acknowledgement is valid.
                                if generation.load(Ordering::Acquire) == 5 {
                                    request(data.hWnd, &generation);
                                }
                                available.load(Ordering::Acquire)
                                    && registered.load(Ordering::Acquire)
                            }
                            NIM_DELETE => registered.swap(false, Ordering::AcqRel),
                            _ => false,
                        }
                    },
                    |reply| match reply {
                        Reply::TrayReady(n, ok) => {
                            ready.push((n, ok));
                            match ready.len() {
                                1 => {
                                    // End the Explorer instance before the popup goes idle.
                                    // Its nested pump receives the refresh posted in WM_ENTERIDLE.
                                    online.store(false, Ordering::Release);
                                    present.store(false, Ordering::Release);
                                    post(h, TRAY, 1, WM_RBUTTONUP as _);
                                }
                                2 => online.store(true, Ordering::Release), // next attempt must come from the retry timer
                                3 => {
                                    post(h, TRAY, 2, WM_LBUTTONUP as _); // wrong ID
                                    post(h, TRAY, 1, WM_LBUTTONUP as _);
                                }
                                _ => post(h, WM_CLOSE, 0, 0),
                            }
                        }
                        Reply::TrayCommand(1) => {
                            clicks += 1;
                            request(h, &requested); // duplicate broadcast while already registered
                        }
                        _ => panic!("unexpected tray command"),
                    },
                );
                DestroyWindow(h);
                assert!(OPENED.with(|v| v.get()));
                assert_eq!(ready, [(3, true), (4, false), (4, true), (6, true)]);
                assert_eq!(
                    *calls.lock().unwrap(),
                    [
                        NIM_ADD, NIM_MODIFY, NIM_ADD, NIM_ADD, NIM_MODIFY, NIM_MODIFY, NIM_DELETE
                    ]
                );
                assert_eq!(clicks, 1);
                assert!(!present.load(Ordering::Acquire));
                Ok(())
            })
            .unwrap();
    }

    #[test]
    #[ignore = "Uses a non-input desktop to exercise Windows' native popup menu"]
    fn isolated_popup_latency() {
        crate::capture::IsolatedDesktop::new()
            .run(|| unsafe {
                let h = create()?;
                let snapshot = Snapshot {
                    panels: (0..128)
                        .map(|i| (i, format!("新建分组{i}"), true))
                        .collect(),
                    ..Default::default()
                };
                let mut times = vec![];
                let mut created = vec![];
                let mut entered = vec![];
                for _ in 0..8 {
                    OPENED.with(|v| v.set(false));
                    let start = Instant::now();
                    SendMessageW(h, TRAY, 1, WM_RBUTTONUP as _);
                    let mut msg = MSG::default();
                    if GetMessageW(&mut msg, h, OPEN, OPEN) <= 0 {
                        return Err("未收到托盘消息".into());
                    }
                    timer(h, RETRY, 1200);
                    OPENED_AT.set(None);
                    let menu = snapshot.menu();
                    created.push(start.elapsed().as_micros());
                    menu.show_fast(h);
                    entered.push(
                        OPENED_AT
                            .take()
                            .ok_or("未进入菜单")?
                            .duration_since(start)
                            .as_micros(),
                    );
                    drop(menu);
                    SetWindowLongPtrW(h, GWLP_USERDATA, 0);
                    KillTimer(h, RETRY);
                    if !OPENED.with(|v| v.get()) {
                        return Err("原生菜单未在限时内进入空闲".into());
                    }
                    times.push(start.elapsed());
                }
                DestroyWindow(h);
                eprintln!("SIRIUS_TRAY us_to_menu={created:?} us_to_first_idle={entered:?}");
                eprintln!(
                    "128-panel tray callback to native popup first idle and dismissal: {times:?}"
                );
                Ok(())
            })
            .unwrap();
    }
    #[test]
    fn sent_tray_click_wakes_idle_pump_and_uses_stable_ids() {
        crate::isolated::IsolatedDesktop::new()
            .run(|| {
                use windows_sys::Win32::System::{
                    StationsAndDesktops::*, Threading::GetCurrentThreadId,
                };
                let desktop = unsafe { GetThreadDesktop(GetCurrentThreadId()) as usize };
                let (send, recv) = std::sync::mpsc::channel();
                let worker = thread::spawn(move || unsafe {
                    assert_ne!(SetThreadDesktop(desktop as _), 0);
                    let h = create().unwrap();
                    send.send(h as usize).unwrap();
                    let mut msg = MSG::default();
                    while GetMessageW(&mut msg, NONE, 0, 0) > 0 {
                        if msg.message == OPEN {
                            let snapshot = Snapshot {
                                panels: vec![(909, "面板".into(), true)],
                                ..Default::default()
                            };
                            let _menu = snapshot.menu();
                            assert_eq!(snapshot.panel(100), Some((909, false)));
                            assert!(snapshot.selected(101).is_none());
                            SetWindowLongPtrW(h, GWLP_USERDATA, 0);
                            send.send(msg.lParam as usize).unwrap();
                        } else {
                            DispatchMessageW(&msg);
                        }
                    }
                    DestroyWindow(h);
                });
                let h = recv.recv().unwrap() as HWND;
                let mut times = vec![];
                for _ in 0..20 {
                    let start = Instant::now();
                    unsafe {
                        SendMessageW(h, TRAY, 1, WM_RBUTTONUP as _);
                    }
                    assert_eq!(
                        recv.recv_timeout(Duration::from_millis(500)).unwrap(),
                        WM_RBUTTONUP as usize
                    );
                    times.push(start.elapsed());
                }
                eprintln!(
                    "tray sent callback to menu ready, slowest of 20: {:?}",
                    times.iter().max().unwrap()
                );
                post(h, WM_CLOSE, 0, 0);
                worker.join().unwrap();
                Ok(())
            })
            .unwrap();
    }
}
