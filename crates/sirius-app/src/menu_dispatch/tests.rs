//! Each client is a fresh test process. It joins the private desktop on
//! a new thread before searching for the test broker. Nothing is installed.
use super::*;
use std::{
    env,
    os::windows::process::CommandExt,
    process::{Child, Command},
    thread,
};
use windows_sys::Win32::System::StationsAndDesktops::*;

const CLIENT: &str = "SIRIUS_ISOLATED_MENU_CLIENT";
const CASE: &str = "menu_dispatch::tests::isolated_menu_lifecycle";
const LIMIT: Duration = Duration::from_secs(8);

fn scope(desktop: &str) -> String {
    let guid = desktop.strip_prefix("Sirius-ui-").unwrap();
    assert!(guid.len() == 64 && guid.bytes().all(|b| b.is_ascii_hexdigit()));
    format!(r"Local\SiriusWorkspace.MenuTest.{guid}")
}
fn desktop_name() -> String {
    unsafe {
        let h = GetThreadDesktop(GetCurrentThreadId());
        let mut input = 1i32;
        let mut len = 0;
        assert_ne!(
            GetUserObjectInformationW(h, UOI_IO, (&raw mut input).cast(), 4, &mut len),
            0
        );
        assert_eq!(input, 0, "must be a non-input desktop");
        let mut buffer = [0u16; 256];
        assert_ne!(
            GetUserObjectInformationW(h, UOI_NAME, buffer.as_mut_ptr().cast(), 512, &mut len),
            0
        );
        String::from_utf16(&buffer[..buffer.iter().position(|&v| v == 0).unwrap()]).unwrap()
    }
}
fn client(desktop: String) {
    let name = scope(&desktop);
    let rights = DESKTOP_READOBJECTS | DESKTOP_WRITEOBJECTS | DESKTOP_CREATEWINDOW;
    let h = unsafe { OpenDesktopW(wide(&desktop).as_ptr(), 0, 0, rights) };
    assert!(!h.is_null());
    let id = h as usize;
    let result = thread::spawn(move || {
        assert_ne!(unsafe { SetThreadDesktop(id as _) }, 0);
        assert_eq!(desktop_name(), desktop);
        let expected = env::var("SIRIUS_TEST_RESULT").unwrap();
        let arg = env::var("SIRIUS_TEST_VERB").unwrap();
        let action = Action::parse(arg.split_whitespace().map(Into::into)).unwrap();
        let limit = if expected == "expired" {
            Duration::from_millis(600)
        } else {
            LIMIT
        };
        let received = match launch(&name, SETTINGS, Some(action), limit) {
            Ok(None) => "accepted",
            Err(e) if e == EXITING => "exited",
            Err(e) if e == EXPIRED => "expired",
            Err(e) => panic!("{e}"),
            Ok(Some(_)) => panic!("a forwarded command must not restart the owner"),
        };
        assert_eq!(expected, received);
    })
    .join();
    unsafe {
        CloseDesktop(h);
    }
    result.unwrap();
}
struct Client(Child);
impl Drop for Client {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
fn spawn(desktop: &str, verb: &str, expected: &str) -> Client {
    Client(
        Command::new(env::current_exe().unwrap())
            .creation_flags(CREATE_NO_WINDOW)
            .args(["--exact", CASE, "--ignored", "--nocapture", "--quiet"])
            .env(CLIENT, desktop)
            .env("SIRIUS_TEST_VERB", verb)
            .env("SIRIUS_TEST_RESULT", expected)
            .spawn()
            .unwrap(),
    )
}
fn wait(mut child: Client) {
    let deadline = Instant::now() + LIMIT + Duration::from_secs(2);
    loop {
        if let Some(status) = child.0.try_wait().unwrap() {
            assert!(status.success(), "client failed: {status}");
            return;
        }
        if Instant::now() > deadline {
            panic!("client did not finish");
        }
        thread::sleep(Duration::from_millis(5));
    }
}
fn wait_for(mut ready: impl FnMut() -> bool) {
    let deadline = Instant::now() + LIMIT;
    while !ready() {
        assert!(Instant::now() < deadline, "no client message");
        thread::sleep(Duration::from_millis(5));
    }
}
fn posted(h: HWND) -> MSG {
    let mut msg = MSG::default();
    wait_for(|| unsafe { PeekMessageW(&mut msg, h, FORWARD, FORWARD, PM_NOREMOVE) != 0 });
    msg
}

fn exercise() -> Result<(), String> {
    let desktop = desktop_name();
    let name = scope(&desktop);
    let first = Action::new(3).unwrap();
    let lock = launch(&name, SETTINGS, Some(first), LIMIT)?.unwrap();
    let temp = tempfile::tempdir().unwrap();
    let files = temp.path().join("desktop");
    std::fs::create_dir(&files).unwrap();
    // A later undo starts while there is no owner window yet.
    let next = spawn(&desktop, "6", "accepted");
    let gate = wide(&format!("{name}.dispatch"));
    wait_for(|| {
        Handle::new(unsafe { OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, 0, gate.as_ptr()) }).is_ok()
    });
    let mut app = diagnostic::make_app(temp.path().join("profile"), &files)?;
    let h = app.owner;
    let initial = app.state().panels.len();
    app.guard.take_initial(Instant::now(), &app.topo);
    app.schedule();
    app.scan();
    app.sync();
    app.menu_action(first);
    assert_eq!(app.revision, 0);
    assert_eq!(app.menu_queue.0.len(), 1);
    ready(h)?;
    posted(h);
    diagnostic::pump(&mut app, LIMIT, |a| a.revision >= 2 && !a.guard.frozen())?;
    wait(next);
    assert_eq!(app.revision, 2);
    assert_eq!(app.state().panels.len(), initial);
    assert!(!app.session.can_undo());

    // A duplicate message carries the same single-use ticket.
    let stale_tray = tray::selection(&app, 2);
    let child = spawn(&desktop, "2", "accepted");
    let msg = posted(h);
    post(h, FORWARD, msg.wParam, msg.lParam);
    diagnostic::pump(&mut app, LIMIT, |a| a.revision >= 3)?;
    wait(child);
    app.reply(stale_tray);
    assert_eq!(app.revision, 3);
    assert!(app.state().locked);

    // Persist and reload through the actual session store. On cold launch
    // undo must consume that transaction, not a boot-time layout edit.
    let store_path = temp.path().join("saved");
    let (mut store, _) = Store::<Session>::open(store_path.clone()).unwrap();
    store.save(app.revision, &app.session).unwrap();
    store.close().unwrap();
    let (store, loaded) = Store::<Session>::open(store_path).unwrap();
    app.session = loaded.value.unwrap();
    store.close().unwrap();
    app.menu_action(Action::new(6).unwrap());
    assert!(!app.state().locked);
    assert_eq!(app.revision, 4);

    let burst: Vec<_> = (0..6).map(|_| spawn(&desktop, "2", "accepted")).collect();
    diagnostic::pump(&mut app, LIMIT, |a| a.revision >= 10)?;
    for child in burst {
        wait(child);
    }
    assert_eq!(app.revision, 10);
    assert!(!app.state().locked);

    let from_tray = tray::selection(&app, 2);
    app.reply(from_tray);
    assert!(app.state().locked);
    let stale = spawn(&desktop, "2 --observed 0", "accepted");
    posted(h);
    diagnostic::pump(&mut app, LIMIT, |_| true)?;
    wait(stale);
    assert_eq!(app.revision, 11);
    assert!(app.state().locked);
    app.menu_action(Action::new(6).unwrap());
    assert!(!app.state().locked);

    // Simulate a blocked UI thread. Neither a revoked token nor a valid
    // ID with a forged token is usable after the pump resumes.
    let blocked = spawn(&desktop, "2", "expired");
    posted(h);
    wait(blocked);
    post(h, FORWARD, 2, 1234);
    post(h, FORWARD, 10, 1234);
    diagnostic::pump(&mut app, LIMIT, |_| true)?;
    assert!(app.running);
    assert_eq!(app.revision, 12);

    // Retiring the broker releases the main mutex. A pending sender must
    // exit, never elect itself or replay into the next generation.
    let stopping = spawn(&desktop, "2", "exited");
    posted(h);
    retiring(h);
    drop(lock);
    wait(stopping);
    let _fresh = launch(&name, SETTINGS, None, LIMIT)?.unwrap();
    ready(h)?;
    diagnostic::pump(&mut app, LIMIT, |_| true)?;
    assert_eq!(app.revision, 12);
    assert!(!app.state().locked);
    // A tray menu may stay open while another entry changes the undo target.
    app.menu_action(Action::new(2).unwrap());
    let old_undo = tray::selection(&app, 6);
    app.menu_action(Action::new(2).unwrap());
    app.reply(old_undo);
    assert_eq!(app.revision, 14, "old popup undid a different transaction");
    assert!(!app.state().locked);
    // History-only saves (e.g. completing an external action) advance the
    // disk revision without replacing the layout or the undo transaction.
    let current_undo = tray::selection(&app, 6);
    app.persist();
    app.reply(current_undo);
    assert!(app.state().locked);
    let old_lock = tray::selection(&app, 2);
    let previous = app.state().spaces.id;
    app.edit(|s| {
        s.new_space("隔离回归".into(), "default", true).unwrap();
    });
    assert_ne!(previous, app.state().spaces.id);
    let switched = app.revision;
    app.reply(old_lock);
    assert_eq!(app.revision, switched);
    assert!(app.state().locked);

    // A full replacement may reuse space and panel IDs.
    let old_panel = tray::selection(&app, 100);
    let old_lock = tray::selection(&app, 2);
    let base = app.session.live.clone();
    let mut replacement = (*base).clone();
    app.session.prepare_replacement(&mut replacement);
    app.publish_edit(base, replacement);
    assert_eq!(app.revision, switched + 1);
    app.reply(old_panel);
    app.reply(old_lock);
    assert_eq!(app.revision, switched + 1);
    retiring(h);
    app.shutdown()
}

#[test]
#[ignore = "Uses synthetic profiles, a private non-input desktop and isolated test processes"]
fn isolated_menu_lifecycle() {
    if let Ok(desktop) = env::var(CLIENT) {
        return client(desktop);
    }
    crate::isolated::IsolatedDesktop::new()
        .run(exercise)
        .unwrap();
}
