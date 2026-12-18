//! Startup takeover is a single attempt, separate from the undoable workspace.
//! A watchdog and two valid restore records must be ready before the UI STA
//! confirms coverage again and authorizes changing Explorer's visibility.
use super::*;
use sirius_shell::TakeoverRequest;
use std::sync::Mutex;
use std::time::Duration;

#[derive(Clone, Default)]
pub(super) struct ActiveTakeover {
    inner: Arc<Mutex<Option<Takeover>>>,
}
impl ActiveTakeover {
    pub fn is_some(&self) -> bool {
        self.inner.lock().unwrap_or_else(|e| e.into_inner()).is_some()
    }
    pub fn is_none(&self) -> bool {
        !self.is_some()
    }
    pub fn take(&self) -> Option<Takeover> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner()).take()
    }
    pub fn replace(&self, session: Takeover) -> Option<Takeover> {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .replace(session)
    }
    pub fn guarded(&self) -> Option<bool> {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_mut()
            .map(Takeover::guarded)
    }
    pub fn recheck(&self) -> Option<Result<(), String>> {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_mut()
            .map(Takeover::recheck)
    }
}

type Prepared = Result<Option<Takeover>, String>;
#[derive(Default)]
pub(super) struct Startup {
    pub enabled: bool,
    pending: bool,
    manual: bool,
    active_manual: bool,
    suspended: Option<bool>,
    armed: bool,
    hide_after_cancel: bool,
    deferred: Option<(Instant, TakeoverRequest)>,
    last_desktop_check: Option<Instant>,
    worker: Option<std::thread::JoinHandle<Prepared>>,
}
impl Startup {
    pub fn new(enabled: bool, clean: bool) -> Self {
        Self {
            enabled,
            pending: enabled && clean,
            ..Default::default()
        }
    }
    // A desktop can be redirected without an accompanying settings
    // broadcast while the old location remains valid. Reuse the watchdog
    // tick and resolve on the worker only while Explorer icons are hidden.
    pub fn desktop_check_due(&mut self, now: Instant) -> bool {
        if self
            .last_desktop_check
            .is_some_and(|t| now.duration_since(t).as_secs() < 60)
        {
            return false;
        }
        self.last_desktop_check = Some(now);
        true
    }
    pub fn preparing(&self) -> bool {
        self.worker.is_some() || self.deferred.is_some()
    }
    pub fn cancel(&mut self) {
        self.pending = false;
        self.manual = false;
        self.suspended = None;
        self.armed = false;
        self.hide_after_cancel = false;
        self.deferred = None;
    }
    /// Remember an active or in-flight takeover that was temporarily paused
    /// because a monitor went offline or display topology is settling.
    pub fn suspend_target(&self, active: bool) -> Option<bool> {
        if active {
            Some(self.active_manual)
        } else if self.preparing() {
            Some(self.manual)
        } else if let Some(manual) = self.suspended {
            Some(manual)
        } else if self.enabled && self.pending {
            Some(false)
        } else {
            None
        }
    }
    pub fn suspend(&mut self, manual: bool) {
        self.suspended = Some(manual);
    }
    fn defer_shortcut(&mut self, request: TakeoverRequest, now: Instant) {
        self.deferred = Some((now + Duration::from_secs(4), request));
    }
    fn shortcut_expired(&self, now: Instant) -> bool {
        self.deferred
            .as_ref()
            .is_some_and(|(until, request)| now >= *until || request.cancelled())
    }
    fn toggle_during_preparation(&mut self) {
        // A cancelled worker still owns its handles until Prepared arrives.
        // Keep only the latest intent without blocking the UI on a join.
        let hide = !self.pending && !self.hide_after_cancel;
        self.cancel();
        self.hide_after_cancel = hide;
    }
    fn arm(&mut self, ready: bool, mapped: bool) -> bool {
        if self.armed || self.preparing() || !ready {
            return false;
        }
        if self.enabled && self.pending {
            self.armed = true;
            return true;
        }
        if let Some(manual) = self.suspended
            && mapped
            && (manual || self.enabled)
        {
            self.armed = true;
            return true;
        }
        false
    }
    fn join(&mut self) -> Prepared {
        let Some(worker) = self.worker.take() else {
            return Ok(None);
        };
        worker
            .join()
            .map_err(|_| sirius_i18n::t("桌面守护初始化失败").to_string())?
    }
    pub fn stop(&mut self) {
        self.cancel();
        drop(self.join());
    }
}
impl App {
    fn can_start(&self) -> bool {
        self.running
            && !self.diagnostic
            && self.takeover.is_none()
            && self.tray_ok
            && self.taskbar != 0
            && self.tray.as_ref().is_some_and(tray::Tray::running)
            && self.ready
            && self.hotkey
            && !self.guard.frozen()
            && self.drag.is_none()
    }
    pub(super) fn schedule_takeover(&mut self) {
        let ready = self.can_start();
        let mapped = ready && self.auto.suspended.is_some() && self.mapped();
        if self.auto.arm(ready, mapped) {
            timer(self.owner, TIMER_AUTO, 120);
        }
    }
    pub(super) fn start_takeover(&mut self) {
        self.auto.armed = false;
        if self.auto.deferred.is_some() {
            if self.auto.shortcut_expired(Instant::now()) {
                self.auto.cancel();
                self.update_desktop_status();
            } else if self.waiting_for_desktop() {
                timer(self.owner, TIMER_AUTO, 120);
            } else if self.can_start() && self.mapped() {
                self.prepare_takeover(true);
            } else {
                self.auto.cancel();
                self.update_desktop_status();
            }
            return;
        }
        if !self.can_start() || self.auto.preparing() {
            return;
        }
        if self.auto.pending {
            if !self.mapped() {
                self.auto.cancel();
                return;
            }
            self.prepare_takeover(false);
        } else if let Some(manual) = self.auto.suspended {
            if !manual && !sirius_shell::auto_enabled(&self.root.join("recovery")) {
                self.auto.cancel();
                self.update_desktop_status();
                return;
            }
            if !self.mapped() {
                // Keep suspended until the offline monitor and panels return.
                return;
            }
            self.prepare_takeover(manual);
        }
    }
    fn prepare_takeover(&mut self, manual: bool) {
        self.auto.manual = manual;
        self.auto.pending = true;
        let root = self.root.join("recovery");
        let sink = self.sink.clone();
        let request = match self.auto.deferred.take() {
            Some((_, request)) => Ok(request),
            None => Takeover::request(&root, !manual),
        };
        let result = request.and_then(|request| {
            std::thread::Builder::new()
                .name("desktop-prepare".into())
                .spawn(move || {
                    let result = request.prepare(true);
                    sink.send(Reply::Prepared);
                    result
                })
                .map_err(|e| e.to_string())
        });
        match result {
            Ok(worker) => self.auto.worker = Some(worker),
            Err(e) => {
                self.auto.cancel();
                if manual {
                    error(&sirius_i18n::tf!("无法准备桌面接管。\n{e}"));
                }
                self.writer.send(Disk::Log(
                    "takeover_skipped",
                    serde_json::json!({"reason":e.to_string()}),
                ));
            }
        }
        self.update_desktop_status();
    }
    pub(super) fn prepared(&mut self) {
        let result = self.auto.join();
        if self.auto.hide_after_cancel {
            drop(result);
            return self.request_manual_takeover(false);
        }
        let manual = self.auto.manual;
        let still_pending = self.auto.pending;
        let resume = self.auto.suspended;
        let auto_ok = manual || sirius_shell::auto_enabled(&self.root.join("recovery"));
        let use_it = still_pending && self.can_start() && self.mapped() && auto_ok;
        self.auto.cancel();
        if use_it {
            match result.and_then(|session| {
                if let Some(mut t) = session {
                    if let Err(reason) = t.recheck() {
                        // The independent restore thread can win the race
                        // between Prepared and its delivery to the UI.
                        if t.cancelled() {
                            return Ok(());
                        }
                        return Err(reason);
                    }
                    self.auto.active_manual = manual;
                    self.takeover_changed_at = Some(Instant::now());
                    self.takeover.replace(t);
                    timer(self.owner, TIMER_GUARD, 5000);
                }
                Ok(())
            }) {
                Ok(()) => {}
                Err(reason) => {
                    self.writer.send(Disk::Log(
                        "takeover_skipped",
                        serde_json::json!({"reason":reason}),
                    ));
                    self.restore();
                    if manual {
                        error(&reason);
                    }
                }
            }
        } else {
            // Discard a late reply after a user restore, layout change or scan.
            drop(result);
            // If another display transition interrupted a display-suspended
            // resume before it finished preparing, keep waiting to resume.
            if still_pending
                && resume.is_some()
                && self.running
                && !self.hidden
                && auto_ok
                && (self.guard.frozen() || !self.mapped())
            {
                self.auto.suspended = resume;
            }
        }
        self.update_desktop_status();
    }
    pub(super) fn desktop_status(&self) -> &'static str {
        if self.takeover.is_some() {
            sirius_i18n::t("已接管。正常退出时恢复原状态。下方的恢复按钮还会关闭启动时接管。")
        } else if self.auto.preparing() {
            sirius_i18n::t("正在核对桌面状态并启动恢复守护进程。")
        } else if !self.auto.enabled {
            sirius_i18n::t("未接管。可随时单独开启本次接管。")
        } else if !self.hotkey || !self.tray_ok || self.taskbar == 0 {
            sirius_i18n::t("托盘或恢复快捷键不可用，已保留 Windows 原有图标状态。")
        } else if self.desktop.unavailable {
            sirius_i18n::t("桌面目录暂不可用，已暂停接管。程序会重试，也可按 F5 重新扫描。")
        } else if !self.ready || self.guard.frozen() {
            sirius_i18n::t("正在等待桌面扫描和显示器配置稳定。")
        } else if !sirius_platform::desktop_available() {
            sirius_i18n::t("未检测到资源管理器桌面，已暂停接管。恢复后可点击「立即接管」。")
        } else if !self.mapped() {
            sirius_i18n::t("未接管。请检查所有桌面项目是否有可见面板入口。")
        } else if self.auto.pending {
            sirius_i18n::t("扫描完成，即将接管桌面图标。")
        } else {
            sirius_i18n::t("未接管。按 Ctrl + Alt + R 可切换系统图标的显示和隐藏。")
        }
    }
    pub(super) fn update_desktop_status(&mut self) {
        self.auto.enabled = sirius_shell::auto_enabled(&self.root.join("recovery"));
        if self.settings.is_some() {
            timer(self.owner, TIMER_SETTINGS, 80);
        }
    }
    pub(super) fn manual_restore(&mut self) {
        self.auto.cancel();
        let pref = sirius_shell::set_auto(&self.root.join("recovery"), false);
        self.restore();
        if let Err(e) = pref {
            error(&sirius_i18n::tf!("无法保存自动接管偏好。\n{e}"));
        }
    }
    pub(super) fn toggle_auto(&mut self) {
        if self.auto.enabled {
            return self.manual_restore();
        }
        if let Err(e) = sirius_shell::set_auto(&self.root.join("recovery"), true) {
            return error(&sirius_i18n::tf!("无法保存自动接管偏好。\n{e}"));
        }
        self.auto.enabled = true;
        if self.auto.preparing() {
            // Do not re-arm an old request that the user already cancelled.
            return;
        }
        self.auto.pending = self.takeover.is_none();
        self.schedule_takeover();
    }
    pub(super) fn toggle_takeover(&mut self) {
        if self.takeover.is_some() || self.auto.preparing() {
            return self.manual_restore();
        }
        self.request_manual_takeover(true);
    }
    pub(super) fn icon_shortcut(&mut self, result: Result<sirius_shell::IconShortcut, String>) {
        self.cancel_drag();
        match result {
            Ok(sirius_shell::IconShortcut::Shown) => self.restore(),
            Ok(sirius_shell::IconShortcut::RequestHide) => {
                // Two presses can queue while a modal dialog blocks the UI.
                // A still-live hide belongs to the preceding queued press.
                if self.auto.deferred.is_some() {
                    return self.restore();
                }
                if self.auto.preparing() {
                    return self.auto.toggle_during_preparation();
                }
                if self.takeover.guarded() == Some(true) {
                    return self.restore();
                }
                // Release cancelled handles before creating a new request.
                if self.takeover.is_some() {
                    self.restore();
                }
                self.request_manual_takeover(false);
            }
            Err(reason) => {
                self.restore();
                error(&reason);
            }
        }
    }
    fn waiting_for_desktop(&self) -> bool {
        !self.desktop.unavailable
            && self.guard.error().is_none()
            && (!self.ready || self.guard.frozen())
    }
    fn request_manual_takeover(&mut self, ask: bool) {
        self.auto.cancel();
        // Changing Explorer's icon visibility can itself broadcast a settings
        // change. While the display samples settle, retain the next keystroke
        // and its cancellation event, never permission to hide unconditionally.
        if !ask && self.waiting_for_desktop() {
            match Takeover::request(&self.root.join("recovery"), false) {
                Ok(request) => {
                    self.auto.defer_shortcut(request, Instant::now());
                    timer(self.owner, TIMER_AUTO, 120);
                    self.update_desktop_status();
                }
                Err(reason) => error(&reason),
            }
            return;
        }
        if !sirius_platform::desktop_available() {
            return error(sirius_i18n::t(
                "未检测到资源管理器桌面。已保留系统图标状态，请在桌面恢复后重试。",
            ));
        }
        if !self.can_start() || !self.mapped() {
            return error(sirius_i18n::t(
                "请等待完整扫描、恢复全部有内容的面板，并确认托盘和恢复快捷键可用。",
            ));
        }
        if !ask
            || confirm(sirius_i18n::t(
                "现在由 Sirius 显示桌面文件并隐藏原生图标？\n\n按 Ctrl + Alt + R 可切换系统图标的显示和隐藏，不影响启动设置。正常退出时恢复原状态，不移动文件。",
            ))
        {
            if self.can_start() && self.mapped() && !self.auto.preparing() {
                self.prepare_takeover(true);
            } else {
                error(sirius_i18n::t("桌面状态已变化，请重新确认面板和恢复入口。"));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shortcut_waits_for_display_samples_but_expires_and_can_be_cancelled() {
        let root = tempfile::tempdir().unwrap();
        let now = Instant::now();
        let mut startup = Startup::new(false, true);
        startup.defer_shortcut(Takeover::request(root.path(), false).unwrap(), now);
        assert!(startup.preparing() && !startup.arm(true, true));
        assert!(!startup.shortcut_expired(now + Duration::from_secs(1)));
        assert!(startup.shortcut_expired(now + Duration::from_secs(4)));
        // The standalone recovery tool must be able to cancel this request
        // even before any worker, watchdog or recovery record exists.
        sirius_shell::recover_manually(root.path()).unwrap();
        assert!(startup.shortcut_expired(now));
        startup.cancel();
        assert!(!startup.preparing());
        assert!(!sirius_shell::recovery_pending(root.path()));
    }
    #[test]
    fn rapid_shortcuts_cancel_and_requeue_without_reusing_the_prepared_session() {
        let mut a = Startup::new(true, true);
        a.toggle_during_preparation();
        assert!(!a.pending && !a.hide_after_cancel);
        a.toggle_during_preparation();
        assert!(!a.pending && a.hide_after_cancel);
        a.toggle_during_preparation();
        assert!(!a.pending && !a.hide_after_cancel);
        a.toggle_during_preparation();
        a.cancel();
        assert!(!a.pending && !a.hide_after_cancel && a.enabled);
    }
    #[test]
    fn auto_is_single_shot_and_cancellable_even_before_first_scan() {
        let mut a = Startup::new(true, true);
        let now = Instant::now();
        assert!(a.desktop_check_due(now));
        assert!(!a.desktop_check_due(now + std::time::Duration::from_secs(59)));
        assert!(a.desktop_check_due(now + std::time::Duration::from_secs(60)));
        assert!(!a.arm(false, true));
        assert!(a.arm(true, true));
        assert!(!a.arm(true, true));
        a.cancel();
        assert!(!a.arm(true, true));
        let mut b = Startup::new(true, true);
        b.cancel();
        assert!(!b.arm(true, true));
        for (enabled, clean) in [(false, false), (false, true), (true, false)] {
            assert!(!Startup::new(enabled, clean).arm(true, true));
        }
    }
    #[test]
    fn display_suspended_takeover_waits_for_mapped_and_clears_on_cancel() {
        let mut a = Startup::new(true, true);
        a.cancel();
        assert!(!a.arm(true, true));
        // Active auto-takeover paused when a monitor goes offline.
        let target = a.suspend_target(true);
        assert_eq!(target, Some(false));
        a.suspend(target.unwrap());
        // Must not arm while the offline panel keeps mapped() false.
        assert!(!a.arm(true, false));
        // Arms once the monitor and its panels recover.
        assert!(a.arm(true, true));
        assert!(!a.arm(true, true));
        // Explicit user restore/cancel clears the suspended resume permanently.
        a.cancel();
        assert!(!a.arm(true, true));
        // Manual takeover (Ctrl+Alt+R) also resumes across monitor power-cycling
        // even when startup auto-takeover is disabled.
        let mut manual = Startup::new(false, true);
        manual.active_manual = true;
        let target = manual.suspend_target(true);
        assert_eq!(target, Some(true));
        manual.suspend(target.unwrap());
        assert!(!manual.arm(true, false));
        assert!(manual.arm(true, true));
        manual.cancel();
        assert!(!manual.arm(true, true));
    }
}
