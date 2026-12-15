//! Extensions can block while drawing or opening a submenu, after the
//! initial QueryContextMenu has succeeded. Probe only our own popup owner.
//! An idle but responsive menu has no lifetime limit.
use super::*;
use std::{sync::mpsc, thread, time::Duration};

fn name(token: &str) -> HSTRING {
    HSTRING::from(format!("{token}.blocked"))
}

pub(super) fn create(token: &str) -> io::Result<OwnedHandle> {
    unsafe {
        let h = CreateEventW(None, true, false, &name(token)).map_err(io::Error::other)?;
        Ok(OwnedHandle::from_raw_handle(h.0))
    }
}

// Dropping the sender stops the observer. No join on the popup thread:
// the observer may itself be waiting for this thread to dispatch WM_NULL.
pub(super) fn monitor(
    owner: HWND,
    interval: Duration,
    timeout: u32,
) -> WinResult<mpsc::Sender<()>> {
    let token = std::env::var(READY).map_err(|_| E_INVALIDARG)?;
    let signal = unsafe {
        let h = OpenEventW(EVENT_MODIFY_STATE, false, &name(&token))?;
        OwnedHandle::from_raw_handle(h.0)
    };
    let (send, recv) = mpsc::channel();
    let hwnd = owner.0 as usize;
    #[cfg(test)]
    let desk = unsafe {
        windows::Win32::System::StationsAndDesktops::GetThreadDesktop(GetCurrentThreadId())?.0
            as usize
    };
    thread::Builder::new()
        .name("popup-watch".into())
        .spawn(move || unsafe {
            #[cfg(test)]
            {
                use windows::Win32::System::StationsAndDesktops::*;
                SetThreadDesktop(HDESK(desk as _)).unwrap();
            }
            let owner = HWND(hwnd as _);
            while matches!(
                recv.recv_timeout(interval),
                Err(mpsc::RecvTimeoutError::Timeout)
            ) {
                let mut pid = 0;
                if GetWindowThreadProcessId(owner, Some(&mut pid)) == 0 || pid != std::process::id()
                {
                    break;
                }
                if SendMessageTimeoutW(
                    owner,
                    WM_NULL,
                    WPARAM(0),
                    LPARAM(0),
                    SMTO_BLOCK | SMTO_ERRORONEXIT,
                    timeout,
                    None,
                )
                .0 == 0
                {
                    if matches!(recv.try_recv(), Err(mpsc::TryRecvError::Empty)) {
                        let _ = SetEvent(HANDLE(signal.as_raw_handle()));
                    }
                    break;
                }
            }
        })
        .map_err(|_| E_FAIL)?;
    Ok(send)
}
