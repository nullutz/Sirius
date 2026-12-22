//! Reversible desktop takeover. A watchdog opens a synchronizable handle to
//! this exact process and acknowledges readiness *before* Explorer can be changed.
use super::{WinResult, helper};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File},
    io::{self, Read, Write},
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    path::{Path, PathBuf},
    process::Child,
    sync::Arc,
    thread,
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::{ERROR_FILE_NOT_FOUND, HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT},
        System::{
            Com::{CLSCTX_LOCAL_SERVER, CoCreateInstance, IServiceProvider},
            Threading::*,
            Variant::VARIANT,
        },
        UI::{
            Shell::*,
            WindowsAndMessaging::{GetShellWindow, GetWindowThreadProcessId},
        },
    },
    core::{GUID, HSTRING, Interface},
};

mod orphan;
mod view;
use view::Explorer;

fn desktop() -> WinResult<IFolderView2> {
    unsafe {
        let shell: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_LOCAL_SERVER)?;
        let disp = shell.FindWindowSW(
            &VARIANT::from(CSIDL_DESKTOP as i32),
            &VARIANT::default(),
            SWC_DESKTOP,
            &mut 0,
            SWFO_NEEDDISPATCH,
        )?;
        let services: IServiceProvider = disp.cast()?;
        let browser: IShellBrowser = services.QueryService(&SID_STopLevelBrowser)?;
        browser.QueryActiveShellView()?.cast()
    }
}

trait Visibility {
    fn shell_pid(&self) -> Result<u32, String>;
    fn hidden(&self) -> Result<bool, String>;
    fn set(&self, hidden: bool, _lock: &Arc<File>) -> Result<(), String>;
}
/// Returns the visibility flag observed before applying the requested change.
fn ensure(view: &impl Visibility, hidden: bool, lock: &Arc<File>) -> Result<bool, String> {
    // The STA checks the Shell while querying it. Its answer can still be
    // queued when Explorer exits, even for a no-op recovery.
    let pid = view.shell_pid()?;
    let current = view.hidden()?;
    if view.shell_pid()? != pid {
        return Err(sirius_i18n::t("资源管理器已更换，请稍后重试").into());
    }
    ensure_from(view, pid, current, hidden, lock)?;
    Ok(current)
}

fn ensure_from(
    view: &impl Visibility,
    pid: u32,
    current: bool,
    hidden: bool,
    lock: &Arc<File>,
) -> Result<(), String> {
    if current != hidden {
        view.set(hidden, lock)?;
        // A write and its verification use separate STA observations. Only
        // acknowledge a reply from the same, still-current Explorer.
        if view.shell_pid()? != pid || view.hidden()? != hidden || view.shell_pid()? != pid {
            return Err(sirius_i18n::t("资源管理器未确认桌面图标状态，请稍后重试").into());
        }
    }
    Ok(())
}

#[derive(Serialize, Deserialize, PartialEq, Debug)]
#[serde(deny_unknown_fields)]
struct Record {
    version: u32,
    token: String,
    was_hidden: bool,
    // Without this flag, old recoverable v1 records retain their meaning.
    // A prepared session has never changed Explorer. Recovery must only
    // discard it, even if the user changes visibility before our first frame.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    prepared: bool,
}

fn path(root: &Path) -> PathBuf {
    root.join("desktop-icons.json")
}
fn backup(root: &Path) -> PathBuf {
    root.join("desktop-icons.backup.json")
}
fn completed(root: &Path) -> PathBuf {
    root.join("desktop-icons.restored.json")
}
fn opt_out(root: &Path) -> PathBuf {
    root.join("desktop-coexistence")
}

// Treat inaccessible markers and dangling links as present. Neither condition
// grants permission to hide the user's desktop or discard the recovery tool.
fn missing(path: &Path) -> bool {
    fs::symlink_metadata(path).is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
}

pub fn auto_enabled(recovery_dir: &Path) -> bool {
    missing(&opt_out(recovery_dir))
}

pub fn recovery_pending(recovery_dir: &Path) -> bool {
    !missing(&path(recovery_dir)) || !missing(&backup(recovery_dir))
}

/// Separate from workspace snapshots and undo. A zero-length or partially
/// written file is enough to opt out, even if the process dies during the write.
pub fn set_auto(recovery_dir: &Path, enabled: bool) -> Result<(), String> {
    let marker = opt_out(recovery_dir);
    if enabled {
        return match fs::remove_file(marker) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(reason(e)),
        };
    }
    fs::create_dir_all(recovery_dir).map_err(reason)?;
    match File::create_new(&marker) {
        Ok(mut file) => file
            .write_all(b"coexist\n")
            .and_then(|_| file.sync_all())
            .map_err(reason),
        Err(e)
            if e.kind() == io::ErrorKind::AlreadyExists
                && fs::symlink_metadata(marker).is_ok_and(|m| m.is_file()) =>
        {
            Ok(())
        }
        Err(e) => Err(reason(e)),
    }
}

fn reason(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn lock(root: &Path) -> Result<Arc<File>, String> {
    lock_for(root, Duration::ZERO)
}
const BUSY: &str = "桌面恢复正在进行，请稍后重试";

fn lock_for(root: &Path, wait: Duration) -> Result<Arc<File>, String> {
    try_lock_for(root, wait)?.ok_or_else(|| sirius_i18n::t(BUSY).to_owned())
}

fn try_lock_for(root: &Path, wait: Duration) -> Result<Option<Arc<File>>, String> {
    fs::create_dir_all(root).map_err(reason)?;
    let lock = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(root.join("desktop-icons.lock"))
        .map_err(reason)?;
    let until = Instant::now() + wait;
    loop {
        match lock.try_lock() {
            Ok(()) => return Ok(Some(Arc::new(lock))),
            Err(fs::TryLockError::WouldBlock) if Instant::now() < until => {
                thread::sleep(Duration::from_millis(20))
            }
            Err(fs::TryLockError::WouldBlock) => return Ok(None),
            Err(e) => return Err(reason(e)),
        }
    }
}

#[derive(Debug)]
enum RecordError {
    Unavailable(io::Error),
    Invalid(&'static str),
}
impl From<RecordError> for String {
    fn from(error: RecordError) -> Self {
        match error {
            RecordError::Unavailable(e) => reason(e),
            RecordError::Invalid(message) => message.to_owned(),
        }
    }
}

fn read_copy(file: &Path) -> Result<Option<Record>, RecordError> {
    // A v1 record is a few hundred bytes. Never allocate the length of a
    // corrupt file at startup or in the independent recovery process.
    const MAX_RECORD: u64 = 4096;
    let input = match File::open(file) {
        Ok(input) => input,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(RecordError::Unavailable(e)),
    };
    let mut buf = Vec::new();
    input
        .take(MAX_RECORD + 1)
        .read_to_end(&mut buf)
        .map_err(RecordError::Unavailable)?;
    if buf.len() as u64 > MAX_RECORD {
        return Err(RecordError::Invalid(sirius_i18n::t("桌面恢复记录过大")));
    }
    let record: Record = serde_json::from_slice(&buf)
        .map_err(|_| RecordError::Invalid(sirius_i18n::t("桌面恢复记录损坏")))?;
    if record.version != 1 || record.token.is_empty() {
        return Err(RecordError::Invalid(sirius_i18n::t("桌面恢复记录版本无效")));
    }
    Ok(Some(record))
}

fn read(root: &Path) -> Result<Option<Record>, RecordError> {
    match (read_copy(&path(root)), read_copy(&backup(root))) {
        // A temporarily locked copy can still be the authoritative
        // prepared record. Never treat a sharing violation as corruption.
        (Err(e @ RecordError::Unavailable(_)), _) | (_, Err(e @ RecordError::Unavailable(_))) => {
            Err(e)
        }
        // Both copies must be promoted before mutating Explorer. A crash
        // between replacements leaves a prepared session.
        (Ok(Some(a)), Ok(Some(b))) if a.token == b.token && a.was_hidden == b.was_hidden => {
            Ok(Some(if a.prepared { a } else { b }))
        }
        (Ok(Some(_)), Ok(Some(_))) => Err(RecordError::Invalid(sirius_i18n::t(
            "两份桌面恢复记录不一致，已停止自动接管",
        ))),
        (Ok(Some(record)), _) | (_, Ok(Some(record))) => Ok(Some(record)),
        (Err(e), _) | (_, Err(e)) => Err(e),
        (Ok(None), Ok(None)) => Ok(None),
    }
}

fn save_copy(dest: &Path, record: &Record) -> Result<(), String> {
    // Never use a recovered token as part of a pathname. A failed attempt
    // must not block a later write to the same destination.
    let temp = dest.with_extension(format!("{:?}.tmp", GUID::new().map_err(reason)?));
    let payload = serde_json::to_vec(record).map_err(reason)?;
    let mut file = File::create_new(&temp).map_err(reason)?;
    let flushed = file.write_all(&payload).and_then(|_| file.sync_all());
    drop(file);
    if let Err(e) = flushed.and_then(|_| fs::rename(&temp, dest)) {
        let _ = fs::remove_file(&temp);
        return Err(reason(e));
    }
    if read_copy(dest)?.as_ref() != Some(record) {
        return Err(sirius_i18n::t("无法验证桌面恢复记录").into());
    }
    Ok(())
}

fn write(root: &Path, record: &Record) -> Result<(), String> {
    if read(root)?.is_some() {
        return Err(sirius_i18n::t("请先恢复上次接管前的 Windows 桌面").into());
    }
    // A crash can leave only the receipt. It authorizes no Shell change.
    remove_receipt(root)?;
    save_copy(&path(root), record)?;
    save_copy(&backup(root), record)
}

fn remove_receipt(root: &Path) -> Result<(), String> {
    match fs::remove_file(completed(root)) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(reason(e)),
    }
}

fn was_restored(root: &Path, record: &Record) -> Result<bool, RecordError> {
    Ok(read_copy(&completed(root))?.as_ref() == Some(record))
}

// A new process cannot see the watchdog's in-memory completion flag.
// Publish before deleting either copy. A failed write leaves both records
// available to the watchdog and the independent recovery tool.
fn finish_restore(
    root: &Path,
    record: &Record,
    preference: Result<(), String>,
) -> Result<(), String> {
    if !record.prepared && !was_restored(root, record)? {
        save_copy(&completed(root), record)
            .map_err(|e| sirius_i18n::tf!("无法保存图标恢复完成记录，已保留原始记录。\n{e}"))?;
    }
    preference?;
    clear(root)
}

fn clear(root: &Path) -> Result<(), String> {
    // Keep a readable copy until last. After an interrupted promotion the
    // prepared copy is authoritative, even if the other copy also parses.
    let Some(authoritative) = read(root)? else {
        return Ok(());
    };
    let mut files = [path(root), backup(root)];
    if read_copy(&files[0]).ok().flatten().as_ref() == Some(&authoritative) {
        files.swap(0, 1);
    }
    for file in files {
        if let Err(e) = fs::remove_file(file)
            && e.kind() != io::ErrorKind::NotFound
        {
            return Err(reason(e));
        }
    }
    remove_receipt(root)
}

#[derive(Clone, Copy)]
enum Restore<'a> {
    Session(Option<&'a str>),
    Requested,
    Crash(&'a str),
    LostGuard(&'a str, &'a std::cell::Cell<bool>),
}

enum RestoreError {
    Busy,
    Storage(String),
    Explorer(String),
}
impl From<String> for RestoreError {
    fn from(error: String) -> Self {
        Self::Storage(error)
    }
}
impl From<RecordError> for RestoreError {
    fn from(error: RecordError) -> Self {
        use windows::Win32::Foundation::{ERROR_LOCK_VIOLATION, ERROR_SHARING_VIOLATION};
        if let RecordError::Unavailable(e) = &error
            && e.raw_os_error().is_some_and(|code| {
                [ERROR_SHARING_VIOLATION.0, ERROR_LOCK_VIOLATION.0].contains(&(code as u32))
            })
        {
            Self::Busy
        } else {
            Self::Storage(error.into())
        }
    }
}

fn restore_reason(error: RestoreError) -> String {
    match error {
        RestoreError::Busy => sirius_i18n::t(BUSY).into(),
        RestoreError::Storage(reason) | RestoreError::Explorer(reason) => reason,
    }
}

fn restore(root: &Path, mode: Restore<'_>, view: &impl Visibility) -> Result<(), String> {
    restore_once(root, mode, view, &mut false).map_err(restore_reason)
}

fn restore_once(
    root: &Path,
    mode: Restore<'_>,
    view: &impl Visibility,
    visibility_restored: &mut bool,
) -> Result<(), RestoreError> {
    if !recovery_pending(root) {
        return Ok(());
    }
    let timeout = if matches!(mode, Restore::Requested) {
        Duration::from_millis(900)
    } else {
        Duration::ZERO
    };
    let lock = try_lock_for(root, timeout)?.ok_or(RestoreError::Busy)?;
    let Some(record) = read(root)? else {
        return Ok(());
    };
    let expected = match mode {
        Restore::Session(token) => token,
        Restore::Requested => None,
        Restore::Crash(token) | Restore::LostGuard(token, _) => Some(token),
    };
    if expected.is_some_and(|token| token != record.token) {
        return Ok(());
    }
    check_desktop_session(&record.token)?;
    // A replacement helper starts asynchronously. Another recovery may
    // have finished before it arrived, and the user may have opted in
    // again. Neither that receipt nor a preparation grants a fresh retry.
    if matches!(mode, Restore::LostGuard(..))
        && (record.prepared || (!*visibility_restored && was_restored(root, &record)?))
    {
        return Ok(());
    }
    // An older watchdog must not alter a newer session's preferences.
    let preference = match mode {
        Restore::Crash(_) => set_auto(root, false),
        // The owner can still be running when only its guard died. Once the
        // opt-out succeeds, a later choice in Settings takes precedence.
        Restore::LostGuard(_, saved) if !saved.get() => {
            set_auto(root, false).inspect(|_| saved.set(true))
        }
        _ => Ok(()),
    };
    if !record.prepared && !*visibility_restored {
        let done = match was_restored(root, &record) {
            // A corrupt receipt leaves the user's later intent unknown.
            // Only an explicit request can resume from the verified originals.
            Err(RecordError::Invalid(_)) if matches!(mode, Restore::Requested) => {
                remove_receipt(root)?;
                false
            }
            Err(RecordError::Invalid(_)) => {
                return Err(RestoreError::Storage(
                    sirius_i18n::t(
                        "图标恢复完成记录损坏，已保留接管前状态。请手动运行桌面恢复工具。",
                    )
                    .into(),
                ));
            }
            result => result?,
        };
        if !done {
            ensure(view, record.was_hidden, &lock).map_err(RestoreError::Explorer)?;
        }
    }
    // A failed opt-out or marker deletion must not lose the only durable
    // recovery information. Retrying cleanup must not change Explorer twice.
    *visibility_restored = true;
    finish_restore(root, &record, preference)?;
    Ok(())
}

fn restore_if(root: &Path, expected: Option<&str>, view: &impl Visibility) -> Result<(), String> {
    restore(root, Restore::Session(expected), view)
}

/// Safe startup and exit recovery. A missing marker is a no-op, including for
/// users who hid their desktop icons before ever using Sirius.
pub fn recover(recovery_dir: &Path) -> Result<(), String> {
    restore_if(recovery_dir, None, &Explorer::default())
}

/// Explicit recovery is also a cancellation while startup is still scanning.
/// Publish it before taking the desktop lock, and always attempt restoration.
pub fn recover_manually(recovery_dir: &Path) -> Result<(), String> {
    request_restore(recovery_dir, &Explorer::default())
}
fn request_restore(root: &Path, view: &impl Visibility) -> Result<(), String> {
    let observed = observed_session(root)?;
    // Manual takeover can start while automatic takeover is already off.
    // Interrupt the in-flight request even before its first record exists.
    cancel_takeover(root);
    let preference = set_auto(root, false);
    let recovered = restore(root, Restore::Requested, view);
    if recovered.is_err()
        && let Some(record) = observed
    {
        request_retry(&record.token);
    }
    match (preference, recovered) {
        (Ok(()), result) => result,
        (Err(p), Ok(())) => Err(sirius_i18n::tf!(
            "已检查并恢复桌面，但未能保存共存偏好。\n{p}"
        )),
        (Err(p), Err(e)) => Err(sirius_i18n::tf!("未能保存共存偏好。\n{p}\n恢复失败。\n{e}")),
    }
}

fn observed_session(root: &Path) -> Result<Option<Record>, String> {
    // Do not cancel a live takeover in another Windows logon session.
    // The authoritative check runs again while holding the file lock.
    let mut observed = None;
    for copy in [path(root), backup(root)] {
        if let Ok(Some(record)) = read_copy(&copy) {
            check_desktop_session(&record.token)?;
            observed = Some(record);
        }
    }
    Ok(observed)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IconShortcut {
    Shown,
    RequestHide,
}

/// Reveal on the independent shortcut thread even if the UI is blocked.
/// Only the UI can authorize a hide after verifying coverage and recovery.
pub fn desktop_icon_shortcut(root: &Path) -> Result<IconShortcut, String> {
    icon_shortcut(root, &Explorer::default())
}

fn icon_shortcut(root: &Path, view: &impl Visibility) -> Result<IconShortcut, String> {
    let observed = observed_session(root)?;
    let interrupted = cancel_takeover(root);
    let result = (|| {
        let lock = lock_for(root, Duration::from_millis(900))?;
        let record = read(root)?;
        if let Some(record) = &record {
            check_desktop_session(&record.token)?;
        }
        // Read Explorer itself. The user may have hidden the icons before
        // starting Sirius, or revealed them from Windows during a takeover.
        let was_hidden = ensure(view, false, &lock)?;
        let preparing = interrupted && record.as_ref().is_none_or(|r| r.prepared);
        if let Some(record) = record {
            finish_restore(root, &record, Ok(()))?;
        }
        Ok(if was_hidden || preparing {
            IconShortcut::Shown
        } else {
            IconShortcut::RequestHide
        })
    })();
    if result.is_err()
        && let Some(record) = observed
    {
        request_retry(&record.token);
    }
    result
}

// A manual reset event spans preparation, promotion and the active session.
// This is a cancellation signal only. The record, process handles and locked
// transaction still determine all authority to change Explorer.
fn cancel_name(root: &Path) -> HSTRING {
    use sha2::{Digest, Sha256};
    use std::os::windows::ffi::OsStrExt;
    let mut hasher = Sha256::new();
    // Use a stable cryptographic hash across compiler versions so sirius-app
    // and sirius-shell always agree on the cancellation event name.
    for unit in root.as_os_str().to_ascii_lowercase().encode_wide() {
        hasher.update(unit.to_le_bytes());
    }
    let digest = hasher.finalize();
    let tag = u64::from_be_bytes(digest[..8].try_into().unwrap());
    HSTRING::from(format!(r"Local\SiriusWorkspace.cancel.{tag:016x}"))
}

fn cancellation(root: &Path) -> Result<OwnedHandle, String> {
    unsafe {
        CreateEventW(None, true, false, &cancel_name(root))
            .map(|event| OwnedHandle::from_raw_handle(event.0))
            .map_err(reason)
    }
}

pub fn cancel_takeover(root: &Path) -> bool {
    unsafe {
        if let Ok(event) = OpenEventW(
            EVENT_MODIFY_STATE | SYNCHRONIZATION_SYNCHRONIZE,
            false,
            &cancel_name(root),
        ) {
            let handle = OwnedHandle::from_raw_handle(event.0);
            let active = !cancelled(&handle);
            let _ = SetEvent(event);
            return active;
        }
        false
    }
}

fn cancelled(event: &OwnedHandle) -> bool {
    unsafe { WaitForSingleObject(HANDLE(event.as_raw_handle()), 0) != WAIT_TIMEOUT }
}

fn event_name(token: &str) -> HSTRING {
    HSTRING::from(format!(r"Local\SiriusWorkspace.watch.{token}"))
}

fn retry_name(token: &str) -> HSTRING {
    HSTRING::from(format!(r"Local\SiriusWorkspace.retry.{token}"))
}

// A user profile can be shared between simultaneous Windows logons.
// Keep both events alive in the owner and watchdog. The Global name tells
// other sessions a takeover is live, the Local one identifies its desktop.
// Neither survives logoff/reboot, so older records remain recoverable.
fn global_name(token: &str) -> HSTRING {
    HSTRING::from(format!(r"Global\SiriusWorkspace.active.{token}"))
}

fn session_events(token: &str) -> Result<[OwnedHandle; 2], String> {
    let create = |name: HSTRING| unsafe {
        CreateEventW(None, false, false, &name)
            .map(|event| OwnedHandle::from_raw_handle(event.0))
            .map_err(reason)
    };
    let local = create(retry_name(token))?;
    let global = create(global_name(token))?;
    Ok([global, local])
}

fn check_desktop_session(token: &str) -> Result<(), String> {
    let exists = |name: HSTRING| unsafe {
        match OpenEventW(EVENT_MODIFY_STATE, false, &name) {
            Ok(handle) => {
                drop(OwnedHandle::from_raw_handle(handle.0));
                Ok(true)
            }
            Err(e) if e.code() == ERROR_FILE_NOT_FOUND.to_hresult() => Ok(false),
            Err(e) => Err(reason(e)),
        }
    };
    if exists(global_name(token))? && !exists(retry_name(token))? {
        return Err(sirius_i18n::t("另一 Windows 会话正在接管桌面，请在原会话中恢复").into());
    }
    Ok(())
}

fn request_retry(token: &str) {
    unsafe {
        if let Ok(ev) = OpenEventW(EVENT_MODIFY_STATE, false, &retry_name(token)) {
            let _handle = OwnedHandle::from_raw_handle(ev.0);
            let _ = SetEvent(ev);
        }
    }
}

fn spawn_watchdog(
    root: &Path,
    token: &str,
    automatic: bool,
    cancel: &OwnedHandle,
) -> Result<Option<Child>, String> {
    let ev = unsafe { CreateEventW(None, true, false, &event_name(token)).map_err(reason)? };
    let _event = unsafe { OwnedHandle::from_raw_handle(ev.0) };
    let mut child = helper()
        .map_err(reason)?
        .arg("--watch")
        .arg(root)
        .arg(std::process::id().to_string())
        .arg(token)
        .spawn()
        .map_err(reason)?;
    let proc = HANDLE(child.as_raw_handle());
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        if cancelled(cancel) || (automatic && !auto_enabled(root)) {
            let _ = child.kill();
            return Ok(None);
        }
        match unsafe { WaitForMultipleObjects(&[ev, proc], false, 50) } {
            WAIT_OBJECT_0 => return Ok(Some(child)),
            WAIT_TIMEOUT if Instant::now() < deadline => continue,
            _ => {
                let _ = child.kill();
                return Err(sirius_i18n::t("桌面守护进程未就绪，已取消接管").into());
            }
        }
    }
}

/// Created before the dispatch to the preparation worker. A restore request
/// can therefore cancel a manual start even if that worker has never run.
pub struct TakeoverRequest {
    root: PathBuf,
    automatic: bool,
    cancel: OwnedHandle,
}
impl TakeoverRequest {
    pub fn cancelled(&self) -> bool {
        cancelled(&self.cancel)
    }

    pub fn prepare(self, all_scanned_and_mapped: bool) -> Result<Option<Takeover>, String> {
        Takeover::prepare(
            &self.root,
            all_scanned_and_mapped,
            self.automatic,
            self.cancel,
        )
    }
}

pub struct Takeover {
    root: PathBuf,
    token: String,
    guard: Child,
    cancel: OwnedHandle,
    session: [OwnedHandle; 2],
    automatic: bool,
    applied: bool,
    visibility_restored: bool,
    shell_pid: u32,
}

impl Takeover {
    pub fn begin(recovery_dir: &Path, all_scanned_and_mapped: bool) -> Result<Self, String> {
        let mut session = Self::request(recovery_dir, false)?
            .prepare(all_scanned_and_mapped)?
            .ok_or(sirius_i18n::t("已取消接管"))?;
        session.recheck()?;
        Ok(session)
    }

    /// A user may opt out while scanning or while the watchdog starts.
    pub fn begin_auto(
        recovery_dir: &Path,
        all_scanned_and_mapped: bool,
    ) -> Result<Option<Self>, String> {
        let Some(mut session) = Self::prepare_auto(recovery_dir, all_scanned_and_mapped)? else {
            return Ok(None);
        };
        if !session.apply()? {
            session.restore()?;
            return Ok(None);
        }
        Ok(Some(session))
    }

    /// Only the first recheck, after renewing
    /// UI coverage checks, may hide icons. Dropping the prepared value cancels it.
    pub fn prepare_auto(
        recovery_dir: &Path,
        all_scanned_and_mapped: bool,
    ) -> Result<Option<Self>, String> {
        Self::request(recovery_dir, true)?.prepare(all_scanned_and_mapped)
    }

    pub fn request(recovery_dir: &Path, automatic: bool) -> Result<TakeoverRequest, String> {
        Ok(TakeoverRequest {
            root: recovery_dir.to_owned(),
            automatic,
            cancel: cancellation(recovery_dir)?,
        })
    }

    fn prepare(
        recovery_dir: &Path,
        all_scanned_and_mapped: bool,
        automatic: bool,
        cancel: OwnedHandle,
    ) -> Result<Option<Self>, String> {
        if cancelled(&cancel) || (automatic && !auto_enabled(recovery_dir)) {
            return Ok(None);
        }
        if !all_scanned_and_mapped {
            return Err(sirius_i18n::t("请等待桌面扫描完成并为所有项目保留可见入口").into());
        }
        let _lock = lock(recovery_dir)?;
        if cancelled(&cancel) || (automatic && !auto_enabled(recovery_dir)) {
            return Ok(None);
        }
        if recovery_pending(recovery_dir) {
            return Err(sirius_i18n::t("请先恢复上次接管前的 Windows 桌面").into());
        }
        let shell_pid = Explorer::default().shell_pid()?;
        let record = Record {
            version: 1,
            prepared: true,
            token: format!("{:?}", GUID::new().map_err(reason)?),
            was_hidden: Explorer::default().hidden()?,
        };
        if cancelled(&cancel) || (automatic && !auto_enabled(recovery_dir)) {
            return Ok(None);
        }
        let session = session_events(&record.token)?;
        write(recovery_dir, &record)?;
        let guard = match spawn_watchdog(recovery_dir, &record.token, automatic, &cancel) {
            Ok(Some(child)) => child,
            Ok(None) => {
                clear(recovery_dir)?;
                return Ok(None);
            }
            Err(e) => {
                // No Shell mutation has happened yet.
                let _ = clear(recovery_dir);
                return Err(e);
            }
        };
        Ok(Some(Self {
            root: recovery_dir.to_owned(),
            token: record.token,
            guard,
            cancel,
            session,
            automatic,
            applied: false,
            visibility_restored: false,
            shell_pid,
        }))
    }

    /// Distinguish an explicit cancellation from a failed hide.
    pub fn cancelled(&self) -> bool {
        cancelled(&self.cancel)
    }

    /// Detect a terminated watchdog or an out-of-band restore without calling
    /// Explorer or re-applying the hidden flag during idle periods.
    pub fn guarded(&mut self) -> bool {
        !self.visibility_restored
            && !self.cancelled()
            && matches!(self.guard.try_wait(), Ok(None))
            && (!self.automatic || auto_enabled(&self.root))
            && missing(&completed(&self.root))
            && (path(&self.root).exists() || backup(&self.root).exists())
    }

    /// Call after TaskbarCreated. Never re-hide after the standalone utility restored.
    pub fn recheck(&mut self) -> Result<(), String> {
        if !self.apply()? {
            self.restore()?;
            return Err(sirius_i18n::t("桌面接管已从其他入口解除").into());
        }
        Ok(())
    }

    fn apply(&mut self) -> Result<bool, String> {
        if self.visibility_restored {
            return Ok(false);
        }
        if self.guard.try_wait().map_err(reason)?.is_some() {
            self.restore()?;
            return Err(sirius_i18n::t("桌面守护进程已退出，已恢复 Windows 桌面").into());
        }
        let view = Explorer::for_takeover(self)?;
        apply_if_current(
            &self.root,
            &self.token,
            self.automatic,
            &mut self.applied,
            &mut self.shell_pid,
            HANDLE(self.guard.as_raw_handle()),
            &view,
        )
    }

    pub fn restore(&mut self) -> Result<(), String> {
        if self.applied {
            // Drop can retry immediately after an explicit restore failed
            // to persist its receipt. Keep the in-process flag as well.
            restore_once(
                &self.root,
                Restore::Session(Some(&self.token)),
                &Explorer::default(),
                &mut self.visibility_restored,
            )
            .map_err(restore_reason)?;
            self.applied = false;
        } else {
            discard_prepared(&self.root, &self.token)?;
        }
        if self.guard.try_wait().map_err(reason)?.is_none() {
            let _ = self.guard.kill();
        }
        Ok(())
    }
}

fn discard_prepared(root: &Path, token: &str) -> Result<(), String> {
    if recovery_pending(root) {
        let _lock = lock(root)?;
        if read(root)?.is_some_and(|r| r.token == token) {
            clear(root)?;
        }
    }
    Ok(())
}

fn apply_if_current(
    root: &Path,
    token: &str,
    automatic: bool,
    applied: &mut bool,
    shell_pid: &mut u32,
    watchdog: HANDLE,
    view: &impl Visibility,
) -> Result<bool, String> {
    // A slow Shell query or record flush can outlive a previously healthy
    // watchdog. Revalidate its process handle at every authorization check.
    let cancel = cancellation(root)?;
    let allowed = || {
        !cancelled(&cancel)
            && (!automatic || auto_enabled(root))
            && unsafe { WaitForSingleObject(watchdog, 0) } == WAIT_TIMEOUT
    };
    if !allowed() {
        return Ok(false);
    }
    let lock = lock(root)?;
    let Some(record) = read(root)? else {
        return Ok(false);
    };
    if !allowed() || record.token != token || was_restored(root, &record)? {
        return Ok(false);
    }
    // A TaskbarCreated broadcast can also arrive without an Explorer
    // restart. Never re-hide a user-revealed desktop in the same Shell.
    let pid = view.shell_pid()?;
    let current = view.hidden()?;
    if !allowed()
        || pid != view.shell_pid()?
        || (!*applied && (current != record.was_hidden || pid != *shell_pid))
    {
        return Ok(false);
    }
    if *applied && !current && pid == *shell_pid {
        finish_restore(root, &record, Ok(()))?;
        return Ok(false);
    }
    if !current {
        // Restoration can survive one corrupt copy, but a new hide always
        // needs two matching records and an unchanged Explorer instance.
        for file in [path(root), backup(root)] {
            if read_copy(&file)?.as_ref() != Some(&record) {
                return Err(sirius_i18n::t("桌面恢复记录不完整，已取消接管").into());
            }
        }
        if record.prepared {
            let active = Record {
                prepared: false,
                ..record
            };
            save_copy(&path(root), &active)?;
            save_copy(&backup(root), &active)?;
        }
        if !allowed() || pid != view.shell_pid()? {
            return Ok(false);
        }
    }
    // Set this before touching Explorer so that even a failed verification rolls back.
    *shell_pid = pid;
    *applied = true;
    ensure_from(view, pid, current, true, &lock)?;
    Ok(allowed())
}

impl Drop for Takeover {
    fn drop(&mut self) {
        // If Explorer is still rebuilding, retry without waiting for the
        // user to exit Sirius. The watchdog is bound to this exact token.
        if self.restore().is_err() {
            delegate_retry(
                &self.token,
                HANDLE(self.guard.as_raw_handle()),
                self.applied && !self.visibility_restored,
                || {
                    // The original error already reached the caller. Never
                    // discard either recovery copy if the helper is unavailable.
                    let _ = orphan::launch(&self.root, &self.token, &self.session);
                },
            );
        }
    }
}

fn delegate_retry(token: &str, guard: HANDLE, pending: bool, fallback: impl FnOnce()) {
    request_retry(token);
    // The owner holds the event too. SetEvent can succeed after the only
    // listener has died. Check the actual process after signalling it.
    if pending && unsafe { WaitForSingleObject(guard, 0) } == WAIT_OBJECT_0 {
        fallback();
    }
}

pub(crate) fn resume_recovery() -> Result<(), String> {
    orphan::resume(&Explorer::default())
}

pub(crate) fn watch(root: &Path, pid: u32, token: &str) -> Result<(), String> {
    watch_with(root, pid, token, &Explorer::default())
}

fn watch_with(root: &Path, pid: u32, token: &str, view: &impl Visibility) -> Result<(), String> {
    let process = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, pid).map_err(reason)? };
    let _process = unsafe { OwnedHandle::from_raw_handle(process.0) };
    let ev = unsafe { OpenEventW(EVENT_MODIFY_STATE, false, &event_name(token)).map_err(reason)? };
    let event = unsafe { OwnedHandle::from_raw_handle(ev.0) };
    let [_global, local] = session_events(token)?;
    let retry = HANDLE(local.as_raw_handle());
    if read(root)?.is_none_or(|r| r.token != token) {
        return Err(sirius_i18n::t("没有对应的接管记录").into());
    }
    unsafe {
        SetEvent(ev).map_err(reason)?;
    }
    drop(event);
    let stopped = match unsafe { WaitForMultipleObjects(&[process, retry], false, INFINITE) } {
        WAIT_OBJECT_0 => true,
        status if status.0 == WAIT_OBJECT_0.0 + 1 => false,
        _ => return Err(sirius_i18n::t("等待桌面恢复信号失败").into()),
    };
    retry_restore(root, token, view, stopped, |stopped, delay| {
        let timeout = delay.as_millis() as u32;
        // Owner exit changes the policy immediately, even during backoff.
        let status = if stopped {
            unsafe { WaitForSingleObject(retry, timeout) }
        } else {
            unsafe { WaitForMultipleObjects(&[process, retry], false, timeout) }
        };
        match status {
            WAIT_OBJECT_0 => Ok(true),
            WAIT_TIMEOUT => Ok(stopped),
            code if !stopped && code.0 == WAIT_OBJECT_0.0 + 1 => Ok(false),
            _ => Err(sirius_i18n::t("等待桌面恢复重试失败").into()),
        }
    })
}

// The Shell can be unavailable longer than a minute after a crash or during
// a remote session transition. Only a visibility failure with a matching,
// active recovery record warrants long retries. Never hold the desktop lock
// while sleeping. Each attempt reopens and checks the token under the lock.
fn retry_restore(
    root: &Path,
    token: &str,
    view: &impl Visibility,
    stopped: bool,
    wait: impl FnMut(bool, Duration) -> Result<bool, String>,
) -> Result<(), String> {
    retry_session(root, token, view, stopped, Restore::Crash(token), wait)
}

fn retry_session(
    root: &Path,
    token: &str,
    view: &impl Visibility,
    mut stopped: bool,
    recovery: Restore<'_>,
    mut wait: impl FnMut(bool, Duration) -> Result<bool, String>,
) -> Result<(), String> {
    let mut attempts = 0u32;
    let mut storage_errors = 0u32;
    let mut visibility_restored = false;
    loop {
        let mode = if stopped {
            recovery
        } else {
            Restore::Session(Some(token))
        };
        match restore_once(root, mode, view, &mut visibility_restored) {
            Ok(()) => return Ok(()),
            Err(RestoreError::Explorer(_) | RestoreError::Busy) => storage_errors = 0,
            Err(RestoreError::Storage(error)) => {
                storage_errors = storage_errors.saturating_add(1);
                if stopped && storage_errors >= 60 {
                    return Err(error);
                }
            }
        }
        attempts = attempts.saturating_add(1);
        let seconds = if (1..60).contains(&storage_errors) {
            1
        } else {
            (1u64 << attempts.saturating_sub(60).min(5)).min(30)
        };
        let exited = wait(stopped, Duration::from_secs(seconds))?;
        if exited && !stopped {
            stopped = true;
            attempts = 0;
            storage_errors = 0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    fn live_process() -> HANDLE {
        unsafe { GetCurrentProcess() }
    }

    #[derive(Default)]
    struct Mock {
        hidden: Cell<bool>,
        calls: Cell<usize>,
        fail: Cell<bool>,
        pid: Cell<u32>,
        replace_after_read: Cell<usize>,
    }
    impl Visibility for Mock {
        fn shell_pid(&self) -> Result<u32, String> {
            Ok(self.pid.get())
        }
        fn hidden(&self) -> Result<bool, String> {
            let result = self.hidden.get();
            // The STA has read the old flags, but Explorer restarts before
            // the transaction thread receives the reply.
            let remaining = self.replace_after_read.get();
            self.replace_after_read.set(remaining.saturating_sub(1));
            if remaining == 1 {
                self.pid.set(self.pid.get() + 1);
                self.hidden.set(!result);
            }
            Ok(result)
        }
        fn set(&self, hidden: bool, _lock: &Arc<File>) -> Result<(), String> {
            self.calls.set(self.calls.get() + 1);
            if self.fail.replace(false) {
                return Err("explorer".into());
            }
            self.hidden.set(hidden);
            Ok(())
        }
    }

    #[test]
    #[ignore = "requires a running Explorer shell on an interactive desktop"]
    fn query_current_view_without_modifying_it() {
        use windows::Win32::System::Ole::{OleInitialize, OleUninitialize};
        unsafe {
            OleInitialize(None).unwrap();
            let result = Explorer::default().hidden();
            OleUninitialize();
            eprintln!("Explorer desktop icons hidden: {}", result.unwrap());
        }
    }

    #[test]
    fn unreadable_prepared_copy_does_not_authorize_a_visibility_write() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let mock = Mock::default();
        let record = Record {
            prepared: true,
            ..sample_record()
        };
        write(root, &record).unwrap();
        // The process died between promotion of the first and second copy.
        // The user hid their own icons after this. Sirius never wrote to them.
        save_copy(&path(root), &sample_record()).unwrap();
        mock.hidden.set(true);
        let blocked = File::options()
            .read(true)
            .share_mode(0)
            .open(backup(root))
            .unwrap();
        assert!(restore_if(root, None, &mock).is_err());
        assert_eq!(
            mock.calls.get(),
            0,
            "partial promotion was mistaken for an active takeover"
        );
        assert!(mock.hidden.get() && recovery_pending(root));
        drop(blocked);
        restore_if(root, None, &mock).unwrap();
        assert!(mock.hidden.get() && !recovery_pending(root));
        assert_eq!(mock.calls.get(), 0);
    }

    #[test]
    fn a_fresh_recovery_after_locked_cleanup_respects_later_user_changes() {
        use std::os::windows::fs::OpenOptionsExt;
        for original in [false, true] {
            for file in [path, backup] {
                let dir = tempfile::tempdir().unwrap();
                let root = dir.path();
                let mock = Mock::default();
                let record = Record {
                    was_hidden: original,
                    ..sample_record()
                };
                write(root, &record).unwrap();
                mock.hidden.set(!original);
                let blocked = File::options()
                    .read(true)
                    .share_mode(1)
                    .open(file(root))
                    .unwrap();
                assert!(restore_if(root, Some("current"), &mock).is_err());
                assert_eq!(mock.hidden.get(), original);
                assert!(recovery_pending(root));
                drop(blocked);
                mock.hidden.set(!original);
                // A new startup or watchdog call does not share any memory
                // with the recovery attempt above.
                restore(root, Restore::Crash("current"), &mock).unwrap();
                assert_eq!(
                    mock.calls.get(),
                    1,
                    "stale recovery overwrote a user change"
                );
                assert_eq!(mock.hidden.get(), !original);
                assert!(!recovery_pending(root) && !auto_enabled(root));
            }
        }
    }

    #[test]
    fn failed_receipt_write_keeps_recovery_records_and_retries_only_cleanup() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let record = sample_record();
        write(root, &record).unwrap();
        let older = Record {
            token: "earlier".into(),
            ..sample_record()
        };
        save_copy(&completed(root), &older).unwrap();
        let mut locked = Some(
            File::options()
                .read(true)
                .share_mode(1)
                .open(completed(root))
                .unwrap(),
        );
        let mock = Mock::default();
        mock.hidden.set(true);
        let mut waits = 0;
        retry_restore(root, &record.token, &mock, true, |_, _| {
            waits += 1;
            assert_eq!(waits, 1);
            assert!(
                !mock.hidden.get(),
                "another token must not suppress restoration"
            );
            assert!(
                recovery_pending(root),
                "receipt failure discarded recovery records"
            );
            for file in [path(root), backup(root)] {
                assert_eq!(read_copy(&file).unwrap().as_ref(), Some(&record));
            }
            assert!(!fs::read_dir(root).unwrap().any(|e| {
                e.unwrap()
                    .path()
                    .extension()
                    .is_some_and(|ext| ext == "tmp")
            }));
            drop(locked.take());
            mock.hidden.set(true);
            Ok(true)
        })
        .unwrap();
        assert_eq!(waits, 1);
        assert!(mock.hidden.get());
        assert_eq!(mock.calls.get(), 1);
        assert!(!recovery_pending(root) && missing(&completed(root)));
    }

    #[test]
    fn invalid_receipt_leaves_automatic_recovery_inert_but_allows_a_user_request() {
        for hidden in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path();
            let record = Record {
                was_hidden: hidden,
                ..sample_record()
            };
            write(root, &record).unwrap();
            fs::write(completed(root), b"{").unwrap();
            let mock = Mock::default();
            mock.hidden.set(!hidden);
            assert!(restore_if(root, None, &mock).is_err());
            assert_eq!(mock.calls.get(), 0);
            assert!(recovery_pending(root));
            request_restore(root, &mock).unwrap();
            assert_eq!(mock.hidden.get(), hidden);
            assert_eq!(mock.calls.get(), 1);
            assert!(!auto_enabled(root) && !recovery_pending(root) && missing(&completed(root)));
            request_restore(root, &mock).unwrap();
            assert_eq!(mock.calls.get(), 1);
        }
    }

    #[test]
    fn a_receipt_blocks_late_rechecks_but_never_a_new_owner() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let record = sample_record();
        write(root, &record).unwrap();
        save_copy(&completed(root), &record).unwrap();
        let mock = Mock::default();
        mock.pid.set(22);
        assert!(
            !apply_if_current(
                root,
                &record.token,
                true,
                &mut true,
                &mut 11,
                live_process(),
                &mock
            )
            .unwrap()
        );
        assert_eq!(mock.calls.get(), 0);
        // Shutdown between deleting both copies and deleting the receipt.
        fs::remove_file(path(root)).unwrap();
        fs::remove_file(backup(root)).unwrap();
        mock.hidden.set(true);
        restore_if(root, None, &mock).unwrap();
        assert!(mock.hidden.get() && !recovery_pending(root));
        let next = Record {
            token: "next".into(),
            ..sample_record()
        };
        write(root, &next).unwrap();
        assert!(missing(&completed(root)));
        restore_if(root, Some("next"), &mock).unwrap();
        assert!(!mock.hidden.get());
        assert_eq!(mock.calls.get(), 1);
    }

    #[test]
    fn locked_copy_retries_past_storage_limit_after_owner_exit() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write(root, &sample_record()).unwrap();
        let mut blocked = Some(
            File::options()
                .read(true)
                .share_mode(0)
                .open(backup(root))
                .unwrap(),
        );
        let mock = Mock::default();
        mock.hidden.set(true);
        let mut waits = 0;
        retry_restore(root, "current", &mock, true, |_, delay| {
            waits += 1;
            assert!(waits <= 68);
            assert_eq!(mock.calls.get(), 0);
            if waits == 68 {
                assert_eq!(delay.as_secs(), 30);
                drop(blocked.take());
            }
            Ok(true)
        })
        .unwrap();
        assert_eq!(waits, 68);
        assert!(!mock.hidden.get() && !recovery_pending(root));
        assert_eq!(mock.calls.get(), 1);
    }

    #[test]
    fn preparing_and_interrupted_promotion_never_restore_over_a_user_change() {
        for interrupted in [false, true] {
            for crash in [false, true] {
                let dir = tempfile::tempdir().unwrap();
                let root = dir.path();
                let mock = Mock::default();
                let prepared = Record {
                    prepared: true,
                    ..sample_record()
                };
                write(root, &prepared).unwrap();
                if interrupted {
                    save_copy(&path(root), &sample_record()).unwrap();
                }
                mock.hidden.set(true);
                if crash {
                    restore(root, Restore::Crash("current"), &mock).unwrap();
                } else {
                    request_restore(root, &mock).unwrap();
                }
                assert_eq!(mock.calls.get(), 0);
                assert!(mock.hidden.get());
                assert!(!recovery_pending(root));
                assert!(!auto_enabled(root));
            }
        }
    }

    #[test]
    fn new_hide_requires_matching_copies_and_same_explorer_after_prepare() {
        for restart in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path();
            let mock = Mock::default();
            write(
                root,
                &Record {
                    prepared: true,
                    ..sample_record()
                },
            )
            .unwrap();
            if restart {
                mock.pid.set(2);
            } else {
                fs::remove_file(backup(root)).unwrap();
            }
            for automatic in [false, true] {
                let mut applied = false;
                assert!(!matches!(
                    apply_if_current(
                        root,
                        "current",
                        automatic,
                        &mut applied,
                        &mut 0,
                        live_process(),
                        &mock
                    ),
                    Ok(true)
                ));
                assert!(!applied);
            }
            assert_eq!(mock.calls.get(), 0);
            assert!(!mock.hidden.get());
        }
    }

    #[test]
    fn stale_explorer_reply_cannot_complete_a_recovery() {
        for original in [false, true] {
            for restart_at in [1, 2] {
                let dir = tempfile::tempdir().unwrap();
                let root = dir.path();
                let record = Record {
                    was_hidden: original,
                    ..sample_record()
                };
                write(root, &record).unwrap();
                let view = Mock::default();
                // Either the initial query already matches, or a write
                // followed by a second query appears to have succeeded.
                view.hidden
                    .set(if restart_at == 1 { original } else { !original });
                view.replace_after_read.set(restart_at);
                let mut retries = 0;
                retry_restore(root, &record.token, &view, true, |_, _| {
                    retries += 1;
                    assert_eq!(retries, 1);
                    assert_ne!(view.hidden.get(), original);
                    assert_eq!(read(root)?.as_ref(), Some(&record));
                    assert!(!completed(root).exists());
                    Ok(true)
                })
                .unwrap();
                assert_eq!(view.hidden.get(), original);
                assert_eq!(retries, 1);
                assert_eq!(view.calls.get(), restart_at);
                assert!(!recovery_pending(root));
            }
        }
    }

    #[test]
    fn stale_explorer_reply_cannot_confirm_a_hide() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write(
            root,
            &Record {
                prepared: true,
                ..sample_record()
            },
        )
        .unwrap();
        let view = Mock::default();
        view.replace_after_read.set(2);
        let mut applied = false;
        let result = apply_if_current(
            root,
            "current",
            true,
            &mut applied,
            &mut 0,
            live_process(),
            &view,
        );
        assert!(!view.hidden.get());
        assert!(result.is_err(), "stale confirmation accepted: {result:?}");
        assert!(applied && recovery_pending(root));
        restore_if(root, Some("current"), &view).unwrap();
        assert_eq!(view.calls.get(), 1);
        assert!(!recovery_pending(root));
    }

    #[test]
    fn watchdog_exit_during_explorer_query_cancels_before_writing() {
        struct Interrupted(HANDLE);
        impl Visibility for Interrupted {
            fn shell_pid(&self) -> Result<u32, String> {
                Ok(2)
            }
            fn hidden(&self) -> Result<bool, String> {
                unsafe { SetEvent(self.0).unwrap() };
                Ok(false)
            }
            fn set(&self, _: bool, _: &Arc<File>) -> Result<(), String> {
                panic!("guard already stopped")
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let record = Record {
            prepared: true,
            ..sample_record()
        };
        write(root, &record).unwrap();
        let event = unsafe { CreateEventW(None, true, false, None).unwrap() };
        let _owned = unsafe { OwnedHandle::from_raw_handle(event.0) };
        let mut applied = false;
        assert!(
            !apply_if_current(
                root,
                "current",
                true,
                &mut applied,
                &mut 2,
                event,
                &Interrupted(event)
            )
            .unwrap()
        );
        assert!(!applied);
        assert_eq!(read(root).unwrap(), Some(record));
    }

    #[test]
    fn only_a_new_explorer_may_renew_an_applied_hide() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let mock = Mock::default();
        write(
            root,
            &Record {
                prepared: true,
                ..sample_record()
            },
        )
        .unwrap();
        let mut applied = false;
        let mut pid = 0;
        let mut recheck = || {
            apply_if_current(
                root,
                "current",
                true,
                &mut applied,
                &mut pid,
                live_process(),
                &mock,
            )
            .unwrap()
        };
        assert!(recheck());
        for copy in [path(root), backup(root)] {
            assert_eq!(read_copy(&copy).unwrap(), Some(sample_record()));
        }
        assert!(recheck());
        assert_eq!(mock.calls.get(), 1);
        mock.pid.set(2);
        mock.hidden.set(false);
        assert!(recheck());
        assert!(recheck());
        assert_eq!(mock.calls.get(), 2);
        assert!(mock.hidden.get());
        mock.hidden.set(false);
        assert!(!recheck());
        mock.pid.set(3);
        assert!(!recheck());
        assert_eq!(mock.calls.get(), 2);
        assert!(!mock.hidden.get());
        assert!(!recovery_pending(root));
    }

    #[test]
    fn dead_guard_cannot_consume_a_retry_while_explorer_is_unavailable() {
        for was_hidden in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path();
            let record = Record {
                token: format!("{:?}", GUID::new().unwrap()),
                was_hidden,
                ..sample_record()
            };
            write(root, &record).unwrap();
            let [_global, retry] = session_events(&record.token).unwrap();
            // Model a terminated watchdog with a signalled waitable handle.
            // The owner still holds the local retry event, but nobody reads it.
            let stopped = unsafe { CreateEventW(None, true, true, None).unwrap() };
            let _guard = unsafe { OwnedHandle::from_raw_handle(stopped.0) };
            let view = Mock::default();
            view.hidden.set(!was_hidden);
            let mut done = false;
            // User-initiated restore, then Drop. Neither can reach Explorer.
            for _ in 0..2 {
                view.fail.set(true);
                assert!(matches!(
                    restore_once(
                        root,
                        Restore::Session(Some(&record.token)),
                        &view,
                        &mut done
                    ),
                    Err(RestoreError::Explorer(_))
                ));
            }
            let mut launched = 0;
            delegate_retry(&record.token, stopped, !done, || {
                launched += 1;
                orphan::recover_session(root, &record.token, &view).unwrap();
            });
            assert_eq!(
                unsafe { WaitForSingleObject(HANDLE(retry.as_raw_handle()), 0) },
                WAIT_OBJECT_0
            );
            assert_eq!(
                view.hidden.get(),
                was_hidden,
                "the dead guard missed the retry"
            );
            assert_eq!(launched, 1);
            assert!(!recovery_pending(root));
            assert!(!auto_enabled(root));
        }
    }

    #[test]
    fn replacement_cleanup_respects_a_later_opt_in() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let record = sample_record();
        write(root, &record).unwrap();
        let mut blocked = Some(
            File::options()
                .read(true)
                .share_mode(1)
                .open(path(root))
                .unwrap(),
        );
        let view = Mock::default();
        view.hidden.set(true);
        retry_session(
            root,
            &record.token,
            &view,
            true,
            Restore::LostGuard(&record.token, &Cell::new(false)),
            |_, _| {
                assert!(blocked.is_some() && !auto_enabled(root) && !view.hidden.get());
                drop(blocked.take());
                view.hidden.set(true);
                set_auto(root, true)?;
                Ok(true)
            },
        )
        .unwrap();
        assert!(view.hidden.get() && auto_enabled(root));
        assert_eq!(view.calls.get(), 1);
        assert!(!recovery_pending(root));
    }

    #[test]
    fn live_guard_and_completed_rollbacks_do_not_start_extra_recovery() {
        let token = format!("{:?}", GUID::new().unwrap());
        let [_global, retry] = session_events(&token).unwrap();
        let guard = unsafe { CreateEventW(None, true, false, None).unwrap() };
        let _handle = unsafe { OwnedHandle::from_raw_handle(guard.0) };
        delegate_retry(&token, guard, true, || panic!("live guard"));
        assert_eq!(
            unsafe { WaitForSingleObject(HANDLE(retry.as_raw_handle()), 0) },
            WAIT_OBJECT_0
        );
        unsafe { SetEvent(guard).unwrap() };
        delegate_retry(&token, guard, false, || {
            panic!("no outstanding visibility change")
        });
    }

    #[test]
    fn watchdog_retries_a_failed_recovery_while_owner_is_alive() {
        use std::process::{Command, Stdio};
        const FIXTURE: &str = "SIRIUS_WATCH_RETRY_FIXTURE";
        if let Some(root) = std::env::var_os(FIXTURE) {
            let root = PathBuf::from(root);
            assert_eq!(root.parent().unwrap(), std::env::temp_dir());
            assert!(
                root.file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("sirius-watch-")
            );
            let pid = std::env::var("SIRIUS_WATCH_TEST_PID")
                .unwrap()
                .parse()
                .unwrap();
            let token = read(&root).unwrap().unwrap().token;
            let mock = Mock::default();
            mock.hidden.set(true);
            mock.fail.set(true); // Explorer still unavailable at first, then returns
            watch_with(&root, pid, &token, &mock).unwrap();
            assert_eq!(mock.calls.get(), 2);
            assert!(!mock.hidden.get());
            return;
        }
        let dir = tempfile::Builder::new()
            .prefix("sirius-watch-")
            .tempdir()
            .unwrap();
        let token = format!("{:?}", GUID::new().unwrap());
        write(
            dir.path(),
            &Record {
                token: token.clone(),
                ..sample_record()
            },
        )
        .unwrap();
        let ev = unsafe { CreateEventW(None, true, false, &event_name(&token)).unwrap() };
        let _event = unsafe { OwnedHandle::from_raw_handle(ev.0) };
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "desktop::tests::watchdog_retries_a_failed_recovery_while_owner_is_alive",
            ])
            .env(FIXTURE, dir.path())
            .env("SIRIUS_WATCH_TEST_PID", std::process::id().to_string())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let ready = unsafe { WaitForSingleObject(ev, 5000) };
        request_retry(&token);
        if unsafe { WaitForSingleObject(HANDLE(child.as_raw_handle()), 5000) } != WAIT_OBJECT_0 {
            let _ = child.kill();
        }
        let status = child.wait().unwrap();
        assert_eq!(ready, WAIT_OBJECT_0);
        assert!(status.success());
        assert!(!recovery_pending(dir.path()));
        assert!(auto_enabled(dir.path()));
    }

    #[test]
    fn another_logon_cannot_restore_or_cancel_a_live_takeover() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let record = Record {
            token: format!("{:?}", GUID::new().unwrap()),
            ..sample_record()
        };
        write(root, &record).unwrap();
        let view = Mock::default();
        view.hidden.set(true);
        // Model the view of a different session: only the global event exists.
        let [global, local] = session_events(&record.token).unwrap();
        check_desktop_session(&record.token).unwrap();
        drop(local);
        assert!(restore_if(root, None, &view).is_err());
        assert!(request_restore(root, &view).is_err());
        assert!(icon_shortcut(root, &view).is_err());
        assert_eq!(view.calls.get(), 0);
        assert!(auto_enabled(root));
        assert_eq!(read(root).unwrap(), Some(record));
        // Once the session is gone, ordinary startup can recover the record.
        drop(global);
        restore_if(root, None, &view).unwrap();
        assert!(!view.hidden.get());
        assert!(!recovery_pending(root));
    }

    #[test]
    fn crash_cleanup_retries_preferences_without_overwriting_a_later_user_change() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write(root, &sample_record()).unwrap();
        fs::create_dir(opt_out(root)).unwrap();
        let view = Mock::default();
        view.hidden.set(true);
        let mut waits = 0;
        retry_restore(root, "current", &view, true, |_, _| {
            waits += 1;
            assert_eq!(waits, 1);
            assert!(recovery_pending(root));
            assert!(!view.hidden.get());
            view.hidden.set(true);
            fs::remove_dir(opt_out(root)).unwrap();
            Ok(true)
        })
        .unwrap();
        assert_eq!(waits, 1);
        assert!(view.hidden.get());
        assert_eq!(view.calls.get(), 1);
        assert!(!auto_enabled(root));
        assert!(!recovery_pending(root));
    }

    #[test]
    fn watchdog_survives_busy_lock_and_storage_errors_while_owner_is_alive() {
        for busy in [true, false] {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path();
            write(root, &sample_record()).unwrap();
            let mut held = busy.then(|| lock(root).unwrap());
            if !busy {
                fs::write(path(root), "{").unwrap();
                fs::write(backup(root), "{").unwrap();
            }
            let view = Mock::default();
            view.hidden.set(true);
            let mut waits = 0;
            retry_restore(root, "current", &view, busy, |stopped, delay| {
                assert_eq!(stopped, busy);
                waits += 1;
                assert!(waits <= 70);
                if waits == 70 {
                    assert_eq!(delay.as_secs(), 30);
                    drop(held.take());
                    if !busy {
                        save_copy(&path(root), &sample_record()).unwrap();
                    }
                    return Ok(true);
                }
                Ok(stopped)
            })
            .unwrap();
            assert_eq!(waits, 70);
            assert!(!view.hidden.get());
            assert!(!auto_enabled(root));
            assert!(!recovery_pending(root));
        }
    }

    #[test]
    fn watchdog_outlasts_long_shell_outage_and_observes_exit_while_waiting() {
        for (crashed, exit_after) in [(true, None), (false, Some(63)), (false, None)] {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path();
            write(root, &sample_record()).unwrap();
            let mock = Mock::default();
            mock.hidden.set(true);
            mock.fail.set(true);
            let mut delays = vec![];
            retry_restore(root, "current", &mock, crashed, |stopped, delay| {
                // Simulated elapsed time. The real file lock must be free.
                drop(lock(root).unwrap());
                delays.push(delay.as_secs());
                assert!(delays.len() <= 70);
                assert_eq!(auto_enabled(root), !stopped);
                mock.fail.set(delays.len() < 70);
                Ok(stopped || Some(delays.len()) == exit_after)
            })
            .unwrap();
            assert_eq!(delays[..60], [1; 60]);
            assert_eq!(delays[60..63], [2, 4, 8]);
            assert_eq!(delays[63], if exit_after.is_some() { 1 } else { 16 });
            assert_eq!(delays[69], if exit_after.is_some() { 1 } else { 30 });
            assert!(!mock.hidden.get() && !recovery_pending(root));
            assert_eq!(auto_enabled(root), !crashed && exit_after.is_none());
            assert_eq!(mock.calls.get(), 71);
        }
    }

    #[test]
    fn stale_watchdog_cannot_restore_a_different_session_after_backoff() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write(root, &sample_record()).unwrap();
        let mock = Mock::default();
        mock.hidden.set(true);
        mock.fail.set(true);
        retry_restore(root, "current", &mock, true, |_, _| {
            clear(root)?;
            set_auto(root, true)?;
            write(
                root,
                &Record {
                    token: "later".into(),
                    ..sample_record()
                },
            )?;
            Ok(true)
        })
        .unwrap();
        assert_eq!(read(root).unwrap().unwrap().token, "later");
        assert!(mock.hidden.get() && auto_enabled(root));
        assert_eq!(mock.calls.get(), 1);
    }

    #[test]
    fn oversized_recovery_record_uses_a_valid_backup_or_stops_without_guessing() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write(root, &sample_record()).unwrap();
        // Valid JSON with excessive padding must not bypass the size check.
        let mut huge = serde_json::to_vec(&sample_record()).unwrap();
        huge.resize(1024 * 1024, b' ');
        fs::write(path(root), &huge).unwrap();
        assert!(read_copy(&path(root)).is_err());
        assert_eq!(read(root).unwrap(), Some(sample_record()));
        fs::write(backup(root), &huge).unwrap();
        let mut waits = 0;
        let mock = Mock::default();
        mock.hidden.set(true);
        assert!(
            retry_restore(root, "current", &mock, true, |_, _| {
                waits += 1;
                assert!(waits <= 60);
                Ok(true)
            })
            .is_err()
        );
        assert_eq!(waits, 59);
        assert!(mock.hidden.get() && recovery_pending(root));
        assert_eq!(mock.calls.get(), 0);
    }

    #[test]
    fn never_take_over_a_partial_scan() {
        let d = tempfile::tempdir().unwrap();
        assert!(Takeover::begin(d.path(), false).is_err());
        assert!(Takeover::begin_auto(d.path(), false).is_err());
        assert!(!path(d.path()).exists());
    }

    fn sample_record() -> Record {
        Record {
            version: 1,
            prepared: false,
            token: "current".into(),
            was_hidden: false,
        }
    }

    #[test]
    fn icon_shortcut_round_trips_both_initial_states_without_changing_startup() {
        for automatic in [false, true] {
            for hidden in [false, true] {
                let dir = tempfile::tempdir().unwrap();
                let root = dir.path();
                set_auto(root, automatic).unwrap();
                let view = Mock::default();
                view.hidden.set(hidden);
                for next_hidden in [!hidden, hidden] {
                    let before = view.calls.get();
                    let action = icon_shortcut(root, &view).unwrap();
                    if next_hidden {
                        assert_eq!(action, IconShortcut::RequestHide);
                        assert_eq!(view.calls.get(), before);
                        assert!(!view.hidden.get() && !recovery_pending(root));
                        // Simulate the UI authorizing a guarded manual takeover.
                        write(
                            root,
                            &Record {
                                prepared: true,
                                ..sample_record()
                            },
                        )
                        .unwrap();
                        let mut applied = false;
                        assert!(
                            apply_if_current(
                                root,
                                "current",
                                false,
                                &mut applied,
                                &mut 0,
                                live_process(),
                                &view,
                            )
                            .unwrap()
                        );
                        assert!(applied);
                    } else {
                        assert_eq!(action, IconShortcut::Shown);
                    }
                    assert_eq!(view.calls.get(), before + 1);
                    assert_eq!(view.hidden.get(), next_hidden);
                    assert_eq!(recovery_pending(root), next_hidden);
                    assert_eq!(auto_enabled(root), automatic);
                }
            }
        }
    }

    #[test]
    fn icon_shortcut_cancels_preparation_without_losing_the_next_press() {
        for prepared in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path();
            let view = Mock::default();
            let request = Takeover::request(root, false).unwrap();
            if prepared {
                write(
                    root,
                    &Record {
                        prepared: true,
                        ..sample_record()
                    },
                )
                .unwrap();
            }
            assert_eq!(icon_shortcut(root, &view).unwrap(), IconShortcut::Shown);
            assert!(cancelled(&request.cancel));
            assert!(!recovery_pending(root));
            assert_eq!(
                icon_shortcut(root, &view).unwrap(),
                IconShortcut::RequestHide
            );
            assert!(auto_enabled(root));
            assert_eq!(view.calls.get(), 0);
        }
    }

    #[test]
    fn icon_shortcut_reveals_preexisting_hidden_icons_and_retains_failed_recovery() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let view = Mock::default();
        let record = Record {
            prepared: true,
            was_hidden: true,
            ..sample_record()
        };
        write(root, &record).unwrap();
        view.hidden.set(true);
        view.fail.set(true);
        assert!(icon_shortcut(root, &view).is_err());
        assert!(view.hidden.get() && recovery_pending(root) && auto_enabled(root));
        assert_eq!(icon_shortcut(root, &view).unwrap(), IconShortcut::Shown);
        assert!(!view.hidden.get() && !recovery_pending(root) && auto_enabled(root));
    }

    #[test]
    fn preference_is_independent_of_recovery_and_cancels_pending_startup() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        let view = Mock::default();
        assert!(auto_enabled(root));
        assert!(!recovery_pending(root));
        // Restore before either the scan or acquisition has finished.
        request_restore(root, &view).unwrap();
        assert!(!auto_enabled(root));
        assert_eq!(view.calls.get(), 0);
        assert!(Takeover::begin_auto(root, false).unwrap().is_none());
        assert!(Takeover::prepare_auto(root, true).unwrap().is_none());
        set_auto(root, false).unwrap();
        set_auto(root, true).unwrap();
        set_auto(root, true).unwrap();
        assert!(auto_enabled(root));
        write(root, &sample_record()).unwrap();
        assert!(recovery_pending(root));
        let mut applied = false;
        assert!(
            apply_if_current(
                root,
                "current",
                true,
                &mut applied,
                &mut 0,
                live_process(),
                &view
            )
            .unwrap()
        );
        assert!(applied);
        assert!(view.hidden.get());
        restore_if(root, Some("current"), &view).unwrap();
        assert!(auto_enabled(root));
        assert!(!view.hidden.get());
        assert!(!recovery_pending(root));
    }

    #[test]
    fn manual_restore_blocks_late_explorer_and_stale_watchdog_callbacks() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        let view = Mock::default();
        write(root, &sample_record()).unwrap();
        restore(root, Restore::Crash("older"), &view).unwrap();
        assert!(auto_enabled(root));
        let mut applied = false;
        assert!(
            apply_if_current(
                root,
                "current",
                true,
                &mut applied,
                &mut 0,
                live_process(),
                &view
            )
            .unwrap()
        );
        request_restore(root, &view).unwrap();
        assert!(
            !apply_if_current(
                root,
                "current",
                true,
                &mut applied,
                &mut 0,
                live_process(),
                &view
            )
            .unwrap()
        );
        assert!(!view.hidden.get());
        assert!(!auto_enabled(root));
        write(root, &sample_record()).unwrap();
        // Even when the recovery file remains, an opt-out wins against auto.
        assert!(
            !apply_if_current(
                root,
                "current",
                true,
                &mut applied,
                &mut 0,
                live_process(),
                &view
            )
            .unwrap()
        );
        assert_eq!(view.calls.get(), 2);
        // Explicit user activation still works.
        applied = false;
        assert!(
            apply_if_current(
                root,
                "current",
                false,
                &mut applied,
                &mut 0,
                live_process(),
                &view
            )
            .unwrap()
        );
        restore_if(root, None, &view).unwrap();
        assert!(!auto_enabled(root));
    }

    #[test]
    fn dropping_prepared_state_cannot_undo_intervening_user_changes() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        let view = Mock::default();
        write(root, &sample_record()).unwrap();
        // The user changed icon visibility before the UI approved the handoff.
        view.hidden.set(true);
        let mut applied = false;
        assert!(
            !apply_if_current(
                root,
                "current",
                true,
                &mut applied,
                &mut 0,
                live_process(),
                &view
            )
            .unwrap()
        );
        assert!(!applied);
        discard_prepared(root, "different").unwrap();
        assert!(recovery_pending(root));
        discard_prepared(root, "current").unwrap();
        assert!(!recovery_pending(root));
        assert!(view.hidden.get());
        assert_eq!(view.calls.get(), 0);
    }

    #[test]
    fn restore_during_a_slow_explorer_query_wins_before_any_visibility_write() {
        struct Cancel<'a>(&'a Path);
        impl Visibility for Cancel<'_> {
            fn shell_pid(&self) -> Result<u32, String> {
                Ok(0)
            }
            fn hidden(&self) -> Result<bool, String> {
                set_auto(self.0, false)?;
                Ok(false)
            }
            fn set(&self, _: bool, _: &Arc<File>) -> Result<(), String> {
                panic!("cancelled before SetCurrentFolderFlags")
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write(root, &sample_record()).unwrap();
        let mut applied = false;
        assert!(
            !apply_if_current(
                root,
                "current",
                true,
                &mut applied,
                &mut 0,
                live_process(),
                &Cancel(root)
            )
            .unwrap()
        );
        assert!(!applied);
        discard_prepared(root, "current").unwrap();
        assert!(!recovery_pending(root));
    }

    #[test]
    fn preference_failure_does_not_skip_restoration() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        let view = Mock::default();
        view.hidden.set(true);
        write(root, &sample_record()).unwrap();
        fs::create_dir(opt_out(root)).unwrap();
        assert!(request_restore(root, &view).is_err());
        assert!(!view.hidden.get());
        assert_eq!(view.calls.get(), 1);
        assert!(!recovery_pending(root));
        assert!(!auto_enabled(root));
    }

    #[test]
    fn cancellation_is_visible_while_desktop_lock_is_busy() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        let lock = lock(root).unwrap();
        write(root, &sample_record()).unwrap();
        thread::scope(|scope| {
            let requested = scope.spawn(|| request_restore(root, &Mock::default()));
            let deadline = Instant::now() + Duration::from_millis(700);
            while auto_enabled(root) && Instant::now() < deadline {
                thread::sleep(Duration::from_millis(5));
            }
            assert!(!auto_enabled(root));
            let view = Mock::default();
            let mut applied = false;
            assert!(
                !apply_if_current(
                    root,
                    "current",
                    true,
                    &mut applied,
                    &mut 0,
                    live_process(),
                    &view
                )
                .unwrap()
            );
            assert!(!applied);
            assert_eq!(view.calls.get(), 0);
            drop(lock);
            requested.join().unwrap().unwrap();
        });
        assert!(!recovery_pending(root));
    }

    #[test]
    fn manual_session_can_be_cancelled_before_records_or_during_promotion() {
        for prepared in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path();
            let other = tempfile::tempdir().unwrap();
            set_auto(root, false).unwrap();
            let cancel = cancellation(root).unwrap();
            let unrelated = cancellation(other.path()).unwrap();
            let transaction = lock(root).unwrap();
            if prepared {
                write(
                    root,
                    &Record {
                        prepared: true,
                        ..sample_record()
                    },
                )
                .unwrap();
            }
            thread::scope(|scope| {
                let request = scope.spawn(|| request_restore(root, &Mock::default()));
                let until = Instant::now() + Duration::from_secs(1);
                while !cancelled(&cancel) && Instant::now() < until {
                    thread::sleep(Duration::from_millis(5));
                }
                assert!(cancelled(&cancel));
                assert!(!cancelled(&unrelated));
                drop(transaction);
                request.join().unwrap().unwrap();
            });
            assert!(!recovery_pending(root));
            write(root, &sample_record()).unwrap();
            let mock = Mock::default();
            let mut applied = false;
            assert!(
                !apply_if_current(
                    root,
                    "current",
                    false,
                    &mut applied,
                    &mut 0,
                    live_process(),
                    &mock
                )
                .unwrap()
            );
            assert!(!applied);
            assert_eq!(mock.calls.get(), 0);
            drop(cancel);
            assert!(!cancelled(&cancellation(root).unwrap()));
            assert!(
                apply_if_current(
                    root,
                    "current",
                    false,
                    &mut applied,
                    &mut 0,
                    live_process(),
                    &mock
                )
                .unwrap()
            );
            assert!(mock.hidden.get());
        }
    }

    #[test]
    fn restoration_is_idempotent_and_respects_preexisting_hidden_icons() {
        for before in [false, true] {
            let d = tempfile::tempdir().unwrap();
            let root = d.path();
            let mock = Mock::default();
            mock.hidden.set(before);
            write(
                root,
                &Record {
                    version: 1,
                    prepared: false,
                    token: "abc".into(),
                    was_hidden: before,
                },
            )
            .unwrap();
            ensure(&mock, true, &lock(root).unwrap()).unwrap();
            ensure(&mock, true, &lock(root).unwrap()).unwrap();
            restore_if(root, Some("old session"), &mock).unwrap();
            assert!(mock.hidden.get());
            restore_if(root, None, &mock).unwrap();
            restore_if(root, None, &mock).unwrap();
            assert_eq!(mock.hidden.get(), before);
            assert_eq!(mock.calls.get(), if before { 0 } else { 2 });
            assert!(!path(root).exists());
            assert!(!backup(root).exists());
        }
    }

    #[test]
    fn failed_writes_and_corrupt_recovery_markers_do_not_lose_state() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        let mock = Mock::default();
        let record = Record {
            version: 1,
            prepared: false,
            token: "first".into(),
            was_hidden: false,
        };
        write(root, &record).unwrap();
        assert!(
            write(
                root,
                &Record {
                    version: 1,
                    prepared: false,
                    token: "next".into(),
                    was_hidden: true
                }
            )
            .is_err()
        );
        mock.hidden.set(true);
        mock.fail.set(true);
        assert!(restore_if(root, None, &mock).is_err());
        assert_eq!(read(root).unwrap(), Some(record));
        fs::write(path(root), "{").unwrap();
        assert!(recovery_pending(root));
        assert!(read(root).unwrap().is_some());
        fs::write(backup(root), "{").unwrap();
        assert!(recovery_pending(root));
        assert!(restore_if(root, None, &mock).is_err());
        assert!(mock.hidden.get());
        assert!(path(root).exists());
    }

    #[test]
    fn restore_before_preparation_worker_runs_cancels_manual_start() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("not-yet-created");
        let request = Takeover::request(&root, false).unwrap();
        request_restore(&root, &Mock::default()).unwrap();
        assert!(cancelled(&request.cancel));
        assert!(request.prepare(true).unwrap().is_none());
        assert!(!recovery_pending(&root));
    }

    #[test]
    fn locked_bad_copy_never_consumes_the_only_authoritative_record() {
        use std::os::windows::fs::OpenOptionsExt;
        for damaged in [path, backup] {
            for promoted in [false, true] {
                let dir = tempfile::tempdir().unwrap();
                let root = dir.path();
                let view = Mock::default();
                view.hidden.set(true);
                let record = Record {
                    prepared: promoted,
                    ..sample_record()
                };
                write(root, &record).unwrap();
                let blocked = damaged(root);
                if promoted {
                    save_copy(&blocked, &sample_record()).unwrap();
                } else {
                    fs::write(&blocked, b"{").unwrap();
                }
                let handle = File::options()
                    .read(true)
                    .share_mode(1)
                    .open(&blocked)
                    .unwrap();
                assert!(restore_if(root, None, &view).is_err());
                assert_eq!(read(root).unwrap(), Some(record));
                drop(handle);
                restore_if(root, None, &view).unwrap();
                assert!(!recovery_pending(root));
                assert_eq!(view.hidden.get(), promoted);
                assert_eq!(view.calls.get(), usize::from(!promoted));
            }
        }
    }

    #[test]
    fn one_good_copy_is_enough_to_restore() {
        for corrupt in [path, backup] {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path();
            let mock = Mock::default();
            mock.hidden.set(true);
            write(
                root,
                &Record {
                    version: 1,
                    prepared: false,
                    token: "abc".into(),
                    was_hidden: false,
                },
            )
            .unwrap();
            fs::write(corrupt(root), "{").unwrap();
            restore_if(root, Some("abc"), &mock).unwrap();
            assert!(!mock.hidden.get());
            assert!(read(root).unwrap().is_none());
        }
    }

    #[test]
    fn watch_restores_on_forcible_process_termination() {
        use std::process::{Command, Stdio};
        if std::env::var_os("SIRIUS_TEST_WAIT_FOR_EXIT").is_some() {
            thread::sleep(Duration::from_secs(15));
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let token = format!("{:?}", GUID::new().unwrap());
        write(
            dir.path(),
            &Record {
                version: 1,
                prepared: false,
                token: token.clone(),
                was_hidden: false,
            },
        )
        .unwrap();
        let ev = unsafe { CreateEventW(None, true, false, &event_name(&token)).unwrap() };
        let _event = unsafe { OwnedHandle::from_raw_handle(ev.0) };
        let mut child = Command::new(std::env::current_exe().unwrap())
            .arg("--exact")
            .arg("desktop::tests::watch_restores_on_forcible_process_termination")
            .env("SIRIUS_TEST_WAIT_FOR_EXIT", "1")
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let pid = child.id();
        let root = dir.path().to_owned();
        let watcher = thread::spawn(move || {
            let mock = Mock::default();
            mock.hidden.set(true);
            watch_with(&root, pid, &token, &mock).unwrap();
            assert!(!mock.hidden.get());
            assert_eq!(mock.calls.get(), 1);
        });
        let ready = unsafe { WaitForSingleObject(ev, 3000) };
        child.kill().unwrap();
        child.wait().unwrap();
        assert_eq!(ready, WAIT_OBJECT_0);
        watcher.join().unwrap();
        assert!(read(dir.path()).unwrap().is_none());
        assert!(!auto_enabled(dir.path()));
    }
}
