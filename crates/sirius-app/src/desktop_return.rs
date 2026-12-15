//! Compatibility mode: Show Desktop can minimize a tool window or move the
//! Shell in front of it. Observe Shell activation, never a keyboard shortcut.
//! Only change Sirius windows and only while that desktop remains foreground.
use super::*;
use crate::desktop_click::{class_is, pid};
use std::cell::Cell;
use windows_sys::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows_sys::core::w;

thread_local! {
    static BROKER: Cell<HWND> = const { Cell::new(NONE) };
}

pub(super) struct Watch(HWINEVENTHOOK);

impl Watch {
    pub(super) fn start(owner: HWND) -> Option<Self> {
        if owner.is_null() || !BROKER.get().is_null() {
            return None;
        }
        let hook = unsafe {
            SetWinEventHook(
                EVENT_SYSTEM_FOREGROUND,
                EVENT_SYSTEM_FOREGROUND,
                NONE,
                Some(foreground),
                0,
                0,
                WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
            )
        };
        if hook.is_null() {
            return None;
        }
        BROKER.set(owner);
        Some(Self(hook))
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        BROKER.set(NONE);
        unsafe {
            UnhookWinEvent(self.0);
        }
    }
}

// Out-of-context callbacks run on the registering thread, including while
// an OLE or Shell modal loop is pumping. Never borrow the application here.
unsafe extern "system" fn foreground(
    _: HWINEVENTHOOK,
    _: u32,
    h: HWND,
    _: i32,
    _: i32,
    _: u32,
    _: u32,
) {
    let owner = BROKER.get();
    // The Shell may still be rebuilding its window tree. Validate the
    // foreground and desktop branch again when each timer fires.
    if !owner.is_null() && !h.is_null() {
        let shell = unsafe { GetShellWindow() };
        if !shell.is_null() && (h == shell || (class_is(h, "WorkerW") && pid(h) == pid(shell))) {
            post(owner, DESKTOP_RETURN, 0, 0);
        }
    }
}

fn active_desktop() -> Option<HWND> {
    unsafe { desktop_root(GetShellWindow(), GetForegroundWindow()) }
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
        if class_is(h, "WorkerW") {
            let view = FindWindowExW(h, NONE, w!("SHELLDLL_DefView"), std::ptr::null());
            if !view.is_null() && pid(view) == explorer {
                return Some(h);
            }
        }
        None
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

impl App {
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
            unsafe {
                // Insert directly above the desktop, under ordinary apps.
                // A topmost insert-after handle could promote our window.
                let prev = GetWindow(root, GW_HWNDPREV);
                if prev == p.h {
                    continue;
                }
                let after = if prev.is_null()
                    || GetWindowLongW(prev, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST != 0
                {
                    HWND_TOP
                } else {
                    prev
                };
                let flags = SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_NOMOVE | SWP_NOSIZE;
                SetWindowPos(p.h, after, 0, 0, 0, 0, flags);
                if GetWindowLongW(p.h, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST != 0 {
                    SetWindowPos(p.h, HWND_NOTOPMOST, 0, 0, 0, 0, flags);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
