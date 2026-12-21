//! Keep panels below ordinary applications. Only an active Shell desktop
//! may restore hidden/minimized panels or bring them forward after Win+D.
use super::*;
use crate::desktop_click::{class_is, pid};
use std::cell::Cell;
use windows_sys::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows_sys::core::w;

thread_local! {
    static BROKER: Cell<HWND> = const { Cell::new(NONE) };
}

pub(super) struct Watch {
    foreground: HWINEVENTHOOK,
    shown: HWINEVENTHOOK,
    refresh: HWINEVENTHOOK,
}

fn hook_desktop_refresh() -> HWINEVENTHOOK {
    let view = sirius_platform::probe_host().def_view as HWND;
    if view.is_null() {
        return std::ptr::null_mut();
    }
    let mut explorer_pid = 0;
    let thread = unsafe { GetWindowThreadProcessId(view, &mut explorer_pid) };
    if explorer_pid == 0 || thread == 0 {
        return std::ptr::null_mut();
    }
    unsafe {
        SetWinEventHook(
            EVENT_OBJECT_REORDER,
            EVENT_OBJECT_REORDER,
            NONE,
            Some(desktop_reordered),
            explorer_pid,
            thread,
            WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
        )
    }
}

impl Watch {
    pub(super) fn start(owner: HWND) -> Option<Self> {
        if owner.is_null() || !BROKER.get().is_null() {
            return None;
        }
        let hook = |event| unsafe {
            SetWinEventHook(
                event,
                event,
                NONE,
                Some(window_event),
                0,
                0,
                WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
            )
        };
        let foreground = hook(EVENT_SYSTEM_FOREGROUND);
        if foreground.is_null() {
            return None;
        }
        // A background launch may show a window without ever activating it.
        // Keep foreground recovery working even if this optional hook fails.
        let shown = hook(EVENT_OBJECT_SHOW);
        // Observe Windows Desktop right-click -> Refresh (and desktop F5) on
        // Explorer's own SHELLDLL_DefView thread only, without polling.
        let refresh = hook_desktop_refresh();
        BROKER.set(owner);
        Some(Self {
            foreground,
            shown,
            refresh,
        })
    }

    /// Re-attach the desktop refresh hook after Explorer restarts (TaskbarCreated).
    pub(super) fn reattach_refresh(&mut self) {
        if !self.refresh.is_null() {
            unsafe {
                UnhookWinEvent(self.refresh);
            }
        }
        self.refresh = hook_desktop_refresh();
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        BROKER.set(NONE);
        unsafe {
            UnhookWinEvent(self.foreground);
            if !self.shown.is_null() {
                UnhookWinEvent(self.shown);
            }
            if !self.refresh.is_null() {
                UnhookWinEvent(self.refresh);
            }
        }
    }
}

unsafe extern "system" fn desktop_reordered(
    _: HWINEVENTHOOK,
    _: u32,
    h: HWND,
    object: i32,
    child: i32,
    _: u32,
    _: u32,
) {
    let owner = BROKER.get();
    if owner.is_null() || h.is_null() || object != OBJID_CLIENT || child != CHILDID_SELF as i32 {
        return;
    }
    let shell = unsafe { GetShellWindow() };
    let explorer = if shell.is_null() { 0 } else { pid(shell) };
    if explorer == 0 || pid(h) != explorer || !class_is(h, "SysListView32") {
        return;
    }
    let parent = unsafe { GetAncestor(h, GA_PARENT) };
    if !parent.is_null() && pid(parent) == explorer && class_is(parent, "SHELLDLL_DefView") {
        post(owner, DESKTOP_REFRESH, 0, 0);
    }
}

// Out-of-context callbacks run on the registering thread, including while
// an OLE or Shell modal loop is pumping. Never borrow the application here.
unsafe extern "system" fn window_event(
    _: HWINEVENTHOOK,
    event: u32,
    h: HWND,
    object: i32,
    child: i32,
    _: u32,
    _: u32,
) {
    let owner = BROKER.get();
    if owner.is_null()
        || h.is_null()
        || object != OBJID_WINDOW
        || child != CHILDID_SELF as i32
        || unsafe { GetAncestor(h, GA_ROOT) } != h
    {
        return;
    }
    let shell = unsafe { GetShellWindow() };
    if !shell.is_null() && (h == shell || (class_is(h, "WorkerW") && pid(h) == pid(shell))) {
        // Validate the Shell branch again when each recovery timer fires.
        if event == EVENT_SYSTEM_FOREGROUND {
            post(owner, DESKTOP_RETURN, 0, 0);
        }
    } else if ordinary_window(h) {
        post(owner, LOWER_PANELS, 0, 0);
    }
}

fn ordinary_window(h: HWND) -> bool {
    unsafe {
        IsWindowVisible(h) != 0
            && IsIconic(h) == 0
            && GetWindowLongW(h, GWL_EXSTYLE) as u32 & (WS_EX_TOOLWINDOW | WS_EX_TOPMOST) == 0
    }
}

fn active_desktop() -> Option<HWND> {
    unsafe { desktop_root(GetShellWindow(), GetForegroundWindow()) }
}

pub(super) fn desktop_for_ordering() -> Option<HWND> {
    // The icon view can belong to a WorkerW above Progman. Using Progman
    // unconditionally could put the panels behind the visible desktop.
    let view = sirius_platform::probe_host().def_view as HWND;
    unsafe {
        let shell = GetShellWindow();
        let root = if view.is_null() {
            shell
        } else {
            GetAncestor(view, GA_ROOT)
        };
        desktop_root(shell, root)
    }
}

pub(super) fn is_desktop_background(h: HWND) -> bool {
    !h.is_null() && unsafe { desktop_root(GetShellWindow(), GetAncestor(h, GA_ROOT)).is_some() }
}

fn desktop_root(shell: HWND, h: HWND) -> Option<HWND> {
    if h.is_null() || shell.is_null() {
        return None;
    }
    unsafe {
        let explorer = pid(shell);
        if explorer == 0
            || pid(h) != explorer
            || GetAncestor(h, GA_ROOT) != h
            || IsWindowVisible(h) == 0
            || IsIconic(h) != 0
            || GetWindowLongW(h, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST != 0
        {
            return None;
        }
        if shell == h && class_is(h, "Progman") {
            return Some(h);
        }
        if class_is(h, "WorkerW") && contains_def_view(h, explorer, 4) {
            return Some(h);
        }
        None
    }
}

fn contains_def_view(parent: HWND, explorer: u32, depth: u8) -> bool {
    unsafe {
        let view = FindWindowExW(parent, NONE, w!("SHELLDLL_DefView"), std::ptr::null());
        if !view.is_null() && pid(view) == explorer {
            return true;
        }
        if depth == 0 {
            return false;
        }
        let mut child = NONE;
        for _ in 0..64 {
            child = FindWindowExW(parent, child, w!("WorkerW"), std::ptr::null());
            if child.is_null() {
                break;
            }
            if pid(child) == explorer && contains_def_view(child, explorer, depth - 1) {
                return true;
            }
        }
        false
    }
}

// Collect only our own obscured panels in front-to-back order. A finite
// walk guards against HWND destruction or reordering during enumeration.
fn behind(root: HWND, panels: &BTreeMap<Id, Canvas>) -> Vec<Id> {
    let mut order = Vec::new();
    let mut next = root;
    for _ in 0..2048 {
        next = unsafe { GetWindow(next, GW_HWNDNEXT) };
        if next.is_null() || next == root {
            break;
        }
        if let Some((&id, _)) = panels.iter().find(|(_, p)| p.shown && p.h == next)
            && !order.contains(&id)
        {
            order.push(id);
        }
    }
    order
}

fn needs_restore(p: &Canvas) -> bool {
    if !p.reachable() {
        return true;
    }
    let mut rect = RECT::default();
    let height = if p.cfg.collapsed {
        sirius_render::header_height(p.dpi)
    } else {
        p.rect.h
    };
    unsafe {
        GetWindowRect(p.h, &mut rect) == 0
            || (
                rect.left,
                rect.top,
                rect.right - rect.left,
                rect.bottom - rect.top,
            ) != (p.rect.x, p.rect.y, p.rect.w, height)
    }
}

fn place_after(panel: HWND, after: HWND) {
    let flags = SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_NOMOVE | SWP_NOSIZE;
    unsafe {
        SetWindowPos(panel, after, 0, 0, 0, 0, flags);
        // A foreign insert-after window can become topmost mid-operation.
        if GetWindowLongW(panel, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST != 0 {
            SetWindowPos(panel, HWND_NOTOPMOST, 0, 0, 0, 0, flags);
        }
    }
}

pub(super) fn place_above_desktop(panel: HWND, root: HWND) {
    let prev = unsafe { GetWindow(root, GW_HWNDPREV) };
    if prev == panel {
        return;
    }
    let after = if prev.is_null()
        || unsafe { GetWindowLongW(prev, GWL_EXSTYLE) } as u32 & WS_EX_TOPMOST != 0
    {
        HWND_TOP
    } else {
        prev
    };
    place_after(panel, after);
}

#[derive(Default, PartialEq)]
pub(super) enum Layer {
    #[default]
    Desktop,
    // Deliberate recall lasts until an application opens or takes focus.
    Raised,
    Pending,
}

impl App {
    pub(super) fn yield_to_apps(&mut self) {
        if self.drag.is_some() {
            self.layer = Layer::Pending;
            return;
        }
        self.layer = Layer::Desktop;
        if !self.diagnostic
            && self.running
            && !self.hidden
            && let Some(root) = desktop_for_ordering()
        {
            self.lower_above(root);
        }
    }

    // Walk upwards from the desktop. Panels already below the lowest app
    // need no work. Never raise a panel from behind the Shell here.
    fn lower_above(&self, root: HWND) {
        let mut panels: std::collections::HashSet<_> = self
            .panels
            .values()
            .filter(|p| {
                p.shown && !p.failed && unsafe { IsWindowVisible(p.h) != 0 && IsIconic(p.h) == 0 }
            })
            .map(|p| p.h)
            .collect();
        let mut next = root;
        let mut after = NONE;
        let mut order = Vec::new();
        for _ in 0..2048 {
            if panels.is_empty() {
                break;
            }
            next = unsafe { GetWindow(next, GW_HWNDPREV) };
            if next.is_null() || next == root {
                break;
            }
            if panels.remove(&next) {
                if !after.is_null() {
                    order.push(next);
                }
            } else if after.is_null() && ordinary_window(next) {
                after = next;
            }
        }
        // Insert bottom to top after the same window to preserve the order
        // of overlapping panels. Never use a topmost insert-after handle.
        for h in order {
            if !ordinary_window(after) {
                return;
            }
            place_after(h, after);
        }
    }

    pub(super) fn desktop_returned(&mut self) {
        if !self.diagnostic {
            self.repair_desktop(active_desktop);
        }
    }

    fn repair_desktop(&mut self, active: impl Fn() -> Option<HWND>) {
        if self.hidden || !self.running || self.guard.frozen() || self.drag.is_some() {
            return;
        }
        let Some(root) = active() else { return };
        // Restoring a minimized HWND can move it above other applications.
        // Record its position before ShowWindow, then put the recovered
        // windows back directly above the desktop in the same order.
        let mut order = behind(root, &self.panels);
        let repairs: Vec<_> = self
            .panels
            .iter()
            .filter(|(_, p)| p.shown && (!p.failed || p.retry_desktop) && needs_restore(p))
            .map(|(&id, _)| id)
            .collect();
        for id in repairs {
            if active() != Some(root) {
                return;
            }
            if self.render_panel(id, true) && !order.contains(&id) {
                order.push(id);
            }
        }
        for id in order {
            let p = &self.panels[&id];
            if p.failed || !p.shown {
                continue;
            }
            if active() != Some(root) {
                return;
            }
            place_above_desktop(p.h, root);
        }
        if self.layer != Layer::Raised && active() == Some(root) {
            self.lower_above(root);
        }
    }
}

#[cfg(test)]
mod tests;
