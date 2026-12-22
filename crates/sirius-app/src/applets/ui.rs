//! App-level orchestration, interaction handlers, timers, and creation commands
//! for the specialized Music Player and Perpetual Calendar panels.
use super::{
    AppletEvent,
    calendar::{DialogOutcome, edit_event_dialog},
    lunar::{step_month, today_local},
    media::MediaAction,
};
use crate::{App, model::*, panel::LiveMedia, win::*};
use sirius_core::Rect;
use sirius_i18n::{t as tr, tf};
use sirius_render::{CalendarHit, CalendarMode, MediaHit, header_height};

impl App {
    pub(crate) fn handle_applet_event(&mut self, event: AppletEvent) {
        match event {
            AppletEvent::MediaState(snap) => {
                self.applets.media.apply_snapshot(snap);
                self.refresh_media_frames();
                self.sync_applet_timers();
            }
            AppletEvent::MediaLyrics {
                track_key,
                lyrics,
                fallback_art,
            } => {
                self.applets
                    .media
                    .apply_lyrics(track_key, lyrics, fallback_art);
                self.refresh_media_frames();
            }
            AppletEvent::CalendarSynced { updates, errors } => {
                self.applets.calendar.apply_sync(updates);
                self.refresh_calendar_frames();
                if let Some(first) = errors.first() {
                    let e = first.as_str();
                    self.writer.send(crate::jobs::Disk::Log(
                        "calendar_sync_error",
                        serde_json::json!({"error": e}),
                    ));
                }
            }
        }
    }

    pub(crate) fn refresh_media_frames(&mut self) {
        let pos_ms = self.applets.media.effective_position_ms();
        let angle_deg = self.applets.media.vinyl_angle_deg;
        let notice = self.applets.media.active_notice();
        for panel in self.panels.values_mut() {
            if matches!(panel.cfg.kind, Kind::MediaPlayer(_)) {
                panel.live_media = Some(LiveMedia {
                    snapshot: self.applets.media.snapshot.clone(),
                    lyrics: self.applets.media.lyrics.clone(),
                    pos_ms,
                    angle_deg,
                    notice: notice.clone(),
                });
                if panel.shown && !panel.failed {
                    repaint(panel.h);
                }
            }
        }
    }

    pub(crate) fn refresh_calendar_frames(&mut self) {
        let mut updates = Vec::new();
        for (&id, panel) in &self.panels {
            if let Kind::Calendar(cfg) = &panel.cfg.kind {
                updates.push((id, cfg.week_starts_monday, cfg.show_lunar));
            }
        }
        for (id, week_starts_monday, show_lunar) in updates {
            let state = self.applets.calendar_state_mut(id).clone();
            let frame = self
                .applets
                .calendar
                .build_frame(&state, week_starts_monday, show_lunar);
            if let Some(panel) = self.panels.get_mut(&id) {
                panel.live_calendar = Some(frame);
                if panel.shown && !panel.failed {
                    repaint(panel.h);
                }
            }
        }
    }

    pub(crate) fn sync_applet_timers(&mut self) {
        if self.diagnostic {
            return;
        }
        // Only run the vinyl animation / lyric progress timer when at least one
        // Music Player panel is visible, expanded, and playback is active.
        let any_media_visible = self
            .panels
            .values()
            .any(|p| p.shown && !p.failed && !p.cfg.collapsed && p.is_media());
        let playing = self.applets.media.snapshot.playing;
        let low_power = self.state().render.low_power;
        let notice_ms = self.applets.media.notice_remaining_ms();
        let want_media_timer = any_media_visible
            && (notice_ms.is_some()
                || (playing
                    && (!low_power
                        || self.panels.values().any(|p| {
                            p.shown
                                && !p.cfg.collapsed
                                && matches!(&p.cfg.kind, Kind::MediaPlayer(c) if c.show_lyrics)
                        }))));
        if want_media_timer {
            let interval = if !playing {
                notice_ms.unwrap_or(500)
            } else if low_power {
                let pos = self.applets.media.effective_position_ms();
                let lyric_wait = self
                    .applets
                    .media
                    .lyrics
                    .next_change_ms(pos)
                    .map_or(1000, |d| (d.min(2000) as u32).max(200));
                notice_ms.map_or(lyric_wait, |n| lyric_wait.min(n))
            } else {
                33
            };
            timer(self.owner, crate::TIMER_MEDIA, interval);
            self.applets.media_timer_active = true;
        } else if self.applets.media_timer_active {
            unsafe {
                KillTimer(self.owner, crate::TIMER_MEDIA);
            }
            self.applets.media_timer_active = false;
        }

        // Only arm the 15-minute calendar sync timer when a Calendar panel
        // exists and at least one external subscription is enabled.
        let has_calendar = self.panels.values().any(|p| p.is_calendar());
        let has_subs = self
            .applets
            .calendar
            .subscriptions
            .iter()
            .any(|s| s.enabled);
        if has_calendar && has_subs {
            if !self.applets.calendar_sync_armed {
                self.applets.calendar_sync_armed = true;
                timer(self.owner, crate::TIMER_CALENDAR_SYNC, 15 * 60 * 1000);
            }
        } else if self.applets.calendar_sync_armed {
            unsafe {
                KillTimer(self.owner, crate::TIMER_CALENDAR_SYNC);
            }
            self.applets.calendar_sync_armed = false;
        }
    }

    pub(crate) fn on_media_tick(&mut self) {
        self.applets.media_timer_active = false;
        let low_power = self.state().render.low_power;
        self.applets.media.advance_vinyl(low_power);
        self.refresh_media_frames();
        self.sync_applet_timers();
    }

    fn create_applet_panel(
        &mut self,
        source: Option<Id>,
        title: String,
        kind: Kind,
        preferred_dip: (i32, i32),
    ) {
        let bounds = |p: &crate::panel::Canvas| Rect {
            h: if p.cfg.collapsed {
                header_height(p.dpi)
            } else {
                p.rect.h
            },
            ..p.rect
        };
        let anchor = source
            .and_then(|id| self.panels.get(&id))
            .map(bounds)
            .unwrap_or_else(|| {
                let at = cursor();
                Rect {
                    x: at.x,
                    y: at.y,
                    w: 1,
                    h: 1,
                }
            });
        let occupied = self
            .panels
            .values()
            .filter(|p| p.shown)
            .map(bounds)
            .collect::<Vec<_>>();
        let topo = self.topo.clone();
        let frozen = self.guard.frozen();
        let mut created = None;
        self.edit(|s| {
            created = s.new_applet(&topo, frozen, anchor, &occupied, title, kind, preferred_dip)
        });
        let Some(id) = created else {
            return error(if frozen || !topo.valid() {
                tr("显示配置变化中，稳定后即可新建分组。")
            } else {
                tr("无法为新分组分配位置，请检查工作区空间和面板数量（最多 128 个）。")
            });
        };
        if self.hidden && self.state().panel(id).is_some() {
            self.hidden = false;
            self.sync();
        }
        if !self.diagnostic
            && let Some(p) = self.panels.get(&id)
        {
            unsafe {
                SetWindowPos(
                    p.h,
                    HWND_TOP,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
                );
            }
        }
    }

    pub fn create_media_player(&mut self, source: Option<Id>) {
        self.create_applet_panel(
            source,
            tr("音乐播放器").into(),
            Kind::MediaPlayer(MediaConfig::default()),
            (480, 270),
        );
    }

    pub fn create_calendar_panel(&mut self, source: Option<Id>) {
        self.create_applet_panel(
            source,
            tr("日程表").into(),
            Kind::Calendar(CalendarConfig::default()),
            (520, 340),
        );
        if !self.diagnostic
            && self
                .applets
                .calendar
                .subscriptions
                .iter()
                .any(|s| s.enabled)
        {
            self.applets.calendar.sync_now(self.sink.clone());
        }
    }

    pub fn media_select_source(&mut self, id: Id, source: Option<String>) {
        self.applets
            .media
            .send(MediaAction::SelectSource(source.clone()));
        self.panel_edit(id, |p| {
            if let Kind::MediaPlayer(cfg) = &mut p.kind {
                cfg.preferred_source = source;
            }
        });
    }

    pub fn media_click(&mut self, id: Id, hit: MediaHit) {
        match hit {
            MediaHit::Prev => self.applets.media.send(MediaAction::Previous),
            MediaHit::PlayPause | MediaHit::Vinyl => {
                self.applets.media.send(MediaAction::TogglePlayPause)
            }
            MediaHit::Next => self.applets.media.send(MediaAction::Next),
            MediaHit::Progress(permille) => {
                if self.applets.media.snapshot.can_seek {
                    self.applets.media.apply_local_seek(permille);
                    self.applets
                        .media
                        .send(MediaAction::SeekPermille(permille));
                    self.refresh_media_frames();
                } else {
                    self.applets.media.show_seek_unsupported_notice();
                    self.refresh_media_frames();
                    self.sync_applet_timers();
                }
            }
            MediaHit::ProgressReadOnly => {
                self.applets.media.show_seek_unsupported_notice();
                self.refresh_media_frames();
                self.sync_applet_timers();
            }
            MediaHit::LyricsToggle => {
                self.panel_edit(id, |p| {
                    if let Kind::MediaPlayer(cfg) = &mut p.kind {
                        cfg.show_lyrics = !cfg.show_lyrics;
                    }
                });
            }
            MediaHit::Source => {
                let sources = self.applets.media.snapshot.available_sources.clone();
                if sources.len() <= 1 {
                    return;
                }
                let current = match self.state().panel(id).map(|p| &p.kind) {
                    Some(Kind::MediaPlayer(cfg)) => cfg.preferred_source.clone(),
                    _ => None,
                };
                let menu = Menu::new();
                menu.item(1, tr("自动优先音乐软件"), true, current.is_none());
                menu.line();
                for (i, (src_id, name)) in sources.iter().enumerate() {
                    menu.item(
                        10 + i,
                        name,
                        true,
                        current.as_deref() == Some(src_id.as_str()),
                    );
                }
                let h = self.panels.get(&id).map_or(self.owner, |p| p.h);
                match menu.show(h) {
                    1 => self.media_select_source(id, None),
                    n if n >= 10 && n - 10 < sources.len() => {
                        self.media_select_source(id, Some(sources[n - 10].0.clone()));
                    }
                    _ => {}
                }
            }
        }
    }

    pub fn calendar_click(&mut self, id: Id, hit: CalendarHit) {
        let is_compact = self
            .panels
            .get(&id)
            .is_some_and(|p| p.layout().calendar_is_compact());
        if !is_compact && self.applets.calendar_state_mut(id).mode == CalendarMode::DayDetail {
            self.applets.calendar_state_mut(id).mode = CalendarMode::Month;
        }
        let selected_date = self.applets.calendar_state_mut(id).selected;
        match hit {
            CalendarHit::Prev => {
                let st = self.applets.calendar_state_mut(id);
                match st.mode {
                    CalendarMode::Month => {
                        let (y, m) = step_month(st.view_year, st.view_month, -1);
                        st.view_year = y;
                        st.view_month = m;
                    }
                    CalendarMode::MonthPicker => {
                        st.view_year = (st.view_year - 1).max(1900);
                    }
                    CalendarMode::YearPicker => {
                        st.view_year = (st.view_year - 12).max(1900);
                    }
                    CalendarMode::DayDetail => {}
                }
                self.refresh_calendar_frames();
            }
            CalendarHit::Next => {
                let st = self.applets.calendar_state_mut(id);
                match st.mode {
                    CalendarMode::Month => {
                        let (y, m) = step_month(st.view_year, st.view_month, 1);
                        st.view_year = y;
                        st.view_month = m;
                    }
                    CalendarMode::MonthPicker => {
                        st.view_year = (st.view_year + 1).min(2100);
                    }
                    CalendarMode::YearPicker => {
                        st.view_year = (st.view_year + 12).min(2100);
                    }
                    CalendarMode::DayDetail => {}
                }
                self.refresh_calendar_frames();
            }
            CalendarHit::TitlePicker => {
                let st = self.applets.calendar_state_mut(id);
                st.mode = match st.mode {
                    CalendarMode::Month => CalendarMode::MonthPicker,
                    CalendarMode::MonthPicker => CalendarMode::YearPicker,
                    CalendarMode::YearPicker | CalendarMode::DayDetail => CalendarMode::Month,
                };
                self.refresh_calendar_frames();
            }
            CalendarHit::Today => {
                let today = today_local();
                let st = self.applets.calendar_state_mut(id);
                st.view_year = today.0;
                st.view_month = today.1;
                st.selected = today;
                st.mode = CalendarMode::Month;
                if let Some(panel) = self.panels.get_mut(&id) {
                    panel.scroll = 0;
                }
                self.refresh_calendar_frames();
            }
            CalendarHit::Day(idx) => {
                let clicked = self
                    .panels
                    .get(&id)
                    .and_then(|p| p.live_calendar.as_ref())
                    .and_then(|f| f.grid_dates.get(idx).copied());
                if let Some(date) = clicked {
                    let st = self.applets.calendar_state_mut(id);
                    st.selected = date;
                    st.view_year = date.0;
                    st.view_month = date.1;
                    // On compact panels, clicking a specific day immediately
                    // expands that day's schedule view.
                    if is_compact {
                        st.mode = CalendarMode::DayDetail;
                    }
                    if let Some(panel) = self.panels.get_mut(&id) {
                        panel.scroll = 0;
                    }
                    self.refresh_calendar_frames();
                }
            }
            CalendarHit::BackToMonth => {
                self.applets.calendar_state_mut(id).mode = CalendarMode::Month;
                if let Some(panel) = self.panels.get_mut(&id) {
                    panel.scroll = 0;
                }
                self.refresh_calendar_frames();
            }
            CalendarHit::PickMonth(m) => {
                let st = self.applets.calendar_state_mut(id);
                st.view_month = m.clamp(1, 12);
                st.mode = CalendarMode::Month;
                self.refresh_calendar_frames();
            }
            CalendarHit::PickYear(y) => {
                let st = self.applets.calendar_state_mut(id);
                st.view_year = y.clamp(1900, 2100);
                st.mode = CalendarMode::MonthPicker;
                self.refresh_calendar_frames();
            }
            CalendarHit::AddEvent => {
                if let DialogOutcome::Save(ev) = edit_event_dialog(None, selected_date) {
                    self.applets.calendar.upsert_local(ev);
                    self.refresh_calendar_frames();
                }
            }
            CalendarHit::Sync => {
                self.applets.calendar.sync_now(self.sink.clone());
                self.refresh_calendar_frames();
            }
            CalendarHit::EventToggle(idx) => {
                let local_id = self
                    .panels
                    .get(&id)
                    .and_then(|p| p.live_calendar.as_ref())
                    .and_then(|f| f.event_items.get(idx))
                    .and_then(|e| e.local_id.clone());
                if let Some(eid) = local_id
                    && self.applets.calendar.toggle_completed(&eid)
                {
                    self.refresh_calendar_frames();
                }
            }
            CalendarHit::EventEdit(idx) => {
                let clicked = self
                    .panels
                    .get(&id)
                    .and_then(|p| p.live_calendar.as_ref())
                    .and_then(|f| f.event_items.get(idx))
                    .cloned();
                let Some(item) = clicked else { return };
                if let Some(local_id) = item.local_id {
                    let existing = self
                        .applets
                        .calendar
                        .events
                        .iter()
                        .find(|e| e.id == local_id)
                        .cloned();
                    match edit_event_dialog(existing.as_ref(), selected_date) {
                        DialogOutcome::Save(ev) => {
                            self.applets.calendar.upsert_local(ev);
                            self.refresh_calendar_frames();
                        }
                        DialogOutcome::Delete(del_id) => {
                            self.applets.calendar.delete_local(&del_id);
                            self.refresh_calendar_frames();
                        }
                        DialogOutcome::Cancel => {}
                    }
                } else {
                    // Remote Outlook/Google synced event: show clean read-only detail modal.
                    let mut body = format!("{}\n{}", item.title, item.time_label);
                    if !item.source_label.is_empty() {
                        body.push_str(&format!("\n{} · {}", item.category_label, item.source_label));
                    }
                    if !item.location.is_empty() {
                        body.push_str(&format!("\n\n{}", item.location));
                    }
                    if !item.notes.is_empty() {
                        body.push_str(&format!("\n\n{}", item.notes));
                    }
                    review(tr("日程详情"), &body, None);
                }
            }
        }
    }

    pub fn calendar_add_subscription(&mut self) {
        let Some(name) = prompt(tr("日历订阅名称（如 Google / Outlook）"), "Outlook") else {
            return;
        };
        let Some(url) = prompt(tr("粘贴私有 .ics 或 webcal:// 链接"), "") else {
            return;
        };
        if let Err(e) = self.applets.calendar.add_subscription(name, url) {
            return error(&e);
        }
        self.applets.calendar.sync_now(self.sink.clone());
        self.refresh_calendar_frames();
        self.sync_applet_timers();
    }

    pub fn calendar_remove_subscription(&mut self, sub_id: &str) {
        if let Err(e) = self.applets.calendar.remove_subscription(sub_id) {
            return error(&e);
        }
        self.refresh_calendar_frames();
        self.sync_applet_timers();
    }

    pub fn calendar_import_ics(&mut self) {
        let Some(path) = pick(false) else {
            return;
        };
        match self.applets.calendar.import_ics_file(&path) {
            Ok(n) => {
                self.refresh_calendar_frames();
                review(tr("日程表"), &tf!("已导入 {} 条日程。", n), None);
            }
            Err(e) => error(&tf!("无法导入日历文件。\n{e}")),
        }
    }
}
