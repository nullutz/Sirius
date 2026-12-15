use super::{WinResult, helper, open, reveal, wide};
use sirius_index::{Entry, Identity};
use std::{
    cell::RefCell,
    io,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    path::Path,
    process::Command,
};
use windows::{
    Win32::{
        Foundation::*,
        System::{LibraryLoader::GetModuleHandleW, Threading::*},
        UI::{Shell::*, WindowsAndMessaging::*},
    },
    core::{GUID, HSTRING, Interface, PCSTR, PCWSTR, w},
};

const READY: &str = "SIRIUS_SHELL_MENU_READY";
const EXPECTED: &str = "SIRIUS_SHELL_MENU_IDENTITY";
const START_MS: u32 = 3500;
mod batch;
pub use batch::MenuSelection;
mod responsiveness;
#[cfg(test)]
mod tests;

/// Call on a dedicated worker. Third-party context menu handlers are never
/// loaded into the main application. User think time and shell operations
/// have no deadline. Unresponsive popup handlers are isolated and revoked.
pub fn context_menu(entry: &Entry, x: i32, y: i32) -> io::Result<()> {
    let path = &entry.path;
    let expected = serde_json::to_string(&entry.identity())?;
    wide(path).map_err(io::Error::other)?;
    with_fallback(|basic| {
        let mut command = helper()?;
        command
            .arg(if basic { "--basic" } else { "--menu" })
            .arg(path)
            .arg(x.to_string())
            .arg(y.to_string())
            .env(EXPECTED, &expected);
        supervise(command, START_MS, true)
    })
}

enum Outcome {
    Done,
    BeforeSelection,
}

fn with_fallback(mut attempt: impl FnMut(bool) -> io::Result<Outcome>) -> io::Result<()> {
    for basic in [false, true] {
        if matches!(attempt(basic)?, Outcome::Done) {
            return Ok(());
        }
    }
    Err(io::Error::other(sirius_i18n::t(
        "右键菜单与基础菜单均无法启动，请刷新后重试。",
    )))
}

fn supervise(mut command: Command, timeout: u32, foreground: bool) -> io::Result<Outcome> {
    let token = format!(
        r"Local\SiriusWorkspace.menu.{:?}",
        GUID::new().map_err(io::Error::other)?
    );
    let signal = unsafe {
        CreateEventW(None, true, false, &HSTRING::from(&token)).map_err(io::Error::other)?
    };
    let ready = unsafe { OwnedHandle::from_raw_handle(signal.0) };
    let blocked = responsiveness::create(&token)?;
    // The supervisor can revoke an unfinished menu, OR the child can finish
    // and invoke a command. Whichever side gets the permit excludes the other.
    let permit = unsafe {
        let h = CreateSemaphoreW(None, 1, 1, &permit_name(&token)).map_err(io::Error::other)?;
        OwnedHandle::from_raw_handle(h.0)
    };
    let revoke =
        || unsafe { WaitForSingleObject(HANDLE(permit.as_raw_handle()), 0) == WAIT_OBJECT_0 };
    let mut child = command.env(READY, token).spawn()?;
    let ev = HANDLE(ready.as_raw_handle());
    let proc = HANDLE(child.as_raw_handle());
    if foreground {
        unsafe {
            let _ = AllowSetForegroundWindow(child.id());
        }
    }
    let failed = unsafe {
        WaitForMultipleObjects(&[ev, proc], false, timeout) != WAIT_OBJECT_0
            || WaitForMultipleObjects(&[proc, HANDLE(blocked.as_raw_handle())], false, INFINITE)
                != WAIT_OBJECT_0
    };
    if failed && revoke() {
        if child.try_wait()?.is_none() {
            let _ = child.kill();
            child.wait()?;
        }
        return Ok(Outcome::BeforeSelection);
    }
    if child.wait()?.success() {
        Ok(Outcome::Done)
    } else if revoke() {
        Ok(Outcome::BeforeSelection)
    } else {
        Err(io::Error::other(sirius_i18n::t(
            "菜单操作未正常结束，文件可能已有变化。请先检查文件状态，避免重复操作。",
        )))
    }
}

fn permit_name(token: &str) -> HSTRING {
    HSTRING::from(format!("{token}.selection"))
}

fn finish_menu() -> WinResult<()> {
    let token = std::env::var(READY).map_err(|_| E_INVALIDARG)?;
    unsafe {
        let permit = OpenSemaphoreW(SYNCHRONIZATION_SYNCHRONIZE, false, &permit_name(&token))?;
        let _guard = OwnedHandle::from_raw_handle(permit.0);
        if WaitForSingleObject(permit, 0) != WAIT_OBJECT_0 {
            return Err(E_ABORT.into());
        }
    }
    Ok(())
}

thread_local! {
    static HANDLER:RefCell<Option<IContextMenu>>=const{RefCell::new(None)};
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if matches!(
        msg,
        WM_INITMENUPOPUP | WM_DRAWITEM | WM_MEASUREITEM | WM_MENUCHAR
    ) && let Some(menu) = HANDLER.with(|h| h.borrow().clone())
    {
        let mut result = LRESULT(0);
        unsafe {
            if let Ok(extended) = menu.cast::<IContextMenu3>() {
                if extended
                    .HandleMenuMsg2(msg, w, l, Some(&mut result))
                    .is_ok()
                {
                    return result;
                }
            } else if let Ok(extended) = menu.cast::<IContextMenu2>()
                && extended.HandleMenuMsg(msg, w, l).is_ok()
            {
                return LRESULT(1);
            }
        }
    }
    unsafe { DefWindowProcW(hwnd, msg, w, l) }
}

struct Owner(HWND);
impl Owner {
    fn new() -> WinResult<Self> {
        unsafe {
            let class = w!("Sirius.Workspace.ShellMenu");
            let module = HINSTANCE(GetModuleHandleW(None)?.0);
            let wc = WNDCLASSW {
                lpfnWndProc: Some(wndproc),
                lpszClassName: class,
                hInstance: module,
                ..Default::default()
            };
            if RegisterClassW(&wc) == 0 {
                return Err(windows::core::Error::from_thread());
            }
            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW,
                class,
                w!("Sirius Workspace"),
                WS_POPUP,
                0,
                0,
                0,
                0,
                None,
                None,
                Some(module),
                None,
            )?;
            Ok(Self(hwnd))
        }
    }
}
impl Drop for Owner {
    fn drop(&mut self) {
        HANDLER.with(|handler| handler.replace(None));
        unsafe {
            let _ = DestroyWindow(self.0);
        }
    }
}
struct Popup(HMENU);
impl Drop for Popup {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyMenu(self.0);
        }
    }
}

fn signal_ready() -> WinResult<()> {
    if let Ok(name) = std::env::var(READY) {
        unsafe {
            let signal = OpenEventW(EVENT_MODIFY_STATE, false, &HSTRING::from(&name))?;
            let _event = OwnedHandle::from_raw_handle(signal.0);
            SetEvent(signal)?;
        }
    }
    Ok(())
}

enum Request<'a> {
    One(&'a Path, Identity),
    Many(MenuSelection),
}

impl Request<'_> {
    fn check(&self, stale: impl FnOnce(io::Error) -> WinResult<()>) -> WinResult<bool> {
        let result = match self {
            Self::One(path, expected) => expected.verify(path).map(drop),
            Self::Many(items) => items.verify(),
        };
        if let Err(e) = result {
            stale(e)?;
            return Ok(false);
        }
        Ok(true)
    }
}

fn warn_changed(e: io::Error, signal: bool) -> WinResult<()> {
    // This is a cancelled request, not a failed menu handler. Do not
    // launch a fallback against a new occupant of the original path.
    if signal {
        finish_menu()?;
        signal_ready()?;
    }
    unsafe {
        MessageBoxW(
            None,
            &HSTRING::from(e.to_string()),
            w!("Sirius Workspace"),
            MB_OK | MB_ICONWARNING,
        );
    }
    Ok(())
}

pub(crate) fn show(path: &Path, x: i32, y: i32, basic: bool) -> WinResult<()> {
    let expected: Identity = std::env::var(EXPECTED)
        .ok()
        .and_then(|v| serde_json::from_str(&v).ok())
        .ok_or(E_INVALIDARG)?;
    display(Request::One(path, expected), x, y, basic)
}

pub(crate) fn show_batch(count: usize, x: i32, y: i32, basic: bool) -> WinResult<()> {
    display(Request::Many(MenuSelection::receive(count)?), x, y, basic)
}

fn display(request: Request<'_>, x: i32, y: i32, basic: bool) -> WinResult<()> {
    if !request.check(|e| warn_changed(e, true))? {
        return Ok(());
    }
    let children = match &request {
        Request::One(..) => None,
        Request::Many(items) => Some(batch::Children::bind(items)?),
    };
    // Resolving a large group of PIDLs can cross a replacement. Revalidate
    // before an extension gets access to those paths, as well as at dispatch.
    if children.is_some() && !request.check(|e| warn_changed(e, true))? {
        return Ok(());
    }
    let owner = Owner::new()?;
    let popup = Popup(unsafe { CreatePopupMenu()? });
    unsafe {
        let context = if basic {
            if children.is_some() {
                AppendMenuW(
                    popup.0,
                    MF_STRING,
                    2,
                    &HSTRING::from(sirius_i18n::t("在文件资源管理器中显示全部选中项")),
                )?;
            } else {
                AppendMenuW(
                    popup.0,
                    MF_STRING,
                    1,
                    &HSTRING::from(sirius_i18n::t("打开")),
                )?;
                AppendMenuW(
                    popup.0,
                    MF_STRING,
                    2,
                    &HSTRING::from(sirius_i18n::t("打开文件所在位置")),
                )?;
            }
            None
        } else {
            let menu: IContextMenu = match (&request, &children) {
                (Request::One(path, _), None) => {
                    let file = wide(path)?;
                    let item: IShellItem =
                        SHCreateItemFromParsingName(PCWSTR(file.as_ptr()), None)?;
                    item.BindToHandler(None, &BHID_SFUIObject)?
                }
                (Request::Many(_), Some(children)) => children.object(owner.0)?,
                _ => return Err(E_INVALIDARG.into()),
            };
            menu.QueryContextMenu(popup.0, 0, 1, 0x7FFF, CMF_NORMAL)
                .ok()?;
            if GetMenuItemCount(Some(popup.0)) <= 0 {
                return Err(E_FAIL.into());
            }
            HANDLER.with(|handler| handler.replace(Some(menu.clone())));
            Some(menu)
        };
        let observer =
            responsiveness::monitor(owner.0, std::time::Duration::from_secs(1), START_MS)?;
        signal_ready()?;
        let _ = SetForegroundWindow(owner.0);
        let selection = TrackPopupMenu(
            popup.0,
            TPM_RETURNCMD | TPM_RIGHTBUTTON,
            x,
            y,
            None,
            owner.0,
            None,
        )
        .0;
        drop(observer);
        // From here on the user has selected a verb or dismissed the menu.
        // Never present another popup if InvokeCommand or cleanup crashes.
        finish_menu()?;
        // The menu may have remained open while the file was replaced.
        if selection == 0 || !request.check(|e| warn_changed(e, false))? {
            return Ok(());
        }
        if let Some(menu) = context {
            let invoke = CMINVOKECOMMANDINFO {
                cbSize: size_of::<CMINVOKECOMMANDINFO>() as u32,
                hwnd: owner.0,
                lpVerb: PCSTR((selection - 1) as usize as *const u8),
                nShow: SW_SHOWNORMAL.0,
                ..Default::default()
            };
            menu.InvokeCommand(&invoke)?;
        } else {
            match (&request, &children, selection) {
                (Request::One(path, _), None, 1) => {
                    open(path).map_err(|_| windows::core::Error::from_thread())?
                }
                (Request::One(path, _), None, 2) => {
                    reveal(path).map_err(|_| windows::core::Error::from_thread())?
                }
                (Request::Many(_), Some(children), 2) => children.reveal()?,
                _ => return Err(E_INVALIDARG.into()),
            }
        }
    }
    Ok(())
}
