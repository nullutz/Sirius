//! Opt-in, compositor-owned material. No screen sampling, additional HWND,
//! window region, or resize-time work. Windows can suspend the effect even
//! while the attribute is selected, e.g. when the window is inactive.
use super::Render;
use windows_sys::{
    Win32::{
        Foundation::HWND,
        Graphics::Dwm::*,
        System::{Power::*, Registry::*},
        UI::{Accessibility::*, WindowsAndMessaging::*},
    },
    core::w,
};

#[derive(Default)]
pub(super) struct Backdrop {
    // Cache denied requests as well as successful ones. Never query system
    // preferences or send a DWM request on every animation or resize frame.
    requested_dark: Option<bool>,
    invalidated: bool,
    active: bool,
    needs_reset: bool,
}

impl Backdrop {
    pub(super) fn active(&self) -> bool {
        self.active
    }

    pub(super) fn invalidate(&mut self) {
        self.invalidated = true;
    }

    pub(super) fn sync(&mut self, hwnd: HWND, theme: &Render, hardware: bool) {
        let dark = (hardware && theme.hardware_acceleration && theme.frosted && !theme.low_power)
            .then_some(theme.dark);
        self.transition(dark, permitted, |value| apply(hwnd, value));
    }

    fn transition(
        &mut self,
        dark: Option<bool>,
        available: impl FnOnce() -> bool,
        mut select: impl FnMut(Option<bool>) -> bool,
    ) {
        if self.requested_dark == dark && !self.invalidated {
            return;
        }
        self.invalidated = false;
        self.requested_dark = dark;
        self.active = false;
        if dark.is_some() && available() {
            self.needs_reset = true;
            if select(dark) {
                self.active = true;
                return;
            }
        }
        // A failed readback may follow a successful write. Always try to
        // restore plain transparency in that case, including on device loss.
        if self.needs_reset && select(None) {
            self.needs_reset = false;
        }
    }
}

fn permitted() -> bool {
    let mut composition = 0;
    let mut contrast = HIGHCONTRASTW {
        cbSize: size_of::<HIGHCONTRASTW>() as u32,
        ..Default::default()
    };
    let mut power = SYSTEM_POWER_STATUS::default();
    let mut transparency = 0u32;
    let mut size = size_of_val(&transparency) as u32;
    unsafe {
        DwmIsCompositionEnabled(&mut composition) >= 0
            && composition != 0
            && GetSystemMetrics(SM_REMOTESESSION) == 0
            && SystemParametersInfoW(
                SPI_GETHIGHCONTRAST,
                contrast.cbSize,
                (&raw mut contrast).cast(),
                0,
            ) != 0
            && contrast.dwFlags & HCF_HIGHCONTRASTON == 0
            && GetSystemPowerStatus(&mut power) != 0
            && power.SystemStatusFlag == 0
            && RegGetValueW(
                HKEY_CURRENT_USER,
                w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
                w!("EnableTransparency"),
                RRF_RT_REG_DWORD,
                std::ptr::null_mut(),
                (&raw mut transparency).cast(),
                &mut size,
            ) == 0
            && transparency == 1
    }
}

pub(super) fn read_kind(hwnd: HWND) -> Option<i32> {
    let mut kind = -1i32;
    let result = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_SYSTEMBACKDROP_TYPE as u32,
            (&raw mut kind).cast(),
            size_of_val(&kind) as u32,
        )
    };
    (result >= 0).then_some(kind)
}

fn apply(hwnd: HWND, dark: Option<bool>) -> bool {
    let kind = if dark.is_some() {
        DWMSBT_TRANSIENTWINDOW
    } else {
        DWMSBT_NONE
    };
    let write = |attribute: i32, value: i32| unsafe {
        DwmSetWindowAttribute(
            hwnd,
            attribute as u32,
            (&raw const value).cast(),
            size_of_val(&value) as u32,
        ) >= 0
    };
    // Probe the documented material attribute before changing the theme on
    // older versions of Windows. This window has no system caption.
    if !write(DWMWA_SYSTEMBACKDROP_TYPE, kind) {
        return false;
    }
    let _ = write(
        DWMWA_USE_IMMERSIVE_DARK_MODE,
        i32::from(dark.unwrap_or(false)),
    );
    read_kind(hwnd) == Some(kind)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capability_changes_and_backend_loss_only_transition_once() {
        let mut state = Backdrop::default();
        let mut calls = Vec::new();
        state.transition(None, || unreachable!(), |_| unreachable!());
        for _ in 0..512 {
            state.transition(
                Some(false),
                || true,
                |m| {
                    calls.push(m);
                    true
                },
            );
        }
        assert!(state.active());
        assert_eq!(calls, [Some(false)]);
        state.transition(
            Some(true),
            || true,
            |m| {
                calls.push(m);
                true
            },
        );
        state.invalidate();
        state.transition(
            Some(true),
            || false,
            |m| {
                calls.push(m);
                true
            },
        );
        assert!(!state.active());
        state.transition(Some(true), || unreachable!(), |_| unreachable!());
        state.invalidate();
        state.transition(
            Some(true),
            || true,
            |m| {
                calls.push(m);
                true
            },
        );
        assert!(state.active());
        state.transition(
            None,
            || unreachable!(),
            |m| {
                calls.push(m);
                true
            },
        );
        assert!(!state.active());
        assert_eq!(calls, [Some(false), Some(true), None, Some(true), None]);
    }

    #[test]
    fn rejection_cleans_up_partial_writes_and_never_retries_on_every_frame() {
        let mut state = Backdrop::default();
        let mut calls = Vec::new();
        for _ in 0..512 {
            state.transition(
                Some(false),
                || true,
                |m| {
                    calls.push(m);
                    false
                },
            );
        }
        assert!(!state.active());
        assert_eq!(calls, [Some(false), None]);
        state.transition(
            None,
            || unreachable!(),
            |m| {
                calls.push(m);
                true
            },
        );
        state.invalidate();
        state.transition(None, || unreachable!(), |_| unreachable!());
        assert_eq!(calls, [Some(false), None, None]);
    }
}
