//! Shell_NotifyIconW may wait on Explorer. Keep its calls serialized away
//! from both UI pumps, including the one handling tray callbacks.
use super::*;
use sirius_i18n::t as tr;
use std::{
    os::windows::io::AsRawHandle,
    sync::{atomic::AtomicBool, mpsc},
};
use windows_sys::Win32::System::Threading::WaitForSingleObject;

pub(super) fn finish(worker: thread::JoinHandle<()>, ms: u32) {
    if unsafe { WaitForSingleObject(worker.as_raw_handle(), ms) } == WAIT_OBJECT_0 {
        let _ = worker.join();
    }
}

pub(super) struct Worker {
    pub requests: mpsc::Sender<()>,
    pub results: mpsc::Receiver<bool>,
    closing: Arc<AtomicBool>,
    owner_alive: Arc<AtomicBool>,
    worker: thread::JoinHandle<()>,
}

impl Worker {
    pub fn start(
        h: HWND,
        mut notify: impl FnMut(u32, &NOTIFYICONDATAW) -> bool + Send + 'static,
    ) -> std::io::Result<Self> {
        let (requests, incoming) = mpsc::channel();
        let (ready, results) = mpsc::channel();
        let closing = Arc::new(AtomicBool::new(false));
        let stop = closing.clone();
        let owner_alive = Arc::new(AtomicBool::new(true));
        let remove = owner_alive.clone();
        let hwnd = h as usize;
        #[cfg(test)]
        let desktop = unsafe {
            use windows_sys::Win32::System::{
                StationsAndDesktops::*, Threading::GetCurrentThreadId,
            };
            GetThreadDesktop(GetCurrentThreadId()) as usize
        };
        let worker = thread::Builder::new()
            .name("sirius-notify".into())
            .spawn(move || {
                #[cfg(test)]
                unsafe {
                    use windows_sys::Win32::System::StationsAndDesktops::*;
                    assert_ne!(SetThreadDesktop(desktop as _), 0);
                }
                let h = hwnd as HWND;
                let mut data = NOTIFYICONDATAW {
                    cbSize: size_of::<NOTIFYICONDATAW>() as u32,
                    hWnd: h,
                    guidItem: ICON_GUID,
                    uID: ICON_ID,
                    uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_GUID,
                    uCallbackMessage: TRAY,
                    hIcon: icon(),
                    ..Default::default()
                };
                let mut registered = false;
                let mut attempted = false;
                while incoming.recv().is_ok() {
                    if stop.load(Ordering::Acquire) {
                        break;
                    }
                    attempted = true;
                    let tip = tr("Sirius Workspace · 单击显隐，右键管理");
                    data.szTip.fill(0);
                    for (dst, src) in data.szTip.iter_mut().zip(tip.encode_utf16()) {
                        *dst = src;
                    }
                    *data.szTip.last_mut().unwrap() = 0;
                    // TaskbarCreated may repeat without losing the icon.
                    let (primary, fallback) = if registered {
                        (NIM_MODIFY, NIM_ADD)
                    } else {
                        (NIM_ADD, NIM_MODIFY)
                    };
                    registered = notify(primary, &data)
                        || (!stop.load(Ordering::Acquire) && notify(fallback, &data));
                    if stop.load(Ordering::Acquire) || ready.send(registered).is_err() {
                        break;
                    }
                    post(h, NOTIFIED, 0, 0);
                }
                // Never issue a delayed GUID deletion after the original tray
                // window has gone away and a new instance could own this icon.
                if attempted && remove.load(Ordering::Acquire) && unsafe { IsWindow(h) } != 0 {
                    notify(NIM_DELETE, &data);
                }
            })?;
        Ok(Self {
            requests,
            results,
            closing,
            owner_alive,
            worker,
        })
    }

    pub fn close(self) {
        self.closing.store(true, Ordering::Release);
        drop(self.requests);
        finish(self.worker, 350);
        self.owner_alive.store(false, Ordering::Release);
    }
}
