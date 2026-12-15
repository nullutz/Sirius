//! The restore shortcut must still work while the main STA is inside a
//! third-party OLE drag loop, a modal dialog or a slow Shell call.
use super::*;
use sirius_index::Entry;
use std::{sync::mpsc, thread};
use windows_sys::Win32::System::Threading::GetCurrentThreadId;

/// Do not load a mismatched Shell helper or migrate a profile during a partial upgrade.
pub fn check_installation(executable: &std::path::Path) -> Result<(), String> {
    let dir = executable
        .parent()
        .ok_or(sirius_i18n::t("无法确定程序所在目录"))?;
    match std::fs::symlink_metadata(dir.join(sirius_menu::SETUP_PENDING)) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(sirius_i18n::tf!("无法检查安装状态，请检查程序目录权限。\n{e}")),
        Ok(_) => Err(sirius_i18n::t("安装或升级尚未完成。请等待安装结束。若上次安装被中断，请重新运行同一版本的安装程序恢复，切勿手动删除安装备份。").into()),
    }
}

#[test]
fn pending_setup_blocks_normal_startup_without_touching_recovery() {
    let dir = tempfile::tempdir().unwrap();
    let exe = dir.path().join("sirius-app.exe");
    let pending = dir.path().join(sirius_menu::SETUP_PENDING);
    check_installation(&exe).unwrap();
    std::fs::write(&pending, b"undo").unwrap();
    assert!(check_installation(&exe).is_err());
    assert_eq!(std::fs::read(&pending).unwrap(), b"undo");
    std::fs::remove_file(&pending).unwrap();
    check_installation(&exe).unwrap();
    std::fs::create_dir(&pending).unwrap();
    assert!(check_installation(&exe).is_err());
}

pub struct RestoreKey(u32);
impl RestoreKey {
    pub fn start(owner: HWND, recovery: PathBuf) -> Option<Self> {
        let owner = owner as isize;
        let (send, recv) = mpsc::sync_channel(1);
        thread::Builder::new()
            .name("desktop-restore".into())
            .spawn(move || unsafe {
                if OleInitialize(None).is_err() {
                    return;
                }
                let mut msg = MSG::default();
                PeekMessageW(&mut msg, NONE, 0, 0, PM_NOREMOVE);
                if RegisterHotKey(NONE, 1, MOD_CONTROL | MOD_ALT | MOD_NOREPEAT, b'R' as u32) != 0 {
                    if send.send(GetCurrentThreadId()).is_ok() {
                        while GetMessageW(&mut msg, NONE, 0, 0) > 0 {
                            if msg.message == WM_HOTKEY && msg.wParam == 1 {
                                // A successful recovery consumes the marker. The main thread's
                                // follow-up is safe to repeat, and releases its watchdog handle.
                                let _ = sirius_shell::recover_manually(&recovery);
                                post(owner as HWND, WM_HOTKEY, 1, 0);
                            } else {
                                TranslateMessage(&msg);
                                DispatchMessageW(&msg);
                            }
                        }
                    }
                    UnregisterHotKey(NONE, 1);
                }
                OleUninitialize();
            })
            .ok()?;
        recv.recv_timeout(std::time::Duration::from_secs(2))
            .ok()
            .map(Self)
    }
}
impl Drop for RestoreKey {
    fn drop(&mut self) {
        unsafe {
            PostThreadMessageW(self.0, WM_QUIT, 0, 0);
        }
    }
}
impl Sink {
    fn shell_job(&self, name: &str, job: impl FnOnce() -> Result<(), String> + Send + 'static) {
        let sink = self.clone();
        let worker = thread::Builder::new()
            .name(name.into())
            .spawn(move || unsafe {
                if OleInitialize(None).is_err() {
                    sink.send(Reply::Alert(
                        sirius_i18n::t("无法初始化 Windows Shell").into(),
                    ));
                    return;
                }
                let result = job();
                OleUninitialize();
                if let Err(e) = result {
                    sink.send(Reply::Finished(Box::new(move |app| {
                        let _ = app.index.send(Request::Refresh);
                        error(&e);
                    })));
                }
            });
        if worker.is_err() {
            self.send(Reply::Alert(
                sirius_i18n::t("无法创建文件操作线程。").into(),
            ));
        }
    }

    /// Non-file-row commands open a mapped folder or reveal a location.
    /// A replacement file at the folder's former path must never execute.
    pub fn launch(&self, path: PathBuf, reveal: bool) {
        self.send(Reply::Finished(Box::new(App::yield_to_apps)));
        self.shell_job("shell-open", move || {
            if !reveal && !path.is_dir() {
                return Err(sirius_i18n::t("映射目录已移走或不再是文件夹。").into());
            }
            launch_path(&path, reveal)
        });
    }

    pub fn launch_item(&self, item: Arc<Entry>, reveal: bool) {
        // Reusing an existing window may produce neither a show nor a
        // foreground event. End an explicit recall on launch as well.
        self.send(Reply::Finished(Box::new(App::yield_to_apps)));
        self.shell_job("shell-item", move || {
            let actual = item.verify().map_err(|e| e.to_string())?;
            launch_path(&actual.path, reveal)
        });
    }

    pub fn drag_items(&self, entries: Vec<Arc<Entry>>, ticket: Arc<()>) {
        let sink = self.clone();
        self.shell_job("shell-drag", move || {
            sirius_shell::drag_when(entries, move || {
                // Do not release capture while the Shell resolves PIDLs.
                // A quick drop in Sirius can finish during that preparation.
                let (tx, rx) = mpsc::channel();
                sink.send(Reply::Finished(Box::new(move |app| {
                    let _ = tx.send(app.claim_shell_drag(&ticket));
                })));
                rx.recv().unwrap_or(false)
            })
        });
    }

    pub fn menu_items(&self, items: sirius_shell::MenuSelection, x: i32, y: i32) {
        self.shell_job("shell-menu", move || {
            items.show(x, y).map_err(|e| e.to_string())
        });
    }

    pub fn pin_items(&self, target: pins::Target, entries: Vec<Arc<Entry>>) {
        let sink = self.clone();
        self.shell_job("verify-pins", move || {
            let items = verified_selection(&entries)?;
            sink.send(Reply::Pin(target, items));
            Ok(())
        });
    }
}

fn launch_path(path: &std::path::Path, reveal: bool) -> Result<(), String> {
    if reveal {
        sirius_shell::reveal(path)
    } else {
        sirius_shell::open(path)
    }
    .map_err(|e| sirius_i18n::tf!("无法打开项目。\n{e}"))
}

fn verified_selection(entries: &[Arc<Entry>]) -> Result<Vec<Entry>, String> {
    sirius_shell::verify_selection(entries).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn multi_pin_is_all_or_nothing_when_a_path_is_reused() {
        let root = tempfile::tempdir().unwrap();
        let first = root.path().join("first");
        let second = root.path().join("second");
        let entries = [&first, &second].map(|p| {
            std::fs::write(p, "original").unwrap();
            Arc::new(Entry::read(p).unwrap())
        });
        assert_eq!(verified_selection(&entries).unwrap().len(), 2);
        std::fs::rename(&second, root.path().join("renamed")).unwrap();
        assert!(verified_selection(&entries).is_err());
        std::fs::write(&second, "original").unwrap();
        assert!(verified_selection(&entries).is_err());
        assert_eq!(verified_selection(&entries[..1]).unwrap()[0], *entries[0]);
        assert!(verified_selection(&[]).is_err());
    }
}
