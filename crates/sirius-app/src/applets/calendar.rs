//! Perpetual calendar data store, category visuals, Outlook/Google ICS sync,
//! local CRUD + Win32 Event Editor dialog, and CalendarView projection.
use super::ics::{self, ParsedIcsEvent};
use super::lunar::{self, days_from_civil, days_in_month, today_local, valid_date, weekday_mon0};
use super::AppletEvent;
use crate::{
    jobs::{Reply, Sink, stamp},
    win::{self, *},
};
use serde::{Deserialize, Serialize};
use sirius_i18n::t as tr;
use sirius_net::{
    http::{self, Request, Response},
    secret::{self, CALENDAR_ENTROPY},
};
use sirius_render::{CalendarDay, CalendarEventView, CalendarMode, CalendarView};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    thread,
};
use windows_sys::core::w;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum EventCategory {
    #[default]
    Work,
    Meeting,
    Personal,
    Important,
    Anniversary,
    Synced,
}

impl EventCategory {
    pub const LOCAL_ALL: [Self; 5] = [
        Self::Work,
        Self::Meeting,
        Self::Personal,
        Self::Important,
        Self::Anniversary,
    ];

    pub const LEGEND_ALL: [Self; 6] = [
        Self::Work,
        Self::Meeting,
        Self::Personal,
        Self::Important,
        Self::Anniversary,
        Self::Synced,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Work => tr("工作"),
            Self::Meeting => tr("会议"),
            Self::Personal => tr("个人"),
            Self::Important => tr("重要"),
            Self::Anniversary => tr("纪念"),
            Self::Synced => tr("订阅"),
        }
    }

    pub const fn color(self) -> u32 {
        match self {
            Self::Work => 0x4b9bff,
            Self::Meeting => 0xa87ffb,
            Self::Personal => 0x34c78f,
            Self::Important => 0xf26464,
            Self::Anniversary => 0xf5a63a,
            Self::Synced => 0x38bdf8,
        }
    }

    pub fn from_hint(hint: &str, fallback: Self) -> Self {
        let lower = hint.to_ascii_lowercase();
        if lower.contains("meet") || lower.contains("会议") || lower.contains("call") {
            Self::Meeting
        } else if lower.contains("important") || lower.contains("urgent") || lower.contains("重要") {
            Self::Important
        } else if lower.contains("birth") || lower.contains("anniv") || lower.contains("纪念") {
            Self::Anniversary
        } else if lower.contains("personal") || lower.contains("home") || lower.contains("个人") {
            Self::Personal
        } else if lower.contains("work") || lower.contains("工作") {
            Self::Work
        } else {
            fallback
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum RepeatRule {
    #[default]
    None,
    Daily,
    Weekly,
    Monthly,
    Yearly,
}

impl RepeatRule {
    pub const ALL: [Self; 5] = [
        Self::None,
        Self::Daily,
        Self::Weekly,
        Self::Monthly,
        Self::Yearly,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::None => tr("不重复"),
            Self::Daily => tr("每天"),
            Self::Weekly => tr("每周"),
            Self::Monthly => tr("每月"),
            Self::Yearly => tr("每年"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalEvent {
    pub id: String,
    pub title: String,
    pub date: (i32, u8, u8),
    pub start_min: Option<u16>,
    pub end_min: Option<u16>,
    pub category: EventCategory,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub completed: bool,
    #[serde(default)]
    pub repeat: RepeatRule,
}

impl LocalEvent {
    pub fn occurs_on(&self, date: (i32, u8, u8)) -> bool {
        let target = days_from_civil(date.0, date.1, date.2);
        let start = days_from_civil(self.date.0, self.date.1, self.date.2);
        if target < start {
            return false;
        }
        match self.repeat {
            RepeatRule::None => date == self.date,
            RepeatRule::Daily => true,
            RepeatRule::Weekly => {
                weekday_mon0(date.0, date.1, date.2)
                    == weekday_mon0(self.date.0, self.date.1, self.date.2)
            }
            RepeatRule::Monthly => date.2 == self.date.2.min(days_in_month(date.0, date.1)),
            RepeatRule::Yearly => {
                date.1 == self.date.1
                    && date.2 == self.date.2.min(days_in_month(date.0, date.1))
            }
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CalendarSubscription {
    pub id: String,
    pub name: String,
    pub url: String,
    pub color: u32,
    pub category: EventCategory,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub etag: Option<String>,
    #[serde(default)]
    pub last_modified: Option<String>,
}

fn default_true() -> bool {
    true
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct LocalStore {
    events: Vec<LocalEvent>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct RemoteCache {
    // sub_id -> parsed events
    by_sub: HashMap<String, Vec<ParsedIcsEvent>>,
}

#[derive(Clone, Debug)]
pub struct PanelCalendarState {
    pub view_year: i32,
    pub view_month: u8,
    pub selected: (i32, u8, u8),
    pub mode: CalendarMode,
}

impl Default for PanelCalendarState {
    fn default() -> Self {
        let today = today_local();
        Self {
            view_year: today.0,
            view_month: today.1,
            selected: today,
            mode: CalendarMode::Month,
        }
    }
}

/// Owned backing strings and slices used to construct a zero-copy `CalendarView`.
pub struct CalendarFrame {
    pub view_year: i32,
    pub view_month: u8,
    pub selected: (i32, u8, u8),
    pub selected_header: String,
    pub selected_lunar: String,
    pub mode: CalendarMode,
    pub week_starts_monday: bool,
    pub show_lunar: bool,
    pub weekdays: [&'static str; 7],
    pub grid_dates: [(i32, u8, u8); 42],
    pub lunar_labels: Vec<String>,
    pub day_meta: Vec<(bool, bool, bool, bool, bool, u16, [u32; 4], u8)>,
    pub event_items: Vec<RenderedEvent>,
    pub legend: Vec<(&'static str, u32)>,
    pub syncing: bool,
    pub has_subscriptions: bool,
}

#[derive(Clone, Debug)]
pub struct RenderedEvent {
    pub local_id: Option<String>,
    pub title: String,
    pub time_label: String,
    pub category_label: String,
    pub source_label: String,
    pub color: u32,
    pub completed: bool,
    pub readonly: bool,
    pub notes: String,
    pub location: String,
}

impl CalendarFrame {
    pub fn fill_buffers<'a>(
        &'a self,
        days_out: &mut Vec<CalendarDay<'a>>,
        events_out: &mut Vec<CalendarEventView<'a>>,
    ) {
        days_out.clear();
        for i in 0..42 {
            let (year, month, day) = self.grid_dates[i];
            let (in_month, is_today, is_selected, is_weekend, is_festival, count, colors, clen) =
                self.day_meta[i];
            days_out.push(CalendarDay {
                year,
                month,
                day,
                in_month,
                is_today,
                is_selected,
                is_weekend,
                lunar: self.lunar_labels.get(i).map_or("", String::as_str),
                is_festival,
                event_count: count,
                category_colors: colors,
                category_len: clen,
            });
        }
        events_out.clear();
        for (idx, ev) in self.event_items.iter().enumerate() {
            events_out.push(CalendarEventView {
                index: idx,
                title: &ev.title,
                time_label: &ev.time_label,
                category_label: &ev.category_label,
                source_label: &ev.source_label,
                color: ev.color,
                completed: ev.completed,
                readonly: ev.readonly,
            });
        }
    }

    pub fn view<'a>(
        &'a self,
        days: &'a [CalendarDay<'a>],
        events: &'a [CalendarEventView<'a>],
    ) -> CalendarView<'a> {
        CalendarView {
            view_year: self.view_year,
            view_month: self.view_month,
            selected_date: self.selected,
            selected_header: &self.selected_header,
            selected_lunar: &self.selected_lunar,
            mode: self.mode,
            week_starts_monday: self.week_starts_monday,
            show_lunar: self.show_lunar,
            weekdays: self.weekdays,
            days,
            events,
            category_legend: &self.legend,
            syncing: self.syncing,
            has_subscriptions: self.has_subscriptions,
        }
    }
}

pub struct CalendarService {
    root: PathBuf,
    loaded: bool,
    pub events: Vec<LocalEvent>,
    pub subscriptions: Vec<CalendarSubscription>,
    remote: HashMap<String, Vec<ParsedIcsEvent>>,
    pub syncing: bool,
}

impl CalendarService {
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            loaded: false,
            events: Vec::new(),
            subscriptions: Vec::new(),
            remote: HashMap::new(),
            syncing: false,
        }
    }

    pub fn ensure_loaded(&mut self) {
        if self.loaded {
            return;
        }
        self.loaded = true;
        if let Ok(raw) = std::fs::read(self.local_path())
            && let Ok(store) = serde_json::from_slice::<LocalStore>(&raw)
        {
            self.events = store.events;
        }
        if let Ok(Some(bytes)) = secret::read_sealed(&self.subs_path(), CALENDAR_ENTROPY)
            && let Ok(subs) = serde_json::from_slice::<Vec<CalendarSubscription>>(&bytes)
        {
            self.subscriptions = subs;
        }
        if let Ok(raw) = std::fs::read(self.cache_path())
            && let Ok(cache) = serde_json::from_slice::<RemoteCache>(&raw)
        {
            self.remote = cache.by_sub;
        }
    }

    fn local_path(&self) -> PathBuf {
        self.root.join("applets").join("calendar.json")
    }

    fn cache_path(&self) -> PathBuf {
        self.root.join("applets").join("calendar-cache.json")
    }

    fn subs_path(&self) -> PathBuf {
        self.root.join("credentials").join("calendar-subs.bin")
    }

    fn save_local(&self) {
        let store = LocalStore {
            events: self.events.clone(),
        };
        if let Ok(bytes) = serde_json::to_vec_pretty(&store) {
            let _ = atomic_write(&self.local_path(), &bytes);
        }
    }

    fn save_subs(&self) -> Result<(), String> {
        let bytes = serde_json::to_vec(&self.subscriptions).map_err(|e| e.to_string())?;
        secret::write_sealed(&self.subs_path(), CALENDAR_ENTROPY, &bytes)
    }

    fn save_cache(&self) {
        let cache = RemoteCache {
            by_sub: self.remote.clone(),
        };
        if let Ok(bytes) = serde_json::to_vec(&cache) {
            let _ = atomic_write(&self.cache_path(), &bytes);
        }
    }

    pub fn upsert_local(&mut self, event: LocalEvent) {
        self.ensure_loaded();
        if let Some(existing) = self.events.iter_mut().find(|e| e.id == event.id) {
            *existing = event;
        } else {
            self.events.push(event);
        }
        self.save_local();
    }

    pub fn delete_local(&mut self, id: &str) {
        self.ensure_loaded();
        self.events.retain(|e| e.id != id);
        self.save_local();
    }

    pub fn toggle_completed(&mut self, id: &str) -> bool {
        self.ensure_loaded();
        if let Some(ev) = self.events.iter_mut().find(|e| e.id == id) {
            ev.completed = !ev.completed;
            self.save_local();
            true
        } else {
            false
        }
    }

    pub fn add_subscription(&mut self, name: String, url: String) -> Result<(), String> {
        self.ensure_loaded();
        http::parse_url(&url)?;
        let lower = url.to_ascii_lowercase();
        let (color, category) = if lower.contains("google") {
            (0x34c78f, EventCategory::Synced)
        } else if lower.contains("outlook") || lower.contains("office365") || lower.contains("live.com") {
            (0x4b9bff, EventCategory::Synced)
        } else {
            (EventCategory::Synced.color(), EventCategory::Synced)
        };
        self.subscriptions.push(CalendarSubscription {
            id: format!("sub-{}", stamp()),
            name,
            url,
            color,
            category,
            enabled: true,
            etag: None,
            last_modified: None,
        });
        self.save_subs()
    }

    pub fn remove_subscription(&mut self, id: &str) -> Result<(), String> {
        self.ensure_loaded();
        self.subscriptions.retain(|s| s.id != id);
        self.remote.remove(id);
        self.save_cache();
        self.save_subs()
    }

    pub fn import_ics_file(&mut self, path: &Path) -> Result<usize, String> {
        self.ensure_loaded();
        let raw = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
        let parsed = ics::parse_ics(&raw);
        let mut added = 0;
        for item in parsed {
            let repeat = match item.rrule.as_ref().map(|r| r.freq) {
                Some(ics::IcsFreq::Daily) => RepeatRule::Daily,
                Some(ics::IcsFreq::Weekly) => RepeatRule::Weekly,
                Some(ics::IcsFreq::Monthly) => RepeatRule::Monthly,
                Some(ics::IcsFreq::Yearly) => RepeatRule::Yearly,
                None => RepeatRule::None,
            };
            let cat = EventCategory::from_hint(&item.category_hint, EventCategory::Personal);
            let id = format!("ics-{}-{}", stamp(), added);
            self.events.push(LocalEvent {
                id,
                title: item.summary,
                date: item.start_date,
                start_min: item.start_min,
                end_min: item.end_min,
                category: cat,
                notes: if item.location.is_empty() {
                    item.description
                } else if item.description.is_empty() {
                    item.location
                } else {
                    format!("{}\n{}", item.location, item.description)
                },
                completed: false,
                repeat,
            });
            added += 1;
        }
        if added > 0 {
            self.save_local();
        }
        Ok(added)
    }

    pub fn sync_now(&mut self, sink: Sink) {
        self.ensure_loaded();
        if self.syncing || self.subscriptions.iter().all(|s| !s.enabled) {
            return;
        }
        self.syncing = true;
        let subs = self.subscriptions.clone();
        thread::Builder::new()
            .name("sirius-cal-sync".into())
            .spawn(move || {
                let mut updates = Vec::new();
                let mut errors = Vec::new();
                for sub in subs.into_iter().filter(|s| s.enabled) {
                    let mut req = Request::get(&sub.url);
                    req.if_none_match = sub.etag.as_deref();
                    req.if_modified_since = sub.last_modified.as_deref();
                    req.timeout_ms = 12_000;
                    req.max_bytes = 6 * 1024 * 1024;
                    match http::get(&req) {
                        Ok(Response::NotModified) => {}
                        Ok(Response::Ok {
                            status,
                            body,
                            etag,
                            last_modified,
                        }) if (200..300).contains(&status) => {
                            let text = String::from_utf8_lossy(&body);
                            let events = ics::parse_ics(&text);
                            updates.push((sub.id, etag, last_modified, events));
                        }
                        Ok(Response::Ok { status, .. }) => {
                            errors.push(format!("{}: HTTP {status}", sub.name));
                        }
                        Err(e) => errors.push(format!("{}: {e}", sub.name)),
                    }
                }
                sink.send(Reply::Applet(AppletEvent::CalendarSynced {
                    updates,
                    errors,
                }));
            })
            .ok();
    }

    pub fn apply_sync(
        &mut self,
        updates: Vec<(String, Option<String>, Option<String>, Vec<ParsedIcsEvent>)>,
    ) {
        self.syncing = false;
        let mut changed_subs = false;
        let mut changed_cache = false;
        for (id, etag, lm, events) in updates {
            if let Some(sub) = self.subscriptions.iter_mut().find(|s| s.id == id) {
                if etag.is_some() {
                    sub.etag = etag;
                    changed_subs = true;
                }
                if lm.is_some() {
                    sub.last_modified = lm;
                    changed_subs = true;
                }
                self.remote.insert(id, events);
                changed_cache = true;
            }
        }
        if changed_cache {
            self.save_cache();
        }
        if changed_subs {
            let _ = self.save_subs();
        }
    }

    pub fn events_on(&self, date: (i32, u8, u8)) -> Vec<RenderedEvent> {
        let mut list = Vec::new();
        for ev in &self.events {
            if ev.occurs_on(date) {
                list.push((
                    ev.start_min.unwrap_or(0),
                    ev.start_min.is_some(),
                    RenderedEvent {
                        local_id: Some(ev.id.clone()),
                        title: ev.title.clone(),
                        time_label: format_time_span(ev.start_min, ev.end_min),
                        category_label: ev.category.label().to_owned(),
                        source_label: String::new(),
                        color: ev.category.color(),
                        completed: ev.completed,
                        readonly: false,
                        notes: ev.notes.clone(),
                        location: String::new(),
                    },
                ));
            }
        }
        for sub in &self.subscriptions {
            if !sub.enabled {
                continue;
            }
            let Some(items) = self.remote.get(&sub.id) else {
                continue;
            };
            for ev in items {
                if ev.occurs_on(date) {
                    let cat = EventCategory::from_hint(&ev.category_hint, sub.category);
                    let color = if cat == EventCategory::Synced {
                        sub.color
                    } else {
                        cat.color()
                    };
                    list.push((
                        ev.start_min.unwrap_or(0),
                        ev.start_min.is_some(),
                        RenderedEvent {
                            local_id: None,
                            title: ev.summary.clone(),
                            time_label: format_time_span(ev.start_min, ev.end_min),
                            category_label: cat.label().to_owned(),
                            source_label: sub.name.clone(),
                            color,
                            completed: false,
                            readonly: true,
                            notes: ev.description.clone(),
                            location: ev.location.clone(),
                        },
                    ));
                }
            }
        }
        // All-day events first, then chronological by start minute
        list.sort_by_key(|(min, timed, _)| (*timed, *min));
        list.into_iter().map(|(_, _, item)| item).collect()
    }

    pub fn build_frame(
        &mut self,
        state: &PanelCalendarState,
        week_starts_monday: bool,
        show_lunar: bool,
    ) -> CalendarFrame {
        self.ensure_loaded();
        let today = today_local();
        let grid_dates = lunar::month_grid(state.view_year, state.view_month, week_starts_monday);
        let mut lunar_labels = Vec::with_capacity(42);
        let mut day_meta = Vec::with_capacity(42);

        for &d in &grid_dates {
            let in_month = d.0 == state.view_year && d.1 == state.view_month;
            let is_today = d == today;
            let is_selected = d == state.selected;
            let wd = weekday_mon0(d.0, d.1, d.2);
            let is_weekend = wd >= 5;
            let li = if show_lunar {
                lunar::lunar_info(d.0, d.1, d.2)
            } else {
                lunar::LunarInfo::default()
            };
            lunar_labels.push(li.short_label);

            // Summarize event count & distinct category colors for quick glanceability
            let mut count = 0u16;
            let mut colors = [0u32; 4];
            let mut clen = 0u8;
            let mut push_color = |rgb: u32| {
                count = count.saturating_add(1);
                if (clen as usize) < 4 && !colors[..clen as usize].contains(&rgb) {
                    colors[clen as usize] = rgb;
                    clen += 1;
                }
            };
            for ev in &self.events {
                if ev.occurs_on(d) {
                    push_color(ev.category.color());
                }
            }
            for sub in &self.subscriptions {
                if !sub.enabled {
                    continue;
                }
                if let Some(items) = self.remote.get(&sub.id) {
                    for ev in items {
                        if ev.occurs_on(d) {
                            let cat = EventCategory::from_hint(&ev.category_hint, sub.category);
                            let rgb = if cat == EventCategory::Synced {
                                sub.color
                            } else {
                                cat.color()
                            };
                            push_color(rgb);
                        }
                    }
                }
            }
            day_meta.push((
                in_month,
                is_today,
                is_selected,
                is_weekend,
                li.is_festival,
                count,
                colors,
                clen,
            ));
        }

        let sel_lunar = if show_lunar {
            lunar::lunar_info(state.selected.0, state.selected.1, state.selected.2).full_label
        } else {
            String::new()
        };
        let event_items = self.events_on(state.selected);
        let legend = EventCategory::LEGEND_ALL
            .iter()
            .filter(|&&c| c != EventCategory::Synced || !self.subscriptions.is_empty())
            .map(|&c| (c.label(), c.color()))
            .collect();

        CalendarFrame {
            view_year: state.view_year,
            view_month: state.view_month,
            selected: state.selected,
            selected_header: lunar::format_selected_header(
                state.selected.0,
                state.selected.1,
                state.selected.2,
            ),
            selected_lunar: sel_lunar,
            mode: state.mode,
            week_starts_monday,
            show_lunar,
            weekdays: lunar::weekday_names(week_starts_monday),
            grid_dates,
            lunar_labels,
            day_meta,
            event_items,
            legend,
            syncing: self.syncing,
            has_subscriptions: !self.subscriptions.is_empty(),
        }
    }
}

fn atomic_write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, bytes).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        e.to_string()
    })
}

pub fn format_time_span(start: Option<u16>, end: Option<u16>) -> String {
    match (start, end) {
        (None, _) => tr("全天").to_owned(),
        (Some(s), Some(e)) if e > s => {
            format!("{:02}:{:02}–{:02}:{:02}", s / 60, s % 60, e / 60, e % 60)
        }
        (Some(s), _) => format!("{:02}:{:02}", s / 60, s % 60),
    }
}

fn parse_date_input(raw: &str) -> Option<(i32, u8, u8)> {
    let mut parts = raw.trim().split(['-', '/', '.']);
    let y: i32 = parts.next()?.parse().ok()?;
    let m: u8 = parts.next()?.parse().ok()?;
    let d: u8 = parts.next()?.parse().ok()?;
    if parts.next().is_some() || !valid_date(y, m, d) {
        return None;
    }
    Some((y, m, d))
}

fn parse_hm(raw: &str) -> Option<u16> {
    let (h, m) = raw.trim().split_once([':', '：'])?;
    let hh: u16 = h.trim().parse().ok()?;
    let mm: u16 = m.trim().parse().ok()?;
    (hh < 24 && mm < 60).then_some(hh * 60 + mm)
}

fn parse_time_input(raw: &str) -> Result<(Option<u16>, Option<u16>), String> {
    let s = raw.trim();
    if s.is_empty() {
        return Ok((None, None));
    }
    if let Some((a, b)) = s.split_once(['-', '–', '~']) {
        let start = parse_hm(a).ok_or_else(|| tr("时间格式无效，请使用 HH:MM 或 HH:MM-HH:MM。").to_owned())?;
        let end = parse_hm(b).ok_or_else(|| tr("时间格式无效，请使用 HH:MM 或 HH:MM-HH:MM。").to_owned())?;
        if end < start {
            return Err(tr("时间格式无效，请使用 HH:MM 或 HH:MM-HH:MM。").into());
        }
        Ok((Some(start), Some(end)))
    } else {
        let start = parse_hm(s).ok_or_else(|| tr("时间格式无效，请使用 HH:MM 或 HH:MM-HH:MM。").to_owned())?;
        Ok((Some(start), None))
    }
}

pub enum DialogOutcome {
    Save(LocalEvent),
    Delete(String),
    Cancel,
}

/// Native Win32 DPI-aware modal form to create or edit a local calendar event.
pub fn edit_event_dialog(existing: Option<&LocalEvent>, default_date: (i32, u8, u8)) -> DialogOutcome {
    let heading = if existing.is_some() {
        tr("编辑日程")
    } else {
        tr("添加日程…")
    };
    let Ok(mut form) = Form::new(heading, 460, 410) else {
        return DialogOutcome::Cancel;
    };

    let init_title = existing.map_or("", |e| e.title.as_str());
    let init_date = existing.map_or(default_date, |e| e.date);
    let date_str = format!("{:04}-{:02}-{:02}", init_date.0, init_date.1, init_date.2);
    let time_str = existing
        .and_then(|e| {
            e.start_min.map(|s| match e.end_min {
                Some(end) if end > s => {
                    format!("{:02}:{:02}-{:02}:{:02}", s / 60, s % 60, end / 60, end % 60)
                }
                _ => format!("{:02}:{:02}", s / 60, s % 60),
            })
        })
        .unwrap_or_default();
    let init_notes = existing.map_or("", |e| e.notes.as_str());

    form.label(tr("标题"), [18, 14, 410, 20]);
    let title_edit = form.control(
        w!("EDIT"),
        init_title,
        101,
        WS_BORDER | WS_TABSTOP | ES_AUTOHSCROLL as u32,
        [18, 36, 408, 28],
    );

    form.label(tr("日期（YYYY-MM-DD）"), [18, 74, 195, 20]);
    let date_edit = form.control(
        w!("EDIT"),
        &date_str,
        102,
        WS_BORDER | WS_TABSTOP | ES_AUTOHSCROLL as u32,
        [18, 96, 192, 28],
    );

    form.label(tr("时间（如 09:30-10:30，留空全天）"), [222, 74, 210, 20]);
    let time_edit = form.control(
        w!("EDIT"),
        &time_str,
        103,
        WS_BORDER | WS_TABSTOP | ES_AUTOHSCROLL as u32,
        [222, 96, 204, 28],
    );

    form.label(tr("分类"), [18, 134, 195, 20]);
    let cat_combo = form.control(
        w!("COMBOBOX"),
        "",
        104,
        WS_TABSTOP | CBS_DROPDOWNLIST as u32 | WS_VSCROLL,
        [18, 156, 192, 160],
    );
    let init_cat = existing.map_or(EventCategory::Work, |e| e.category);
    let cat_idx = EventCategory::LOCAL_ALL
        .iter()
        .position(|&c| c == init_cat)
        .unwrap_or(0);
    unsafe {
        for cat in EventCategory::LOCAL_ALL {
            SendMessageW(cat_combo, CB_ADDSTRING, 0, wide(cat.label()).as_ptr() as _);
        }
        SendMessageW(cat_combo, CB_SETCURSEL, cat_idx, 0);
    }

    form.label(tr("重复"), [222, 134, 204, 20]);
    let rep_combo = form.control(
        w!("COMBOBOX"),
        "",
        105,
        WS_TABSTOP | CBS_DROPDOWNLIST as u32 | WS_VSCROLL,
        [222, 156, 204, 160],
    );
    let init_rep = existing.map_or(RepeatRule::None, |e| e.repeat);
    let rep_idx = RepeatRule::ALL
        .iter()
        .position(|&r| r == init_rep)
        .unwrap_or(0);
    unsafe {
        for rep in RepeatRule::ALL {
            SendMessageW(rep_combo, CB_ADDSTRING, 0, wide(rep.label()).as_ptr() as _);
        }
        SendMessageW(rep_combo, CB_SETCURSEL, rep_idx, 0);
    }

    form.label(tr("备注"), [18, 196, 408, 20]);
    let notes_edit = form.control(
        w!("EDIT"),
        &init_notes.replace('\n', "\r\n"),
        106,
        WS_BORDER | WS_TABSTOP | WS_VSCROLL | (ES_MULTILINE | ES_AUTOVSCROLL) as u32,
        [18, 218, 408, 74],
    );

    if existing.is_some() {
        form.button(3, tr("删除"), [18, 310, 96, 34]);
    }
    form.button(1, tr("保存"), [222, 310, 98, 34]);
    form.button(2, tr("取消"), [328, 310, 98, 34]);
    form.show();

    let read_edit = |h: HWND| unsafe {
        let len = GetWindowTextLengthW(h).clamp(0, 4096) as usize;
        let mut buf = vec![0u16; len + 1];
        let n = GetWindowTextW(h, buf.as_mut_ptr(), (len + 1) as i32);
        String::from_utf16_lossy(&buf[..n.max(0) as usize])
    };

    unsafe {
        SetFocus(title_edit);
        SendMessageW(title_edit, 0xB1, 0, -1);
        let mut msg = MSG::default();
        loop {
            if GetMessageW(&mut msg, NONE, 0, 0) <= 0 {
                PostQuitMessage(0);
                return DialogOutcome::Cancel;
            }
            let mut done = 0usize;
            if msg.message == WM_KEYDOWN && msg.wParam == VK_ESCAPE as usize {
                done = 2;
            } else if msg.message == WM_KEYDOWN
                && msg.wParam == VK_RETURN as usize
                && msg.hwnd != notes_edit
            {
                done = 1;
            } else if IsDialogMessageW(form.h, &msg) == 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            while let Some(e) = win::pop() {
                if e.0 != form.h {
                    continue;
                }
                if e.1 == WM_CLOSE {
                    done = 2;
                } else if e.1 == WM_COMMAND && matches!(e.2 & 0xffff, 1..=3) {
                    done = e.2 & 0xffff;
                }
            }
            match done {
                2 => return DialogOutcome::Cancel,
                3 => {
                    if let Some(ev) = existing {
                        return DialogOutcome::Delete(ev.id.clone());
                    }
                }
                1 => {
                    let title = read_edit(title_edit).trim().to_owned();
                    if title.is_empty() {
                        SetFocus(title_edit);
                        continue;
                    }
                    let Some(date) = parse_date_input(&read_edit(date_edit)) else {
                        error(tr("日期格式无效，请使用 YYYY-MM-DD。"));
                        SetFocus(date_edit);
                        continue;
                    };
                    let (start_min, end_min) = match parse_time_input(&read_edit(time_edit)) {
                        Ok(v) => v,
                        Err(e) => {
                            error(&e);
                            SetFocus(time_edit);
                            continue;
                        }
                    };
                    let ci = (SendMessageW(cat_combo, CB_GETCURSEL, 0, 0) as usize)
                        .min(EventCategory::LOCAL_ALL.len() - 1);
                    let ri = (SendMessageW(rep_combo, CB_GETCURSEL, 0, 0) as usize)
                        .min(RepeatRule::ALL.len() - 1);
                    let notes = read_edit(notes_edit).replace("\r\n", "\n").trim().to_owned();
                    let event = LocalEvent {
                        id: existing
                            .map(|e| e.id.clone())
                            .unwrap_or_else(|| format!("evt-{}", stamp())),
                        title,
                        date,
                        start_min,
                        end_min,
                        category: EventCategory::LOCAL_ALL[ci],
                        notes,
                        completed: existing.is_some_and(|e| e.completed),
                        repeat: RepeatRule::ALL[ri],
                    };
                    return DialogOutcome::Save(event);
                }
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_events_recurrence_and_category_density_frame_work() {
        let temp = tempfile::tempdir().unwrap();
        let mut svc = CalendarService::new(temp.path().to_path_buf());
        svc.upsert_local(LocalEvent {
            id: "1".into(),
            title: "站会".into(),
            date: (2026, 12, 22),
            start_min: Some(9 * 60 + 30),
            end_min: Some(10 * 60),
            category: EventCategory::Meeting,
            notes: String::new(),
            completed: false,
            repeat: RepeatRule::Weekly,
        });
        svc.upsert_local(LocalEvent {
            id: "2".into(),
            title: "交付版本".into(),
            date: (2026, 12, 22),
            start_min: None,
            end_min: None,
            category: EventCategory::Important,
            notes: String::new(),
            completed: false,
            repeat: RepeatRule::None,
        });
        let state = PanelCalendarState {
            view_year: 2026,
            view_month: 12,
            selected: (2026, 12, 22),
            mode: CalendarMode::Month,
        };
        let frame = svc.build_frame(&state, true, true);
        assert_eq!(frame.event_items.len(), 2);
        // All-day event sorts before timed event
        assert_eq!(frame.event_items[0].title, "交付版本");
        assert_eq!(frame.event_items[1].title, "站会");
        // Next Tuesday (Dec 29) inherits weekly meeting
        assert_eq!(svc.events_on((2026, 12, 29)).len(), 1);
        // Reload from disk preserves local events
        let mut reloaded = CalendarService::new(temp.path().to_path_buf());
        reloaded.ensure_loaded();
        assert_eq!(reloaded.events_on((2026, 12, 22)).len(), 2);
    }

    #[test]
    fn parses_time_and_date_inputs() {
        assert_eq!(parse_date_input("2026-12-22"), Some((2026, 12, 22)));
        assert_eq!(parse_date_input("2026-02-29"), None);
        assert_eq!(parse_time_input("").unwrap(), (None, None));
        assert_eq!(
            parse_time_input("09:30-10:45").unwrap(),
            (Some(570), Some(645))
        );
        assert!(parse_time_input("14:00-13:00").is_err());
    }
}
