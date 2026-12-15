//! Exercise the actual settings button, deferred Win32 notifications and
//! search keyboard routing without sending input to the user's desktop.
use super::*;
use std::time::Duration;
use windows::Win32::System::SystemServices::MK_RBUTTON;

fn drain(app: &mut App) {
    while let Some(event) = pop() {
        app.event(event);
    }
}

fn click_search(app: &mut App, button: HWND) -> (HWND, HWND) {
    unsafe {
        SetFocus(button);
        assert_eq!(GetFocus(), button);
        SendMessageW(button, BM_CLICK, 0, 0);
    }
    // Opening the form queues more events when focus moves to its edit.
    // Drain those too before checking that the first click actually stuck.
    drain(app);
    let search = app.search.as_ref().expect("one click should open search");
    assert_ne!(unsafe { IsWindowVisible(search.form.h) }, 0);
    assert_eq!(unsafe { GetFocus() }, search.input);
    (search.form.h, search.input)
}

#[test]
#[ignore = "Native search and settings windows on a private non-input desktop"]
fn search_stays_open_after_settings_click() -> Result<(), String> {
    crate::isolated::IsolatedDesktop::create()?.run(|| {
        let tmp = tempfile::tempdir().map_err(|e| e.to_string())?;
        let desktop = tmp.path().join("Desktop");
        std::fs::create_dir(&desktop).map_err(|e| e.to_string())?;
        let mut app = diagnostic::make_app(tmp.path().join("profile"), &desktop)?;
        app.show_settings(false);
        let settings = app.settings.as_ref().unwrap().h;
        let button = unsafe {
            ShowWindow(settings, SW_SHOWNOACTIVATE);
            SetActiveWindow(settings);
            GetDlgItem(settings, 28)
        };
        assert!(!button.is_null() && unsafe { IsWindowVisible(button) } != 0);
        let (form, input) = click_search(&mut app, button);
        let timeout = Duration::from_secs(5);
        diagnostic::pump(&mut app, timeout, |a| {
            a.search.as_ref().is_none_or(|s| s.ready)
        })?;
        app.on_timer(TIMER_SETTINGS);
        drain(&mut app);
        assert_eq!(unsafe { GetFocus() }, input);
        let search = app.search.as_ref().expect("search closed during indexing");
        assert!(!search.hits.is_empty());
        let list = search.list;
        unsafe {
            SetFocus(list);
            assert_eq!(GetFocus(), list);
            SetActiveWindow(settings);
            SetFocus(button);
        }
        drain(&mut app);
        assert_eq!(app.search.as_ref().unwrap().form.h, form);
        assert_eq!(click_search(&mut app, button), (form, input));

        // Neither a focus notification from the default button nor an
        // unrelated message with IDCANCEL in its low word is a command.
        unsafe {
            let locate = GetDlgItem(form, IDOK);
            SendMessageW(
                form,
                WM_COMMAND,
                (BN_SETFOCUS as usize) << 16 | 1,
                locate as _,
            );
            SendMessageW(form, WM_KILLFOCUS, 0x10002, 0);
            SendMessageW(form, WM_TIMER, 2, 0);
            SendMessageW(form, WM_MOUSEMOVE, MK_RBUTTON.0 as usize, 0x0005_0005);
        }
        drain(&mut app);
        assert_eq!(app.search.as_ref().unwrap().form.h, form);
        assert_eq!(unsafe { GetFocus() }, input);

        assert!(app.dispatch_native(&MSG {
            hwnd: input,
            message: WM_KEYDOWN,
            wParam: VK_ESCAPE as _,
            ..Default::default()
        }));
        diagnostic::pump(&mut app, timeout, |a| a.search.is_none())?;
        assert_eq!(unsafe { IsWindow(form) }, 0);

        let (form, _) = click_search(&mut app, button);
        unsafe {
            SendMessageW(form, WM_COMMAND, IDCANCEL as usize, 0);
        }
        drain(&mut app);
        assert!(app.search.is_none());
        assert_ne!(unsafe { IsWindowVisible(settings) }, 0);

        // Each fresh open must deliver keyboard focus and keep the window
        // visible after the next Settings refresh, without a second click.
        for _ in 0..8 {
            let (form, input) = click_search(&mut app, button);
            diagnostic::pump(&mut app, timeout, |a| {
                a.search.as_ref().is_none_or(|s| s.ready)
            })?;
            app.on_timer(TIMER_SETTINGS);
            drain(&mut app);
            assert_ne!(unsafe { IsWindowVisible(form) }, 0);
            assert_eq!(unsafe { GetFocus() }, input);
            unsafe { SendMessageW(form, WM_CLOSE, 0, 0) };
            drain(&mut app);
            assert!(app.search.is_none());
        }
        app.shutdown()
    })
}
