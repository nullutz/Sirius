//! Only this integration test's child process remaps HKCU. The parent owns and
//! removes an exclusively created fixture even if that child panics or aborts.
use sirius_menu::{
    COMMANDS, can_manage, configure_quiet, enabled, modern, owns_startup, starts, startup,
};
use std::{
    process::{self, Command},
    ptr::{null, null_mut},
    time::{SystemTime, UNIX_EPOCH},
};
use windows_registry::{CURRENT_USER as HKCU, Key};
use windows_sys::Win32::System::Registry::*;

const WORKER: &str = "SIRIUS_MENU_TEST_HKCU";
const CLASSIC: &str = r"Software\Classes\DesktopBackground\shell\SiriusWorkspace";
const SIBLING: &str = r"Software\Classes\DesktopBackground\shell\Unrelated";
const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

fn fixture_path(token: u128) -> String {
    format!(r"Software\SiriusWorkspace.MenuTest.{token}")
}

struct Fixture(u128);
impl Fixture {
    fn new() -> Self {
        let token = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
            ^ ((process::id() as u128) << 96);
        let path = fixture_path(token)
            .encode_utf16()
            .chain([0])
            .collect::<Vec<_>>();
        let mut handle = null_mut();
        let mut disposition = 0;
        let status = unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                path.as_ptr(),
                0,
                null(),
                REG_OPTION_NON_VOLATILE,
                KEY_ALL_ACCESS,
                null(),
                &mut handle,
                &mut disposition,
            )
        };
        assert_eq!(status, 0);
        let key = unsafe { Key::from_raw(handle) };
        assert_eq!(disposition, REG_CREATED_NEW_KEY, "test key already exists");
        let fixture = Self(token);
        key.create("Fixture")
            .unwrap()
            .set_string("Token", token.to_string())
            .unwrap();
        fixture
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let path = fixture_path(self.0);
        HKCU.remove_tree(&path)
            .expect("cleanup of isolated test key failed");
        assert!(HKCU.open(&path).is_err());
    }
}

struct Redirect;
impl Drop for Redirect {
    fn drop(&mut self) {
        let status = unsafe { RegOverridePredefKey(HKEY_CURRENT_USER, null_mut()) };
        assert_eq!(status, 0);
    }
}

fn exercise(token: u128) {
    let parent = HKCU
        .options()
        .read()
        .write()
        .open(fixture_path(token))
        .unwrap();
    assert_eq!(
        unsafe { RegOverridePredefKey(HKEY_CURRENT_USER, parent.as_raw()) },
        0
    );
    let _mapping = Redirect;
    // Confirm redirection through the same high-level API used in production.
    // No writes or application code are allowed before this check.
    assert_eq!(
        HKCU.open("Fixture").unwrap().get_string("Token").unwrap(),
        token.to_string()
    );
    assert!(HKCU.open("Software").is_err());
    let dir = std::env::temp_dir().join(format!("Sirius 测试 {token}"));
    assert!(!dir.exists()); // no MSIX, no executable, no package activation
    let exe = dir.join("sirius-app.exe");
    HKCU.create(SIBLING)
        .unwrap()
        .set_string("MUIVerb", "Preserve me")
        .unwrap();
    let run = HKCU.create(RUN).unwrap();
    run.set_string("Unrelated", "Preserve me").unwrap();
    assert!(!enabled() && !modern() && !starts());

    for round in 0..2 {
        configure_quiet(&exe, true).unwrap();
        configure_quiet(&exe, true).unwrap(); // installer repair must not duplicate entries
        assert!(enabled() && !modern());
        {
            let root = HKCU.open(CLASSIC).unwrap();
            assert_eq!(root.get_string("MUIVerb").unwrap(), "Sirius Workspace");
            assert_eq!(
                root.get_string("Icon").unwrap(),
                format!("\"{}\",0", exe.display())
            );
            assert_eq!(root.get_string("SubCommands").unwrap(), "");
            let shell = root.open("shell").unwrap();
            assert_eq!(shell.keys().unwrap().count(), 8);
            for (index, label) in COMMANDS.iter().enumerate() {
                let id = index + 1;
                let sub = shell.open(format!("{id:02}")).unwrap();
                assert_eq!(sub.get_string("MUIVerb").unwrap(), *label);
                assert_eq!(
                    sub.open("command").unwrap().get_string("").unwrap(),
                    format!(
                        "\"{}\" --command {}",
                        exe.display(),
                        sirius_menu::IDS[index]
                    )
                );
            }
        }
        startup(&exe, true).unwrap();
        assert!(starts());
        assert_eq!(
            run.get_string("SiriusWorkspace").unwrap(),
            format!("\"{}\"", exe.display())
        );
        configure_quiet(&exe, false).unwrap();
        assert!(!enabled() && !modern() && starts());
        assert!(HKCU.open(CLASSIC).is_err());
        if round == 1 {
            startup(&exe, false).unwrap();
            configure_quiet(&exe, false).unwrap();
            assert!(!starts());
        }
    }
    assert_eq!(run.get_string("Unrelated").unwrap(), "Preserve me");
    assert_eq!(
        HKCU.open(SIBLING).unwrap().get_string("MUIVerb").unwrap(),
        "Preserve me"
    );
    assert!(HKCU.open(r"Software\SiriusWorkspace").is_err());
    assert!(HKCU.open(r"Software\Classes\Directory").is_err());

    // RC4 wrote seven numbered classic commands. A repair must add the new
    // command once. Preserve a separately launched portable copy's entries.
    let preferences = HKCU.create(r"Software\SiriusWorkspace").unwrap();
    preferences
        .set_string("OtherPreference", "user choice")
        .unwrap();
    preferences
        .create("Unrelated")
        .unwrap()
        .set_u32("Option", 17)
        .unwrap();
    configure_quiet(&exe, true).unwrap();
    HKCU.remove_tree(format!(r"{CLASSIC}\shell\08")).unwrap();
    configure_quiet(&exe, true).unwrap();
    assert_eq!(
        HKCU.open(CLASSIC)
            .unwrap()
            .open("shell")
            .unwrap()
            .keys()
            .unwrap()
            .count(),
        8
    );
    startup(&exe, true).unwrap();
    let other = dir.join("portable").join("sirius-app.exe");
    assert!(!can_manage(&other).unwrap());
    assert!(can_manage(&exe).unwrap());

    // Exercise persistence in the redirected hive only. A second copy must
    // never relabel the first copy's registered desktop commands.
    let shell = HKCU.open(CLASSIC).unwrap().open("shell").unwrap();
    let mut previous = sirius_i18n::Language::ZhCn;
    for lang in sirius_i18n::Language::ALL {
        sirius_i18n::set_preference(Some(lang)).unwrap();
        assert_eq!(preferences.get_string("Language").unwrap(), lang.code());
        sirius_i18n::init();
        assert_eq!(sirius_i18n::current(), lang);
        assert_eq!(sirius_i18n::preference(), Some(lang));
        assert!(!sirius_menu::refresh_language_quiet(&other));
        assert_eq!(
            shell.open("03").unwrap().get_string("MUIVerb").unwrap(),
            sirius_i18n::translate(previous, COMMANDS[2])
        );
        assert_eq!(sirius_menu::refresh_language_quiet(&exe), previous != lang);
        assert!(!sirius_menu::refresh_language_quiet(&exe));
        for (i, key) in COMMANDS.iter().enumerate() {
            let verb = shell.open(format!("{:02}", i + 1)).unwrap();
            let label = verb.get_string("MUIVerb").unwrap();
            assert_eq!(label, sirius_i18n::t(key));
            assert_eq!(
                verb.open("command").unwrap().get_string("").unwrap(),
                format!("\"{}\" --command {}", exe.display(), sirius_menu::IDS[i])
            );
        }
        previous = lang;
    }
    drop(shell);
    sirius_i18n::set_preference(None).unwrap();
    sirius_i18n::init();
    assert_eq!(sirius_i18n::preference(), None);
    assert!(owns_startup(&exe) && !owns_startup(&other));
    for requested in [true, false] {
        assert!(configure_quiet(&other, requested).is_err());
        assert!(startup(&other, requested).is_err());
        assert!(enabled() && owns_startup(&exe));
    }
    configure_quiet(&exe, false).unwrap();
    startup(&exe, false).unwrap();
    assert!(!enabled() && !starts());
    // A foreign ownership marker must stop the operation before any MSIX
    // lookup or deployment. The redirected registry contains no real package.
    preferences
        .set_string("MenuOwner", exe.to_string_lossy())
        .unwrap();
    preferences.set_u32("Modern", 1).unwrap();
    preferences.set_u32("MenuState", 7).unwrap();
    sirius_menu::publish(false, false, false);
    assert_eq!(preferences.get_u32("MenuState").unwrap(), 7);
    assert!(!can_manage(&other).unwrap());
    assert!(configure_quiet(&other, false).is_err());
    assert_eq!(
        preferences.get_string("MenuOwner").unwrap(),
        exe.to_string_lossy()
    );
    assert_eq!(
        preferences.get_string("OtherPreference").unwrap(),
        "user choice"
    );
    assert_eq!(
        preferences
            .open("Unrelated")
            .unwrap()
            .get_u32("Option")
            .unwrap(),
        17
    );
}

#[test]
fn isolated_classic_menu_and_startup() {
    if let Ok(token) = std::env::var(WORKER) {
        exercise(token.parse().unwrap());
        return;
    }
    let fixture = Fixture::new();
    let report = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "isolated_classic_menu_and_startup",
            "--nocapture",
        ])
        .env(WORKER, fixture.0.to_string())
        .output()
        .unwrap();
    drop(fixture);
    assert!(
        report.status.success(),
        "child failed: {}\n{}",
        String::from_utf8_lossy(&report.stdout),
        String::from_utf8_lossy(&report.stderr)
    );
}
