//! A native RGB edit alongside the continuous HSV picker. Keep partial text
//! private to its panel, even across unrelated settings refreshes.
use super::*;
use std::cell::Cell;

const SUBMIT: u32 = 0x714;
thread_local! {
    static SYNC: Cell<bool> = const { Cell::new(false) };
}

pub(super) fn synchronizing(command: usize) -> bool {
    command & 0xffff == HEX && SYNC.get()
}

fn text(h: HWND) -> String {
    let mut buf = [0u16; 34];
    let n = unsafe { GetWindowTextW(h, buf.as_mut_ptr(), buf.len() as i32) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

fn parse(value: &str) -> Option<u32> {
    let value = value.trim();
    let digits = value.strip_prefix('#').unwrap_or(value);
    if digits.len() != 6 || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    u32::from_str_radix(digits, 16).ok()
}

pub(super) fn read(h: HWND) -> Option<u32> {
    parse(&text(h))
}

pub(super) fn sync(h: HWND, color: Option<u32>) {
    let label = color.map(|c| format!("#{c:06X}")).unwrap_or_default();
    if text(h) != label {
        // SetWindowText generates synchronous EN_CHANGE. Do not enqueue
        // another user operation or replace a partial draft on the next tick.
        let old = SYNC.replace(true);
        unsafe {
            SetWindowTextW(h, wide(&label).as_ptr());
        }
        SYNC.set(old);
    }
}

pub(super) fn handle_key(s: &Settings, msg: &MSG) -> bool {
    unsafe {
        match msg.wParam as u16 {
            VK_RETURN => {
                SendMessageW(
                    s.h,
                    WM_COMMAND,
                    HEX | ((SUBMIT as usize) << 16),
                    msg.hwnd as _,
                );
            }
            VK_ESCAPE if s.color_draft.is_some() => {
                SendMessageW(s.h, WM_COMMAND, CANCEL_PREVIEW, 0);
            }
            VK_A if key(VK_CONTROL) => {
                SendMessageW(msg.hwnd, EM_SETSEL, 0, -1);
            }
            _ => return false,
        }
    }
    true
}

impl App {
    pub(super) fn color_input(&mut self, code: u32) {
        let Some(s) = self.settings.as_ref() else {
            return;
        };
        let id = s.selected;
        let edit = s.get(HEX);
        let draft = s.color_draft == Some(id);
        match code {
            EN_CHANGE => {
                if let Some(rgb) = read(edit) {
                    self.adjust(HEX, rgb, false);
                } else {
                    self.cancel_look();
                }
                self.settings.as_mut().unwrap().color_draft = Some(id);
            }
            EN_KILLFOCUS | SUBMIT if draft => {
                if let Some(rgb) = read(edit) {
                    self.adjust(HEX, rgb, true);
                } else if code == EN_KILLFOCUS {
                    self.cancel_look();
                }
            }
            EN_SETFOCUS | EN_KILLFOCUS | SUBMIT => {}
            _ => return,
        }
        if self.settings.is_some() {
            self.show_settings(false);
            if matches!(code, EN_SETFOCUS | SUBMIT) && unsafe { GetFocus() } == edit {
                unsafe {
                    SendMessageW(edit, EM_SETSEL, 0, -1);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn color_syntax_and_compact_work_areas() {
        for (text, value) in [(" #010fF1 ", 0x010ff1), ("000000", 0), ("FFFFFF", 0xffffff)] {
            assert_eq!(parse(text), Some(value));
        }
        for text in [
            "",
            "123",
            "#12345",
            "+12345",
            "ＦＦＦＦＦＦ",
            "#12gg56",
            "#1234567",
        ] {
            assert_eq!(parse(text), None);
        }
        for (dpi, w, h) in [
            (96, 620, 340),
            (192, 580, 314),
            (288, 1152, 592),
            (192, 2400, 1400),
        ] {
            let fit = content_dpi(dpi, w, h);
            assert!(WIDTH * fit / 96 <= w && HEIGHT * fit / 96 <= h);
            assert!(fit <= dpi as i32);
        }
    }

    #[test]
    #[ignore = "real controls on a private non-input desktop"]
    fn private_settings_appearance() -> Result<(), String> {
        crate::isolated::IsolatedDesktop::create()?.run(|| unsafe {
            let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
            let desktop = dir.path().join("Desktop");
            std::fs::create_dir(&desktop).map_err(|e| e.to_string())?;
            let mut app = diagnostic::make_app(dir.path().join("profile"), &desktop)?;
            let id = app.state().panels[0].id;
            let old = app.state().panel(id).unwrap().accent;
            app.sync();
            app.panel_settings(id);
            let form = app.settings.as_ref().unwrap();
            let win = form.h;
            let edit = form.get(HEX);
            let picker = form.get(COLOR);
            let opacity = form.get(OPACITY);
            let rev = app.revision;
            let drain = |a: &mut App| {
                while let Some(e) = pop() {
                    a.event(e);
                }
            };
            let type_text = |a: &mut App, value: &str| {
                SendMessageW(edit, EM_SETSEL, 0, -1);
                SendMessageW(edit, EM_REPLACESEL, 1, wide(value).as_ptr() as _);
                drain(a);
            };
            let press = |a: &mut App, key: u16| {
                assert!(a.settings.as_ref().unwrap().key(&MSG {
                    hwnd: edit,
                    message: WM_KEYDOWN,
                    wParam: key as _,
                    ..Default::default()
                }));
                drain(a);
            };
            ShowWindow(win, SW_SHOWNOACTIVATE);
            SetFocus(edit);
            drain(&mut app);
            assert_eq!(GetFocus(), edit);
            assert_eq!(read(edit), Some(old));
            type_text(&mut app, "#12");
            app.show_settings(false);
            assert_eq!(text(edit), "#12");
            assert!(app.settings.as_ref().unwrap().info.hex_invalid);
            press(&mut app, VK_ESCAPE);
            assert_eq!(read(edit), Some(old));
            type_text(&mut app, "#1CeF24");
            assert_eq!(palette::rgb(picker), 0x1cef24);
            assert_eq!(app.revision, rev);
            press(&mut app, VK_RETURN);
            assert_eq!(app.state().panel(id).unwrap().accent, 0x1cef24);
            assert_eq!(text(edit), "#1CEF24");
            type_text(&mut app, "21a5c7");
            SetFocus(picker);
            drain(&mut app);
            assert_eq!(app.revision, rev + 2);
            assert_eq!(app.state().panel(id).unwrap().accent, 0x21a5c7);
            SendMessageW(picker, WM_KEYDOWN, VK_DOWN as _, 0);
            drain(&mut app);
            assert_ne!(read(edit), Some(0x21a5c7));
            assert_eq!(read(edit), Some(palette::rgb(picker)));
            SendMessageW(picker, WM_KEYUP, VK_DOWN as _, 0);
            drain(&mut app);
            assert_eq!(app.revision, rev + 3);
            let original = SendMessageW(opacity, TBM_GETPOS, 0, 0);
            for active in [true, false] {
                Arc::make_mut(&mut app.session.live).render.low_power = active;
                app.show_settings(false);
                assert_eq!(IsWindowEnabled(opacity) == 0, active);
                assert_eq!(
                    SendMessageW(opacity, TBM_GETPOS, 0, 0),
                    if active { 100 } else { original }
                );
            }
            assert_eq!(app.settings.as_ref().unwrap().get(HEX), edit);
            // Tab can transfer focus before the key-up reaches the trackbar.
            let radius = app.settings.as_ref().unwrap().get(RADIUS);
            SetFocus(radius);
            SendMessageW(radius, WM_KEYDOWN, VK_RIGHT as _, 0);
            drain(&mut app);
            assert!(app.settings.as_ref().unwrap().previewing());
            SetFocus(edit);
            drain(&mut app);
            assert!(!app.settings.as_ref().unwrap().previewing());
            assert_eq!(app.revision, rev + 4);
            SendMessageW(radius, WM_KEYUP, VK_RIGHT as _, 0);
            drain(&mut app);
            assert_eq!(app.revision, rev + 4);
            app.close_settings();
            app.shutdown()
        })
    }
}
