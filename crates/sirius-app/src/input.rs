use super::*;
use sirius_core::Rect;
use sirius_render::{Hit, WidgetTarget};
use windows::Win32::System::SystemServices::MK_RBUTTON;
mod alignment;
#[cfg(test)]
pub(crate) use alignment::snap_distance;
mod drag_image;
mod file_drag;
#[cfg(test)]
mod frame_tests;
mod geometry;
use geometry::footprint;
#[derive(Clone, Copy, PartialEq, Eq)]
enum TitleClick {
    None,
    Rename,
    Collapse,
}

#[derive(PartialEq)]
enum Gesture {
    TitlePress,
    Move,
    Resize,
    Select,
    Files(PressedFile),
    Widget(WidgetTarget, u64),
    Media(sirius_render::MediaHit),
    MediaScrub(u16),
    Calendar(sirius_render::CalendarHit),
    Scroll,
}

impl Gesture {
    fn widget_release(&self, panel: &Canvas, x: i32, y: i32) -> Option<WidgetTarget> {
        let Self::Widget(target, revision) = self else {
            return None;
        };
        (panel.shown
            && panel.widget_revision == *revision
            && panel.hit(x, y) == Hit::Widget(*target))
        .then_some(*target)
    }

    fn media_release(&self, panel: &Canvas, x: i32, y: i32) -> Option<sirius_render::MediaHit> {
        if !panel.shown {
            return None;
        }
        match self {
            Self::MediaScrub(permille) => Some(sirius_render::MediaHit::Progress(
                panel.layout().media_progress_permille(x).unwrap_or(*permille),
            )),
            Self::Media(initial) => match panel.hit(x, y) {
                Hit::Media(b) if *initial == b => Some(b),
                _ => None,
            },
            _ => None,
        }
    }

    fn calendar_release(
        &self,
        panel: &Canvas,
        x: i32,
        y: i32,
    ) -> Option<sirius_render::CalendarHit> {
        let Self::Calendar(initial) = self else {
            return None;
        };
        (panel.shown && panel.hit(x, y) == Hit::Calendar(*initial)).then_some(*initial)
    }
}

fn widget_key(panel: &mut Canvas, vk: u16, reverse: bool) {
    if panel.cfg.collapsed {
        return;
    }
    let layout = panel.layout();
    let [_, top, _, bottom] = layout.viewport();
    let mut scroll = layout.scroll;
    let mut focus = None;
    match vk {
        VK_ESCAPE => {}
        VK_HOME => scroll = 0,
        VK_END => scroll = layout.max_scroll,
        VK_PRIOR | VK_NEXT => {
            let page = ((bottom - top) * 9 / 10).max(1);
            scroll += if vk == VK_PRIOR { -page } else { page };
        }
        VK_TAB | VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN => {
            let previous = matches!(vk, VK_LEFT | VK_UP) || vk == VK_TAB && reverse;
            let mut controls: Vec<_> = layout.widget_controls().collect();
            if previous {
                controls.reverse();
            }
            if controls.is_empty() {
                scroll += if previous {
                    -layout.row_height
                } else {
                    layout.row_height
                };
            } else {
                let next = controls
                    .iter()
                    .position(|(t, _)| Some(*t) == panel.widget_focus)
                    .map(|n| (n + 1) % controls.len())
                    .or_else(|| {
                        controls
                            .iter()
                            .position(|(_, [_, y, _, b])| *y < bottom && *b > top)
                    })
                    .unwrap_or(0);
                let target = controls[next].0;
                focus = Some(target);
                scroll = layout.reveal_widget(target);
            }
        }
        _ => return,
    }
    panel.hover = None;
    panel.widget_focus = focus;
    panel.scroll_to(scroll.clamp(0, layout.max_scroll));
    repaint(panel.h);
}

fn focused_widget(panel: &Canvas) -> Option<WidgetTarget> {
    let focus = panel.widget_focus?;
    let layout = panel.layout();
    let [_, top, _, bottom] = layout.viewport();
    layout
        .widget_controls()
        .any(|(t, [_, y, _, b])| t == focus && y < bottom && b > top)
        .then_some(focus)
}

// Hit testing may immediately settle a moving grid. Keep the identity that
// was under the pointer, not whatever ends up in that slot after settling.
#[derive(PartialEq)]
struct PressedFile {
    index: usize,
    entry: Arc<sirius_index::Entry>,
    collapse_on_release: bool,
    _frame: Option<Arc<()>>,
    moving: bool,
    marker: Option<Id>,
    shell_pending: Option<Arc<()>>,
}
impl PressedFile {
    fn press(panel: &mut Canvas, index: usize, extend: bool, toggle: bool) -> Option<Self> {
        let entry = panel.row(index)?.entry.clone();
        let collapse_on_release = !extend && !toggle && panel.selected.contains(&entry.path);
        if !collapse_on_release {
            panel.select(index, extend, toggle);
        }
        Some(Self {
            index,
            entry,
            collapse_on_release,
            _frame: panel.hold_reflow(),
            moving: false,
            marker: None,
            shell_pending: None,
        })
    }

    fn selected(&self, panel: &Canvas) -> bool {
        panel.selected.contains(&self.entry.path)
            && panel
                .row(self.index)
                .is_some_and(|r| Arc::ptr_eq(&r.entry, &self.entry))
    }

    fn release_without_modifiers(&self, panel: &mut Canvas) {
        // A Shift/Ctrl click already chose its range on button-down. A
        // modifier can be released before the mouse button is released.
        if self.collapse_on_release && self.selected(panel) {
            panel.select(self.index, false, false);
        }
    }

    fn drag_entries(&self, panel: &Canvas) -> Option<Vec<Arc<sirius_index::Entry>>> {
        if !self.selected(panel) {
            return None;
        }
        let entries = panel.selected_entries();
        entries
            .iter()
            .any(|e| Arc::ptr_eq(e, &self.entry))
            .then_some(entries)
    }
}

// A menu can rename, delete or launch a file. A refresh or a finishing
// resize may put a different item under the same screen coordinate.
pub(super) struct ContextPress {
    panel: Id,
    rect: Rect,
    dpi: u32,
    file: Option<Row>,
    selection: Vec<Row>,
    frame: Option<Arc<()>>,
}

impl ContextPress {
    // A right click outside the selection targets only the clicked row.
    // Inside it, a scan can drop a different file while the button is down.
    // Compare the selected rows in display order, including missing pins.
    fn selection<'a>(p: &'a Canvas, file: &Row) -> impl Iterator<Item = &'a Row> {
        p.selected
            .contains(&file.entry.path)
            .then_some(&p.rows)
            .into_iter()
            .flatten()
            .filter(|r| p.selected.contains(&r.entry.path))
    }

    fn begin(p: &mut Canvas, hit: Hit) -> Option<Self> {
        if !p.shown || p.failed {
            return None;
        }
        let file = match hit {
            Hit::Item(i) => Some(p.row(i)?.clone()),
            _ => None,
        };
        let selection = file
            .as_ref()
            .map(|row| Self::selection(p, row).cloned().collect())
            .unwrap_or_default();
        Some(Self {
            panel: p.cfg.id,
            rect: p.rect,
            dpi: p.dpi,
            file,
            selection,
            frame: p.hold_reflow(),
        })
    }

    fn matches(&self, p: &Canvas, hit: Hit) -> bool {
        p.shown
            && !p.failed
            && self.panel == p.cfg.id
            && self.rect == p.rect
            && self.dpi == p.dpi
            && match (&self.file, hit) {
                (Some(old), Hit::Item(i)) => p.row(i).is_some_and(|row| {
                    let mut current = Self::selection(p, row);
                    panel::same_item(old, row)
                        && self.selection.iter().all(|prior| {
                            current
                                .next()
                                .is_some_and(|next| panel::same_item(prior, next))
                        })
                        && current.next().is_none()
                }),
                (None, Hit::Item(_)) | (Some(_), _) => false,
                (None, _) => true,
            }
    }
}

fn double_click_target(panel: &Canvas, index: usize) -> bool {
    // The first click selected and focused the original file. On refresh
    // Canvas keeps focus only if it can still identify that same file.
    panel.focus == Some(index)
        && panel
            .row(index)
            .is_some_and(|r| panel.selected.contains(&r.entry.path))
}

fn wheel_delta(w: WPARAM) -> i16 {
    (w >> 16) as i16
}

fn button_hit(panel: &mut Canvas, x: i32, y: i32) -> Hit {
    // A click acts on the last submitted view. Do not move content behind a
    // selection, double-click or context menu before the next paint.
    panel.cancel_pending_scroll();
    panel.hit(x, y)
}

// WM_MOUSEWHEEL supplies signed screen coordinates. Use its own
// position even when several later events are already in the queue.
fn wheel_client(panel: &Canvas, l: LPARAM) -> Option<(i32, i32)> {
    let (x, y) = point(l);
    let mut pt = POINT { x, y };
    (unsafe { ScreenToClient(panel.h, &mut pt) } != 0
        && (0..panel.rect.w).contains(&pt.x)
        && (0..panel.rect.h).contains(&pt.y))
    .then_some((pt.x, pt.y))
}

fn track_leave(h: HWND) {
    unsafe {
        let mut track = TRACKMOUSEEVENT {
            cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
            dwFlags: TME_LEAVE,
            hwndTrack: h,
            dwHoverTime: 0,
        };
        TrackMouseEvent(&mut track);
    }
}

struct GeometryContext {
    document: Option<u32>,
    space: Id,
    displays: Topology,
}

pub struct Drag {
    id: Id,
    gesture: Gesture,
    image: Option<drag_image::DragImage>,
    guides: alignment::Guides,
    snap_peers: Vec<Rect>,
    title_click: TitleClick,
    origin: Rect,
    start: POINT,
    client: (i32, i32),
    pending: Rect,
    target: String,
    // A late release must not modify a new workspace, or a surviving
    // monitor after an unplug.
    context: Option<GeometryContext>,
    start_dpi: u32,
    frames: usize,
    last_input_us: u64,
    last_input_qpc: u64,
    target_since_us: u64,
    timing: Option<Vec<Timing>>,
    started: Instant,
}
impl Drag {
    fn current(&self, app: &App) -> bool {
        self.context.as_ref().is_none_or(|source| {
            app.state().spaces.document == source.document
                && app.state().spaces.id == source.space
                && app.topo == source.displays
        })
    }
}
// Aggregate on the storage thread after mouse-up, never do file I/O in motion.
// The composition clock describes the last completed frame, not the frame
// on which the newly submitted position will actually become visible.
const TRACE_LIMIT: usize = 8192;

fn qpc() -> u64 {
    let mut ticks = 0;
    unsafe { windows::Win32::System::Performance::QueryPerformanceCounter(&mut ticks) }
        .map_or(0, |_| ticks as u64)
}

#[derive(serde::Serialize)]
pub struct DragTrace {
    version: u8,
    kind: &'static str,
    qpc_hz: u64,
    updates: usize,
    samples: Vec<Timing>,
}

#[derive(serde::Serialize)]
struct Timing {
    input_us: u64,
    input_qpc: u64,
    submit_qpc: u64,
    hardware: bool,
    painted: bool,
    target_since_us: u64,
    adapter: i64,
    submit_us: u64,
    hz: f64,
    output: u32,
    completed_frame: u64,
    completed_qpc: u64,
    refresh_count: u32,
}
// SetWindowPos can succeed even when WM_WINDOWPOSCHANGING suppressed
// the move. Check the actual HWND before accepting a preview or saving it.
// A resize publishes its dimensions later via UpdateLayeredWindow.
fn window_matches_position(p: &Canvas) -> bool {
    let mut native = RECT::default();
    (unsafe { GetWindowRect(p.h, &mut native) != 0 })
        && native.left == p.rect.x
        && native.top == p.rect.y
}

impl App {
    pub(super) fn clear_icon_selection(&mut self, except: Option<Id>) {
        for (&id, panel) in &mut self.panels {
            if Some(id) != except && (!panel.selected.is_empty() || panel.focus.is_some()) {
                panel.clear_selection();
                if panel.shown {
                    repaint(panel.h);
                }
            }
        }
    }
    fn take_context_press(&mut self) -> Option<ContextPress> {
        let press = self.context_press.take()?;
        if press.frame.is_some()
            && let Some(panel) = self.panels.get(&press.panel)
        {
            repaint(panel.h);
        }
        Some(press)
    }
    pub fn input(&mut self, id: Id, m: u32, w: usize, l: isize) {
        // A broadcast can reach a panel before the owner, even before
        // the first button-down of an otherwise valid move.
        if matches!(m, WM_DISPLAYCHANGE | WM_POWERBROADCAST | WM_SETTINGCHANGE)
            || (m == WM_DPICHANGED
                && self.drag.as_ref().is_some_and(|drag| {
                    // The native window may cross the seam before or after
                    // our drag target. Only known monitor scales are safe.
                    let dpi = u32::from(w as u16);
                    drag.id != id
                        || drag.gesture != Gesture::Move
                        || dpi != u32::from((w >> 16) as u16)
                        || !self.topo.monitors.iter().any(|m| m.dpi == dpi)
                }))
        {
            return self.environment();
        }
        if self.drag.is_some() && matches!(m, WM_LBUTTONDOWN | WM_LBUTTONDBLCLK) {
            return;
        }
        if matches!(m, WM_RBUTTONDOWN | WM_RBUTTONDBLCLK)
            && self
                .drag
                .as_ref()
                .is_some_and(|d| matches!(d.gesture, Gesture::Files(_)))
        {
            return self.cancel_drag();
        }
        if m == WM_COMMAND {
            self.rename_command(id, w, l);
            return;
        }
        if m == WM_MOUSEWHEEL {
            let delta = wheel_delta(w);
            // Use the event's button mask. A right release outside this window
            // can omit WM_RBUTTONUP, so a latched flag could block all scrolling.
            if delta == 0 || self.drag.is_some() || w & MK_RBUTTON.0 as usize != 0 {
                return;
            }
            self.take_context_press();
            for (&key, p) in &mut self.panels {
                if key != id {
                    p.wheel_pointer(None);
                    continue;
                }
                let pointer = wheel_client(p, l);
                if !self.diagnostic && pointer.is_some() && p.hover.is_none() {
                    track_leave(p.h);
                }
                let target = self.topo.target(p.rect, None);
                if p.scroll_wheel(delta, pointer, target.hz) {
                    self.clock.request(target);
                }
            }
            return;
        }
        let (x, y) = point(l);
        if matches!(
            m,
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_RBUTTONDOWN | WM_RBUTTONDBLCLK
        ) || (matches!(
            m,
            WM_MOUSELEAVE | WM_CANCELMODE | WM_CAPTURECHANGED | WM_KILLFOCUS
        ) && self.context_press.as_ref().is_some_and(|c| c.panel == id))
        {
            self.take_context_press();
        }
        let context = if m == WM_RBUTTONUP {
            // A release after cancellation or in another panel has no
            // target and must not freeze the current scroll position.
            let Some(press) = self.take_context_press().filter(|c| c.panel == id) else {
                return;
            };
            Some(press)
        } else {
            None
        };
        let hit = if matches!(
            m,
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_RBUTTONDOWN | WM_RBUTTONDBLCLK | WM_RBUTTONUP
        ) {
            self.commit_rename();
            // Resolve before clearing the rectangles used for the last paint.
            let Some(panel) = self.panels.get_mut(&id) else {
                return;
            };
            let target = button_hit(panel, x, y);
            if !panel.current_target(x, y, target) {
                return;
            }
            target
        } else {
            Hit::Body
        };
        if matches!(m, WM_LBUTTONDOWN | WM_LBUTTONDBLCLK) {
            // The pressed tile still needs its selection and range anchor for
            // Ctrl/Shift, dragging a group and collapsing it on release.
            let keep = !matches!(hit, Hit::Body | Hit::Title | Hit::TitleText);
            self.clear_icon_selection(keep.then_some(id));
        }
        if matches!(
            m,
            WM_LBUTTONDOWN | WM_RBUTTONUP | WM_LBUTTONDBLCLK | WM_KEYDOWN
        ) && self.drag.is_none()
        {
            for canvas in self.panels.values_mut() {
                if canvas.animating {
                    canvas.pause_reflow();
                }
                // A drag takes ownership of the clock and can cancel its
                // outstanding tick. Finish any other panel's pending scroll.
                canvas.release_wheel_frame();
            }
        }
        let Some(p) = self.panels.get_mut(&id) else {
            return;
        };
        let h = p.h;
        // Navigation and filtering reset the wheel themselves. Only freeze
        // the current frame for actions on it, never for an unused key.
        if m == WM_KEYDOWN
            && (matches!(w as u16, VK_APPS | VK_RETURN | VK_F2)
                || (p.is_widget() && w as u16 == VK_SPACE)
                || (matches!(w as u16, VK_A | VK_F | VK_Z) && key(VK_CONTROL)))
        {
            p.cancel_wheel();
        }
        match m {
            WM_RBUTTONDOWN | WM_RBUTTONDBLCLK if self.drag.is_none() => {
                self.context_press = ContextPress::begin(p, hit);
            }
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK if m == WM_LBUTTONDOWN || hit == Hit::Title => {
                if !self.diagnostic {
                    unsafe {
                        SetFocus(h);
                    }
                }
                let gesture = match hit {
                    Hit::Menu => return self.panel_menu(id),
                    Hit::Search => {
                        if p.searching && y >= sirius_render::header_height(p.dpi) {
                            return;
                        }
                        p.searching = !p.searching;
                        p.search.clear();
                        p.scroll = 0;
                        p.filter();
                        return;
                    }
                    Hit::Collapse => return self.panel_edit(id, |p| p.collapsed = !p.collapsed),
                    Hit::Widget(target) => {
                        p.widget_focus = Some(target);
                        repaint(h);
                        Gesture::Widget(target, p.widget_revision)
                    }
                    Hit::Media(sirius_render::MediaHit::Progress(permille))
                        if p.live_media.as_ref().is_some_and(|m| m.snapshot.can_seek) =>
                    {
                        p.media_scrub = Some(permille);
                        p.hover = Some(Hit::Media(sirius_render::MediaHit::Progress(permille)));
                        repaint(h);
                        Gesture::MediaScrub(permille)
                    }
                    Hit::Media(target) => {
                        p.hover = Some(Hit::Media(target));
                        repaint(h);
                        Gesture::Media(target)
                    }
                    Hit::Calendar(target) => {
                        p.hover = Some(Hit::Calendar(target));
                        repaint(h);
                        Gesture::Calendar(target)
                    }
                    Hit::Item(i) => {
                        let Some(file) = PressedFile::press(p, i, key(VK_SHIFT), key(VK_CONTROL))
                        else {
                            return;
                        };
                        Gesture::Files(file)
                    }
                    Hit::Scroll => {
                        p.widget_focus = None;
                        p.scroll_to(p.layout().scroll_at(y));
                        repaint(h);
                        Gesture::Scroll
                    }
                    Hit::Body if p.is_custom() => {
                        p.widget_focus = None;
                        repaint(h);
                        return;
                    }
                    Hit::Body if !p.marquee_ready() => return,
                    Hit::Body => {
                        p.marquee = Some([x, y, x, y]);
                        repaint(h);
                        Gesture::Select
                    }
                    Hit::Resize if p.locked || self.guard.frozen() => return,
                    Hit::Title | Hit::TitleText => Gesture::TitlePress,
                    Hit::Resize => Gesture::Resize,
                };
                let mut start = POINT { x, y };
                unsafe {
                    if ClientToScreen(h, &mut start) == 0 {
                        return;
                    }
                    if !self.diagnostic {
                        SetCapture(h);
                        if GetCapture() != h {
                            return;
                        }
                    }
                }
                if gesture == Gesture::Resize {
                    p.begin_resize();
                }
                let context = matches!(
                    gesture,
                    Gesture::TitlePress | Gesture::Resize | Gesture::Files(_)
                )
                .then(|| GeometryContext {
                    document: self.session.live.spaces.document,
                    space: self.session.live.spaces.id,
                    displays: self.topo.clone(),
                });
                let area = footprint(p.rect, p.cfg.collapsed, p.dpi);
                self.drag = Some(Drag {
                    id,
                    image: None,
                    guides: alignment::Guides::default(),
                    snap_peers: Vec::new(),
                    title_click: match hit {
                        Hit::TitleText => TitleClick::Rename,
                        Hit::Title => TitleClick::Collapse,
                        _ => TitleClick::None,
                    },
                    origin: p.rect,
                    start,
                    client: (x, y),
                    pending: p.rect,
                    target: self.topo.target(area, None).id.clone(),
                    context,
                    start_dpi: p.dpi,
                    frames: 0,
                    last_input_us: 0,
                    last_input_qpc: 0,
                    target_since_us: 0,
                    timing: (matches!(gesture, Gesture::TitlePress | Gesture::Resize)
                        && std::env::var_os("SIRIUS_TRACE_DRAG").is_some_and(|v| v == "1"))
                    .then(|| Vec::with_capacity(TRACE_LIMIT)),
                    gesture,
                    started: Instant::now(),
                });
            }
            WM_MOUSEMOVE if self.drag.is_some() => self.motion(id, x, y, false),
            WM_MOUSEMOVE => {
                p.wheel_pointer(Some((x, y)));
                let hit = p.hit(x, y);
                if p.hover != Some(hit) {
                    p.hover = Some(hit);
                    p.repaint_with_scroll();
                    if !self.diagnostic {
                        track_leave(h);
                    }
                }
                if !self.diagnostic
                    && matches!(
                        hit,
                        Hit::Resize
                            | Hit::TitleText
                            | Hit::Widget(_)
                            | Hit::Calendar(_)
                    )
                    || (!self.diagnostic
                        && matches!(hit, Hit::Media(m) if m != sirius_render::MediaHit::ProgressReadOnly))
                {
                    unsafe {
                        SetCursor(LoadCursorW(
                            NONE,
                            match hit {
                                Hit::Resize => IDC_SIZENWSE,
                                Hit::Widget(_) | Hit::Media(_) | Hit::Calendar(_) => IDC_HAND,
                                _ => IDC_IBEAM,
                            },
                        ));
                    }
                }
            }
            WM_MOUSELEAVE => {
                p.wheel_pointer(None);
                p.hover = None;
                repaint(h);
            }
            WM_LBUTTONUP if self.drag.as_ref().is_some_and(|d| d.id == id) => {
                let target = self
                    .drag
                    .as_ref()
                    .and_then(|d| d.gesture.widget_release(p, x, y));
                let media_target = self
                    .drag
                    .as_ref()
                    .and_then(|d| d.gesture.media_release(p, x, y));
                let cal_target = self
                    .drag
                    .as_ref()
                    .and_then(|d| d.gesture.calendar_release(p, x, y));
                self.motion(id, x, y, true);
                self.finish(true);
                if let Some((component, item)) = target {
                    self.widget_click(id, component, item);
                } else if let Some(mh) = media_target {
                    self.media_click(id, mh);
                } else if let Some(ch) = cal_target {
                    self.calendar_click(id, ch);
                }
            }
            WM_CANCELMODE | WM_CAPTURECHANGED | WM_KILLFOCUS
                if self.drag.as_ref().is_some_and(|d| d.id == id) =>
            {
                self.cancel_drag()
            }
            WM_RBUTTONUP => {
                if !context.is_some_and(|c| c.matches(p, hit)) {
                    return;
                }
                if let Hit::Item(i) = hit {
                    if !p
                        .row(i)
                        .is_some_and(|row| p.selected.contains(&row.entry.path))
                    {
                        p.select(i, false, false);
                    }
                    self.file_menu(id, i);
                } else {
                    self.panel_menu(id);
                }
            }
            WM_LBUTTONDBLCLK => match hit {
                Hit::Item(i) if double_click_target(p, i) => self.open_item(id, i),
                Hit::TitleText => self.panel_edit(id, |p| p.collapsed = !p.collapsed),
                Hit::Calendar(sirius_render::CalendarHit::Day(idx)) => {
                    self.calendar_click(id, sirius_render::CalendarHit::Day(idx));
                    if !self
                        .panels
                        .get(&id)
                        .is_some_and(|p| p.layout().calendar_is_compact())
                    {
                        self.calendar_click(id, sirius_render::CalendarHit::AddEvent);
                    }
                }
                _ => {}
            },
            WM_KEYDOWN if p.is_media() => match w as u16 {
                VK_ESCAPE if self.drag.is_some() => self.cancel_drag(),
                _ if self.drag.is_some() => {}
                VK_SPACE if l & (1 << 30) == 0 => {
                    self.media_click(id, sirius_render::MediaHit::PlayPause)
                }
                VK_LEFT => self.media_click(id, sirius_render::MediaHit::Prev),
                VK_RIGHT => self.media_click(id, sirius_render::MediaHit::Next),
                VK_F2 => self.begin_rename(id),
                VK_APPS => self.panel_menu(id),
                VK_Z if key(VK_CONTROL) => self.command(6),
                _ => {}
            },
            WM_KEYDOWN if p.is_calendar() => match w as u16 {
                VK_ESCAPE if self.drag.is_some() => self.cancel_drag(),
                _ if self.drag.is_some() => {}
                VK_ESCAPE => self.calendar_click(id, sirius_render::CalendarHit::BackToMonth),
                VK_LEFT => self.calendar_click(id, sirius_render::CalendarHit::Prev),
                VK_RIGHT => self.calendar_click(id, sirius_render::CalendarHit::Next),
                VK_F2 => self.begin_rename(id),
                VK_APPS => self.panel_menu(id),
                VK_Z if key(VK_CONTROL) => self.command(6),
                _ => {}
            },
            WM_KEYDOWN if p.is_widget() => match w as u16 {
                VK_ESCAPE if self.drag.is_some() => self.cancel_drag(),
                _ if self.drag.is_some() => {}
                VK_RETURN | VK_SPACE if l & (1 << 30) == 0 => {
                    if let Some((component, item)) = focused_widget(p) {
                        self.widget_click(id, component, item);
                    }
                }
                VK_F2 => self.begin_rename(id),
                VK_APPS => self.panel_menu(id),
                VK_Z if key(VK_CONTROL) => self.command(6),
                vk => widget_key(p, vk, key(VK_SHIFT)),
            },
            WM_KEYDOWN => match w as u16 {
                VK_ESCAPE if self.drag.is_some() => self.cancel_drag(),
                _ if self.drag.is_some() => {}
                VK_ESCAPE => {
                    p.search.clear();
                    p.searching = false;
                    p.clear_selection();
                    p.filter();
                }
                VK_RETURN => {
                    if let Some(i) = p.focus {
                        self.open_item(id, i)
                    }
                }
                VK_APPS => {
                    if let Some(i) = p.focus {
                        self.file_menu(id, i)
                    } else {
                        self.panel_menu(id)
                    }
                }
                VK_F2 => self.begin_rename(id),
                VK_F5 => self.command(25),
                VK_BACK if p.searching => {
                    p.search.pop();
                    p.clear_selection();
                    p.scroll = 0;
                    p.filter();
                    p.focus = (!p.search.is_empty() && p.len() > 0).then_some(0);
                }
                VK_F if key(VK_CONTROL) => {
                    p.searching = true;
                    repaint(h);
                }
                VK_A if key(VK_CONTROL) => p.select_all(),
                VK_Z if key(VK_CONTROL) => self.command(6),
                vk => p.navigate(vk),
            },
            WM_CHAR if self.drag.is_none() && !p.is_custom() && !key(VK_CONTROL) => {
                if let Some(ch) = char::from_u32(w as u32)
                    && !ch.is_control()
                    && p.search.len() < 256
                {
                    p.searching = true;
                    p.search.push(ch);
                    p.clear_selection();
                    p.scroll = 0;
                    p.filter();
                    p.focus = (p.len() > 0).then_some(0);
                }
            }
            _ => {}
        }
    }
    fn open_item(&mut self, id: Id, i: usize) {
        let Some(row) = self.panels[&id].row(i) else {
            return;
        };
        if row.missing {
            return self.file_menu(id, i);
        }
        self.sink.launch_item(row.entry.clone(), false);
    }
    fn motion(&mut self, id: Id, x: i32, y: i32, release: bool) {
        if self.drag.as_ref().is_some_and(|d| !d.current(self)) {
            return self.cancel_drag();
        }
        let Some(d) = self.drag.as_mut().filter(|d| d.id == id) else {
            return;
        };
        let p = self.panels.get_mut(&id).unwrap();
        let mut pt = POINT { x, y };
        if unsafe { ClientToScreen(p.h, &mut pt) } == 0 {
            return self.cancel_drag();
        }
        let (dx, dy) = (pt.x - d.start.x, pt.y - d.start.y);
        if d.gesture == Gesture::TitlePress {
            if !title_dragged(dx, dy, d.start_dpi) {
                if release {
                    d.title_click = match (d.title_click, p.hit(x, y)) {
                        (TitleClick::Rename, Hit::TitleText) => TitleClick::Rename,
                        (TitleClick::Collapse, Hit::Title) => TitleClick::Collapse,
                        _ => TitleClick::None,
                    };
                }
                return;
            }
            d.title_click = TitleClick::None;
            if p.locked || self.guard.frozen() {
                return;
            }
            d.gesture = Gesture::Move;
        }
        match d.gesture {
            Gesture::TitlePress => {}
            Gesture::Widget(_, _) | Gesture::Media(_) | Gesture::Calendar(_) => {
                let hit = p.hit(x, y);
                if p.hover != Some(hit) {
                    p.hover = Some(hit);
                    repaint(p.h);
                }
            }
            Gesture::MediaScrub(ref mut permille) => {
                if let Some(next) = p.layout().media_progress_permille(x) {
                    *permille = next;
                    p.media_scrub = Some(next);
                    p.hover = Some(Hit::Media(sirius_render::MediaHit::Progress(next)));
                    repaint(p.h);
                }
            }
            Gesture::Scroll => {
                p.scroll_to(p.layout().scroll_at(y));
                repaint(p.h);
            }
            Gesture::Select => {
                let (a, b) = d.client;
                p.select_rect([a.min(x), b.min(y), a.max(x), b.max(y)]);
            }
            Gesture::Files(ref mut file) => {
                if file.moving || dx.abs() > 5 || dy.abs() > 5 {
                    if !file.moving {
                        let Some(entries) = file.drag_entries(p) else {
                            return self.cancel_drag();
                        };
                        if !release {
                            d.image =
                                drag_image::DragImage::new(p, file.index, d.client, entries.len());
                            if !self.diagnostic {
                                unsafe {
                                    SetCursor(LoadCursorW(NONE, IDC_ARROW));
                                }
                            }
                        }
                        file.moving = true;
                    }
                    self.file_motion(id, pt, release);
                } else if release && !key(VK_CONTROL) && !key(VK_SHIFT) {
                    file.release_without_modifiers(p);
                }
            }
            Gesture::Move | Gesture::Resize => {
                if self.guard.frozen() || !p.shown || p.failed || p.locked {
                    return self.cancel_drag();
                }
                let (target, r) = d.preview(&self.topo, pt, p.cfg.collapsed);
                let switched = d.target != target.id;
                if switched {
                    d.target.clone_from(&target.id);
                }
                if d.pending != r || switched {
                    d.pending = r;
                    if !release {
                        if d.timing.is_some() {
                            d.last_input_qpc = qpc();
                        }
                        d.last_input_us = d.started.elapsed().as_micros() as u64;
                        if switched {
                            d.target_since_us = d.last_input_us;
                        }
                        self.clock.request(target);
                    }
                }
            }
        }
    }
    pub fn frame(&mut self) {
        if self.drag.as_ref().is_some_and(|d| !d.current(self)) {
            return self.cancel_drag();
        }
        if self.drag.is_none() {
            for p in self.panels.values_mut() {
                p.release_wheel_frame();
            }
            if let Some((&id, p)) = self.panels.iter_mut().find(|(_, p)| p.animating) {
                p.advance();
                if p.animating {
                    self.clock.request(self.topo.target(p.rect, None));
                }
                self.paint_panel(id);
            }
            return;
        }
        if let Some(d) = self.drag.as_mut()
            && matches!(d.gesture, Gesture::Move | Gesture::Resize)
            && let Some(p) = self.panels.get_mut(&d.id)
            && let Some(target) = self.topo.monitors.iter().find(|m| m.id == d.target)
            && (p.rect != d.pending || p.dpi != target.dpi || p.animating)
        {
            let id = d.id;
            let dpi = target.dpi;
            let paint = d.gesture == Gesture::Resize
                || p.dpi != dpi
                || p.rect.w != d.pending.w
                || p.rect.h != d.pending.h;
            let geometry_changed = p.rect != d.pending;
            let stats = (geometry_changed
                && d.timing.as_ref().is_some_and(|t| t.len() < TRACE_LIMIT))
            .then(|| self.clock.stats());
            p.position(d.pending, dpi, true);
            if d.gesture == Gesture::Move && !window_matches_position(p) {
                return self.cancel_drag();
            }
            if d.gesture == Gesture::Resize {
                p.advance();
                if p.animating {
                    self.clock.request(target);
                }
            } else {
                let plan = d.alignment(&self.panels, target);
                d.guides.update(plan, target.work);
            }
            if paint && !self.render_panel(id, false) {
                return self.cancel_drag();
            }
            // Animation ticks without a new pointer position can repaint,
            // but do not count them as new geometry or reuse old input times.
            if geometry_changed && let Some(d) = &mut self.drag {
                d.frames += 1;
                if let (Some(stats), Some(trace)) = (stats, &mut d.timing) {
                    trace.push(Timing {
                        input_us: d.last_input_us,
                        input_qpc: d.last_input_qpc,
                        submit_qpc: qpc(),
                        hardware: self.panels[&id].renderer.hardware(),
                        painted: paint,
                        target_since_us: d.target_since_us,
                        adapter: stats.adapter,
                        submit_us: d.started.elapsed().as_micros() as u64,
                        hz: stats.hz,
                        output: stats.output,
                        completed_frame: stats.frame,
                        completed_qpc: stats.present_qpc,
                        refresh_count: stats.refresh_count,
                    });
                }
            }
        }
    }
    pub fn cancel_drag(&mut self) {
        self.take_context_press();
        self.finish(false);
    }
    fn finish(&mut self, commit: bool) {
        let Some(mut d) = self.drag.take() else {
            return;
        };
        drop(d.image.take());
        d.guides = alignment::Guides::default();
        self.clock.cancel();
        let id = d.id;
        if let Gesture::Files(file) = &d.gesture
            && let Some(marker) = file.marker
            && let Some(panel) = self.panels.get_mut(&marker)
        {
            panel.marquee = None;
            repaint(panel.h);
        }
        if !self.diagnostic
            && self
                .panels
                .get(&id)
                .is_some_and(|p| unsafe { GetCapture() } == p.h)
        {
            unsafe {
                ReleaseCapture();
            }
        }
        let current = d.current(self);
        let mut saved = false;
        let mut previous_size = None;
        if let Some(p) = self.panels.get_mut(&id) {
            p.drag_origin = false;
            p.marquee = None;
            p.media_scrub = None;
            repaint(p.h);
            if matches!(d.gesture, Gesture::Move | Gesture::Resize) {
                previous_size = Some((p.rect.w, p.rect.h, p.dpi));
                if !current {
                    // Never apply the old source pixels to a new workspace.
                    if !self.topo.monitors.is_empty() {
                        self.sync();
                    }
                } else if commit
                    && (d.pending != d.origin || d.gesture == Gesture::Move)
                    && !self.guard.frozen()
                    && let Some(target) = self.topo.monitors.iter().find(|m| m.id == d.target)
                {
                    let collapsed = p.cfg.collapsed;
                    let t = self.topo.clone();
                    let rect = d.alignment(&self.panels, target).rect;
                    let placement = if collapsed {
                        Rect {
                            h: d.pending.h,
                            ..rect
                        }
                    } else {
                        rect
                    };
                    // Release can arrive before the next clock tick. Apply the
                    // snapped origin first so a refused move never enters undo.
                    let p = self.panels.get_mut(&id).unwrap();
                    p.position(placement, target.dpi, true);
                    if placement != d.origin && window_matches_position(p) {
                        let revision = self.revision;
                        self.edit(|s| {
                            if collapsed {
                                s.layouts.commit_folded(
                                    &t,
                                    id,
                                    placement,
                                    true,
                                    rect.h.min(placement.h),
                                );
                            } else {
                                s.layouts.commit(&t, id, placement, true);
                            }
                        });
                        saved = revision != self.revision;
                        if !saved {
                            // A rejected edit or a snap back to the original
                            // projection did not call changed().
                            self.sync();
                        }
                    } else {
                        p.position(d.origin, d.start_dpi, false);
                    }
                } else {
                    p.position(d.origin, d.start_dpi, false);
                }
            }
        }
        if d.gesture == Gesture::Resize
            && let Some(p) = self.panels.get_mut(&id)
        {
            p.finish_resize(saved);
            if p.animating {
                self.clock.request(self.topo.target(p.rect, None));
            }
            self.paint_panel(id);
        } else if let Some(size) = previous_size
            && let Some(p) = self.panels.get(&id)
            && p.shown
            && size != (p.rect.w, p.rect.h, p.dpi)
        {
            // Position only moves the HWND. Publish the final layered size
            // now, including Escape or a release before the first clock tick.
            self.paint_panel(id);
        }
        if current
            && commit
            && matches!(d.gesture, Gesture::Move | Gesture::Resize)
            && (saved || d.frames > 0)
        {
            let kind = if d.gesture == Gesture::Move {
                "move"
            } else {
                "resize"
            };
            let stats = self.clock.stats();
            let target_hz = self
                .topo
                .monitors
                .iter()
                .find(|m| m.id == d.target)
                .map(|m| m.hz);
            self.writer.send(Disk::Log(
                "drag",
                serde_json::json!({"kind":kind,"target_hz":target_hz,
                "clock_hz":stats.hz,"output":stats.output,"updates":d.frames,"saved":saved,
                "last_qpc":stats.present_qpc,"duration_ms":d.started.elapsed().as_millis()}),
            ));
            // A return to the starting point is still a meaningful trace.
            // Do not replace the most recent usable trace with a short click.
            if let Some(samples) = d.timing
                && samples.len() >= 2
            {
                let mut frequency = 0;
                if unsafe {
                    windows::Win32::System::Performance::QueryPerformanceFrequency(&mut frequency)
                }
                .is_ok()
                {
                    self.writer.send(Disk::Timing(DragTrace {
                        version: 2,
                        kind,
                        updates: d.frames,
                        qpc_hz: frequency as u64,
                        samples,
                    }));
                }
            }
        }
        self.schedule_takeover();
        if let Some(scan) = self.pending_scan.take() {
            self.reply(scan);
        }
        // Requests for other windows can complete during a long gesture.
        // Do not wait for another icon or a pointer move to display them.
        if self.dirty_icons {
            self.on_timer(TIMER_PAINT);
        }
        if current && commit && d.gesture == Gesture::TitlePress {
            match d.title_click {
                TitleClick::Rename => self.rename_click(id, d.start),
                TitleClick::Collapse => self.panel_edit(id, |p| p.collapsed = !p.collapsed),
                TitleClick::None => {}
            }
        }
        if self.layer == desktop_return::Layer::Pending {
            self.yield_to_apps();
        }
    }
}

fn title_dragged(dx: i32, dy: i32, dpi: u32) -> bool {
    unsafe {
        dx.unsigned_abs() >= GetSystemMetricsForDpi(SM_CXDRAG, dpi).max(2) as u32
            || dy.unsigned_abs() >= GetSystemMetricsForDpi(SM_CYDRAG, dpi).max(2) as u32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn panel() -> Result<Canvas, String> {
        let mut panel = Canvas::hidden_test_panel(&Panel::default())?;
        panel.rect = Rect {
            w: 350,
            h: 274,
            ..Default::default()
        };
        let rows = (0..24)
            .map(|n| Row {
                entry: Arc::new(sirius_index::Entry {
                    name: n.to_string(),
                    path: PathBuf::from(n.to_string()),
                    id: Some(n.to_string()),
                    size: 0,
                    modified: 0,
                    is_dir: false,
                    type_icon_only: false,
                    path_bound: false,
                }),
                missing: false,
                assigned: false,
                pinned: false,
                desktop: true,
            })
            .collect();
        panel.replace(rows, "");
        Ok(panel)
    }

    #[test]
    fn insertion_tracks_scrolled_tiles_list_rows_and_filter_gaps() -> Result<(), String> {
        let mut p = panel()?;
        let layout = p.layout();
        p.scroll = layout.row_height * 2;
        let [left, top, _, _] = layout.viewport();
        let slot = 2 * layout.columns;
        let [_, _, right, _] = p.layout().tile_bounds(slot, &[]).unwrap();
        let before = p.insertion_at(left + 1, top + 2).unwrap();
        let after = p.insertion_at(right - 1, top + 2).unwrap();
        assert_eq!(before.index, Some(slot));
        assert_eq!(after.index, Some(slot + 1));
        assert_eq!(before.marker.unwrap()[0], left);
        assert_eq!(after.marker.unwrap()[2], right);
        p.scroll = 0;
        p.cfg.list = true;
        p.search = "1".into();
        p.filter();
        assert_eq!(p.row(1).unwrap().entry.name, "10");
        let [x, top, _, bottom] = p.layout().tile_bounds(1, &[]).unwrap();
        assert_eq!(p.insertion_at(x + 1, top + 1).unwrap().index, Some(10));
        assert_eq!(p.insertion_at(x + 1, bottom - 1).unwrap().index, Some(11));
        p.search = "23".into();
        p.filter();
        assert!(p.insertion_at(x + 1, top + 1).unwrap().index.is_none());
        Ok(())
    }

    #[test]
    fn wheel_params_preserve_signed_delta_and_negative_desktop_coordinates() {
        for delta in [i16::MIN, -720, -120, -1, 0, 1, 30, 120, 720, i16::MAX] {
            let word = (delta as i32) << 16 | 0x1f;
            assert_eq!(wheel_delta(word as usize), delta);
            assert_eq!(wheel_delta(word as u32 as usize), delta);
        }
        assert_eq!(
            point(((-241i32 << 16) | i32::from((-1780i16) as u16)) as isize),
            (-1780, -241)
        );
    }

    #[test]
    fn shift_keyboard_expands_shrinks_and_crosses_the_initial_row() -> Result<(), String> {
        let mut p = panel()?;
        p.cfg.list = true;
        p.select(4, false, false);
        for (key, focus, range) in [
            (VK_DOWN, 5, 4..=5),
            (VK_DOWN, 6, 4..=6),
            (VK_UP, 5, 4..=5),
            (VK_UP, 4, 4..=4),
            (VK_UP, 3, 3..=4),
            (VK_HOME, 0, 0..=4),
            (VK_END, 23, 4..=23),
        ] {
            p.navigate_with_shift(key, true);
            assert_eq!(p.focus, Some(focus));
            assert_eq!(selected_names(&p), range.collect::<Vec<_>>());
        }
        p.navigate_with_shift(VK_UP, false);
        p.navigate_with_shift(VK_UP, true);
        assert_eq!(selected_names(&p), [21, 22]);
        Ok(())
    }

    fn selected_names(panel: &Canvas) -> Vec<usize> {
        panel
            .selected_entries()
            .iter()
            .map(|entry| entry.name.parse().unwrap())
            .collect()
    }

    #[test]
    fn shift_click_reverses_and_tracks_the_same_anchor_after_a_scan() -> Result<(), String> {
        let mut p = panel()?;
        PressedFile::press(&mut p, 4, false, false).unwrap();
        let shifted = PressedFile::press(&mut p, 1, true, false).unwrap();
        shifted.release_without_modifiers(&mut p);
        assert_eq!(selected_names(&p), [1, 2, 3, 4]);
        PressedFile::press(&mut p, 6, true, false).unwrap();
        assert_eq!(selected_names(&p), [4, 5, 6]);
        let mut rows = p.rows.clone();
        rows.rotate_right(2);
        p.replace(rows, "");
        assert_eq!(p.focus, Some(8));
        PressedFile::press(&mut p, 9, true, false).unwrap();
        assert_eq!(selected_names(&p), [4, 5, 6, 7]);

        // The same name now refers to a different file. The surviving
        // focus becomes the new anchor instead of selecting a replacement.
        let mut rows = p.rows.clone();
        Arc::make_mut(&mut rows[6].entry).id = Some("replacement".into());
        p.replace(rows, "");
        PressedFile::press(&mut p, 10, true, false).unwrap();
        assert_eq!(selected_names(&p), [7, 8]);
        p.search = "1".into();
        p.filter();
        PressedFile::press(&mut p, 0, true, false).unwrap();
        assert_eq!(selected_names(&p), [1]);
        Ok(())
    }

    #[test]
    fn shift_range_resets_on_a_plain_click_or_lost_focus() -> Result<(), String> {
        let mut p = panel()?;
        p.select(1, false, false);
        let ctrl = PressedFile::press(&mut p, 5, false, true).unwrap();
        ctrl.release_without_modifiers(&mut p);
        assert_eq!(selected_names(&p), [1, 5]);
        PressedFile::press(&mut p, 7, true, true).unwrap();
        assert_eq!(selected_names(&p), [1, 5, 6, 7]);

        // A plain press inside a range keeps all drag sources until release.
        let plain = PressedFile::press(&mut p, 6, false, false).unwrap();
        assert_eq!(plain.drag_entries(&p).unwrap().len(), 4);
        plain.release_without_modifiers(&mut p);
        assert_eq!(selected_names(&p), [6]);
        p.navigate_with_shift(VK_LEFT, true);
        p.navigate_with_shift(VK_LEFT, true);
        assert_eq!(selected_names(&p), [4, 5, 6]);
        let mut rows = p.rows.clone();
        rows.remove(4);
        p.replace(rows, "");
        assert_eq!(p.focus, None);
        assert_eq!(selected_names(&p), [5, 6]);
        PressedFile::press(&mut p, 2, true, false).unwrap();
        assert_eq!(selected_names(&p), [2]);
        Ok(())
    }

    #[test]
    fn unpublished_wheel_cannot_change_a_button_target() -> Result<(), String> {
        let mut p = panel()?;
        p.shown = true;
        p.select(0, false, false);
        let (x, y) = (25, p.layout().viewport()[1] + 24);
        let next = p.layout().columns;
        p.scroll_wheel(-120, Some((x, y)), 60.);
        assert_eq!(button_hit(&mut p, x, y), Hit::Item(0));
        assert!(double_click_target(&p, 0));
        p.scroll = p.layout().row_height;
        assert_eq!(button_hit(&mut p, x, y), Hit::Item(next));
        assert!(!double_click_target(&p, next));
        Ok(())
    }

    #[test]
    fn press_during_reflow_never_targets_the_new_occupant() -> Result<(), String> {
        let mut p = panel()?;
        assert_eq!(p.hit(280, 139), Hit::Body);
        p.shown = true;
        p.begin_resize();
        p.rect.w = 351;
        p.advance();
        let Hit::Item(i) = p.hit(280, 139) else {
            panic!("expected an icon")
        };
        assert_eq!(i, 5);
        p.end_reflow();
        let file = PressedFile::press(&mut p, i, false, false).unwrap();
        assert_eq!(p.hit(280, 139), Hit::Item(7));
        assert_eq!(file.drag_entries(&p), Some(vec![file.entry.clone()]));
        assert!(!double_click_target(&p, 7));
        assert!(double_click_target(&p, 5));
        p.scroll = p.layout().row_height;
        assert_eq!(p.hit(280, 139), Hit::Item(11));
        assert!(file.selected(&p));
        assert!(!double_click_target(&p, 11));
        Ok(())
    }

    #[test]
    fn context_press_requires_the_displayed_file_at_both_ends() -> Result<(), String> {
        let mut p = panel()?;
        p.shown = true;
        p.begin_resize();
        p.rect.w = 351;
        p.advance();
        let target = button_hit(&mut p, 280, 139);
        assert_eq!(target, Hit::Item(5));
        let press = ContextPress::begin(&mut p, target).unwrap();
        assert!(press.matches(&p, target));
        p.end_reflow();
        assert_eq!(p.hit(280, 139), Hit::Item(7));
        assert!(!press.matches(&p, p.hit(280, 139)));
        assert!(!press.matches(&p, Hit::Body));
        let background = ContextPress::begin(&mut p, Hit::Body).unwrap();
        assert!(background.matches(&p, Hit::Body));
        assert!(!background.matches(&p, target));

        // A scan can rebuild every Arc without changing the file identity.
        let mut fresh = p.rows.clone();
        Arc::make_mut(&mut fresh[5].entry).modified += 1;
        p.replace(fresh, "");
        assert!(press.matches(&p, target));
        let mut rows = p.rows.clone();
        Arc::make_mut(&mut rows[5].entry).id = Some("replaced".into());
        p.replace(rows, "");
        assert!(!press.matches(&p, target));
        p.cfg.id += 1;
        assert!(!background.matches(&p, Hit::Body));
        p.shown = false;
        assert!(ContextPress::begin(&mut p, target).is_none());
        Ok(())
    }

    #[test]
    #[ignore = "Hidden panel on a private non-input desktop, no popup or file operation"]
    fn native_menu_press_tracks_all_selected_files() -> Result<(), String> {
        isolated::IsolatedDesktop::new().run(|| {
            let mut p = panel()?;
            p.shown = true;
            p.select(0, false, false);
            p.select(2, false, true);
            let target = Hit::Item(0);
            let press = ContextPress::begin(&mut p, target).unwrap();
            let mut rows = p.rows.clone();
            Arc::make_mut(&mut rows[2].entry).modified += 1;
            p.replace(rows, "");
            assert!(press.matches(&p, target));

            let mut rows = p.rows.clone();
            Arc::make_mut(&mut rows[2].entry).id = Some("replacement".into());
            p.replace(rows, "");
            assert_eq!(selected_names(&p), [0]);
            assert!(!press.matches(&p, target));
            p.select(2, false, true);
            assert!(!press.matches(&p, target));

            let press = ContextPress::begin(&mut p, target).unwrap();
            let mut rows = p.rows.clone();
            rows.remove(2);
            p.replace(rows, "");
            assert_eq!(selected_names(&p), [0]);
            assert!(!press.matches(&p, target));
            p.select(3, false, true);
            assert!(!press.matches(&p, target));
            Ok(())
        })
    }

    #[test]
    fn folder_remap_clears_old_input_before_the_next_scan() -> Result<(), String> {
        let mut p = panel()?;
        p.cfg.kind = Kind::Folder(PathBuf::from(r"C:\old"));
        let mut cfg = p.cfg.clone();
        let pressed = PressedFile::press(&mut p, 2, false, false).unwrap();
        p.searching = true;
        p.hover = Some(Hit::Item(2));
        p.scroll = 10;
        cfg.title = "相同目录，更改名称".into();
        p.update(&cfg, &Workspace::default(), p.rect, true, 96);
        assert!(pressed.selected(&p));
        let rows = p.rows.clone();
        cfg.kind = Kind::Folder(PathBuf::from(r"C:\new"));
        p.update(&cfg, &Workspace::default(), p.rect, true, 96);
        assert!(p.rows.is_empty() && p.len() == 0 && p.selected_entries().is_empty());
        assert!(p.focus.is_none() && p.hover.is_none() && !p.searching);
        assert!(p.scroll == 0 && p.selected.is_empty());
        assert!(!double_click_target(&p, 2) && pressed.drag_entries(&p).is_none());
        p.replace(rows, "");
        assert_eq!(p.len(), 24);
        assert!(!pressed.selected(&p));
        Ok(())
    }

    #[test]
    fn removed_or_toggled_file_cannot_drag_others_or_a_replacement() -> Result<(), String> {
        let mut p = panel()?;
        p.select(2, false, false);
        let file = PressedFile::press(&mut p, 4, false, true).unwrap();
        assert_eq!(file.drag_entries(&p).unwrap().len(), 2);
        let toggled = PressedFile::press(&mut p, 4, false, true).unwrap();
        assert_eq!(toggled.drag_entries(&p), None);
        let mut rows = p.rows.clone();
        Arc::make_mut(&mut rows[4].entry).id = Some("replacement".into());
        p.replace(rows, "");
        assert!(!double_click_target(&p, 4));
        p.select(4, false, false);
        assert_eq!(file.drag_entries(&p), None);
        Ok(())
    }

    fn widget() -> Result<Canvas, String> {
        use sirius_render::{ChecklistItem, Component};
        let cfg = Panel {
            kind: Kind::Widget(vec![
                Component::ProgressBar { value: 0.5 },
                Component::Checklist {
                    items: (0..9)
                        .map(|n| ChecklistItem {
                            id: format!("task-{n}"),
                            text: format!("检查第 {n} 项"),
                            checked: n % 2 == 0,
                        })
                        .collect(),
                },
                Component::ActionButton {
                    label: "打开项目".into(),
                    action_id: "open_project".into(),
                },
            ]),
            ..Default::default()
        };
        let mut p = Canvas::hidden_test_panel(&cfg)?;
        p.update(
            &cfg,
            &Workspace::default(),
            Rect {
                x: 0,
                y: 0,
                w: 260,
                h: 178,
            },
            true,
            96,
        );
        assert_eq!(unsafe { IsWindowVisible(p.h) }, 0);
        Ok(p)
    }

    #[test]
    fn widget_focus_scrolls_to_tasks_and_buttons_without_file_state() -> Result<(), String> {
        let mut p = widget()?;
        widget_key(&mut p, VK_TAB, false);
        assert_eq!(focused_widget(&p), Some((1, Some(0))));
        widget_key(&mut p, VK_TAB, true);
        assert_eq!(focused_widget(&p), Some((2, None)));
        assert!(p.scroll > 0);
        widget_key(&mut p, VK_UP, false);
        assert_eq!(focused_widget(&p), Some((1, Some(8))));
        widget_key(&mut p, VK_HOME, false);
        assert_eq!(p.scroll, 0);
        assert_eq!(focused_widget(&p), None);
        widget_key(&mut p, VK_NEXT, false);
        assert!(p.scroll > 0 && p.scroll < p.layout().max_scroll);
        widget_key(&mut p, VK_END, false);
        assert_eq!(p.scroll, p.layout().max_scroll);
        p.begin_resize();
        p.rect.w += 160;
        p.advance();
        assert!(!p.animating && p.selected_entries().is_empty() && p.focus.is_none());
        p.finish_resize(true);
        Ok(())
    }

    #[test]
    fn widget_release_requires_the_same_visible_unmodified_control() -> Result<(), String> {
        let mut p = widget()?;
        let target = (1, Some(0));
        let gesture = Gesture::Widget(target, p.widget_revision);
        let (_, [x, y, u, b]) = p.layout().widget_controls().next().unwrap();
        let (x, y) = ((x + u) / 2, (y + b) / 2);
        assert_eq!(gesture.widget_release(&p, x, y), Some(target));
        assert_eq!(gesture.widget_release(&p, x, y + 36), None);
        p.widget_focus = Some(target);
        let mut cfg = p.cfg.clone();
        let Kind::Widget(components) = &mut cfg.kind else {
            unreachable!()
        };
        let sirius_render::Component::Checklist { items } = &mut components[1] else {
            unreachable!()
        };
        items[0].checked = false;
        p.update(&cfg, &Workspace::default(), p.rect, true, 96);
        assert_eq!(p.widget_focus, Some(target));
        assert_eq!(gesture.widget_release(&p, x, y), None);
        let gesture = Gesture::Widget(target, p.widget_revision);
        p.update(&cfg, &Workspace::default(), p.rect, false, 96);
        assert_eq!(p.widget_focus, None);
        assert_eq!(gesture.widget_release(&p, x, y), None);
        Ok(())
    }

    #[test]
    fn widget_reused_panel_id_cannot_expose_old_directory_contents() -> Result<(), String> {
        let mut p = panel()?;
        p.select(1, false, false);
        p.searching = true;
        let rows = p.rows.clone();
        let cfg = widget()?.cfg.clone();
        p.update(&cfg, &Workspace::default(), p.rect, true, 96);
        p.replace(rows, "unexpected scan");
        assert!(p.is_widget() && p.rows.is_empty() && p.len() == 0);
        assert!(p.selected.is_empty() && p.focus.is_none() && !p.searching);
        assert!(p.selected_entries().is_empty() && p.status.is_empty());
        assert_eq!(p.hit(30, 90), Hit::Widget((1, Some(0))));
        Ok(())
    }

    #[test]
    fn title_bar_click_toggles_collapse_without_breaking_drag_or_rename() -> Result<(), String> {
        let pack = |x: i32, y: i32| ((x as u16 as u32) | ((y as u16 as u32) << 16)) as isize;
        let find_title_blank = |app: &App, id: Id| -> (i32, i32) {
            let p = &app.panels[&id];
            let y = sirius_render::header_height(p.dpi) / 2;
            let x = (0..p.rect.w)
                .rev()
                .find(|&x| p.hit(x, y) == Hit::Title)
                .expect("panel must have blank title bar area");
            (x, y)
        };
        let paint_one = |app: &mut App, id: Id| -> Result<(), String> {
            let p = app
                .panels
                .get_mut(&id)
                .ok_or_else(|| format!("panel {id} missing from app.panels"))?;
            if !p.shown {
                return Err(format!("panel {id} not shown (rect={:?})", p.rect));
            }
            p.paint(&app.icons)
        };
        let temp = tempfile::tempdir().map_err(|e| e.to_string())?;
        let desktop = temp.path().join("desktop");
        std::fs::create_dir(&desktop).map_err(|e| e.to_string())?;
        std::fs::write(desktop.join("report.txt"), b"Sirius").map_err(|e| e.to_string())?;
        let mut app = crate::diagnostic::make_app(temp.path().join("profile"), &desktop)?;
        app.guard = sirius_core::TopologyGuard::default();
        let mut ids = vec![2u64];
        let topo = app.topo.clone();
        let work = topo.primary().work;
        app.edit(|s| {
            ids.push(s.add("自定义分组".into(), Kind::Virtual));
            ids.push(s.add("文件夹面板".into(), Kind::Folder(desktop.clone())));
            ids.push(s.add(
                "任务卡片".into(),
                Kind::Widget(vec![sirius_render::Component::ProgressBar { value: 0.5 }]),
            ));
            ids.push(s.add("音乐播放器".into(), Kind::MediaPlayer(Default::default())));
            ids.push(s.add("日程表".into(), Kind::Calendar(Default::default())));
            for (idx, &id) in ids.iter().enumerate() {
                s.layouts.commit(
                    &topo,
                    id,
                    Rect {
                        x: work.x + 24 + (idx as i32 % 3) * 340,
                        y: work.y + 24 + (idx as i32 / 3) * 300,
                        w: 320,
                        h: 260,
                    },
                    true,
                );
            }
        });
        app.scan();
        app.sync();
        crate::diagnostic::pump(&mut app, std::time::Duration::from_secs(5), |a| a.ready)?;
        let result = (|| -> Result<(), String> {
            for &id in &ids {
                paint_one(&mut app, id)?;
            }

            // Single-clicking the blank title bar toggles collapse/expand on every panel kind.
            for &id in &ids {
                let (tx, ty) = find_title_blank(&app, id);
                assert!(!app.panels[&id].cfg.collapsed);
                app.input(id, WM_LBUTTONDOWN, 0, pack(tx, ty));
                app.input(id, WM_LBUTTONUP, 0, pack(tx, ty));
                assert!(app.panels[&id].cfg.collapsed, "panel {id} did not collapse");
                paint_one(&mut app, id)?;

                app.input(id, WM_LBUTTONDOWN, 0, pack(tx, ty));
                app.input(id, WM_LBUTTONUP, 0, pack(tx, ty));
                assert!(!app.panels[&id].cfg.collapsed, "panel {id} did not expand");
                paint_one(&mut app, id)?;
            }

            // Single-clicking the title text still enters inline rename without collapsing.
            let id = ids[0];
            let [lx, ly, rx, ry] = app.panels[&id].layout().title_text;
            let text_pt = pack((lx + rx) / 2, (ly + ry) / 2);
            app.input(id, WM_LBUTTONDOWN, 0, text_pt);
            app.input(id, WM_LBUTTONUP, 0, text_pt);
            assert!(app.panels[&id].editor.is_some());
            assert!(!app.panels[&id].cfg.collapsed);
            app.commit_rename();
            paint_one(&mut app, id)?;

            // Dragging the title bar (even back to the starting point) must not toggle collapse.
            let (tx, ty) = find_title_blank(&app, id);
            let origin = app.panels[&id].rect;
            app.input(id, WM_LBUTTONDOWN, 0, pack(tx, ty));
            app.input(id, WM_MOUSEMOVE, 0, pack(tx + 40, ty + 20));
            app.frame();
            app.input(id, WM_MOUSEMOVE, 0, pack(tx - 40, ty - 20));
            app.input(id, WM_LBUTTONUP, 0, pack(tx - 40, ty - 20));
            assert!(!app.panels[&id].cfg.collapsed);
            assert_eq!(app.panels[&id].rect, origin);
            paint_one(&mut app, id)?;

            // Cancelling a title press with Escape must not toggle collapse.
            app.input(id, WM_LBUTTONDOWN, 0, pack(tx, ty));
            app.input(id, WM_KEYDOWN, VK_ESCAPE as usize, 0);
            app.input(id, WM_LBUTTONUP, 0, pack(tx, ty));
            assert!(!app.panels[&id].cfg.collapsed);

            // Releasing after sliding onto the title text (within drag threshold) must not toggle.
            let edge_x = rx;
            assert_eq!(app.panels[&id].hit(edge_x, ty), Hit::Title);
            assert_eq!(app.panels[&id].hit(edge_x - 1, ty), Hit::TitleText);
            app.input(id, WM_LBUTTONDOWN, 0, pack(edge_x, ty));
            app.input(id, WM_LBUTTONUP, 0, pack(edge_x - 1, ty));
            assert!(!app.panels[&id].cfg.collapsed);
            assert!(app.panels[&id].editor.is_none());

            // Locked panels still collapse/expand on title click, while dragging does neither.
            app.panel_edit(id, |p| p.locked = true);
            paint_one(&mut app, id)?;
            let (tx, ty) = find_title_blank(&app, id);
            let locked_origin = app.panels[&id].rect;
            app.input(id, WM_LBUTTONDOWN, 0, pack(tx, ty));
            app.input(id, WM_MOUSEMOVE, 0, pack(tx + 40, ty));
            app.input(id, WM_MOUSEMOVE, 0, pack(tx, ty));
            app.input(id, WM_LBUTTONUP, 0, pack(tx, ty));
            assert!(!app.panels[&id].cfg.collapsed);
            assert_eq!(app.panels[&id].rect, locked_origin);

            app.input(id, WM_LBUTTONDOWN, 0, pack(tx, ty));
            app.input(id, WM_LBUTTONUP, 0, pack(tx, ty));
            assert!(app.panels[&id].cfg.collapsed);
            paint_one(&mut app, id)?;

            // Rapid second click (WM_LBUTTONDBLCLK) toggles back on release, and drags cleanly when unlocked.
            app.input(id, WM_LBUTTONDBLCLK, 0, pack(tx, ty));
            app.input(id, WM_LBUTTONUP, 0, pack(tx, ty));
            assert!(!app.panels[&id].cfg.collapsed);
            app.panel_edit(id, |p| p.locked = false);
            paint_one(&mut app, id)?;
            let before_drag = app.panels[&id].rect;
            app.input(id, WM_LBUTTONDBLCLK, 0, pack(tx, ty));
            app.input(id, WM_MOUSEMOVE, 0, pack(tx + 48, ty + 24));
            app.frame();
            app.input(id, WM_LBUTTONUP, 0, pack(tx + 48, ty + 24));
            assert!(!app.panels[&id].cfg.collapsed);
            assert_ne!(app.panels[&id].rect, before_drag);
            Ok(())
        })();
        let shut = app.shutdown();
        result.and(shut)
    }
}
