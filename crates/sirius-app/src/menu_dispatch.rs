//! A menu click starts a short-lived client. It may wait here, never in
//! Explorer. An unclaimed request is cancelled on timeout or owner exit.
use super::*;
use sirius_menu::Action;
use std::{collections::VecDeque, ptr::null, time::Duration};
use windows_sys::{Win32::System::Threading::*, core::w};
#[cfg(test)]
mod tests;

const NAME: &str = r"Local\SiriusWorkspace.Main.v1";
const MARK: *const u16 = w!("SiriusWorkspace.MenuReceiver.v2");
const TIMEOUT: Duration = Duration::from_secs(12);
const EXITING: &str = "主实例已退出或正在安装，未执行菜单命令。请稍后重试。";
const EXPIRED: &str = "主实例暂未响应，菜单命令已取消。请稍后重试。";

struct Handle(HANDLE);
impl Handle {
    fn new(raw: HANDLE) -> Result<Self, String> {
        if raw.is_null() {
            Err(std::io::Error::last_os_error().to_string())
        } else {
            Ok(Self(raw))
        }
    }
}
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}

// The setup program uses the same named object as an unowned presence
// guard. Only the main UI thread owns the mutex for its entire lifetime.
pub(super) struct Instance(Handle);
impl Drop for Instance {
    fn drop(&mut self) {
        unsafe {
            ReleaseMutex(self.0.0);
        }
    }
}

#[derive(Clone, Copy)]
struct Request {
    action: Action,
    nonce: usize,
}
impl Request {
    fn name(self, pid: u32) -> String {
        format!(
            r"Local\SiriusWorkspace.Menu.{pid}.{}.{:x}",
            self.action.encode(),
            self.nonce
        )
    }
    fn open(self) -> Option<Ticket> {
        let name = self.name(std::process::id());
        unsafe {
            Some(Ticket {
                permit: Handle::new(OpenSemaphoreW(
                    SYNCHRONIZATION_SYNCHRONIZE,
                    0,
                    wide(&name).as_ptr(),
                ))
                .ok()?,
                accepted: Handle::new(OpenEventW(
                    EVENT_MODIFY_STATE,
                    0,
                    wide(&(name + ".ack")).as_ptr(),
                ))
                .ok()?,
            })
        }
    }
    fn claim(self) -> bool {
        let Some(ticket) = self.open() else {
            return false;
        };
        if !ticket.take() {
            return false;
        }
        unsafe {
            SetEvent(ticket.accepted.0);
        }
        true
    }
}

struct Ticket {
    permit: Handle,
    accepted: Handle,
}
impl Ticket {
    fn create(pid: u32, action: Action) -> Result<(Request, Self), String> {
        let random = sirius_ipc::generate_token()?;
        let nonce = usize::from_str_radix(&random[..size_of::<usize>() * 2], 16)
            .map_err(|e| e.to_string())?;
        let request = Request { action, nonce };
        let name = request.name(pid);
        let permit_name = wide(&name);
        let ack_name = wide(&(name + ".ack"));
        unsafe {
            SetLastError(ERROR_SUCCESS);
            let permit = Handle::new(CreateSemaphoreW(null(), 1, 1, permit_name.as_ptr()))?;
            if GetLastError() == ERROR_ALREADY_EXISTS {
                return Err(sirius_i18n::t("菜单请求冲突").into());
            }
            SetLastError(ERROR_SUCCESS);
            let accepted = Handle::new(CreateEventW(null(), 1, 0, ack_name.as_ptr()))?;
            if GetLastError() == ERROR_ALREADY_EXISTS {
                return Err(sirius_i18n::t("菜单请求冲突").into());
            }
            Ok((request, Self { permit, accepted }))
        }
    }
    // Exactly one side can consume this permit. Even a duplicate window
    // message cannot replay it. A cancelled message is harmless if a modal
    // dialog dispatches it much later.
    fn take(&self) -> bool {
        unsafe { WaitForSingleObject(self.permit.0, 0) == WAIT_OBJECT_0 }
    }
}

fn wait(main: &Handle, other: Option<&Handle>, ms: u32) -> Result<bool, String> {
    let objects = [main.0, other.map_or(NONE, |o| o.0)];
    let count = if other.is_some() { 2 } else { 1 };
    let result = unsafe { WaitForMultipleObjects(count, objects.as_ptr(), 0, ms) };
    match result {
        WAIT_OBJECT_0 | WAIT_ABANDONED_0 => {
            unsafe {
                ReleaseMutex(main.0);
            }
            Err(sirius_i18n::t(EXITING).into())
        }
        WAIT_TIMEOUT => Ok(false),
        n if n == WAIT_OBJECT_0 + 1 || n == WAIT_ABANDONED_0 + 1 => Ok(true),
        _ => Err(std::io::Error::last_os_error().to_string()),
    }
}

pub(super) fn instance(action: Option<Action>) -> Result<Option<Instance>, String> {
    launch(NAME, OWNER, action, TIMEOUT)
}

fn launch(
    name: &str,
    class: *const u16,
    action: Option<Action>,
    timeout: Duration,
) -> Result<Option<Instance>, String> {
    let main_name = wide(name);
    let (main, exists) = unsafe {
        SetLastError(ERROR_SUCCESS);
        let h = Handle::new(CreateMutexW(null(), 1, main_name.as_ptr()))?;
        (h, GetLastError() == ERROR_ALREADY_EXISTS)
    };
    if !exists {
        return Ok(Some(Instance(main)));
    }

    let end = Instant::now() + timeout;
    let remaining = || end.saturating_duration_since(Instant::now()).as_millis() as u32;
    // Serialize secondary senders during startup. Wait on the original
    // owner as well, so a restart cannot inherit an earlier invocation.
    let gate = Handle::new(unsafe {
        CreateMutexW(null(), 0, wide(&format!("{name}.dispatch")).as_ptr())
    })?;
    if !wait(&main, Some(&gate), remaining())? {
        return Err(sirius_i18n::t(EXPIRED).into());
    }
    let _gate = Instance(gate);
    let action = action.unwrap_or_else(|| Action::new(7).unwrap());
    loop {
        if remaining() == 0 {
            return Err(sirius_i18n::t(EXPIRED).into());
        }
        let h = unsafe { FindWindowW(class, null()) };
        let mut pid = 0;
        if !h.is_null()
            && unsafe { GetWindowThreadProcessId(h, &mut pid) } != 0
            && unsafe { GetPropW(h, MARK) } as usize == pid as usize
        {
            let (request, ticket) = Ticket::create(pid, action)?;
            if unsafe { PostMessageW(h, FORWARD, action.encode(), request.nonce as isize) } == 0 {
                return Err(std::io::Error::last_os_error().to_string());
            }
            let outcome = wait(&main, Some(&ticket.accepted), remaining());
            if matches!(outcome, Ok(true)) || !ticket.take() {
                return Ok(None);
            }
            return Err(outcome
                .err()
                .unwrap_or_else(|| sirius_i18n::t(EXPIRED).into()));
        }
        wait(&main, None, remaining().min(25))?;
    }
}

pub(super) fn ready(h: HWND) -> Result<(), String> {
    if unsafe { SetPropW(h, MARK, std::process::id() as usize as HANDLE) } == 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    Ok(())
}
pub(super) fn retiring(h: HWND) {
    unsafe {
        RemovePropW(h, MARK);
    }
}

#[derive(Default)]
pub(super) struct Queue(VecDeque<Pending>);
struct Pending {
    action: Action,
    scope: Option<tray::Scope>,
    remote: Option<Request>,
    until: Instant,
}

impl App {
    pub(super) fn menu_action(&mut self, action: Action) {
        self.enqueue_menu(action, None, None);
    }
    pub(super) fn tray_action(&mut self, action: Action, scope: tray::Scope) {
        self.enqueue_menu(action, None, Some(scope));
    }
    pub(super) fn forwarded(&mut self, w: WPARAM, l: LPARAM) {
        let Some(action) = Action::decode(w) else {
            return;
        };
        let request = Request {
            action,
            nonce: l as usize,
        };
        if request.open().is_none()
            || self
                .menu_queue
                .0
                .iter()
                .any(|p| p.remote.is_some_and(|r| r.nonce == request.nonce))
        {
            return;
        }
        self.enqueue_menu(action, Some(request), None);
    }
    fn enqueue_menu(
        &mut self,
        action: Action,
        remote: Option<Request>,
        scope: Option<tray::Scope>,
    ) {
        self.menu_queue.0.push_back(Pending {
            action,
            scope,
            remote,
            until: Instant::now() + TIMEOUT,
        });
        self.drain_menu();
    }
    pub(super) fn drain_menu(&mut self) {
        while self.running
            && let Some(pending) = self.menu_queue.0.front()
        {
            if pending.until <= Instant::now() {
                if self.menu_queue.0.pop_front().unwrap().remote.is_none() {
                    error(sirius_i18n::t(EXPIRED));
                }
                continue;
            }
            if pending.action.needs_placement() && self.guard.frozen() {
                timer(self.owner, TIMER_MENU, 75);
                return;
            }
            let pending = self.menu_queue.0.pop_front().unwrap();
            if pending.remote.is_some_and(|r| !r.claim()) {
                continue;
            }
            if let Some(cmd) = pending.action.resolve(
                self.hidden || self.shell_hid_panels(),
                self.state().locked,
                self.session.can_undo(),
            ) && pending.scope.is_none_or(|scope| scope.applies(self, cmd))
            {
                self.command(cmd);
            }
        }
    }
}
