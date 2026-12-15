//! Only when the original watchdog died and immediate rollback failed.
//! No arbitrary directory parameter, token in argv, or general --recover:
//! the latter could cancel a newer takeover on delayed process startup.
use super::*;
use windows::Win32::{
    Foundation::{
        DUPLICATE_HANDLE_OPTIONS, DuplicateHandle, HANDLE_FLAG_INHERIT, HANDLE_FLAGS,
        SetHandleInformation,
    },
    Storage::FileSystem::{FILE_TYPE_PIPE, GetFileType},
};

const INVALID: &str = "恢复请求无效";
const LENGTH: usize = 36;

fn directory() -> Result<PathBuf, String> {
    let root = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or(sirius_i18n::t("本地配置目录无效"))?;
    Ok(root.join("SiriusWorkspace").join("recovery"))
}

fn valid(token: &str) -> bool {
    token.len() == LENGTH
        && token.bytes().enumerate().all(|(i, c)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                c == b'-'
            } else {
                c.is_ascii_hexdigit()
            }
        })
}

fn transfer(
    command: &mut std::process::Command,
    token: &str,
    session: &[OwnedHandle; 2],
) -> Result<Child, String> {
    if !valid(token) {
        return Err(sirius_i18n::t(INVALID).into());
    }
    let (read, mut write) = io::pipe().map_err(reason)?;
    let child = command.stdin(read).spawn().map_err(reason)?;
    // No inheritable session handles in the parent, even while another
    // helper starts concurrently. Only this child receives wait-only refs.
    // These two handle values belong to the child, never to this process.
    // Keep them for its lifetime, including the interval *before* main().
    // On error, EOF without a token makes the child exit without restoring.
    for event in session {
        let mut remote = HANDLE::default();
        unsafe {
            DuplicateHandle(
                GetCurrentProcess(),
                HANDLE(event.as_raw_handle()),
                HANDLE(child.as_raw_handle()),
                &mut remote,
                SYNCHRONIZATION_SYNCHRONIZE.0,
                false,
                DUPLICATE_HANDLE_OPTIONS(0),
            )
        }
        .map_err(reason)?;
    }
    // One 36-byte GUID fits in the empty pipe. Closing the write side
    // here lets the helper verify EOF even if the owner exits immediately.
    write.write_all(token.as_bytes()).map_err(reason)?;
    Ok(child)
}

fn decode(input: impl Read) -> Result<String, String> {
    let mut token = String::new();
    input
        .take(LENGTH as u64 + 1)
        .read_to_string(&mut token)
        .map_err(|_| sirius_i18n::t(INVALID))?;
    if !valid(&token) {
        return Err(sirius_i18n::t(INVALID).into());
    }
    Ok(token)
}

pub(super) fn launch(root: &Path, token: &str, session: &[OwnedHandle; 2]) -> Result<(), String> {
    if root != directory()? {
        return Err(sirius_i18n::t(INVALID).into());
    }
    // Independent recovery must outlive shutdown. Dropping a Windows Child
    // closes our process handle without terminating or waiting for it.
    let mut command = helper().map_err(reason)?;
    transfer(command.arg("--resume-recovery"), token, session).map(drop)
}

fn receive(input: impl Read + Send + 'static, timeout: Duration) -> Result<String, String> {
    // A stalled launcher cannot hold the replacement (and its two event
    // references) indefinitely. This worker has no authority to restore.
    let (send, recv) = std::sync::mpsc::channel();
    thread::Builder::new()
        .name("recovery-ticket".into())
        .spawn(move || {
            let _ = send.send(decode(input));
        })
        .map_err(reason)?;
    recv.recv_timeout(timeout)
        .map_err(|_| sirius_i18n::t(INVALID))?
}

pub(super) fn resume(view: &impl Visibility) -> Result<(), String> {
    let input = io::stdin();
    let handle = HANDLE(input.as_raw_handle());
    unsafe {
        if GetFileType(handle) != FILE_TYPE_PIPE {
            return Err(sirius_i18n::t(INVALID).into());
        }
        SetHandleInformation(handle, HANDLE_FLAG_INHERIT.0, HANDLE_FLAGS(0)).map_err(reason)?;
    }
    recover_session(
        &directory()?,
        &receive(input, Duration::from_secs(3))?,
        view,
    )
}

pub(super) fn recover_session(
    root: &Path,
    token: &str,
    view: &impl Visibility,
) -> Result<(), String> {
    // Never manufacture proof of membership after a failed transfer.
    // Both original names must still exist in this logon. Each retry
    // also checks the durable record and the session under the lock.
    let existing = |name: HSTRING| unsafe {
        OpenEventW(SYNCHRONIZATION_SYNCHRONIZE, false, &name)
            .map(|h| OwnedHandle::from_raw_handle(h.0))
            .map_err(reason)
    };
    let _global = existing(global_name(token))?;
    let retry = existing(retry_name(token))?;
    retry_session(
        root,
        token,
        view,
        true,
        Restore::LostGuard(token, &std::cell::Cell::new(false)),
        |_, delay| {
            let event = HANDLE(retry.as_raw_handle());
            match unsafe { WaitForSingleObject(event, delay.as_millis() as u32) } {
                WAIT_TIMEOUT | WAIT_OBJECT_0 => Ok(true),
                _ => Err(sirius_i18n::t("等待桌面恢复重试失败").into()),
            }
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{os::windows::process::CommandExt, process::Command};

    fn record() -> Record {
        Record {
            version: 1,
            token: format!("{:?}", GUID::new().unwrap()),
            was_hidden: false,
            prepared: false,
        }
    }

    #[derive(Default)]
    struct TestView {
        hidden: std::cell::Cell<bool>,
        calls: std::cell::Cell<usize>,
    }
    impl Visibility for TestView {
        fn shell_pid(&self) -> Result<u32, String> {
            Ok(1)
        }
        fn hidden(&self) -> Result<bool, String> {
            Ok(self.hidden.get())
        }
        fn set(&self, hidden: bool, _: &Arc<File>) -> Result<(), String> {
            let n = self.calls.get();
            self.calls.set(n + 1);
            if n == 0 {
                return Err("test outage".into());
            }
            self.hidden.set(hidden);
            Ok(())
        }
    }

    #[test]
    fn ticket_has_exactly_one_guid() {
        let token = record().token;
        assert_eq!(decode(token.as_bytes()).unwrap(), token);
        assert!(decode(io::repeat(b'A')).is_err());
        assert!(decode(&token.as_bytes()[..35]).is_err());
        assert!(decode(format!("{token}\n").as_bytes()).is_err());
        assert!(decode(token.replace('-', "X").as_bytes()).is_err());
        assert!(decode(&b"not-a-guid"[..]).is_err());
        let (reader, writer) = io::pipe().unwrap();
        assert!(receive(reader, Duration::from_millis(20)).is_err());
        drop(writer);
    }

    #[test]
    fn late_handoff_never_touches_missing_stale_prepared_completed_or_foreign_sessions() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let mut owner = record();
        let view = TestView::default();
        view.hidden.set(true);
        assert!(recover_session(root, &owner.token, &view).is_err());
        let [global, local] = session_events(&owner.token).unwrap();
        recover_session(root, &owner.token, &view).unwrap();
        assert!(auto_enabled(root) && !recovery_pending(root));
        write(root, &owner).unwrap();
        let other = record();
        let _stale = session_events(&other.token).unwrap();
        recover_session(root, &other.token, &view).unwrap();
        assert!(auto_enabled(root) && recovery_pending(root));
        drop(local);
        assert!(recover_session(root, &owner.token, &view).is_err());
        assert!(auto_enabled(root) && recovery_pending(root));
        drop(global);
        let _live = session_events(&owner.token).unwrap();
        save_copy(&completed(root), &owner).unwrap();
        recover_session(root, &owner.token, &view).unwrap();
        assert!(
            auto_enabled(root),
            "a late retry disabled the user's restored preference"
        );
        clear(root).unwrap();
        owner.prepared = true;
        write(root, &owner).unwrap();
        recover_session(root, &owner.token, &view).unwrap();
        assert!(auto_enabled(root));
        assert_eq!(read(root).unwrap(), Some(owner));
        assert_eq!(view.calls.get(), 0);
    }

    #[test]
    fn isolated_recovery_child_completes_after_owner_drops_its_handles() {
        use windows::Win32::Foundation::GetHandleInformation;
        const FIXTURE: &str = "SIRIUS_ORPHAN_TEST";
        if let Ok(gate_name) = std::env::var(FIXTURE) {
            let profile = PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap());
            assert_eq!(profile.parent().unwrap(), std::env::temp_dir());
            assert!(
                profile
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("sirius-orphan-")
            );
            let gate = unsafe {
                OpenEventW(
                    SYNCHRONIZATION_SYNCHRONIZE,
                    false,
                    &HSTRING::from(gate_name),
                )
                .unwrap()
            };
            let _gate = unsafe { OwnedHandle::from_raw_handle(gate.0) };
            // Do not read the token or open the session events before the
            // parent has dropped its last handles and checked the boundary.
            assert_eq!(unsafe { WaitForSingleObject(gate, 10_000) }, WAIT_OBJECT_0);
            let view = TestView::default();
            view.hidden.set(true);
            resume(&view).unwrap();
            assert_eq!(view.calls.get(), 2);
            assert!(!view.hidden.get());
            let mut flags = 0;
            unsafe {
                GetHandleInformation(HANDLE(io::stdin().as_raw_handle()), &mut flags).unwrap()
            };
            assert_eq!(flags & HANDLE_FLAG_INHERIT.0, 0);
            return;
        }
        let profile = tempfile::Builder::new()
            .prefix("sirius-orphan-")
            .tempdir()
            .unwrap();
        let root = profile.path().join("SiriusWorkspace").join("recovery");
        fs::create_dir_all(&root).unwrap();
        let owner = record();
        write(&root, &owner).unwrap();
        let handles = session_events(&owner.token).unwrap();
        let gate_name = format!(r"Local\SiriusTests.orphan.{:?}", GUID::new().unwrap());
        let gate = unsafe { CreateEventW(None, true, false, &HSTRING::from(&gate_name)).unwrap() };
        let _gate = unsafe { OwnedHandle::from_raw_handle(gate.0) };
        let mut command = Command::new(std::env::current_exe().unwrap());
        command
            .creation_flags(CREATE_NO_WINDOW.0)
            .env("LOCALAPPDATA", profile.path())
            .env(FIXTURE, gate_name)
            .args(["--exact", "desktop::orphan::tests::isolated_recovery_child_completes_after_owner_drops_its_handles"])
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());
        let child = transfer(&mut command, &owner.token, &handles).unwrap();
        drop(command);
        drop(handles);
        let events = || {
            [global_name(&owner.token), retry_name(&owner.token)].map(|name| unsafe {
                OpenEventW(SYNCHRONIZATION_SYNCHRONIZE, false, &name)
                    .map(|handle| OwnedHandle::from_raw_handle(handle.0))
                    .is_ok()
            })
        };
        let held_before_read = events();
        unsafe { SetEvent(gate).unwrap() };
        let result = child.wait_with_output().unwrap();
        assert_eq!(
            held_before_read,
            [true, true],
            "the session was left unprotected"
        );
        assert_eq!(
            events(),
            [false, false],
            "stale handoff handles survived exit"
        );
        assert!(
            result.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&result.stdout),
            String::from_utf8_lossy(&result.stderr)
        );
        assert!(!recovery_pending(&root) && !auto_enabled(&root));
    }
}
