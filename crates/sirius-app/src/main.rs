#![windows_subsystem = "windows"]
mod applets;
#[cfg(test)]
mod capture;
mod commands;
mod control;
mod desktop_click;
mod desktop_return;
mod diagnostic;
mod input;
mod isolated;
mod jobs;
mod menu_dispatch;
mod model;
mod palette;
mod panel;
mod pins;
mod rename;
mod safety;
mod search;
mod settings;
mod spaces;
mod takeover;
mod tray;
mod win;
mod workspace_ui;

use jobs::*;
use model::*;
use panel::Canvas;
use sirius_core::{Topology, TopologyGuard};
use sirius_platform::FrameClock;
use sirius_shell::{Icons, Takeover};
use sirius_storage::Store;
use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{
        Arc,
        mpsc::{Receiver, Sender},
    },
    time::Instant,
};
use win::*;
use windows::Win32::System::Ole::{OleInitialize, OleUninitialize};

struct App {
    owner: HWND,
    diagnostic: bool,
    root: PathBuf,
    session: Session,
    revision: u64,
    epoch: u64,
    panels: BTreeMap<Id, Canvas>,
    settings: Option<settings::Settings>,
    search: Option<search::Search>,
    control: control::Control,
    desktop_click: Option<desktop_click::DesktopClick>,
    hidden: bool,
    recall: bool,
    layer: desktop_return::Layer,
    topo: Topology,
    // GDI work areas during a failed hardware query. These may rescue
    // inaccessible windows, but must never select a saved layout profile.
    protected_views: Option<Topology>,
    guard: TopologyGuard,
    clock: FrameClock,
    drag: Option<input::Drag>,
    context_press: Option<input::ContextPress>,
    icons: Icons,
    tray: Option<tray::Tray>,
    tray_ok: bool,
    auto: takeover::Startup,
    hotkey: bool,
    toggle_key: bool,
    takeover: takeover::ActiveTakeover,
    takeover_changed_at: Option<Instant>,
    desktop_watch: Option<desktop_return::Watch>,
    session_end: Option<win::SessionEndGuard>,
    taskbar: u32,
    shell_refresh: bool,
    ready: bool,
    desktop: DesktopScan,
    running: bool,
    save_error: bool,
    busy: bool,
    writer: Writer,
    index: Sender<Request>,
    sink: Sink,
    rx: Receiver<Reply>,
    pending_scan: Option<Reply>,
    menu_queue: menu_dispatch::Queue,
    dirty_icons: bool,
    refresh_flash: Option<RefreshFlash>,
    applets: applets::Applets,
}
struct RefreshFlash {
    started: Instant,
    generation: u64,
    min_elapsed: bool,
}
const TIMER_TOPO: usize = 1;
const TIMER_AUTO: usize = 2;
const TIMER_PAINT: usize = 3;
const TIMER_DESKTOP: usize = 4;
const TIMER_SETTINGS: usize = 5;
const TIMER_GUARD: usize = 6;
const TIMER_RETURN: usize = 7;
const TIMER_SETTLED: usize = 8;
const TIMER_MENU: usize = 9;
const TIMER_DESKTOP_REFRESH: usize = 10;
const TIMER_REFRESH_FLASH: usize = 11;
const REFRESH_FLASH_MIN_MS: u64 = 75;
const REFRESH_FLASH_MAX_MS: u64 = 180;
const TIMER_MEDIA: usize = 12;
const TIMER_CALENDAR_SYNC: usize = 13;

impl App {
    fn change_language(&mut self, preference: Option<sirius_i18n::Language>) {
        // Compare the editor with its original display title before changing languages.
        self.commit_rename();
        if let Err(e) = sirius_i18n::set_preference(preference) {
            return error(&sirius_i18n::tf!("无法保存语言设置。\n{e}"));
        }
        if let Ok(exe) = std::env::current_exe() {
            sirius_menu::refresh_language(&exe);
        }
        self.refresh_search_language();
        for panel in self.panels.values_mut() {
            panel.renderer.refresh_language();
            unsafe {
                SetWindowTextW(panel.h, wide(panel.cfg.display_title()).as_ptr());
            }
            panel.renderer.invalidate_layer();
            if panel.shown {
                repaint(panel.h);
            }
        }
        self.refresh_calendar_frames();
        if let Some(tray) = &self.tray {
            tray.update(self);
            tray.register();
        }
        self.reopen_settings();
    }

    fn state(&self) -> &Workspace {
        &self.session.live
    }
    fn edit(&mut self, f: impl FnOnce(&mut Workspace)) {
        let base = self.session.live.clone();
        let mut next = (*base).clone();
        f(&mut next);
        if base.spaces.id == next.spaces.id {
            next.finish_layout(&base, &self.topo);
        }
        self.publish_edit(base, next);
    }
    fn publish_edit(&mut self, base: Arc<Workspace>, next: Workspace) {
        match self.session.commit(&base, next) {
            Ok(true) => self.changed(Some(&base)),
            Ok(false) => {}
            Err(e) => error(&e),
        }
    }
    fn panel_edit(&mut self, id: Id, f: impl FnOnce(&mut Panel)) {
        self.edit(|s| {
            if let Some(p) = s.panels.iter_mut().find(|p| p.id == id) {
                f(p);
            }
        });
    }
    fn persist(&mut self) {
        self.revision = self.revision.saturating_add(1);
        self.writer
            .send(Disk::Save(self.revision, self.session.clone()));
    }
    fn changed(&mut self, old: Option<&Workspace>) {
        let replaced = old.is_some_and(|o| o.spaces.document != self.state().spaces.document);
        let switched = replaced || old.is_some_and(|o| o.spaces.id != self.state().spaces.id);
        if switched {
            self.cancel_refresh_flash();
            self.context_press = None;
            self.recall = false;
            self.pending_scan = None;
            self.cancel_drag();
        }
        if replaced {
            // A different snapshot can reuse every UI and workflow ID.
            if self.takeover.is_some() || self.auto.preparing() {
                self.restore();
            }
            self.control.clear_workflows();
            self.search = None;
            self.cancel_look();
            self.panels.clear();
        }
        if switched
            || old.is_none_or(|base| {
                base.spaces.shared != self.state().spaces.shared
                    || base
                        .panels
                        .iter()
                        .any(|p| base.group(p.id) && !self.state().group(p.id))
            })
        {
            self.sink.invalidate_pins();
        }
        if let Some(previous) = old
            && (switched || !self.state().layouts.same_bindings(&previous.layouts))
        {
            // An imported space may bind the very same ports in reverse.
            // Do not paint, tile, or save with the preceding workspace's IDs.
            match self
                .state()
                .layouts
                .match_sample(&previous.layouts, &self.topo)
            {
                Ok(t) if !self.guard.frozen() => self.topo = t,
                _ => {
                    // Also invalidates any in-flight sample of the old registry.
                    self.topo = sirius_platform::fallback();
                    self.protected_views = None;
                    self.environment();
                    if self.takeover.is_some() {
                        self.restore();
                    }
                }
            }
        }
        self.control.workspace_changed(
            &self.session.live,
            switched,
            self.revision.saturating_add(1),
        );
        self.session.history.local(self.revision.saturating_add(1));
        self.persist();
        if replaced
            || old.is_none_or(|o| {
                // Widget and applet content do not affect file membership.
                o.panels
                    .iter()
                    .filter(|p| !p.is_custom())
                    .map(|p| (p.id, &p.kind, p.sort, &p.order, &p.top))
                    .ne(self
                        .state()
                        .panels
                        .iter()
                        .filter(|p| !p.is_custom())
                        .map(|p| (p.id, &p.kind, p.sort, &p.order, &p.top)))
                    || o.rules != self.state().rules
                    || o.pins != self.state().pins
                    || !o.same_pin_scope(self.state())
            })
        {
            self.scan();
        }
        self.sync();
    }
    fn scan(&mut self) {
        self.epoch += 1;
        self.ready = false;
        let _ = self
            .index
            .send(Request::Watch(self.epoch, self.session.live.clone()));
    }
    fn sync(&mut self) {
        self.sync_panels(false);
    }
    fn sync_panels(&mut self, restore_visible: bool) {
        if self.hidden {
            self.context_press = None;
            self.layer = desktop_return::Layer::Desktop;
        }
        let desktop = std::cell::OnceCell::new();
        let s = self.session.live.clone();
        self.applets
            .sync_services(&s, &self.root, &self.sink, self.diagnostic);
        self.panels.retain(|id, _| s.panel(*id).is_some());
        for (ordinal, cfg) in s.panels.iter().enumerate() {
            let id = cfg.id;
            let (mut rect, visible, parked, mut dpi) = s.display_placement(&self.topo, cfg);
            let canvas = match self.panels.entry(id) {
                std::collections::btree_map::Entry::Occupied(p) => p.into_mut(),
                std::collections::btree_map::Entry::Vacant(p) => {
                    match Canvas::create(cfg, self.sink.clone(), self.diagnostic) {
                        Ok(v) => p.insert(v),
                        Err(e) => {
                            error(&sirius_i18n::tf!("面板窗口创建失败\n{e}"));
                            continue;
                        }
                    }
                }
            };
            let auto_hidden = cfg.hides_when_empty()
                && canvas.rows.is_empty()
                && s.layouts.resolve(&self.topo, id).is_none();
            let show = !self.hidden && visible && (!parked || self.recall) && !auto_hidden;
            if show && let Some(views) = &self.protected_views {
                // Losing even the right edge can make search and the menu
                // unreachable while layout editing is frozen. A folded panel
                // only needs its title bar inside the current work area.
                let mut visible_rect = rect;
                if cfg.collapsed {
                    visible_rect.h = sirius_render::header_height(dpi);
                }
                let target = views.target(visible_rect, None);
                let target = if target.work.valid() && (24..=1536).contains(&target.dpi) {
                    target
                } else {
                    views.primary()
                };
                let fitted = visible_rect.clamped(target.work);
                if fitted != visible_rect
                    && target.dpi == dpi
                    && visible_rect.x < target.work.right()
                    && visible_rect.right() > target.work.x
                    && visible_rect.y < target.work.bottom()
                    && visible_rect.bottom() > target.work.y
                {
                    // A smaller work area may hide only the menu or grip.
                    // Keep all dimensions that still fit, including the
                    // expanded height of a panel currently showing its title.
                    rect.x = fitted.x;
                    rect.y = fitted.y;
                    rect.w = fitted.w;
                    if !cfg.collapsed {
                        rect.h = fitted.h;
                    }
                } else if fitted != visible_rect {
                    dpi = target.dpi;
                    rect = s
                        .layouts
                        .project_onto(
                            &self.topo,
                            id,
                            target,
                            MIN_PANEL_DIP,
                            cfg.collapsed.then(|| sirius_render::header_height(dpi)),
                        )
                        .unwrap_or_else(|| {
                            dpi = views.primary().dpi;
                            let slot = s.layouts.default_slot(id, ordinal);
                            Workspace::default_rect(views, slot, s.spaces.initial_slots)
                        });
                }
            }
            let failed = canvas.failed;
            let reveal = show && (!canvas.shown || restore_visible || failed);
            // reveal() preserves Z order. Position new panels while still
            // hidden, before a slow first frame can flash over another app.
            if show
                && (!canvas.shown || failed)
                && !self.diagnostic
                && self.layer != desktop_return::Layer::Raised
                && let Some(root) = *desktop.get_or_init(desktop_return::desktop_for_ordering)
            {
                desktop_return::place_above_desktop(canvas.h, root);
            }
            canvas.update(cfg, &s, rect, show, dpi);
            if matches!(cfg.kind, Kind::MediaPlayer(_)) {
                let notice = self.applets.media.active_notice();
                canvas.live_media = Some(panel::LiveMedia {
                    snapshot: self.applets.media.snapshot.clone(),
                    lyrics: self.applets.media.lyrics.clone(),
                    pos_ms: self.applets.media.effective_position_ms(),
                    angle_deg: self.applets.media.vinyl_angle_deg,
                    notice,
                });
            } else if let Kind::Calendar(cal_cfg) = &cfg.kind {
                let state = self.applets.calendar_state_mut(id).clone();
                canvas.live_calendar = Some(self.applets.calendar.build_frame(
                    &state,
                    cal_cfg.week_starts_monday,
                    cal_cfg.show_lunar,
                ));
            }
            if let Some(form) = &self.settings {
                form.apply_preview(&mut canvas.cfg);
            }
            if reveal
                && let Err(e) = canvas.reveal(&self.icons)
                && !failed
            {
                error(&sirius_i18n::tf!(
                    "初始化面板失败，请在设置中重试或切换为软件绘制。\n{e}"
                ));
            }
        }
        if restore_visible && self.layer != desktop_return::Layer::Raised {
            self.yield_to_apps();
        }
        if self.takeover.is_some() && !self.hidden && !self.covered() {
            if self.uncovered_only_by_parked() {
                self.suspend_takeover_for_display();
            } else {
                self.restore();
                error(sirius_i18n::t(
                    "部分桌面项目失去显示入口，已恢复 Windows 桌面。",
                ));
            }
        }
        if !self.diagnostic {
            sirius_menu::publish(
                self.hidden || self.shell_hid_panels(),
                s.locked,
                self.session.can_undo(),
            );
            if let Some(tray) = &self.tray {
                tray.update(self);
            }
            self.schedule_takeover();
            self.sync_desktop_selection(false);
        }
        if self.settings.is_some() {
            timer(self.owner, TIMER_SETTINGS, 180);
        }
        self.sync_applet_timers();
    }
    fn reply(&mut self, msg: Reply) {
        // While dragging, coalesce visual changes only. A later successful
        // scan must not mask a loss of desktop coverage or a stale drop.
        if let Reply::Scan { epoch, desktop, .. } = &msg {
            if *epoch != self.epoch {
                return;
            }
            let changed =
                self.desktop.generation != 0 && self.desktop.generation != desktop.generation;
            self.desktop = *desktop;
            if changed || desktop.unavailable {
                self.ready = false;
            }
            if changed {
                self.sink.invalidate_pins();
            }
            if (changed || desktop.unavailable)
                && (self.takeover.is_some() || self.auto.preparing())
            {
                self.restore();
                self.writer.send(Disk::Log(
                    "desktop_source_changed",
                    serde_json::json!({
                        "unavailable": desktop.unavailable
                    }),
                ));
            }
        }
        if matches!(&msg, Reply::Snapshot(_)) {
            self.writer.snapshot_received();
        }
        match msg {
            Reply::Prepared => self.prepared(),
            Reply::Finished(callback) => callback(self),
            Reply::Search(key, rows, ready) => self.search_rows(key, rows, ready),
            Reply::Control(call) => self.handle_call(call),
            Reply::TrayReady(generation, ok) => {
                if !self.tray.as_ref().is_some_and(|t| t.current(generation)) {
                    return;
                }
                self.tray_ok = ok;
                if ok {
                    self.schedule_takeover();
                } else if self.takeover.is_some() {
                    self.restore();
                }
            }
            Reply::TrayCommand(cmd) => self.command(cmd),
            Reply::TrayPanel(id, show) => {
                if self.state().panel(id).is_some() {
                    self.visibility(id, show);
                }
            }
            m @ Reply::Scan { .. } if self.drag.is_some() => self.pending_scan = Some(m),
            Reply::Scan {
                mut views,
                pins,
                ready,
                desktop,
                failed,
                ..
            } => {
                self.ready = ready;
                self.control.invalidate_items();
                if pins != self.state().pins {
                    match self.session.reconcile_pins(pins) {
                        Ok(roots_changed) => {
                            self.persist();
                            if roots_changed {
                                self.scan();
                            }
                        }
                        Err(e) => {
                            self.ready = false;
                            if self.takeover.is_some() || self.auto.preparing() {
                                self.restore();
                            }
                            self.writer
                                .send(Disk::Log("pin_conflict", serde_json::json!({"error":e})));
                            return;
                        }
                    }
                }
                for (id, p) in &mut self.panels {
                    if p.is_custom() {
                        continue;
                    }
                    let msg = match &p.cfg.kind {
                        Kind::Folder(root) if failed.contains(root) => "目录暂不可用 · 正在重试",
                        Kind::Folder(_) => "",
                        _ if desktop.unavailable => "桌面目录暂不可用 · 正在重试",
                        _ if !ready => "正在读取桌面…",
                        _ => "",
                    };
                    p.replace(views.remove(id).unwrap_or_default(), msg);
                }
                self.sync();
            }
            Reply::Dropped(id, paths, (x, y), generation) => {
                if self.sink.pin_generation() != generation {
                    error(sirius_i18n::t("接收文件的工作空间已改变，请重新拖入。"));
                } else if let Some(at) =
                    self.panels.get(&id).and_then(|p| p.drop_at(POINT { x, y }))
                {
                    let target = pins::Target::for_drop(self, id, at.index);
                    self.sink.read_paths(target, paths);
                } else {
                    error(sirius_i18n::t(
                        "目标分组不可用或显示内容已变化，请重新拖入。",
                    ))
                }
            }
            Reply::Pin(target, entries) => {
                if let Err(e) = self.accept_pins(target, entries) {
                    error(&e);
                }
            }
            Reply::Sample(n, result) => {
                let failed = self.guard.awaiting(n) && !result.as_ref().is_ok_and(Topology::valid);
                if let Some(t) = self.guard.submit(n, result, Instant::now()) {
                    if self.topo.key() != t.key() {
                        self.recall = false;
                    }
                    self.topo = t;
                    self.protected_views = None;
                    // Wait for stable work areas before restoring HWNDs. An
                    // Explorer restart must not unpark or raise any panels.
                    let restore = std::mem::take(&mut self.shell_refresh);
                    self.sync_panels(restore);
                    // A foreground notification may have arrived while
                    // topology writes and window repairs were suspended.
                    self.desktop_returned();
                    if self.takeover.is_some() && !self.mapped() {
                        if !self.hidden
                            && !self.save_error
                            && self.ready
                            && self.hotkey
                            && self.tray_ok
                            && sirius_platform::desktop_available()
                            && self.uncovered_only_by_parked()
                        {
                            self.suspend_takeover_for_display();
                        } else {
                            self.restore();
                        }
                    }
                    self.writer.send(Disk::Log(
                        "topology_stable",
                        serde_json::json!({"screens":self.topo.monitors.len()}),
                    ));
                } else if failed {
                    let views = sirius_platform::fallback();
                    let main = views.primary();
                    // An unnamed GetSystemMetrics placeholder means GDI
                    // enumeration itself failed. Do not infer a removal.
                    if !main.name.is_empty()
                        && main.work.w > 1
                        && main.work.h > 1
                        && (24..=1536).contains(&main.dpi)
                        && self.protected_views.as_ref() != Some(&views)
                    {
                        self.protected_views = Some(views);
                        self.sync();
                    }
                }
                if self.guard.error().is_some() && self.takeover.is_some() {
                    self.suspend_takeover_for_display();
                }
                self.schedule();
            }
            Reply::Integration(result) => {
                self.busy = false;
                if let Err(e) = result {
                    error(&e);
                }
                self.sync();
            }
            Reply::Alert(e) => error(&e),
            Reply::Saved(r) => {
                self.control.ack(r, true);
                self.control.workflow_receipt(r, true);
                if r == self.revision && self.save_error {
                    self.save_error = false;
                    if self.settings.is_some() {
                        timer(self.owner, TIMER_SETTINGS, 80);
                    }
                }
            }
            Reply::SaveError(revision, e) => {
                self.control.ack(revision, false);
                self.control.workflow_receipt(revision, false);
                if self.save_error {
                    return;
                }
                self.save_error = true;
                if self.settings.is_some() {
                    timer(self.owner, TIMER_SETTINGS, 80);
                }
                error(&sirius_i18n::tf!(
                    "无法保存本次更新。上次有效版本仍保留，请检查磁盘空间并导出快照。\n{e}"
                ));
            }
            Reply::Snapshot(Err(reason)) => error(&reason),
            Reply::Snapshot(Ok(Snapshot::Imported(s, true))) => {
                if confirm(sirius_i18n::t(
                    "将新增一个工作空间并读取其中引用的本地目录。请只导入可信文件。现有工作空间将保留。",
                )) && let Some(name) = prompt(sirius_i18n::t("导入为新工作空间"), &s.spaces.name)
                {
                    self.workspace_edit(|v| v.import_space(*s, name).map(|_| ()));
                }
            }
            Reply::Snapshot(Ok(Snapshot::Imported(mut s, false))) => {
                if confirm(sirius_i18n::t(
                    "将替换面板、规则、偏好和布局，并清除当前工作流绑定。仅导入可信快照，Sirius 将读取其中列出的目录。可撤销布局，工作流需重新绑定。",
                )) {
                    self.commit_rename();
                    self.restore();
                    self.cancel_drag();
                    self.session.prepare_replacement(&mut s);
                    // An imported workspace brings its own layout history.
                    self.publish_edit(self.session.live.clone(), *s);
                    self.environment();
                }
            }
            Reply::Snapshot(Ok(Snapshot::Exported(path))) => {
                if confirm(&sirius_i18n::tf!(
                    "快照已保存。\n{}\n\n在文件资源管理器中定位？",
                    path.display()
                )) {
                    self.sink.launch(path, true);
                }
            }
            Reply::Applet(ev) => self.handle_applet_event(ev),
        }
    }
    fn schedule(&self) {
        if let Some(ms) = self.guard.wait_ms(Instant::now()) {
            timer(self.owner, TIMER_TOPO, ms);
        }
    }
    fn environment(&mut self) {
        self.cancel_drag();
        let notify = !self.guard.frozen();
        self.guard.changed(Instant::now());
        if notify && let Some(tray) = &self.tray {
            tray.update(self);
        }
        self.schedule();
    }
    fn restore(&mut self) {
        self.restore_inner(true);
    }
    fn restore_inner(&mut self, show_error: bool) {
        self.auto.cancel();
        unsafe {
            KillTimer(self.owner, TIMER_GUARD);
        }
        let result = if let Some(mut takeover) = self.takeover.take() {
            self.takeover_changed_at = Some(Instant::now());
            takeover.restore()
        } else if self.auto.preparing() {
            Ok(())
        } else {
            sirius_shell::recover(&self.root.join("recovery"))
        };
        self.update_desktop_status();
        if show_error && let Err(e) = result {
            error(&sirius_i18n::tf!(
                "尚未恢复桌面，请重试或运行 sirius-shell.exe --recover。\n{e}"
            ))
        }
    }
    fn suspend_takeover_for_display(&mut self) {
        let manual = self.auto.suspend_target(self.takeover.is_some());
        self.restore_inner(true);
        if let Some(manual) = manual {
            self.auto.suspend(manual);
            self.update_desktop_status();
        }
    }
    fn uncovered_only_by_parked(&self) -> bool {
        let s = self.state();
        self.panels.len() == s.panels.len()
            && self.panels.values().all(|p| {
                if matches!(p.cfg.kind, Kind::Folder(_))
                    || p.rows.is_empty()
                    || (p.shown && !p.failed)
                {
                    return true;
                }
                if p.failed {
                    return false;
                }
                let (_, visible, parked, _) = s.display_placement(&self.topo, &p.cfg);
                visible && parked && !self.recall
            })
    }
    fn shell_hid_panels(&self) -> bool {
        self.panels.values().any(|p| p.shown) && !self.panels.values().any(Canvas::reachable)
    }
    fn desktop_inaccessible(&self) -> bool {
        if self.hidden {
            return false;
        }
        // A widget or a folder mirror cannot replace access to desktop files.
        let mut reachable = false;
        let mut occupied = false;
        let mut accessible_files = false;
        for p in self
            .panels
            .values()
            .filter(|p| matches!(p.cfg.kind, Kind::Builtin(_) | Kind::Virtual))
        {
            let visible = p.reachable();
            reachable |= visible;
            if !p.rows.is_empty() {
                occupied = true;
                // One working panel must not mask another occupied panel
                // hidden or minimized by the Shell.
                if p.shown && !visible {
                    return true;
                }
                accessible_files |= visible;
            }
        }
        !reachable || (occupied && !accessible_files)
    }
    fn mapped(&self) -> bool {
        self.ready
            && self.hotkey
            && self.tray_ok
            && !self.hidden
            && !self.guard.frozen()
            && !self.save_error
            && self.covered()
            && !self.desktop_inaccessible()
            && self
                .panels
                .values()
                .filter(|p| p.shown && !p.rows.is_empty())
                .all(Canvas::reachable)
            && sirius_platform::desktop_available()
    }
    fn covered(&self) -> bool {
        self.panels.len() == self.state().panels.len()
            && self.panels.values().all(|p| {
                matches!(p.cfg.kind, Kind::Folder(_)) || p.rows.is_empty() || (p.shown && !p.failed)
            })
    }
    fn on_timer(&mut self, id: usize) {
        unsafe {
            KillTimer(self.owner, id);
        }
        match id {
            TIMER_TOPO => {
                if let Some(n) = self.guard.poll(Instant::now()) {
                    self.sink.sample(n, self.session.live.clone());
                }
                self.schedule();
            }
            TIMER_AUTO => self.start_takeover(),
            TIMER_MENU => self.drain_menu(),
            TIMER_PAINT if self.drag.is_none() && self.dirty_icons => {
                self.dirty_icons = false;
                for p in self
                    .panels
                    .values_mut()
                    .filter(|p| p.shown && !p.failed && p.icon_updates.ready())
                {
                    p.repaint_with_scroll();
                }
            }
            TIMER_SETTINGS => {
                if self.settings.is_some() {
                    self.show_settings(false);
                }
            }
            TIMER_RETURN | TIMER_SETTLED => self.desktop_returned(),
            TIMER_GUARD => {
                if self.takeover.is_some() && self.auto.desktop_check_due(Instant::now()) {
                    let _ = self.index.send(Request::CheckDesktop);
                }
                if self.takeover.is_some() && !sirius_platform::desktop_available() {
                    return self.restore();
                }
                if self.takeover.is_some() && self.desktop_inaccessible() {
                    self.desktop_returned();
                    if self.desktop_inaccessible() {
                        if self.guard.frozen()
                            || self.uncovered_only_by_parked()
                            || self.panels.values().any(Canvas::off_monitor)
                        {
                            return self.suspend_takeover_for_display();
                        }
                        return self.restore();
                    }
                }
                if let Some(guarded) = self.takeover.guarded() {
                    if guarded {
                        timer(self.owner, TIMER_GUARD, 5000);
                    } else {
                        self.restore();
                    }
                }
            }
            TIMER_DESKTOP => {
                if self.takeover.is_some() && !self.mapped() {
                    return self.restore();
                }
                if let Some(Err(e)) = self.takeover.recheck() {
                    self.restore();
                    error(&e);
                }
            }
            TIMER_DESKTOP_REFRESH => self.refresh(),
            TIMER_REFRESH_FLASH => {
                if let Some(flash) = &mut self.refresh_flash {
                    flash.min_elapsed = true;
                    let elapsed = flash.started.elapsed();
                    let max = std::time::Duration::from_millis(REFRESH_FLASH_MAX_MS);
                    if self.icons.settled(flash.generation) || elapsed >= max {
                        self.finish_refresh_flash();
                    } else {
                        let remain = max.saturating_sub(elapsed).as_millis().max(1) as u32;
                        timer(self.owner, TIMER_REFRESH_FLASH, remain);
                    }
                }
            }
            TIMER_MEDIA => self.on_media_tick(),
            TIMER_CALENDAR_SYNC => {
                self.applets.calendar.sync_now(self.sink.clone());
                self.applets.calendar_sync_armed = false;
                self.sync_applet_timers();
            }
            _ => {}
        }
    }
    fn drain_replies(&mut self) {
        self.sink.begin_batch();
        let start = Instant::now();
        let mut count = 0;
        // Never run a queued dialog after tray exit. Stop between callbacks,
        // leaving file safety checks, transactions and their order intact.
        while self.running
            && let Ok(reply) = self.rx.try_recv()
        {
            self.reply(reply);
            count += 1;
            if self.running
                && (count >= 32 || start.elapsed() >= std::time::Duration::from_millis(2))
                && self.sink.wake()
            {
                break;
            }
        }
    }

    fn event(&mut self, Event(h, m, w, l): Event) {
        if m == WM_ENDSESSION && w != 0 {
            self.running = false;
            return;
        }
        if m == self.taskbar && h == self.owner {
            self.tray_ok = false;
            self.shell_refresh = true;
            if let Some(watch) = &mut self.desktop_watch {
                watch.reattach_refresh();
            }
            let _ = self.index.send(Request::CheckDesktop);
            if let Some(tray) = &self.tray {
                tray.register();
            }
            timer(h, TIMER_DESKTOP, 1600);
            self.environment();
            return;
        }
        if h == self.owner {
            match m {
                FORWARD => self.forwarded(w, l),
                WM_HOTKEY if w == 3 => self.command(27),
                WM_HOTKEY if w == 4 => self.command(28),
                WM_HOTKEY if w == 5 => {
                    self.cancel_drag();
                    self.next_workspace();
                }
                WM_HOTKEY if w == 2 => self.command(1),
                LOWER_PANELS => self.yield_to_apps(),
                DESKTOP_RETURN if !self.hidden && !self.diagnostic => {
                    // Shell animations can change Z order again after activation.
                    timer(self.owner, TIMER_RETURN, 45);
                    timer(self.owner, TIMER_SETTLED, 380);
                }
                DESKTOP_REFRESH if !self.diagnostic => {
                    if self
                        .takeover_changed_at
                        .is_none_or(|t| t.elapsed() >= std::time::Duration::from_millis(600))
                    {
                        // Coalesce Explorer's multi-event column/list rebuild during
                        // Windows Desktop right-click -> Refresh into one full refresh.
                        timer(self.owner, TIMER_DESKTOP_REFRESH, 80);
                    }
                }
                WM_TIMER => self.on_timer(w),
                WM_CLOSE => self.command(10),
                WM_THEMECHANGED | WM_DWMCOMPOSITIONCHANGED => self.refresh_materials(),
                WM_DISPLAYCHANGE | WM_SETTINGCHANGE | WM_POWERBROADCAST | WM_DPICHANGED => {
                    self.refresh_materials();
                    if matches!(m, WM_SETTINGCHANGE | WM_POWERBROADCAST) {
                        let _ = self.index.send(Request::CheckDesktop);
                    }
                    self.environment()
                }
                FRAME if self.clock.ack() => self.frame(),
                ICONS => {
                    if let Some(flash) = &self.refresh_flash {
                        let max = std::time::Duration::from_millis(REFRESH_FLASH_MAX_MS);
                        if flash.min_elapsed
                            && (self.icons.settled(flash.generation)
                                || flash.started.elapsed() >= max)
                        {
                            self.finish_refresh_flash();
                        }
                    } else if !self.dirty_icons {
                        self.dirty_icons = true;
                        if self.drag.is_none() {
                            timer(h, TIMER_PAINT, 45);
                        }
                    }
                }
                WAKE => self.drain_replies(),
                _ => {}
            }
        } else if self.search.as_ref().is_some_and(|s| s.form.h == h) {
            self.search_event(m, w, l);
        } else if self.settings.as_ref().is_some_and(|s| s.h == h) {
            match m {
                WM_COMMAND | WM_HSCROLL => self.setting_event(m, w, l),
                WM_CLOSE => self.close_settings(),
                WM_DPICHANGED | WM_DISPLAYCHANGE => self.adapt_settings(),
                _ => {}
            }
        } else if let Some(id) = self
            .panels
            .iter()
            .find_map(|(&id, p)| (p.h == h).then_some(id))
        {
            match m {
                LOWER_PANELS if self.layer != desktop_return::Layer::Raised => self.yield_to_apps(),
                LOWER_PANELS => {}
                WM_PAINT => self.paint_panel(id),
                WHEEL_PAINT if self.panels[&id].wheel_ready() => {
                    // Native button input can be behind posted messages. Let
                    // the press target the still-visible row before scrolling.
                    if unsafe { GetQueueStatus(QS_MOUSEBUTTON) } >> 16 != 0 {
                        repaint(h);
                    } else {
                        self.paint_panel(id);
                    }
                }
                WHEEL_PAINT => {}
                WM_DPICHANGED if self.drag.is_none() => self.environment(),
                WM_CLOSE => self.visibility(id, false),
                _ => {
                    if matches!(m, WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_LBUTTONDBLCLK)
                        && self.refresh_flash.is_some()
                    {
                        self.finish_refresh_flash();
                    }
                    self.input(id, m, w, l)
                }
            }
            match m {
                WM_LBUTTONDOWN | WM_LBUTTONUP | WM_LBUTTONDBLCLK | WM_RBUTTONUP | WM_KEYDOWN
                | WM_CHAR => self.sync_desktop_selection(true),
                WM_CANCELMODE | WM_CAPTURECHANGED | WM_KILLFOCUS => {
                    self.sync_desktop_selection(false)
                }
                _ => {}
            }
        }
    }
    fn paint_panel(&mut self, id: Id) {
        self.render_panel(id, false);
    }
    fn cancel_refresh_flash(&mut self) {
        if self.refresh_flash.take().is_none() {
            return;
        }
        unsafe {
            KillTimer(self.owner, TIMER_REFRESH_FLASH);
        }
        for panel in self.panels.values_mut() {
            panel.refresh_blink = false;
        }
    }
    fn finish_refresh_flash(&mut self) {
        if self.refresh_flash.take().is_none() {
            return;
        }
        unsafe {
            KillTimer(self.owner, TIMER_REFRESH_FLASH);
        }
        let ids: Vec<Id> = self
            .panels
            .iter_mut()
            .filter_map(|(&id, p)| {
                let was_blinking = std::mem::replace(&mut p.refresh_blink, false);
                (was_blinking || (p.shown && !p.failed && !p.is_widget())).then_some(id)
            })
            .collect();
        for id in ids {
            if self.panels.get(&id).is_some_and(|p| p.shown && !p.failed) {
                self.render_panel(id, false);
            }
        }
        if self.icons.stats().2 == 0 {
            self.dirty_icons = false;
        }
    }
    fn refresh_materials(&mut self) {
        for panel in self
            .panels
            .values_mut()
            .filter(|p| p.shown && p.theme.frosted)
        {
            panel.refresh_backdrop();
            repaint(panel.h);
        }
    }

    fn render_panel(&mut self, id: Id, desktop_restore: bool) -> bool {
        let Some(p) = self.panels.get_mut(&id) else {
            return false;
        };
        unsafe {
            ValidateRect(p.h, std::ptr::null());
        }
        let failed = p.failed;
        let status = |panel: &Canvas| {
            (
                panel.failed,
                panel.renderer.hardware(),
                panel.frosted_applied(),
                panel.renderer.failure().is_some(),
            )
        };
        let before = status(p);
        let result = if desktop_restore {
            p.hover = None;
            p.reveal(&self.icons)
        } else {
            p.paint(&self.icons)
        };
        if self.settings.is_some() && before != status(p) {
            timer(self.owner, TIMER_SETTINGS, 80);
        }
        let Err(e) = result else { return true };
        if desktop_restore {
            // A desktop activation must not put a modal warning in front of
            // another application. Report in Settings and retry only once.
            p.retry_desktop = !failed;
            if !failed {
                timer(self.owner, TIMER_SETTLED, 380);
            }
            self.writer.send(Disk::Log(
                "desktop_render_failed",
                serde_json::json!({
                    "panel":id, "retry":failed, "error":e
                }),
            ));
        }
        if !failed && self.takeover.is_some() {
            self.restore();
        }
        if !desktop_restore && !failed {
            error(&sirius_i18n::tf!(
                "面板绘制失败，数据已保留。可在设置中切换渲染方式。\n{e}"
            ));
        }
        false
    }
    fn run(mut self) -> Result<(), String> {
        self.desktop_watch = desktop_return::Watch::start(self.owner);
        if self.desktop_watch.is_none() {
            self.writer.send(Disk::Log(
                "desktop_watch_unavailable",
                serde_json::json!({}),
            ));
        }
        self.message_loop();
        self.desktop_watch = None;
        self.shutdown()
    }
    fn message_loop(&mut self) {
        let mut msg = MSG::default();
        while self.running {
            let mut more_jobs = false;
            while let Some(e) = pop() {
                self.event(e);
                if !self.running {
                    return;
                }
                self.offer_workflows();
                if e.0 == self.owner && e.1 == WAKE && self.sink.wake_pending() {
                    // A full posted queue can make the next wake arrive
                    // synchronously in wnd. Never drain two batches in a row.
                    more_jobs = true;
                    break;
                }
            }
            unsafe {
                if more_jobs {
                    // A posted continuation normally outranks both input
                    // and generated timers. Give each a bounded turn, then
                    // service the posted queue even under continuous input.
                    if PeekMessageW(&mut msg, NONE, 0, 0, PM_REMOVE | PM_QS_INPUT | PM_QS_PAINT)
                        != 0
                        && !self.dispatch_native(&msg)
                    {
                        return;
                    }
                    if PeekMessageW(&mut msg, self.owner, WM_TIMER, WM_TIMER, PM_REMOVE) != 0
                        && !self.dispatch_native(&msg)
                    {
                        return;
                    }
                    // Dispatch may have added deferred events. Never block
                    // waiting for another native message in this case.
                    if PeekMessageW(&mut msg, NONE, 0, 0, PM_REMOVE) == 0 {
                        continue;
                    }
                } else if GetMessageW(&mut msg, NONE, 0, 0) <= 0 {
                    return;
                }
                if !self.dispatch_native(&msg) {
                    return;
                }
            }
        }
    }
    fn dispatch_native(&self, msg: &MSG) -> bool {
        if msg.message == WM_QUIT {
            return false;
        }
        unsafe {
            if let Some(s) = &self.search
                && (s.key(msg) || IsDialogMessageW(s.form.h, msg) != 0)
            {
                return true;
            }
            if let Some(s) = &self.settings
                && (s.key(msg) || IsDialogMessageW(s.h, msg) != 0)
            {
                return true;
            }
            TranslateMessage(msg);
            DispatchMessageW(msg);
        }
        true
    }
    fn arm_session_end(&mut self) {
        if self.diagnostic {
            return;
        }
        let recovery = self.root.join("recovery");
        let takeover = self.takeover.clone();
        let writer = self.writer.shutdown_handle();
        self.session_end = Some(win::SessionEndGuard::register(move || {
            // Abort any in-flight preparation without changing desktop-coexistence.
            sirius_shell::cancel_takeover(&recovery);
            if let Some(mut session) = takeover.take() {
                let _ = session.restore();
            } else if sirius_shell::recovery_pending(&recovery) {
                let _ = sirius_shell::recover(&recovery);
            }
            let _ = writer.close_with_log(Some((
                "exit",
                serde_json::json!({"reason": "session_end"}),
            )));
        }));
    }
    fn shutdown(mut self) -> Result<(), String> {
        let ended = self
            .session_end
            .as_ref()
            .is_some_and(win::SessionEndGuard::triggered);
        if !self.diagnostic {
            menu_dispatch::retiring(self.owner);
        }
        self.commit_rename();
        if !self.diagnostic {
            sirius_shell::cancel_takeover(&self.root.join("recovery"));
        }
        self.auto.stop();
        self.restore_inner(!ended);
        let _ = self.index.send(Request::Quit);
        self.settings = None;
        self.search = None;
        self.control.stop();
        self.applets.stop();
        self.desktop_click = None;
        self.panels.clear();
        self.tray = None;
        unsafe {
            // The recovery thread unregisters its own hotkey.
            for id in 2..=5 {
                UnregisterHotKey(self.owner, id);
            }
            DestroyWindow(self.owner);
        }
        if !ended {
            self.writer.send(Disk::Log(
                "exit",
                serde_json::json!({"revision":self.revision}),
            ));
        }
        let result = self.writer.close();
        self.session_end = None;
        if !self.diagnostic && !ended && result.is_ok() {
            sirius_menu::publish(false, self.session.live.locked, self.session.can_undo());
        }
        result
    }
}

fn start() -> Result<(), String> {
    let started = Instant::now();
    let mut args = std::env::args_os().skip(1);
    let mode = args.next();
    if let Some(flag) = mode
        .as_deref()
        .and_then(|m| m.to_str())
        .and_then(|m| m.strip_prefix("--measure-visible"))
    {
        return diagnostic::visible::run(flag, started);
    }
    if mode
        .as_ref()
        .is_some_and(|a| a == "--diagnose" || a == "--measure-idle")
    {
        return diagnostic::run(mode.is_some_and(|a| a == "--measure-idle"));
    }
    if mode
        .as_ref()
        .is_some_and(|a| a == "--measure-empty" || a == "--measure-empty-cpu")
    {
        return diagnostic::empty_measure(mode.is_some_and(|a| a == "--measure-empty"));
    }
    if mode.as_ref().is_some_and(|a| a == "--soak") {
        let seconds = args
            .next()
            .and_then(|a| a.to_str()?.parse::<u64>().ok())
            .filter(|n| (1..=604800).contains(n))
            .ok_or(sirius_i18n::t("运行时长应为 1 至 604800 秒"))?;
        return diagnostic::soak(seconds);
    }
    let action = if mode.is_some_and(|a| a == "--command") {
        Some(sirius_menu::Action::parse(args)?)
    } else {
        None
    };
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    safety::check_installation(&exe)?;
    let Some(_lock) = menu_dispatch::instance(action)? else {
        return Ok(());
    };
    unsafe {
        // Shut down before Explorer so WM_ENDSESSION can still restore desktop
        // icons and flush recovery/session.lock cleanly on normal OS shutdown.
        windows_sys::Win32::System::Threading::SetProcessShutdownParameters(0x300, 0);
    }
    sirius_menu::refresh_language(&exe);
    let root = sirius_storage::home().map_err(|e| e.to_string())?;
    let _lease = sirius_storage::lease(&root).map_err(|e| e.to_string())?;
    let recovery = root.join("recovery");
    let mut clean_start = !sirius_shell::recovery_pending(&recovery);
    if let Err(e) = sirius_shell::recover(&recovery) {
        clean_start = false;
        error(&e);
    }
    register()?;
    let owner = window(OWNER, WS_POPUP, WS_EX_TOOLWINDOW)?;
    let (store, loaded) = match Store::<Session>::open(root.clone()) {
        Ok(data) => data,
        Err(e) if e.kind() == std::io::ErrorKind::InvalidData => {
            if !confirm(sirius_i18n::t(
                "当前配置及历史记录无法通过验证。是否选择以前导出的可信快照进行恢复？损坏文件会单独保留。",
            )) {
                return Ok(());
            }
            let Some(path) = pick(false) else {
                return Ok(());
            };
            let snapshot = sirius_storage::import::<Workspace>(&path).map_err(|e| e.to_string())?;
            clean_start = false;
            Store::rescue(&root, &Session::from_snapshot(snapshot)).map_err(|e| e.to_string())?;
            Store::<Session>::open(root.clone()).map_err(|e| e.to_string())?
        }
        Err(e) => return Err(e.to_string()),
    };
    let auto = takeover::Startup::new(
        sirius_shell::auto_enabled(&recovery),
        clean_start && !loaded.unclean && !loaded.recovered,
    );
    let session = loaded.value.unwrap_or_default();
    let mut guard = TopologyGuard::default();
    let topo = match sirius_platform::sample(&session.live.layouts) {
        Ok(first) => {
            guard.take_initial(Instant::now(), &first);
            first
        }
        Err(_) => {
            guard.changed(Instant::now());
            sirius_platform::fallback()
        }
    };
    let (sink, rx) = Sink::new(owner);
    let index = jobs::watch_system(sink.clone());
    let token = owner as isize;
    let icons = Icons::start(move || post(token as _, ICONS, 0, 0));
    let writer = Writer::new(store, sink.clone());
    let restore_key = safety::RestoreKey::start(sink.clone(), root.join("recovery"));
    let toggle_key = unsafe {
        RegisterHotKey(
            owner,
            2,
            MOD_CONTROL | MOD_ALT | MOD_NOREPEAT,
            VK_SPACE as u32,
        ) != 0
    };
    for (id, key) in [(3, VK_W), (4, VK_F), (5, VK_RIGHT)] {
        unsafe {
            RegisterHotKey(owner, id, MOD_CONTROL | MOD_ALT | MOD_NOREPEAT, key as u32);
        }
    }
    let hotkey = restore_key.is_some();
    let taskbar = unsafe { RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()) };
    let tray =
        tray::Tray::start(sink.clone()).map_err(|e| sirius_i18n::tf!("无法创建托盘窗口。{e}"))?;
    let applets = applets::Applets::new(root.clone());
    let mut app = App {
        owner,
        diagnostic: false,
        root,
        session,
        revision: loaded.revision,
        epoch: 0,
        panels: BTreeMap::new(),
        settings: None,
        search: None,
        control: Default::default(),
        desktop_click: None,
        hidden: false,
        recall: false,
        layer: Default::default(),
        topo,
        protected_views: None,
        guard,
        clock: FrameClock::new(token, FRAME),
        drag: None,
        context_press: None,
        icons,
        tray: Some(tray),
        tray_ok: false,
        auto,
        hotkey,
        toggle_key,
        takeover: Default::default(),
        takeover_changed_at: None,
        desktop_watch: None,
        session_end: None,
        taskbar,
        shell_refresh: false,
        ready: false,
        desktop: DesktopScan::default(),
        running: true,
        save_error: false,
        busy: false,
        writer,
        index,
        sink,
        rx,
        pending_scan: None,
        menu_queue: Default::default(),
        dirty_icons: false,
        refresh_flash: None,
        applets,
    };
    app.arm_session_end();
    app.schedule();
    app.scan();
    app.sync();
    if let Some(tray) = &app.tray {
        tray.register();
    }
    app.writer.send(Disk::Log("started",serde_json::json!({"init_ms":started.elapsed().as_millis(),"recovered":loaded.recovered,"unclean":loaded.unclean,"screens":app.topo.monitors.len()})));
    if loaded.recovered {
        app.persist();
    }
    if loaded.recovered || loaded.unclean {
        error(sirius_i18n::t(
            "上次退出不完整或配置损坏。已载入最近可验证的版本，请检查布局。",
        ));
    }
    // Queue the launching verb before accepting any later requests.
    if let Some(action) = action {
        app.menu_action(action);
    }
    if let Err(e) = menu_dispatch::ready(owner) {
        app.shutdown()?;
        return Err(sirius_i18n::tf!("无法接收桌面菜单命令。\n{e}"));
    }
    if let Err(e) = app.control.restore_access(
        &app.root,
        exe.parent().ok_or(sirius_i18n::t("无法定位程序目录"))?,
        app.sink.clone(),
    ) {
        error(&sirius_i18n::tf!(
            "CLI / MCP 本机接入未启动。请在设置中重新开启。\n{e}"
        ));
    }
    app.run()
}
fn main() {
    sirius_i18n::init();
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        if OleInitialize(None).is_err() {
            error(sirius_i18n::t("无法初始化 Windows OLE。"));
            return;
        }
        if let Err(e) = start() {
            if std::env::args_os().nth(1).is_some_and(|a| {
                a == "--diagnose"
                    || a == "--measure-idle"
                    || a == "--soak"
                    || a == "--measure-empty"
                    || a == "--measure-empty-cpu"
                    || a.to_str()
                        .is_some_and(|m| m.starts_with("--measure-visible"))
            }) {
                eprintln!("{e}");
                std::process::exit(1);
            }
            error(&e)
        }
        OleUninitialize();
    }
}
