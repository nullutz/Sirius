use crate::{jobs::Sink, model::*, win::*};
use sirius_core::Rect;
use sirius_render::{
    Component, Hit, Icon, Item, Layout, Renderer, View, WidgetTarget, header_height,
};
use sirius_shell::{DropRegistration, Icons};
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    time::Instant,
};

mod backdrop;
#[cfg(test)]
mod recovery;
mod submitted;

/// Only shorten the rendered label. Selection, filtering and Shell actions
/// continue to use the indexed name and path.
pub(super) fn icon_label(name: &str, is_dir: bool) -> &str {
    if !is_dir
        && let Some((stem, suffix)) = name.rsplit_once('.')
        && !stem.is_empty()
        && !suffix.is_empty()
    {
        stem
    } else {
        name
    }
}

pub(super) fn same_item(old: &Row, new: &Row) -> bool {
    old.missing == new.missing
        && old.desktop == new.desktop
        && old.entry.path == new.entry.path
        && match (&old.entry.id, &new.entry.id) {
            (Some(a), Some(b)) => a == b,
            (None, None) => old.entry == new.entry,
            _ => false,
        }
}

fn retain_selection(selected: &mut HashSet<PathBuf>, old: &[Row], new: &[Row]) {
    if selected.is_empty() {
        return;
    }
    let mut previous = HashMap::with_capacity(selected.len());
    for row in old {
        let path = &row.entry.path;
        if selected.contains(path) {
            previous
                .entry(path)
                .and_modify(|value| *value = None)
                .or_insert(Some(row));
        }
    }
    selected.clear();
    for row in new {
        let path = &row.entry.path;
        if previous
            .remove(path)
            .flatten()
            .is_some_and(|item| same_item(item, row))
        {
            selected.insert(path.clone());
        } else {
            selected.remove(path);
        }
    }
}

fn focus_after_refresh(previous: &Row, rows: &[Row], filtered: &[usize]) -> Option<usize> {
    filtered.iter().position(|&i| same_item(previous, &rows[i]))
}

fn widget_identity(kind: &Kind, (index, item): WidgetTarget) -> Option<(&str, &str)> {
    let Kind::Widget(data) = kind else {
        return None;
    };
    match (data.get(index)?, item) {
        (Component::Checklist { items }, Some(i)) => {
            let task = items.get(i)?;
            Some((&task.id, &task.text))
        }
        (Component::ActionButton { label, action_id }, None) => Some((action_id, label)),
        _ => None,
    }
}

fn file_drop(h: HWND, id: Id, sink: Sink) -> Option<DropRegistration> {
    sirius_shell::register_drop_at(native(h), move |paths, point| {
        sink.dropped(id, paths, point)
    })
    .ok()
}

fn accepts_files(kind: &Kind) -> bool {
    matches!(kind, Kind::Builtin(_) | Kind::Virtual)
}

/// Index into all rows, before the dragged entries are taken out. A filtered
/// view and the underlying group can have very different indices.
pub(super) struct DropLocation {
    pub index: Option<usize>,
    pub marker: Option<[i32; 4]>,
}

#[test]
#[ignore = "Uses real OLE registration on a hidden, non-input test desktop"]
fn only_pin_targets_accept_ole_drops() -> Result<(), String> {
    crate::isolated::IsolatedDesktop::create()?.run(|| {
        let temp = tempfile::tempdir().map_err(|e| e.to_string())?;
        let workspace = Workspace::default();
        let mut cfg = Panel {
            kind: Kind::Folder(temp.path().to_owned()),
            ..Default::default()
        };
        let mut panel = Canvas::hidden_test_panel(&cfg)?;
        let vacant = || sirius_shell::register_drop(native(panel.h), |_| {}).is_ok();
        assert!(vacant());
        let rect = Rect {
            x: 0,
            y: 0,
            w: 360,
            h: 240,
        };
        for (kind, accepts) in [
            (Kind::Virtual, true),
            (Kind::Folder(temp.path().to_owned()), false),
            (Kind::Widget(vec![]), false),
            (workspace.panels[0].kind.clone(), true),
        ] {
            cfg.kind = kind;
            panel.update(&cfg, &workspace, rect, false, 96);
            assert_eq!(panel.registration.is_some(), accepts);
            assert_eq!(
                sirius_shell::register_drop(native(panel.h), |_| {}).is_err(),
                accepts
            );
        }
        Ok(())
    })
}

/// Keep scroll input separate from the offset used to draw and hit-test the
/// current frame. Windows may deliver several wheel events before WM_PAINT.
#[derive(Default)]
struct Wheel {
    next: Option<i32>,
    remainder: i32,
    pointer: Option<(i32, i32)>,
    last_motion: Option<Instant>,
    prior_motion: Option<Instant>,
    clocked: bool,
    refresh_pending: bool,
}
impl Wheel {
    // Only batch packets arriving well inside the last refresh period.
    // Keep the first input and ordinary wheel notches on the immediate path.
    fn dense(&self, now: Instant, hz: f64) -> bool {
        let Some(last) = self.last_motion.filter(|_| hz.is_finite() && hz >= 30.) else {
            return false;
        };
        let gap = now.saturating_duration_since(last).as_secs_f64() * hz;
        // 240 Hz packets on a 180 Hz display straddle the 3/4-period
        // threshold. Use two intervals when near the boundary, but exclude
        // packets queued together and never delay a full-period movement.
        gap < 0.75
            || (gap < 1.
                && self.prior_motion.is_some_and(|prior| {
                    let preceding = last.saturating_duration_since(prior).as_secs_f64() * hz;
                    preceding >= 0.5 && gap + preceding < 1.6
                }))
    }
    fn note_motion(&mut self, now: Instant, hz: f64) -> bool {
        let dense = self.dense(now, hz);
        // Include packets merged into the pending offset. No subpixel packet
        // before the first visible movement should delay the initial paint.
        if self.next.is_some() {
            self.prior_motion = self.last_motion.replace(now);
        }
        dense
    }

    /// Accumulate in units of 1/120 physical pixel. Clamp before rounding so
    /// extra motion against an edge never delays a reversal.
    fn queue(&mut self, scroll: i32, row: i32, max: i32, delta: i16) -> bool {
        const UNIT: i64 = WHEEL_DELTA as i64;
        let position = i64::from(self.next.unwrap_or(scroll)) * UNIT + i64::from(self.remainder);
        let desired =
            (position - i64::from(delta) * i64::from(row)).clamp(0, i64::from(max) * UNIT);
        let pixels = (desired + UNIT / 2) / UNIT;
        self.remainder = (desired - pixels * UNIT) as i32;
        let invalidate = self.next.is_none() && pixels as i32 != scroll;
        self.next = (pixels as i32 != scroll).then_some(pixels as i32);
        invalidate
    }
}

pub struct LiveMedia {
    pub snapshot: crate::applets::media::MediaSnapshot,
    pub lyrics: crate::applets::lyrics::ParsedLyrics,
    pub pos_ms: u64,
    pub angle_deg: f32,
    pub notice: String,
}

pub struct Canvas {
    pub h: HWND,
    pub rect: Rect,
    pub dpi: u32,
    pub shown: bool,
    diagnostic: bool,
    pub renderer: Renderer,
    backdrop: backdrop::Backdrop,
    pub(crate) paints: u64,
    pub(super) icon_updates: sirius_shell::IconUpdates,
    pub(super) refresh_blink: bool,
    // Opt-in test observation of the exact images handed to the renderer.
    // Weak references must not pin payloads against LRU eviction.
    #[cfg(test)]
    pub(super) frame_icons: Option<Vec<(usize, std::sync::Weak<sirius_shell::Icon>)>>,
    submitted: submitted::Submitted,
    pub cfg: Panel,
    // Scale the latest committed Shell images during slider previews. Requesting
    // each intermediate resolution would flood the thumbnail worker.
    image_size: u32,
    // Actual Shell request sizes, newest first. Keep a few across successive
    // DPI or committed size changes while the asynchronous helper catches up.
    recent_pixels: Vec<u32>,
    pub locked: bool,
    pub theme: Render,
    pub rows: Vec<Row>,
    filtered: Vec<usize>,
    pub status: String,
    pub search: String,
    pub searching: bool,
    pub selected: HashSet<PathBuf>,
    pub focus: Option<usize>,
    // The fixed endpoint while Shift moves the focus through filtered rows.
    range_anchor: Option<usize>,
    pub widget_focus: Option<WidgetTarget>,
    pub widget_revision: u64,
    pub marquee: Option<[i32; 4]>,
    pub(super) drag_origin: bool,
    pub scroll: i32,
    // Repeated navigation keys build on the requested offset. Pointer hits
    // still use the previous offset until the new position has been painted.
    scroll_origin: Option<i32>,
    wheel: Wheel,
    pub hover: Option<Hit>,
    pub editor: Option<crate::rename::Editor>,
    pub failed: bool,
    /// One more foreground-checked attempt after a failed Shell restoration.
    pub(super) retry_desktop: bool,
    reflow: sirius_render::Reflow,
    held_frame: std::sync::Weak<()>,
    pub animating: bool,
    resizing: bool,
    start_scroll: i32,
    // Pin the visible Shell images for this gesture. LRU pressure as more
    // rows enter the viewport must not replace earlier icons with placeholders.
    resize_icons: HashMap<usize, std::sync::Arc<sirius_shell::Icon>>,
    registration: Option<DropRegistration>,
    drop_sink: Sink,
    pub live_media: Option<LiveMedia>,
    pub media_scrub: Option<u16>,
    pub live_calendar: Option<crate::applets::calendar::CalendarFrame>,
}
impl Canvas {
    pub(crate) fn frosted_applied(&self) -> bool {
        self.backdrop.active()
    }

    pub(crate) fn refresh_backdrop(&mut self) {
        self.backdrop.invalidate();
    }

    pub fn create(cfg: &Panel, sink: Sink, diagnostic: bool) -> Result<Self, String> {
        Self::create_window(PANEL, cfg, sink, diagnostic)
    }
    pub(crate) fn isolated_display(&mut self, enable: bool) {
        debug_assert!(!self.shown);
        self.diagnostic = !enable;
    }
    #[cfg(test)]
    pub fn hidden_test_panel(cfg: &Panel) -> Result<Self, String> {
        let (sink, _) = Sink::new(NONE);
        Self::create_window(windows_sys::core::w!("STATIC"), cfg, sink, true)
    }
    fn create_window(
        class: *const u16,
        cfg: &Panel,
        sink: Sink,
        diagnostic: bool,
    ) -> Result<Self, String> {
        let h = window(
            class,
            WS_POPUP | WS_CLIPCHILDREN,
            WS_EX_TOOLWINDOW | WS_EX_LAYERED,
        )?;
        let id = cfg.id;
        unsafe {
            SetWindowTextW(h, wide(cfg.display_title()).as_ptr());
        }
        let registration = if accepts_files(&cfg.kind) {
            file_drop(h, id, sink.clone())
        } else {
            None
        };
        Ok(Self {
            h,
            rect: Rect::default(),
            dpi: 96,
            shown: false,
            diagnostic,
            renderer: Renderer::default(),
            backdrop: backdrop::Backdrop::default(),
            paints: 0,
            icon_updates: Default::default(),
            refresh_blink: false,
            #[cfg(test)]
            frame_icons: None,
            submitted: submitted::Submitted::default(),
            cfg: cfg.clone(),
            image_size: cfg.icon_size,
            recent_pixels: Vec::new(),
            locked: false,
            theme: Render::default(),
            rows: vec![],
            filtered: vec![],
            status: String::new(),
            search: String::new(),
            searching: false,
            selected: HashSet::new(),
            focus: None,
            range_anchor: None,
            widget_focus: None,
            widget_revision: 0,
            marquee: None,
            drag_origin: false,
            scroll: 0,
            scroll_origin: None,
            wheel: Wheel::default(),
            hover: None,
            editor: None,
            failed: false,
            retry_desktop: false,
            reflow: Default::default(),
            held_frame: std::sync::Weak::new(),
            animating: false,
            resizing: false,
            start_scroll: 0,
            resize_icons: HashMap::new(),
            registration,
            drop_sink: sink,
            live_media: None,
            media_scrub: None,
            live_calendar: None,
        })
    }
    pub fn update(&mut self, cfg: &Panel, s: &Workspace, rect: Rect, show: bool, dpi: u32) {
        // Synchronization also runs after edits to other panels, background
        // scans and menu integration. Leave unrelated layered windows alone.
        let redraw = show
            && (!self.shown
                || self.failed
                || self.rect != rect
                || self.dpi != dpi
                || self.image_size != cfg.icon_size
                || self.cfg != *cfg
                || self.locked != (cfg.locked || s.locked)
                || self.theme != s.render);
        let widget = matches!(cfg.kind, Kind::Widget(_));
        let custom = cfg.is_custom();
        let kind_changed = self.cfg.kind != cfg.kind;
        let changes_drop_target = accepts_files(&self.cfg.kind) != accepts_files(&cfg.kind);
        if kind_changed && (!widget || !self.is_widget()) {
            // Remapping a folder, importing or switching workspaces can reuse
            // an HWND and panel ID. Old rows must stop accepting input now,
            // before the asynchronous scan for the new source returns.
            self.end_reflow();
            self.changing_rows();
            self.recent_pixels.clear();
            self.rows.clear();
            self.filtered.clear();
            self.clear_selection();
            self.status.clear();
            self.search.clear();
            self.searching = false;
            self.marquee = None;
            self.hover = None;
            self.editor = None;
            self.scroll = 0;
            if changes_drop_target {
                self.registration = if accepts_files(&cfg.kind) {
                    file_drop(self.h, cfg.id, self.drop_sink.clone())
                } else {
                    None
                };
            }
        }
        if (widget || self.is_widget()) && kind_changed {
            self.widget_revision = self.widget_revision.wrapping_add(1);
            self.hover = None;
            self.widget_focus = self.widget_focus.filter(|&t| {
                widget_identity(&cfg.kind, t)
                    .is_some_and(|key| widget_identity(&self.cfg.kind, t) == Some(key))
            });
        }
        if !show {
            self.submitted = submitted::Submitted::default();
            self.retry_desktop = false;
        }
        if !show || cfg.collapsed {
            self.widget_focus = None;
        }
        if self.cfg.title != cfg.title {
            // A different transaction (for example undo or import) now owns
            // this title. Never overwrite it with a stale edit.
            self.editor = None;
            unsafe {
                SetWindowTextW(self.h, wide(cfg.display_title()).as_ptr());
            }
        }
        self.image_size = cfg.icon_size;
        if !show
            || kind_changed
            || self.cfg.list != cfg.list
            || self.cfg.icon_size != cfg.icon_size
            || self.cfg.collapsed != cfg.collapsed
        {
            self.scroll_origin = None;
            self.cancel_wheel();
            self.end_reflow();
            self.hover = None;
        }
        self.cfg = cfg.clone();
        self.locked = cfg.locked || s.locked;
        // Hidden windows never paint. A now-empty automatic category would
        // otherwise keep textures and filenames from its last populated frame.
        if !show {
            if self.theme.hardware_acceleration != s.render.hardware_acceleration
                || (!s.render.hardware_acceleration && self.renderer.hardware())
            {
                self.renderer = Renderer::default();
            } else if kind_changed || cfg.collapsed || (!custom && self.rows.is_empty()) {
                self.renderer.release_surfaces();
            }
            self.icon_updates.clear();
            self.failed = false;
        }
        self.theme = s.render.clone();
        self.position(rect, dpi, false);
        if !show && self.shown {
            self.backdrop.sync(self.h, &self.theme, false);
            if let Some(editor) = &self.editor {
                editor.blur();
            }
            if !self.diagnostic {
                unsafe {
                    ShowWindow(self.h, SW_HIDE);
                }
            }
        }
        self.shown = show;
        if redraw {
            repaint(self.h);
        }
    }
    /// The workspace stores intended visibility. Show Desktop and other
    /// shell transitions can independently hide or minimize a tool window.
    pub fn reachable(&self) -> bool {
        if !self.shown || self.failed {
            return false;
        }
        if self.diagnostic {
            // Headless diagnostics don't expose HWNDs on the input desktop.
            return true;
        }
        let mut rect = RECT::default();
        unsafe {
            if IsWindowVisible(self.h) == 0
                || IsIconic(self.h) != 0
                || GetWindowRect(self.h, &mut rect) == 0
                || rect.left >= rect.right
                || rect.top >= rect.bottom
            {
                return false;
            }
            rect.bottom = rect
                .bottom
                .min(rect.top.saturating_add(header_height(self.dpi)));
            !MonitorFromRect(&rect, MONITOR_DEFAULTTONULL).is_null()
        }
    }
    /// True when the window is still visibly shown and unminimized, but its
    /// title bar no longer intersects any active monitor (e.g. a monitor was
    /// just powered off before display topology settled).
    pub fn off_monitor(&self) -> bool {
        if !self.shown || self.failed || self.diagnostic {
            return false;
        }
        let mut rect = RECT::default();
        unsafe {
            if IsWindowVisible(self.h) == 0
                || IsIconic(self.h) != 0
                || GetWindowRect(self.h, &mut rect) == 0
                || rect.left >= rect.right
                || rect.top >= rect.bottom
            {
                return false;
            }
            rect.bottom = rect
                .bottom
                .min(rect.top.saturating_add(header_height(self.dpi)));
            MonitorFromRect(&rect, MONITOR_DEFAULTTONULL).is_null()
        }
    }
    /// Only a user-initiated recall raises panels. Keep them non-topmost,
    /// leave the active application focused and never expose hidden panels.
    pub fn raise_on_recall(&self) {
        if !self.diagnostic && self.shown && !self.failed {
            unsafe {
                SetWindowPos(
                    self.h,
                    HWND_TOP,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
                );
            }
        }
    }
    /// Populate both layers before exposing the window. A restore can change
    /// the native bounds without any change to the stored workspace rectangle.
    pub fn reveal(&mut self, icons: &Icons) -> Result<(), String> {
        // A normal sync or explicit user retry supersedes any queued repair.
        self.retry_desktop = false;
        if !self.shown {
            return Ok(());
        }
        if !self.diagnostic && unsafe { IsIconic(self.h) } != 0 {
            unsafe {
                ShowWindow(self.h, SW_SHOWNOACTIVATE);
            }
        }
        self.renderer.invalidate_layer();
        self.paint_frame(icons)?;
        if !self.diagnostic {
            // UpdateLayeredWindow already supplied the exact (possibly
            // collapsed) size. Reassert the origin without stretching it.
            let ok = unsafe {
                SetWindowPos(
                    self.h,
                    NONE,
                    self.rect.x,
                    self.rect.y,
                    0,
                    0,
                    SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOSIZE | SWP_SHOWWINDOW,
                )
            };
            if ok == 0 {
                let error = std::io::Error::last_os_error();
                self.failed = true;
                unsafe {
                    ShowWindow(self.h, SW_HIDE);
                }
                return Err(error.to_string());
            }
        }
        Ok(())
    }
    pub fn position(&mut self, r: Rect, dpi: u32, drag: bool) {
        let changed = self.dpi != dpi || self.rect.w != r.w || self.rect.h != r.h;
        let moved = self.rect.x != r.x || self.rect.y != r.y || self.rect.w == 0;
        // A previous transition describes physical pixels in the old viewport.
        // Only a live resize computes a new transition before the next paint.
        if changed && !self.resizing && !self.reflow.bounds().is_empty() {
            self.end_reflow();
        }
        if changed || moved {
            self.scroll_origin = None;
            self.cancel_wheel();
            self.hover = None;
        }
        self.dpi = dpi;
        self.rect = r;
        // Resizing a WS_EX_LAYERED HWND here exposes an empty/stretched layer
        // while waiting for WM_PAINT. Move only. UpdateLayeredWindow publishes
        // the new dimensions together with the already rendered frame.
        if moved {
            unsafe {
                SetWindowPos(
                    self.h,
                    NONE,
                    r.x,
                    r.y,
                    0,
                    0,
                    SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOSIZE | SWP_NOREDRAW,
                );
            }
        }
        if self.editor.is_some() {
            let field = self.layout().title_editor;
            if let Some(editor) = &mut self.editor {
                editor.align(field, dpi);
            }
        }
        if changed && !drag {
            repaint(self.h);
        }
    }
    pub fn begin_resize(&mut self) {
        self.end_reflow();
        self.start_scroll = self.scroll;
        self.resizing = true;
        self.reflow.start(&self.layout());
    }
    pub fn end_reflow(&mut self) {
        self.reflow.clear();
        self.held_frame = std::sync::Weak::new();
        self.animating = false;
        self.resizing = false;
        self.renderer.release_resize_mask();
        self.resize_icons.clear();
    }
    /// Stop ticking, but keep the last submitted tiles available to queued
    /// input. A marquee holds these tiles until release or cancellation.
    pub fn pause_reflow(&mut self) {
        self.animating = false;
        self.hover = None;
        repaint(self.h);
    }
    /// A press can outlive several repaints. Its owner is the gesture, so
    /// cancellation, hiding and switching workspaces cannot latch a hold.
    pub(super) fn hold_reflow(&mut self) -> Option<std::sync::Arc<()>> {
        if self.reflow.bounds().is_empty() || self.resizing {
            return None;
        }
        self.pause_reflow();
        let hold = std::sync::Arc::new(());
        self.held_frame = std::sync::Arc::downgrade(&hold);
        Some(hold)
    }
    pub fn finish_resize(&mut self, commit: bool) {
        if !commit {
            self.scroll = self.start_scroll;
            self.end_reflow();
        } else {
            self.advance();
            self.resizing = false;
            self.renderer.release_resize_mask();
            if !self.animating {
                self.end_reflow();
            }
        }
    }
    pub fn advance(&mut self) {
        self.advance_at(Instant::now());
    }
    pub(super) fn advance_at(&mut self, now: Instant) {
        if !self.resizing && !self.animating {
            return;
        }
        let mut layout = self.layout();
        if self.resizing {
            let anchored = self.reflow.anchored_scroll(&layout);
            if self.scroll != anchored {
                self.scroll = anchored;
                layout = self.layout();
            }
        }
        self.animating =
            !self.theme.low_power && !self.cfg.list && self.reflow.update(&layout, now);
        if !self.animating && !self.resizing {
            self.end_reflow();
        }
        // The grid can move under a stationary pointer without WM_MOUSEMOVE.
        // A button press or a geometry change clears the old client point.
        self.hover = self
            .wheel
            .pointer
            .map(|(x, y)| layout.hit_with_reflow(x, y, self.reflow.bounds()));
    }
    pub fn replace(&mut self, rows: Vec<Row>, status: &str) {
        if self.is_custom() {
            return;
        }
        // A duplicate watcher update must not clear pending wheel input, a
        // selection anchor, hover, or an in-flight animation. Entry equality
        // deliberately omits the transient cloud/association icon policy.
        // Batch scans can append to a stable prefix during a burst. Keep
        // both a queued offset and any subpixel remainder in that case.
        let same_len = self.rows.len() == rows.len();
        let appending = self.rows.len() < rows.len()
            && (self.wheel.next.is_some() || self.wheel.remainder != 0);
        let same_prefix = (same_len || appending)
            && self.rows.iter().zip(&rows).all(|(a, b)| {
                a.pinned == b.pinned
                    && a.assigned == b.assigned
                    && a.missing == b.missing
                    && a.desktop == b.desktop
                    && (std::sync::Arc::ptr_eq(&a.entry, &b.entry)
                        || (a.entry.type_icon_only == b.entry.type_icon_only && a.entry == b.entry))
            });
        if same_len && same_prefix {
            if self.status != status {
                self.status = status.into();
                // Dropping the status bar enlarges the viewport. Keep the
                // clamped offset if the next scan brings the bar back.
                // A pending scroll commits its own offset after painting.
                if status.is_empty()
                    && !self.cfg.collapsed
                    && self.scroll_origin.is_none()
                    && self.wheel.next.is_none()
                {
                    let offset = self.layout().scroll;
                    if self.scroll != offset {
                        self.scroll = offset;
                        self.hover = None;
                    }
                }
                if self.shown {
                    repaint(self.h);
                }
            }
            return;
        }
        self.changing_rows();
        if self.animating && !self.resizing {
            self.end_reflow();
        }
        let focus = self.focus.and_then(|i| self.row(i)).cloned();
        let anchor = self.range_anchor.and_then(|i| self.row(i)).cloned();
        retain_selection(&mut self.selected, &self.rows, &rows);
        self.rows = rows;
        self.status = status.into();
        self.rebuild_filter(same_prefix);
        // A rescan can reorder rows or replace a path. Never keep a range
        // endpoint by its old index if the original item disappeared.
        let locate = |row: &Row| focus_after_refresh(row, &self.rows, &self.filtered);
        self.focus = focus.as_ref().and_then(locate);
        self.range_anchor = self.focus.and(anchor.as_ref()).and_then(locate);
    }
    pub fn filter(&mut self) {
        self.rebuild_filter(false);
    }
    fn rebuild_filter(&mut self, preserve_wheel: bool) {
        self.changing_rows();
        self.scroll_origin = None;
        if !preserve_wheel {
            self.cancel_wheel();
        }
        self.end_reflow();
        self.hover = None;
        let needle = self.search.to_lowercase();
        self.filtered = self
            .rows
            .iter()
            .enumerate()
            .filter(|(_, row)| needle.is_empty() || row.entry.name.to_lowercase().contains(&needle))
            .map(|(i, _)| i)
            .collect();
        self.focus = None;
        self.range_anchor = None;
        self.scroll = self.layout().scroll;
        if self.shown {
            repaint(self.h);
        }
    }
    pub fn len(&self) -> usize {
        self.filtered.len()
    }
    pub fn row(&self, i: usize) -> Option<&Row> {
        self.filtered.get(i).and_then(|&n| self.rows.get(n))
    }
    pub fn selected_entries(&self) -> Vec<std::sync::Arc<sirius_index::Entry>> {
        // A missing pinned file and its replacement can share a path. A drag on
        // the missing row must never pass the replacement to an outside target.
        let missing: HashSet<_> = self
            .rows
            .iter()
            .filter(|r| r.missing)
            .map(|r| &r.entry.path)
            .collect();
        if self.selected.iter().any(|path| missing.contains(path)) {
            return Vec::new();
        }
        self.filtered
            .iter()
            .map(|&n| &self.rows[n])
            .filter(|row| self.selected.contains(&row.entry.path))
            .map(|row| row.entry.clone())
            .collect()
    }
    pub fn clear_selection(&mut self) {
        self.selected.clear();
        self.focus = None;
        self.range_anchor = None;
    }
    pub fn select(&mut self, i: usize, extend: bool, toggle: bool) {
        if i >= self.len() {
            return;
        }
        if !toggle {
            self.selected.clear();
        }
        let a = if extend {
            self.range_anchor.or(self.focus).unwrap_or(i)
        } else {
            i
        };
        self.range_anchor = extend.then_some(a);
        for j in a.min(i)..=a.max(i) {
            let path = self.rows[self.filtered[j]].entry.path.clone();
            if toggle && !extend && self.selected.remove(&path) {
                continue;
            }
            self.selected.insert(path);
        }
        self.focus = Some(i);
        repaint(self.h);
    }
    pub fn select_all(&mut self) {
        self.range_anchor = None;
        self.selected = self
            .filtered
            .iter()
            .map(|&i| self.rows[i].entry.path.clone())
            .collect();
        repaint(self.h);
    }
    pub fn select_rect(&mut self, rect: [i32; 4]) {
        self.range_anchor = None;
        self.marquee = Some(rect);
        self.selected = self
            .pointer_layout()
            .intersecting_with_reflow(rect, self.reflow.bounds())
            .iter()
            .filter_map(|&i| self.row(i).map(|r| r.entry.path.clone()))
            .collect();
        repaint(self.h);
    }
    pub fn navigate(&mut self, key: u16) {
        self.navigate_with_shift(key, crate::win::key(VK_SHIFT));
    }
    pub(super) fn navigate_with_shift(&mut self, key: u16, extend: bool) {
        if self.len() == 0 {
            return;
        }
        let l = self.layout();
        let n = self.focus.unwrap_or(0);
        let step = l.columns;
        let target = match key {
            VK_HOME => 0,
            VK_END => self.len() - 1,
            VK_LEFT => n.saturating_sub(1),
            VK_RIGHT => n + 1,
            VK_UP => n.saturating_sub(step),
            VK_DOWN => n + step,
            VK_PRIOR => n.saturating_sub(l.visible().len()),
            VK_NEXT => n + l.visible().len(),
            _ => return,
        }
        .min(self.len() - 1);
        self.scroll_to(l.ensure_visible(target));
        self.select(target, extend, false);
    }
    pub fn is_widget(&self) -> bool {
        matches!(self.cfg.kind, Kind::Widget(_))
    }
    pub fn is_media(&self) -> bool {
        matches!(self.cfg.kind, Kind::MediaPlayer(_))
    }
    pub fn is_calendar(&self) -> bool {
        matches!(self.cfg.kind, Kind::Calendar(_))
    }
    pub fn is_custom(&self) -> bool {
        self.cfg.is_custom()
    }
    fn fill_applet_buffers<'a>(
        &'a self,
        media_lyrics: &mut Vec<&'a str>,
        cal_days: &mut Vec<sirius_render::CalendarDay<'a>>,
        cal_events: &mut Vec<sirius_render::CalendarEventView<'a>>,
    ) -> Option<usize> {
        let mut lyric_current = None;
        if let Kind::MediaPlayer(cfg) = &self.cfg.kind
            && cfg.show_lyrics
            && let Some(live) = &self.live_media
        {
            let pos_ms = self.effective_media_pos_ms(live);
            lyric_current = live.lyrics.fill_window(pos_ms, media_lyrics);
        }
        if matches!(self.cfg.kind, Kind::Calendar(_))
            && let Some(frame) = &self.live_calendar
        {
            frame.fill_buffers(cal_days, cal_events);
        }
        lyric_current
    }
    fn effective_media_pos_ms(&self, live: &LiveMedia) -> u64 {
        if let Some(permille) = self.media_scrub
            && live.snapshot.duration_ms > 0
        {
            (live.snapshot.duration_ms as u128 * u128::from(permille.min(1000)) / 1000) as u64
        } else {
            live.pos_ms
        }
    }
    fn build_media_view<'a>(
        &'a self,
        lyric_lines: &'a [&'a str],
        lyric_current: Option<usize>,
    ) -> Option<sirius_render::MediaView<'a>> {
        let Kind::MediaPlayer(cfg) = &self.cfg.kind else {
            return None;
        };
        if let Some(live) = &self.live_media {
            let artwork = live
                .snapshot
                .artwork
                .as_ref()
                .map(|(w, h, px)| Icon::cached(*w, *h, px));
            let backdrop_artwork = live
                .snapshot
                .backdrop_artwork
                .as_ref()
                .map(|(w, h, px)| Icon::cached(*w, *h, px));
            let pos_ms = self.effective_media_pos_ms(live);
            Some(sirius_render::MediaView {
                title: &live.snapshot.title,
                artist: &live.snapshot.artist,
                album: &live.snapshot.album,
                source: &live.snapshot.source_name,
                sources_count: live.snapshot.available_sources.len(),
                playing: live.snapshot.playing,
                has_session: live.snapshot.has_session,
                vinyl_angle_deg: live.angle_deg,
                artwork,
                backdrop_artwork,
                position_ms: pos_ms,
                duration_ms: live.snapshot.duration_ms,
                can_seek: live.snapshot.can_seek,
                scrubbing: self.media_scrub.is_some(),
                notice: &live.notice,
                show_lyrics: cfg.show_lyrics,
                lyric_lines,
                lyric_current,
                can_prev: live.snapshot.can_prev,
                can_next: live.snapshot.can_next,
                can_toggle: live.snapshot.can_toggle,
            })
        } else {
            Some(sirius_render::MediaView {
                show_lyrics: cfg.show_lyrics,
                ..Default::default()
            })
        }
    }
    fn build_view<'a>(
        &'a self,
        scroll_override: Option<i32>,
        media_lyrics: &'a [&'a str],
        lyric_current: Option<usize>,
        cal_days: &'a [sirius_render::CalendarDay<'a>],
        cal_events: &'a [sirius_render::CalendarEventView<'a>],
    ) -> View<'a> {
        let calendar = if matches!(self.cfg.kind, Kind::Calendar(_)) {
            self.live_calendar
                .as_ref()
                .map(|frame| frame.view(cal_days, cal_events))
        } else {
            None
        };
        View {
            width: self.rect.w,
            height: if self.cfg.collapsed {
                header_height(self.dpi)
            } else {
                self.rect.h
            },
            dpi: self.dpi,
            title: self.cfg.display_title(),
            search: &self.search,
            searching: self.searching,
            status: sirius_i18n::t(&self.status),
            widget: if let Kind::Widget(data) = &self.cfg.kind {
                Some(data)
            } else {
                None
            },
            widget_focus: self.widget_focus,
            media: self.build_media_view(media_lyrics, lyric_current),
            calendar,
            total_items: self.len(),
            scroll: scroll_override.unwrap_or(self.scroll),
            list: self.cfg.list,
            collapsed: self.cfg.collapsed,
            locked: self.locked,
            dark: self.theme.dark,
            accent: self.cfg.accent,
            opacity: if self.theme.low_power {
                255
            } else {
                self.cfg.opacity
            },
            radius: self.cfg.radius,
            icon_size: self.cfg.icon_size,
            marquee: self.marquee,
            dragging_selection: self.drag_origin,
            hover: self.hover,
            focused: self.focus,
            refresh_blink: self.refresh_blink,
            ..Default::default()
        }
    }
    pub fn layout(&self) -> Layout {
        let mut media_lyrics = Vec::new();
        let mut cal_days = Vec::new();
        let mut cal_events = Vec::new();
        let lyric_cur = self.fill_applet_buffers(&mut media_lyrics, &mut cal_days, &mut cal_events);
        self.build_view(None, &media_lyrics, lyric_cur, &cal_days, &cal_events)
            .layout()
    }
    fn pointer_layout(&self) -> Layout {
        let mut media_lyrics = Vec::new();
        let mut cal_days = Vec::new();
        let mut cal_events = Vec::new();
        let lyric_cur = self.fill_applet_buffers(&mut media_lyrics, &mut cal_days, &mut cal_events);
        self.build_view(
            Some(self.scroll_origin.unwrap_or(self.scroll)),
            &media_lyrics,
            lyric_cur,
            &cal_days,
            &cal_events,
        )
        .layout()
    }
    pub fn hit(&self, x: i32, y: i32) -> Hit {
        if self.failed || !self.shown {
            return Hit::Body;
        }
        self.pointer_layout()
            .hit_with_reflow(x, y, self.reflow.bounds())
    }
    pub(super) fn icon_bounds(&self, index: usize) -> Option<[i32; 4]> {
        let layout = self.pointer_layout();
        let tile = layout.tile_bounds(index, self.reflow.bounds())?;
        Some(layout.icon_bounds(tile, self.cfg.list, self.dpi))
    }

    /// Use the already visible Shell image, including any previous DPI size
    /// used during reflow. A cold lookup queues work outside the input thread.
    pub(super) fn drag_icon(
        &self,
        icons: &Icons,
        index: usize,
    ) -> Option<std::sync::Arc<sirius_shell::Icon>> {
        if let Some(image) = self.resize_icons.get(&index) {
            return Some(image.clone());
        }
        let entry = &self.row(index)?.entry;
        let pixels = (self.image_size * self.dpi / 96).clamp(16, 192);
        let revision = entry.icon_revision();
        icons.get(&entry.path, pixels, revision).or_else(|| {
            icons.cached_sizes_tracked(
                &entry.path,
                &self.recent_pixels,
                revision,
                &mut Default::default(),
            )
        })
    }
    pub(super) fn drop_at(&self, mut point: POINT) -> Option<DropLocation> {
        if !self.shown
            || self.failed
            || !accepts_files(&self.cfg.kind)
            || unsafe { ScreenToClient(self.h, &mut point) } == 0
        {
            return None;
        }
        let (x, y) = (point.x, point.y);
        if !(0..self.rect.w).contains(&x)
            || !(0..self.rect.h).contains(&y)
            || !self.current_target(x, y, self.hit(x, y))
        {
            return None;
        }
        self.insertion_at(x, y)
    }
    pub(super) fn insertion_at(&self, x: i32, y: i32) -> Option<DropLocation> {
        let layout = self.pointer_layout();
        let bounds = self.reflow.bounds();
        let hit = layout.hit_with_reflow(x, y, bounds);
        let Hit::Item(i) = hit else {
            // The panel itself, including empty tiles, accepts an append.
            return Some(DropLocation {
                index: None,
                marker: None,
            });
        };
        let [left, top, right, bottom] = layout.tile_bounds(i, bounds)?;
        let half = ((self.dpi as i32 + 48) / 96).max(1);
        let (after, marker) = if self.cfg.list {
            let after = y >= top + (bottom - top) / 2;
            let edge = if after { bottom - half } else { top + half };
            (after, [left, edge - half, right, edge + half])
        } else {
            let after = x >= left + (right - left) / 2;
            let edge = if after { right - half } else { left + half };
            (after, [edge - half, top, edge + half, bottom])
        };
        Some(DropLocation {
            index: Some(*self.filtered.get(i)? + usize::from(after)),
            marker: Some(marker),
        })
    }
    pub fn scroll_to(&mut self, offset: i32) {
        self.cancel_wheel();
        if self.scroll != offset {
            self.scroll_origin.get_or_insert(self.scroll);
            self.scroll = offset;
            self.hover = None;
        }
    }
    pub fn cancel_pending_scroll(&mut self) {
        self.cancel_wheel();
        if let Some(old) = self.scroll_origin.take() {
            self.scroll = old;
        }
    }
    pub fn cancel_wheel(&mut self) {
        self.flush_wheel_refresh();
        self.wheel = Wheel::default();
    }
    pub fn repaint_with_scroll(&mut self) {
        // The pending frame will use the latest pointer and icon cache.
        // A separate WM_PAINT would consume its scroll early, bypassing
        // the compositor clock during fast input.
        if self.wheel.next.is_some() {
            self.wheel.refresh_pending = true;
        } else {
            repaint(self.h);
        }
    }
    fn flush_wheel_refresh(&mut self) {
        // Reversing before the tick or pressing a button can cancel the
        // scroll entirely. Hover and icon updates still need a frame.
        if std::mem::take(&mut self.wheel.refresh_pending) && self.shown {
            repaint(self.h);
        }
    }
    pub fn wheel_pointer(&mut self, point: Option<(i32, i32)>) {
        self.wheel.pointer = point;
        if point.is_none() {
            // Keep a pending whole-pixel movement when the pointer leaves.
            self.wheel.remainder = 0;
            self.wheel.last_motion = None;
            self.wheel.prior_motion = None;
            self.release_wheel_frame();
        }
    }
    pub fn release_wheel_frame(&mut self) {
        if std::mem::take(&mut self.wheel.clocked) && self.wheel.next.is_some() {
            self.request_wheel_paint();
        }
    }
    pub fn wheel_ready(&self) -> bool {
        self.wheel.next.is_some() && !self.wheel.clocked
    }

    // Generated WM_PAINT can starve indefinitely behind posted notifications.
    // The first whole-pixel change queues one turn after existing input. Any
    // later packets still update the same offset. An intervening paint, click
    // or hide makes the queued turn a no-op.
    fn request_wheel_paint(&self) {
        if unsafe { PostMessageW(self.h, WHEEL_PAINT, 0, 0) } == 0 {
            repaint(self.h);
        }
    }

    /// Return true only when the caller needs to request a compositor tick.
    pub fn scroll_wheel(&mut self, delta: i16, pointer: Option<(i32, i32)>, hz: f64) -> bool {
        if !self.shown || self.cfg.collapsed || delta == 0 {
            return false;
        }
        let layout = self.layout();
        self.wheel.pointer = pointer;
        let first = self
            .wheel
            .queue(layout.scroll, layout.row_height, layout.max_scroll, delta);
        // A slow paint must not reclassify the next ordinary notch as a burst.
        let dense = self.wheel.note_motion(Instant::now(), hz);
        if self.wheel.next.is_none() {
            self.flush_wheel_refresh();
        }
        if !first {
            return false;
        }
        if !self.animating && dense {
            self.wheel.clocked = true;
            return true;
        }
        self.wheel.clocked = false;
        self.request_wheel_paint();
        false
    }
    pub fn paint(&mut self, icons: &Icons) -> Result<(), String> {
        if !self.shown {
            return Ok(());
        }
        if self.failed {
            return self.reveal(icons);
        }
        self.paint_frame(icons)
    }
    fn paint_frame(&mut self, icons: &Icons) -> Result<(), String> {
        self.paints = self.paints.wrapping_add(1);
        let pending = self.wheel.next;
        let settle = !self.reflow.bounds().is_empty()
            && (pending.is_some()
                || (!self.animating
                    && !self.resizing
                    && self.held_frame.strong_count() == 0
                    && self.marquee.is_none()));
        // Temporarily move the renderer out, so the view only borrows immutable UI state.
        let mut renderer = std::mem::take(&mut self.renderer);
        let mut pinned = std::mem::take(&mut self.resize_icons);
        let mut updates = std::mem::take(&mut self.icon_updates);
        updates.clear();
        let pixels = (self.image_size * self.dpi / 96).clamp(16, 192);
        if !self.cfg.collapsed
            && !self.filtered.is_empty()
            && self.recent_pixels.first() != Some(&pixels)
        {
            self.recent_pixels.retain(|&size| size != pixels);
            self.recent_pixels.truncate(7);
            self.recent_pixels.insert(0, pixels);
        }
        let (result, layout, hover, frame_icons) = {
            let mut media_lyrics = Vec::new();
            let mut cal_days = Vec::new();
            let mut cal_events = Vec::new();
            let lyric_cur =
                self.fill_applet_buffers(&mut media_lyrics, &mut cal_days, &mut cal_events);
            let mut view =
                self.build_view(pending, &media_lyrics, lyric_cur, &cal_days, &cal_events);
            if self.editor.is_some() {
                view.title = "";
                if view.hover == Some(Hit::TitleText) {
                    view.hover = None;
                }
            }
            if pending.is_some() {
                view.widget_focus = None;
            }
            let layout = view.layout();
            if pending.is_some() || self.scroll_origin.is_some() {
                view.hover = self.wheel.pointer.map(|(x, y)| layout.hit(x, y));
            }
            let hover = view.hover;
            let range = layout.visible();
            view.scroll = layout.scroll;
            if !settle {
                view.reflow = self.reflow.bounds();
            }
            let indices = if view.reflow.is_empty() {
                range.clone().collect::<Vec<_>>()
            } else {
                view.reflow.iter().map(|(index, _)| *index).collect()
            };
            let images: Vec<_> = indices
                .iter()
                .copied()
                .map(|i| {
                    if !settle && let Some(image) = pinned.get(&i) {
                        return Some(image.clone());
                    }
                    let row = self.row(i)?;
                    if row.missing {
                        return None;
                    }
                    let revision = row.entry.icon_revision();
                    let image = icons
                        .get_tracked(&row.entry.path, pixels, revision, &mut updates)
                        .or_else(|| {
                            icons.cached_sizes_tracked(
                                &row.entry.path,
                                self.recent_pixels.get(1..)?,
                                revision,
                                &mut updates,
                            )
                        })?;
                    if (self.resizing || self.animating) && pinned.len() < 256 {
                        pinned.insert(i, image.clone());
                    }
                    Some(image)
                })
                .collect();
            #[cfg(test)]
            let frame_icons = self.frame_icons.as_ref().map(|_| {
                indices
                    .iter()
                    .copied()
                    .zip(images.iter().map(|icon| {
                        icon.as_ref()
                            .map(std::sync::Arc::downgrade)
                            .unwrap_or_default()
                    }))
                    .collect()
            });
            #[cfg(not(test))]
            let frame_icons = ();
            let items: Vec<_> = indices
                .into_iter()
                .zip(images.iter())
                .filter_map(|(i, photo)| {
                    let row = self.row(i)?;
                    Some(Item {
                        name: icon_label(&row.entry.name, row.entry.is_dir),
                        selected: self.selected.contains(&row.entry.path),
                        missing: row.missing,
                        pinned: row.pinned,
                        icon: photo
                            .as_ref()
                            .map(|p| Icon::cached(p.width, p.height, &p.pixels)),
                    })
                })
                .collect();
            view.items_offset = range.start;
            view.items = &items;
            let result = renderer.paint(native(self.h), &view, self.theme.hardware_acceleration);
            (result, layout, hover, frame_icons)
        };
        #[cfg(not(test))]
        let _ = frame_icons;
        if !self.resizing {
            renderer.release_resize_mask();
        }
        self.resize_icons = pinned;
        self.icon_updates = updates;
        self.renderer = renderer;
        self.failed = result.is_err();
        self.backdrop.sync(
            self.h,
            &self.theme,
            self.shown && !self.failed && self.renderer.hardware(),
        );
        if result.is_ok() {
            #[cfg(test)]
            {
                self.frame_icons = frame_icons;
            }
            self.retry_desktop = false;
            if settle {
                self.end_reflow();
            }
            if self.scroll_origin.take().is_some() || pending.is_some() {
                self.scroll = layout.scroll;
                self.hover = hover;
            }
            if pending.is_some() {
                self.widget_focus = None;
                self.wheel.next = None;
                self.wheel.clocked = false;
                self.wheel.refresh_pending = false;
            }
            self.submitted(layout);
        } else if !self.diagnostic {
            // Keep requested visibility for settings/retry, but never expose
            // an uninitialized HWND or an old frame with new hit targets.
            unsafe {
                ShowWindow(self.h, SW_HIDE);
            }
        }
        result.map_err(|e| e.to_string())
    }
}
impl Drop for Canvas {
    fn drop(&mut self) {
        drop(self.editor.take());
        drop(self.registration.take());
        drop(std::mem::take(&mut self.renderer));
        unsafe {
            DestroyWindow(self.h);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sirius_index::Entry;
    use std::sync::Arc;

    #[test]
    fn icon_labels_hide_only_the_final_file_extension() {
        for (name, expected) in [
            ("文档.pdf", "文档"),
            ("Editor 6.4.1.LNK", "Editor 6.4.1"),
            ("工具.exe.lnk", "工具.exe"),
            ("数据.tar.gz", "数据.tar"),
            ("README", "README"),
            (".gitignore", ".gitignore"),
            ("name.", "name."),
        ] {
            assert_eq!(icon_label(name, false), expected);
            assert_eq!(icon_label(name, true), name);
        }
    }

    #[test]
    fn dense_wheel_follows_the_output_without_delaying_the_first_packet() {
        use std::time::Duration;
        let mut wheel = Wheel::default();
        let now = Instant::now();
        assert!(!wheel.dense(now, 60.));
        wheel.last_motion = Some(now);
        for hz in [60., 120., 144., 165., 240.] {
            let period = Duration::from_secs_f64(1. / hz);
            assert!(wheel.dense(now + period / 2, hz));
            assert!(!wheel.dense(now + period, hz));
        }
        let at = now + Duration::from_millis(6);
        assert!(wheel.dense(at, 60.));
        assert!(!wheel.dense(at, 144.));
        for hz in [0., 1., f64::NAN, f64::INFINITY] {
            assert!(!wheel.dense(now, hz));
        }
    }

    #[test]
    fn dense_stream_does_not_toggle_across_jittery_packets() {
        use std::time::Duration;
        let mut wheel = Wheel::default();
        let start = Instant::now();
        let mut scroll = 0;
        // 240 Hz input on a 180 Hz display, with alternating +/- 0.4 ms
        // scheduling jitter. Never hold a regular 180 Hz packet afterwards.
        for i in 0..18 {
            let when = start + Duration::from_micros(i * 4167 + (i % 2) * 400);
            assert!(wheel.queue(scroll, 73, 2000, -5));
            let clocked = wheel.note_motion(when, 180.);
            if i >= 2 {
                assert!(clocked, "unexpected immediate packet {i}");
            }
            scroll = wheel.next.take().unwrap();
        }
        let last = wheel.last_motion.unwrap();
        for i in 1..=4 {
            assert!(wheel.queue(scroll, 73, 2000, -5));
            assert!(!wheel.note_motion(last + Duration::from_micros(i * 5556), 180.));
            scroll = wheel.next.take().unwrap();
        }
    }

    #[test]
    fn ordinary_wheel_input_recovers_immediately_after_a_late_paint() {
        use std::time::Duration;
        let mut wheel = Wheel::default();
        let start = Instant::now();
        assert!(!wheel.queue(0, 36, 200, -1));
        assert!(!wheel.note_motion(start, 60.));
        assert!(wheel.queue(0, 36, 200, -1));
        assert!(!wheel.note_motion(start + Duration::from_millis(1), 60.));
        // Another event in the same pending frame still counts toward cadence.
        assert!(!wheel.queue(0, 36, 200, -30));
        assert!(wheel.note_motion(start + Duration::from_millis(7), 60.));
        let scroll = wheel.next.take().unwrap();
        assert!(wheel.queue(scroll, 36, 200, -30));
        assert!(wheel.note_motion(start + Duration::from_millis(17), 60.));
        // The queued frame finishes just before the next 60 Hz movement.
        let scroll = wheel.next.take().unwrap();
        assert!(wheel.queue(scroll, 36, 200, -120));
        assert!(!wheel.note_motion(start + Duration::from_micros(33_667), 60.));
    }

    #[test]
    fn pending_wheel_survives_leaving_but_not_clicking_or_hiding() {
        let mut p = Canvas::hidden_test_panel(&Panel::default()).unwrap();
        p.shown = true;
        p.wheel.next = Some(24);
        p.wheel.clocked = true;
        p.wheel.remainder = 4;
        p.wheel_pointer(None);
        assert!(!p.wheel.clocked);
        assert_eq!(p.wheel.next, Some(24));
        assert_eq!(p.wheel.remainder, 0);
        p.wheel.clocked = true;
        p.cancel_pending_scroll();
        p.release_wheel_frame();
        assert!(!p.wheel.clocked);
        assert_eq!(p.wheel.next, None);
        assert_eq!(p.scroll, 0);
        p.shown = false;
        assert!(!p.scroll_wheel(-120, None, 60.));
        assert!(p.wheel.next.is_none());
    }

    #[test]
    fn fractional_wheel_is_independent_of_packet_size_and_paint_frequency() {
        for height in [24, 36, 44, 73, 96, 104, 133, 200] {
            for packet in [1i16, 2, 3, 4, 5, 6, 8, 10, 12, 15, 20, 24, 30, 40, 60, 120] {
                for paint_each in [true, false] {
                    let mut wheel = Wheel::default();
                    let mut scroll = 0;
                    for direction in [-1, 1] {
                        let mut invalidations = 0;
                        for _ in 0..120 / packet {
                            if wheel.queue(scroll, height, 4000, packet * direction) {
                                invalidations += 1;
                            }
                            if paint_each {
                                scroll = wheel.next.take().unwrap_or(scroll);
                            }
                        }
                        scroll = wheel.next.take().unwrap_or(scroll);
                        assert_eq!(scroll, if direction < 0 { height } else { 0 });
                        assert_eq!(wheel.remainder, 0);
                        if !paint_each {
                            assert_eq!(invalidations, 1);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn wheel_clamps_before_reversing_and_handles_large_signed_packets() {
        let mut wheel = Wheel::default();
        assert!(!wheel.queue(0, 73, 300, i16::MAX));
        assert!(wheel.queue(0, 73, 300, i16::MIN));
        assert_eq!(wheel.next, Some(300));
        assert!(!wheel.queue(0, 73, 300, 1));
        assert_eq!(wheel.next, Some(299));
        wheel.queue(0, 73, 300, -1);
        assert_eq!(wheel.next, Some(300));
        wheel.queue(0, 73, 300, 720);
        assert_eq!(wheel.next, None);
        assert_eq!(wheel.remainder, 0);
        assert!(!wheel.queue(0, 36, 0, -120));
        assert!(wheel.queue(i32::MAX - 1, 1064, i32::MAX, i16::MIN));
        assert_eq!(wheel.next, Some(i32::MAX));
    }

    pub(super) fn row(name: &str, id: &str) -> Row {
        Row {
            entry: Arc::new(Entry {
                path: PathBuf::from(name),
                name: name.into(),
                id: Some(id.into()),
                is_dir: false,
                size: 1,
                modified: 1,
                type_icon_only: false,
                path_bound: false,
            }),
            missing: false,
            assigned: false,
            pinned: false,
            desktop: true,
        }
    }
    #[test]
    fn matching_scan_restoring_status_does_not_jump_back_to_old_scroll_limit() {
        let mut p = Canvas::hidden_test_panel(&Panel::default()).unwrap();
        p.rect = Rect {
            w: 330,
            h: 274,
            ..Default::default()
        };
        p.shown = true;
        let rows: Vec<_> = (0..60)
            .map(|i| row(&format!("file-{i}"), &i.to_string()))
            .collect();
        p.replace(rows.clone(), "读取中");
        let old_bottom = p.layout().max_scroll;
        p.scroll = old_bottom;
        p.replace(rows.clone(), "");
        let bottom = p.layout().scroll;
        assert!(bottom > 0 && bottom < old_bottom);
        p.replace(rows, "读取中");
        assert_eq!(p.layout().scroll, bottom);
    }

    #[test]
    fn matching_scan_preserves_in_flight_scroll_but_updates_placeholder_safety() {
        let mut p = Canvas::hidden_test_panel(&Panel::default()).unwrap();
        p.rect = Rect {
            w: 330,
            h: 274,
            ..Default::default()
        };
        p.shown = true;
        let files = || {
            (0..60)
                .map(|i| row(&format!("file-{i}"), &i.to_string()))
                .collect()
        };
        p.replace(files(), "");
        p.hover = Some(Hit::Item(0));
        p.scroll_wheel(-40, Some((28, 74)), 60.);
        let next = p.wheel.next;
        assert!(next.is_some());
        p.replace(files(), "");
        assert_eq!(p.wheel.next, next);
        assert_eq!(p.hover, Some(Hit::Item(0)));
        p.replace(files(), "读取中");
        assert_eq!(p.wheel.next, next);
        assert_eq!(p.status, "读取中");
        p.replace(files(), "");
        assert_eq!(p.wheel.next, next);
        assert_eq!(p.hover, Some(Hit::Item(0)));
        let mut offline = p.rows.clone();
        Arc::make_mut(&mut offline[0].entry).type_icon_only = true;
        p.replace(offline, "");
        assert!(p.row(0).unwrap().entry.type_icon_only);
        assert!(p.wheel.next.is_none());
        let mut rows = p.rows.clone();
        rows[0].desktop = false;
        p.replace(rows, "");
        assert!(!p.rows[0].desktop);
        for field in ["assigned", "pinned", "missing"] {
            let mut rows = p.rows.clone();
            match field {
                "assigned" => rows[0].assigned = true,
                "pinned" => rows[0].pinned = true,
                _ => rows[0].missing = true,
            }
            p.replace(rows, "");
        }
        assert!(p.rows[0].assigned && p.rows[0].pinned && p.rows[0].missing);
    }

    #[test]
    fn focus_and_selection_follow_the_item_and_reject_a_replacement() {
        let old = vec![row("b.exe", "1")];
        let new = vec![row("a.exe", "2"), old[0].clone()];
        let mut selected = HashSet::from([old[0].entry.path.clone()]);
        retain_selection(&mut selected, &old, &new);
        assert_eq!(selected.len(), 1);
        assert_eq!(focus_after_refresh(&old[0], &new, &[0, 1]), Some(1));
        assert_eq!(focus_after_refresh(&old[0], &new, &[1]), Some(0));
        let replaced = vec![row("b.exe", "3")];
        retain_selection(&mut selected, &new, &replaced);
        assert!(selected.is_empty());
        assert_eq!(focus_after_refresh(&old[0], &replaced, &[0]), None);
    }
}
