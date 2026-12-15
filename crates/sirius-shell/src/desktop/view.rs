//! Explorer is an out-of-process COM server. Keep the interface on the STA
//! that obtained it. A timeout during discovery must not leave a task capable
//! of writing later, even if Explorer comes back after a manual restore.
use super::*;
use std::{
    cell::RefCell,
    sync::{
        atomic::{AtomicUsize, Ordering},
        mpsc::{self, RecvTimeoutError, Sender},
    },
};
use windows::Win32::System::Ole::{OleInitialize, OleUninitialize};

const RESPONSE: Duration = Duration::from_millis(900);
const TIMEOUT: &str = "等待资源管理器响应超时，已暂停桌面接管";
const FAILED: &str = "桌面状态查询已中断";
static WORKERS: AtomicUsize = AtomicUsize::new(0);

struct Slot;
impl Slot {
    fn acquire() -> Result<Self, String> {
        // A stuck COM server must not grow the retrying watchdog indefinitely.
        WORKERS
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |n| {
                (n < 4).then_some(n + 1)
            })
            .map(|_| Self)
            .map_err(|_| sirius_i18n::t(TIMEOUT).to_owned())
    }
}
impl Drop for Slot {
    fn drop(&mut self) {
        WORKERS.fetch_sub(1, Ordering::Release);
    }
}

struct Change {
    hidden: bool,
    deadline: Instant,
    // Preserve transaction ordering if the caller times out inside the
    // write. Other recovery attempts can retry once the call returns.
    _lock: Arc<File>,
    done: Sender<Result<(), String>>,
}
struct Observation {
    hidden: bool,
    change: Sender<Change>,
}
impl Observation {
    fn set(self, hidden: bool, lock: &Arc<File>, timeout: Duration) -> Result<(), String> {
        let (done, reply) = mpsc::channel();
        self.change
            .send(Change {
                hidden,
                deadline: Instant::now() + timeout,
                _lock: lock.clone(),
                done,
            })
            .map_err(|_| sirius_i18n::t(FAILED))?;
        reply.recv_timeout(timeout).map_err(wait_error)?
    }
}

fn wait_error(error: RecvTimeoutError) -> String {
    match error {
        RecvTimeoutError::Timeout => sirius_i18n::t(TIMEOUT),
        RecvTimeoutError::Disconnected => sirius_i18n::t(FAILED),
    }
    .into()
}

fn observe<W>(
    timeout: Duration,
    open: impl FnOnce() -> OpenResult<W> + Send + 'static,
) -> Result<Observation, String>
where
    W: Fn(bool) -> Result<(), String>,
{
    let (report, result) = mpsc::channel();
    thread::Builder::new()
        .name("desktop-view".into())
        .spawn(move || {
            let (hidden, write) = match open() {
                Ok(pair) => pair,
                Err(error) => {
                    let _ = report.send(Err(error));
                    return;
                }
            };
            let (change, permit) = mpsc::channel();
            if report.send(Ok(Observation { hidden, change })).is_err() {
                return;
            }
            // Dropping the observation, including a late response, disconnects
            // the only sender. No Shell call is made without an explicit permit.
            if let Ok(change) = permit.recv_timeout(timeout) {
                let result = if Instant::now() >= change.deadline {
                    Err(sirius_i18n::t(TIMEOUT).to_owned())
                } else {
                    write(change.hidden)
                };
                drop(change._lock);
                let _ = change.done.send(result);
            }
        })
        .map_err(reason)?;
    result.recv_timeout(timeout).map_err(wait_error)?
}

struct Apartment {
    _slot: Slot,
}
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { OleUninitialize() };
    }
}

type OpenResult<W> = Result<(bool, W), String>;

// The owner makes its final check before granting the write. The STA must
// repeat it after dequeuing the permit. A restore uses no such restriction.
struct Authorization {
    guard: OwnedHandle,
    cancel: OwnedHandle,
    auto_root: Option<PathBuf>,
}
impl Authorization {
    fn check(&self) -> Result<(), String> {
        if self
            .auto_root
            .as_ref()
            .is_some_and(|root| !auto_enabled(root))
            || cancelled(&self.cancel)
            || unsafe { WaitForSingleObject(HANDLE(self.guard.as_raw_handle()), 0) } != WAIT_TIMEOUT
        {
            return Err(sirius_i18n::t("已取消桌面接管，或守护进程已退出").into());
        }
        Ok(())
    }
}

fn open_view(
    authorization: Option<Arc<Authorization>>,
) -> OpenResult<impl Fn(bool) -> Result<(), String>> {
    let slot = Slot::acquire()?;
    unsafe { OleInitialize(None) }.map_err(reason)?;
    let apartment = Apartment { _slot: slot };
    let pid = shell_pid()?;
    let view = desktop().map_err(|e| sirius_i18n::tf!("无法访问 Windows 桌面 ({e})"))?;
    let mask = FWF_NOICONS.0 as u32;
    let flags = unsafe { view.GetCurrentFolderFlags() }
        .map_err(|e| sirius_i18n::tf!("无法读取 Windows 桌面状态 ({e})"))?;
    if shell_pid()? != pid {
        return Err(sirius_i18n::t("资源管理器已更换，已取消桌面操作").into());
    }
    // Declaration order also covers a cancelled permit. Release the Shell
    // interface before uninitializing its STA, outside the desktop lock.
    struct Opened {
        view: IFolderView2,
        _apartment: Apartment,
    }
    let opened = Opened {
        view,
        _apartment: apartment,
    };
    let write = move |hidden: bool| {
        let opened = &opened;
        let view = &opened.view;
        if shell_pid()? != pid {
            return Err(sirius_i18n::t("资源管理器已更换，已取消桌面操作").into());
        }
        if let Some(authorization) = &authorization {
            authorization.check()?;
        }
        unsafe { view.SetCurrentFolderFlags(mask, if hidden { mask } else { 0 }) }
            .map_err(|e| sirius_i18n::tf!("无法修改 Windows 桌面状态 ({e})"))
    };
    Ok((flags & mask != 0, write))
}

fn shell_pid() -> Result<u32, String> {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(GetShellWindow(), Some(&mut pid)) };
    if pid == 0 {
        Err(sirius_i18n::t("资源管理器尚未就绪").into())
    } else {
        Ok(pid)
    }
}

#[derive(Default)]
pub(super) struct Explorer {
    current: RefCell<Option<Observation>>,
    authorization: Option<Arc<Authorization>>,
}
impl Explorer {
    pub(super) fn for_takeover(takeover: &Takeover) -> Result<Self, String> {
        use std::os::windows::io::AsHandle;
        let authorization = Authorization {
            guard: takeover
                .guard
                .as_handle()
                .try_clone_to_owned()
                .map_err(reason)?,
            cancel: takeover.cancel.try_clone().map_err(reason)?,
            auto_root: takeover.automatic.then(|| takeover.root.clone()),
        };
        Ok(Self {
            authorization: Some(Arc::new(authorization)),
            ..Default::default()
        })
    }
}
impl Visibility for Explorer {
    fn shell_pid(&self) -> Result<u32, String> {
        shell_pid()
    }
    fn hidden(&self) -> Result<bool, String> {
        self.current.take();
        let authorization = self.authorization.clone();
        let observed = observe(RESPONSE, move || open_view(authorization))?;
        let hidden = observed.hidden;
        self.current.replace(Some(observed));
        Ok(hidden)
    }
    fn set(&self, hidden: bool, lock: &Arc<File>) -> Result<(), String> {
        self.current
            .take()
            .ok_or(sirius_i18n::t(FAILED))?
            .set(hidden, lock, RESPONSE)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_late_write_after_a_timeout_or_a_cancelled_observation() {
        for cancel in [false, true] {
            let (release, wait) = mpsc::channel();
            let (attempt, writes) = mpsc::channel();
            let result = observe(
                if cancel {
                    Duration::from_secs(5)
                } else {
                    Duration::from_millis(25)
                },
                move || {
                    if !cancel {
                        wait.recv_timeout(Duration::from_secs(5)).unwrap();
                    }
                    Ok((false, move |hidden| {
                        attempt.send(hidden).unwrap();
                        Ok(())
                    }))
                },
            );
            if cancel {
                drop(result.unwrap());
            } else {
                assert!(matches!(result, Err(message) if message == sirius_i18n::t(TIMEOUT)));
                release.send(()).unwrap();
            }
            assert_eq!(
                writes.recv_timeout(Duration::from_secs(5)),
                Err(RecvTimeoutError::Disconnected)
            );
        }
    }

    #[test]
    fn queued_permit_rechecks_guard_and_cancellation_on_the_sta() {
        for interruption in ["restore", "exit", "opt-out"] {
            let temp = tempfile::tempdir().unwrap();
            let root = temp.path();
            let guard = unsafe { CreateEventW(None, true, false, None).unwrap() };
            let authorization = Authorization {
                guard: unsafe { OwnedHandle::from_raw_handle(guard.0) },
                cancel: cancellation(root).unwrap(),
                auto_root: Some(root.to_owned()),
            };
            authorization.check().unwrap();
            let (queued, entered) = mpsc::channel();
            let (release, ready) = mpsc::channel();
            let wait = Duration::from_secs(5);
            let observed = observe(wait, move || {
                Ok((false, move |_: bool| {
                    queued.send(()).unwrap();
                    ready.recv_timeout(wait).unwrap();
                    authorization.check()
                }))
            })
            .unwrap();
            let transaction = lock(root).unwrap();
            let request = thread::spawn(move || observed.set(true, &transaction, wait));
            entered.recv_timeout(wait).unwrap();
            match interruption {
                "restore" => assert!(cancel_takeover(root)),
                "exit" => unsafe { SetEvent(guard).unwrap() },
                _ => set_auto(root, false).unwrap(),
            }
            release.send(()).unwrap();
            assert!(request.join().unwrap().unwrap_err().contains("已取消"));
        }
    }

    #[test]
    fn slow_write_keeps_exclusive_recovery_until_shell_returns() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let transaction = lock(root).unwrap();
        let (entered, start) = mpsc::channel();
        let (resume, wait) = mpsc::channel();
        let observed = observe(Duration::from_secs(5), move || {
            Ok((false, move |hidden| {
                entered.send(hidden).unwrap();
                wait.recv_timeout(Duration::from_secs(5)).unwrap();
                Ok(())
            }))
        })
        .unwrap();
        let request =
            thread::spawn(move || observed.set(true, &transaction, Duration::from_millis(200)));
        assert!(start.recv_timeout(Duration::from_secs(3)).unwrap());
        assert_eq!(request.join().unwrap(), Err(sirius_i18n::t(TIMEOUT).into()));
        assert_eq!(lock(root).unwrap_err(), BUSY);
        resume.send(()).unwrap();
        drop(lock_for(root, Duration::from_secs(2)).unwrap());
    }
}
