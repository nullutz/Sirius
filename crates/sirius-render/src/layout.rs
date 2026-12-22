use crate::{
    CalendarHit, MediaHit, View, WidgetTarget,
    calendar::{CalendarLayout, CalendarSplit},
    media::MediaLayout,
    widget::Flow,
};
use std::{
    cell::RefCell,
    ops::Range,
    sync::Arc,
    time::{Duration, Instant},
};
use taffy::prelude::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Title,
    TitleText,
    Collapse,
    Menu,
    Search,
    Resize,
    Body,
    Item(usize),
    Widget(WidgetTarget),
    Media(MediaHit),
    Calendar(CalendarHit),
    Scroll,
}

pub(crate) fn px(dpi: u32, dip: i32) -> i32 {
    (dip * dpi.clamp(48, 768) as i32 + 48) / 96
}

pub fn header_height(dpi: u32) -> i32 {
    px(dpi, 42)
}

/// All geometry is shared by hit testing and painting. Only a single template row
/// is laid out by Taffy, irrespective of the number of files in the directory.
pub struct Layout {
    pub columns: usize,
    pub row_height: i32,
    pub max_scroll: i32,
    pub scroll: i32,
    /// Clickable title ink and full editing field, both in physical client pixels.
    pub title_text: [i32; 4],
    pub title_editor: [i32; 4],
    pub(crate) badge: Option<[i32; 4]>,
    pub(crate) count: usize,
    pub(crate) header: i32,
    pub(crate) button: i32,
    pub(crate) body: [i32; 4],
    pub(crate) widget: Option<std::rc::Rc<Flow>>,
    pub(crate) media: Option<MediaLayout>,
    pub(crate) calendar: Option<CalendarLayout>,
    pub(crate) dpi: u32,
    pub(crate) icon: i32,
    pub(crate) status: i32,
    pub(crate) grip: i32,
    pub(crate) width: i32,
    pub(crate) height: i32,
    pub(crate) collapsed: bool,
    list: bool,
    pub(crate) locked: bool,
    pub(crate) thumb: Option<[i32; 4]>,
    col_edges: Arc<[i32]>,
}

// Reuse row geometry across hit tests and scrolling. The cache contains no
// item names, selections, or thumbnail references.
struct RowTemplate {
    x: i32,
    width: i32,
    columns: usize,
    edges: Arc<[i32]>,
}
thread_local! {
    static ROWS:RefCell<Vec<RowTemplate>>=const {RefCell::new(Vec::new())};
}

fn column_edges(x: i32, width: i32, columns: usize) -> Arc<[i32]> {
    ROWS.with(|cache| {
        let mut cache = cache.borrow_mut();
        if let Some(existing) = cache
            .iter()
            .find(|e| (e.x, e.width, e.columns) == (x, width, columns))
        {
            return existing.edges.clone();
        }
        let edges: Arc<[i32]> = compute_edges(x, width, columns)
            .unwrap_or_else(|_| {
                (0..=columns)
                    .map(|i| x + i as i32 * width / columns as i32)
                    .collect()
            })
            .into();
        if cache.len() >= 8 {
            cache.remove(0);
        }
        cache.push(RowTemplate {
            x,
            width,
            columns,
            edges: edges.clone(),
        });
        edges
    })
}

fn compute_edges(x: i32, width: i32, columns: usize) -> Result<Vec<i32>, taffy::TaffyError> {
    let mut tree: TaffyTree<()> = TaffyTree::with_capacity(columns + 1);
    let children = (0..columns)
        .map(|_| tree.new_leaf(Style::default()))
        .collect::<Result<Vec<_>, _>>()?;
    let row = tree.new_with_children(
        Style {
            display: Display::Grid,
            size: Size {
                width: length(width as f32),
                height: length(1.0),
            },
            grid_template_columns: vec![fr(1.0); columns],
            ..Default::default()
        },
        &children,
    )?;
    tree.compute_layout(row, Size::MAX_CONTENT)?;
    let mut edges = Vec::with_capacity(columns + 1);
    for child in children {
        edges.push(x + tree.layout(child)?.location.x.round() as i32);
    }
    edges.push(x + width);
    Ok(edges)
}

impl Layout {
    pub(crate) fn new(view: &View<'_>) -> Self {
        let dip = |v| px(view.dpi, v);
        let width = view.width.clamp(1, 32768);
        let height = view.height.clamp(1, 32768);
        let is_applet = view.media.is_some() || view.calendar.is_some();
        let is_widget = view.widget.is_some() || is_applet;
        let count = if is_widget {
            0
        } else if view.total_items > 0 {
            view.total_items
        } else {
            view.items.len()
        };
        let header = header_height(view.dpi);
        let button = dip(33).min(width / 4);
        let mut end = width - button * if view.collapsed || is_widget { 1 } else { 2 };
        if view.locked {
            end -= dip(21);
        }
        let badge_width = dip(14 + count.to_string().len() as i32 * 7);
        let badge = (!is_widget && end - button - badge_width >= dip(62)).then(|| {
            let bounds = [
                end - badge_width - dip(4),
                header / 2 - dip(10),
                end - dip(4),
                header / 2 + dip(10),
            ];
            end -= badge_width + dip(8);
            bounds
        });
        let title_width = crate::draw::title_width(view.title, view.dpi);
        let title_text = [
            button,
            header / 2 - dip(12),
            (button + title_width + dip(2)).min(end),
            header / 2 + dip(12),
        ];
        let title_editor = [
            button - dip(4),
            header / 2 - dip(14),
            end,
            header / 2 + dip(14),
        ];
        let status = if !view.status.is_empty() && count > 0 {
            dip(24)
        } else {
            0
        };
        const GRIP_DIP: i32 = 15;
        const INSET_DIP: i32 = 8;
        let grip = dip(GRIP_DIP);
        let search = if !is_widget && (view.searching || !view.search.is_empty()) {
            dip(34)
        } else {
            0
        };
        let top = header + dip(2) + search;
        let bottom = if view.collapsed {
            top
        } else {
            (height - dip(10) - status).max(top)
        };
        let inset = dip(INSET_DIP);
        let body_width = (width - inset - grip).max(1);
        let body = [inset, top, inset + body_width, bottom];
        let icon_dip = view.icon_size.clamp(16, 96) as i32;
        let icon = dip(icon_dip);
        let widget = view.widget.map(|data| {
            if view.collapsed {
                Default::default()
            } else {
                Flow::get(data, body_width, view.dpi)
            }
        });
        let media = view.media.as_ref().and_then(|m| {
            (!view.collapsed).then(|| MediaLayout::compute(body, view.dpi, m))
        });
        let calendar = view.calendar.as_ref().and_then(|c| {
            (!view.collapsed).then(|| CalendarLayout::compute(body, view.dpi, view.scroll, c))
        });
        let cols = if view.list || is_widget {
            1
        } else {
            // Round the whole minimum width once, not each column separately.
            // This is the largest integral n for which px(dpi, n) <= width.
            let available_dip = (width * 96 + 47) / view.dpi.clamp(48, 768) as i32;
            ((available_dip - INSET_DIP - GRIP_DIP) / (icon_dip + 28).max(82)).clamp(1, 256)
                as usize
        };
        let row_height = if let Some(cal) = &calendar {
            cal.event_row_height + cal.event_row_gap
        } else if is_widget {
            dip(36)
        } else if view.list {
            icon + dip(8)
        } else {
            icon + dip(37)
        };
        let content_height = if let Some(cal) = &calendar {
            cal.content_height
        } else if media.is_some() {
            0
        } else if let Some(flow) = &widget {
            flow.height
        } else {
            count
                .div_ceil(cols)
                .saturating_mul(row_height as usize)
                .min(i32::MAX as usize) as i32
        };
        let (scroll_top, viewport) = if let Some(cal) = &calendar {
            (
                cal.events_viewport[1],
                (cal.events_viewport[3] - cal.events_viewport[1]).max(0),
            )
        } else {
            (top, bottom - top)
        };
        let max_scroll = if let Some(cal) = &calendar {
            cal.max_scroll
        } else if viewport > 0 {
            (content_height - viewport).max(0)
        } else {
            0
        };
        let scroll = view.scroll.clamp(0, max_scroll);
        let thumb = (max_scroll > 0).then(|| {
            let track = (viewport - grip / 2).max(1);
            let length = ((track as i64 * viewport as i64 / content_height.max(1) as i64) as i32)
                .max(dip(22))
                .min(track);
            let y = scroll_top + ((track - length) as i64 * scroll as i64 / max_scroll as i64) as i32;
            [width - dip(7), y, width - dip(4), y + length]
        });
        let col_edges = column_edges(body[0], body_width, cols);
        Self {
            columns: cols,
            row_height,
            max_scroll,
            scroll,
            title_text,
            title_editor,
            badge,
            count,
            header,
            button,
            body,
            widget,
            media,
            calendar,
            dpi: view.dpi,
            icon,
            width,
            height,
            collapsed: view.collapsed,
            list: view.list,
            locked: view.locked,
            grip,
            thumb,
            status,
            col_edges,
        }
    }

    pub fn hit(&self, x: i32, y: i32) -> Hit {
        self.hit_with_reflow(x, y, &[])
    }

    /// Use the same client clip and the same visible rectangles as the
    /// current paint pass, including gaps between tiles during a row break.
    pub fn hit_with_reflow(&self, x: i32, y: i32, frame: &[(usize, [i32; 4])]) -> Hit {
        if !(0..self.width).contains(&x) || !(0..self.height).contains(&y) {
            return Hit::Body;
        }
        if y < self.header {
            return if x < self.button {
                Hit::Collapse
            } else if x >= self.width - self.button {
                Hit::Menu
            } else if !self.collapsed
                && self.widget.is_none()
                && self.media.is_none()
                && self.calendar.is_none()
                && x >= self.width - 2 * self.button
            {
                Hit::Search
            } else if (self.title_text[0]..self.title_text[2]).contains(&x)
                && (self.title_text[1]..self.title_text[3]).contains(&y)
            {
                Hit::TitleText
            } else {
                Hit::Title
            };
        }
        if self.collapsed {
            return Hit::Body;
        }
        if !self.locked && x >= self.width - self.grip && y >= self.height - self.grip {
            return Hit::Resize;
        }
        let [left, top, right, bottom] = self.body;
        if top - self.header > self.grip && y < top {
            return Hit::Search;
        }
        if y < top || y >= bottom {
            return Hit::Body;
        }
        if self.thumb.is_some() && x >= right {
            return Hit::Scroll;
        }
        if x < left || x >= right {
            return Hit::Body;
        }
        if let Some(media) = &self.media {
            return media.hit(x, y).map_or(Hit::Body, Hit::Media);
        }
        if let Some(cal) = &self.calendar {
            return cal.hit(x, y, self.dpi).map_or(Hit::Body, Hit::Calendar);
        }
        if self.widget.is_some() {
            return self
                .widget_controls()
                .find_map(|(target, [l, t, r, b])| {
                    ((l..r).contains(&x) && (t..b).contains(&y)).then_some(Hit::Widget(target))
                })
                .unwrap_or(Hit::Body);
        }
        if !frame.is_empty() {
            return frame
                .iter()
                .find_map(|&(i, [l, t, r, b])| {
                    (i < self.count && (l..r).contains(&x) && (t..b).contains(&y))
                        .then_some(Hit::Item(i))
                })
                .unwrap_or(Hit::Body);
        }
        let col = self
            .col_edges
            .partition_point(|edge| *edge <= x)
            .saturating_sub(1);
        let row = ((y - top + self.scroll) / self.row_height) as usize;
        let idx = row * self.columns + col;
        if idx < self.count {
            Hit::Item(idx)
        } else {
            Hit::Body
        }
    }

    /// All actionable rows in tab order, including those outside the viewport.
    pub fn widget_controls(
        &self,
    ) -> impl DoubleEndedIterator<Item = (WidgetTarget, [i32; 4])> + '_ {
        self.widget
            .iter()
            .flat_map(|flow| flow.rows.iter())
            .filter_map(|row| Some((row.target?, row.rect(self.body, self.scroll))))
    }

    pub fn viewport(&self) -> [i32; 4] {
        self.body
    }

    pub fn calendar_is_compact(&self) -> bool {
        self.calendar
            .as_ref()
            .is_some_and(|c| c.split == CalendarSplit::Compact)
    }

    pub fn media_progress_permille(&self, x: i32) -> Option<u16> {
        self.media.as_ref()?.progress_permille(x)
    }

    /// Scroll only as far as needed to reveal a keyboard-focused control.
    pub fn reveal_widget(&self, target: WidgetTarget) -> i32 {
        let Some((_, [_, y, _, bottom])) = self.widget_controls().find(|(t, _)| *t == target)
        else {
            return self.scroll;
        };
        let above = y - self.body[1];
        let below = bottom - self.body[3];
        let delta = if above < 0 || below > above {
            above
        } else {
            below.max(0)
        };
        (self.scroll + delta).clamp(0, self.max_scroll)
    }

    /// Range in the full, filtered item list. Includes partially visible rows.
    pub fn visible(&self) -> Range<usize> {
        let height = self.body[3] - self.body[1];
        if height <= 0 || self.count == 0 {
            return 0..0;
        }
        let first = (self.scroll / self.row_height) as usize;
        let end = ((self.scroll + height) as usize).div_ceil(self.row_height as usize);
        (first * self.columns).min(self.count)..(end * self.columns).min(self.count)
    }

    /// Bounds used to paint a file tile, including its transient position
    /// during reflow. Use the index from `hit_with_reflow` for the same frame.
    pub fn tile_bounds(&self, i: usize, frame: &[(usize, [i32; 4])]) -> Option<[i32; 4]> {
        if i >= self.count {
            return None;
        }
        if frame.is_empty() {
            Some(self.rect(i))
        } else {
            frame
                .iter()
                .find(|(j, _)| *j == i)
                .map(|&(_, bounds)| bounds)
        }
    }

    /// Physical icon bounds for a tile in the same frame as hit testing.
    /// The drag hotspot and both paint backends use the same DIP rounding.
    pub fn icon_bounds(&self, [x, y, right, _]: [i32; 4], list: bool, dpi: u32) -> [i32; 4] {
        let size = self.icon;
        let (left, top) = if list {
            (x + px(dpi, 7), y + (self.row_height - size) / 2)
        } else {
            ((x + right) / 2 - size / 2, y + px(dpi, 4))
        };
        [left, top, left + size, top + size]
    }

    pub(crate) fn rect(&self, i: usize) -> [i32; 4] {
        let col = i % self.columns;
        let y = self.body[1] + ((i / self.columns) as i32 * self.row_height - self.scroll);
        [
            self.col_edges[col],
            y,
            self.col_edges[col + 1],
            y + self.row_height,
        ]
    }

    pub fn intersecting(&self, rect: [i32; 4]) -> Vec<usize> {
        self.intersecting_with_reflow(rect, &[])
    }

    /// Use the same clipped tile rectangles as hit_with_reflow, including
    /// partially visible rows and gaps while a tile crosses a row break.
    pub fn intersecting_with_reflow(
        &self,
        rect: [i32; 4],
        frame: &[(usize, [i32; 4])],
    ) -> Vec<usize> {
        let [x, y, u, v] = rect;
        let left = x.min(u).max(self.body[0]);
        let right = x.max(u).min(self.body[2]);
        let top = y.min(v).max(self.body[1]);
        let bottom = y.max(v).min(self.body[3]);
        if left >= right || top >= bottom {
            return vec![];
        }
        let overlaps = |[l, t, r, b]: [i32; 4]| l < right && t < bottom && left < r && top < b;
        if frame.is_empty() {
            self.visible().filter(|&i| overlaps(self.rect(i))).collect()
        } else {
            frame
                .iter()
                .filter_map(|&(i, area)| (i < self.count && overlaps(area)).then_some(i))
                .collect()
        }
    }

    pub fn ensure_visible(&self, index: usize) -> i32 {
        if index >= self.count || self.collapsed {
            return self.scroll;
        }
        let y = (index / self.columns)
            .saturating_mul(self.row_height as usize)
            .min(i32::MAX as usize) as i32;
        let viewport = self.body[3] - self.body[1];
        let min = y.saturating_add((self.row_height - viewport).min(0));
        self.scroll.clamp(min, y).clamp(0, self.max_scroll)
    }

    /// Center the scroll thumb at the specified client pixel.
    pub fn scroll_at(&self, y: i32) -> i32 {
        let Some([_, top, _, bottom]) = self.thumb else {
            return 0;
        };
        let size = bottom - top;
        let travel = (self.body[3] - self.body[1] - self.grip / 2 - size).max(1);
        let target = (y as i64 - self.body[1] as i64 - (size / 2) as i64).clamp(0, travel as i64);
        ((self.max_scroll as i64 * target + travel as i64 / 2) / travel as i64) as i32
    }
}

/// Anchor a resize to the same item and fractional row instead of recomputing
/// an anchor after each column change (which accumulates rounding errors).
#[derive(Clone, Copy)]
struct Anchor {
    first: usize,
    offset: i32,
    count: usize,
    row_height: i32,
}

impl Anchor {
    fn compatible(self, l: &Layout) -> bool {
        !l.collapsed
            && !l.list
            && l.count == self.count
            && l.row_height == self.row_height
            && l.body[3] > l.body[1]
    }
}

/// The grid is continuous in column count. At integer endpoints these are the
/// exact Taffy row proportions. Each row remains ordered throughout a change.
#[derive(Clone, Copy, PartialEq)]
struct Grid {
    first: f64,
    top: f64,
    columns: f64,
    width: f64,
}

impl Grid {
    fn new(l: &Layout, anchor: Anchor) -> Self {
        let row = anchor.first / l.columns;
        Self {
            first: (row * l.columns) as f64,
            top: (l.body[1] - l.scroll) as f64 + row as f64 * l.row_height as f64,
            columns: l.columns as f64,
            width: (l.body[2] - l.body[0]) as f64,
        }
    }

    fn needs_motion(self, target: Self, count: usize) -> bool {
        // Adding or removing empty columns can leave the occupied cells
        // exactly in place, e.g. going from two to four columns at equal pitch.
        self != target
            && !(count as f64 <= self.columns.min(target.columns)
                && self.first == target.first
                && self.top == target.top
                && self.width / self.columns == target.width / target.columns)
    }

    fn visible(self, l: &Layout, out: &mut Vec<(usize, [i32; 4])>) {
        let [left, top, right, bottom] = l.body;
        let height = l.row_height as f64;
        let above = ((top as f64 - self.top) / height).floor();
        let below = ((bottom as f64 - self.top) / height).ceil();
        let start = (self.first + above * self.columns - 0.5).floor().max(0.) as usize;
        let end = (self.first + below * self.columns + 0.5).ceil().max(0.) as usize;
        let cell = self.width / self.columns;
        for i in start..end.min(l.count) {
            let pos = i as f64 - self.first + 0.5;
            let row = (pos / self.columns).floor();
            let col = pos - row * self.columns;
            let y = (self.top + row * height).round() as i32;
            if y >= bottom || y + l.row_height <= top {
                continue;
            }
            // At row breaks, slide the whole tile out before entering from
            // the opposite edge. Accelerate past the right edge of this grid
            // as the last half-cell runs out. This hides the wrap even when
            // the window is growing faster than the grid. Never reference
            // the target width for motion: reversing must preserve positions.
            let leading = (col - 0.5).min(0.);
            let trailing = (col - self.columns + 0.5).max(0.);
            if trailing >= 0.5 {
                continue;
            }
            let shift = leading + trailing / (1. - (2. * trailing).powi(4));
            let edge = |offset: f64| (left as f64 + (col + offset + shift) * cell).round() as i32;
            let a = edge(-0.5);
            let b = edge(0.5);
            if a < right && b > left {
                out.push((i, [a, y, b, y + l.row_height]));
            }
        }
    }
}

#[derive(Clone, Copy)]
struct Transition {
    source: Grid,
    since: Instant,
}

impl Transition {
    const DURATION: Duration = Duration::from_millis(108);
    fn sample(self, target: Grid, now: Instant) -> Option<Grid> {
        let elapsed = now.saturating_duration_since(self.since);
        if elapsed >= Self::DURATION {
            return None;
        }
        let t = elapsed.as_secs_f64() / Self::DURATION.as_secs_f64();
        // Start promptly when the pointer crosses another threshold, then
        // decelerate to zero at the final slot.
        let ease = t * (1. + t - t * t);
        let blend = |a: f64, b: f64| a + (b - a) * ease;
        Some(Grid {
            first: blend(self.source.first, target.first),
            top: blend(self.source.top, target.top),
            columns: blend(self.source.columns, target.columns),
            width: blend(self.source.width, target.width),
        })
    }
}

/// Per-panel resize animation. Only the visible frame is kept. No file data,
/// icons or per-directory arrays are retained by the animation.
#[derive(Default)]
pub struct Reflow {
    base: Option<(Anchor, Grid)>,
    transition: Option<Transition>,
    frame: Vec<(usize, [i32; 4])>,
}

impl Reflow {
    pub fn start(&mut self, layout: &Layout) {
        self.clear();
        if layout.collapsed || layout.list || layout.visible().is_empty() {
            return;
        }
        let anchor = Anchor {
            first: layout.visible().start,
            offset: layout.scroll % layout.row_height,
            count: layout.count,
            row_height: layout.row_height,
        };
        self.base = Some((anchor, Grid::new(layout, anchor)));
    }

    /// Apply to the view's scroll before computing the layout passed to update.
    pub fn anchored_scroll(&self, layout: &Layout) -> i32 {
        let Some((anchor, _)) = self.base.filter(|(a, _)| a.compatible(layout)) else {
            return layout.scroll;
        };
        let row = anchor.first / layout.columns;
        row.saturating_mul(layout.row_height as usize)
            .saturating_add(anchor.offset as usize)
            .min(layout.max_scroll as usize) as i32
    }

    /// Returns true while another frame is needed. On completion bounds are
    /// empty, so the caller paints one final frame using exact layout geometry.
    pub fn update(&mut self, layout: &Layout, now: Instant) -> bool {
        self.frame.clear();
        let Some((anchor, previous)) = self.base.filter(|(a, _)| a.compatible(layout)) else {
            self.start(layout);
            return false;
        };
        let target = Grid::new(layout, anchor);
        if previous.columns != target.columns {
            // Re-target from the in-flight grid, never from a future endpoint.
            let source = self
                .transition
                .and_then(|t| t.sample(previous, now))
                .unwrap_or(previous);
            self.transition = source
                .needs_motion(target, layout.count)
                .then_some(Transition { source, since: now });
        }
        self.base = Some((anchor, target));
        let Some(grid) = self.transition.and_then(|t| t.sample(target, now)) else {
            self.transition = None;
            return false;
        };
        grid.visible(layout, &mut self.frame);
        if self.frame.is_empty() {
            // A very narrow clip can exclude the last item at a row break.
            // Settle immediately rather than blinking back to regular layout.
            self.transition = None;
            return false;
        }
        true
    }

    pub fn clear(&mut self) {
        self.base = None;
        self.transition = None;
        self.frame.clear();
    }

    pub fn bounds(&self) -> &[(usize, [i32; 4])] {
        &self.frame
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resize_grid(width: i32, scroll: i32) -> Layout {
        View {
            width,
            height: 274,
            total_items: 10_000,
            scroll,
            ..Default::default()
        }
        .layout()
    }

    #[test]
    fn grid_breakpoints_scale_as_a_whole_without_per_column_drift() {
        for dpi in [96, 108, 120, 132, 144, 168, 192, 216, 240] {
            for icon_size in [16, 40, 54, 55, 73, 96] {
                for count in [2, 3, 4, 5, 8, 12] {
                    let threshold = px(dpi, 23 + count * (icon_size as i32 + 28).max(82));
                    for width in [threshold - 1, threshold, threshold + 1] {
                        let layout = View {
                            width,
                            height: px(dpi, 380),
                            dpi,
                            icon_size,
                            total_items: 100,
                            ..Default::default()
                        }
                        .layout();
                        let expected = count as usize - usize::from(width < threshold);
                        assert_eq!(
                            layout.columns, expected,
                            "dpi={dpi} icon={icon_size} w={width}"
                        );
                        let [x, y, _, _] = layout.viewport();
                        assert_eq!(
                            layout.hit(x + 4, y + layout.row_height + 4),
                            Hit::Item(expected)
                        );
                    }
                }
            }
        }
    }

    fn check_frame(reflow: &Reflow, layout: &Layout) {
        let [left, top, right, bottom] = layout.body;
        assert!(!reflow.bounds().is_empty());
        for &(i, [x, y, u, v]) in reflow.bounds() {
            assert!(i < layout.count && u > left && x < right && y < bottom && v > top);
        }
        for pair in reflow.bounds().windows(2) {
            let [(i, a), (j, b)] = pair else {
                unreachable!()
            };
            assert!(i < j, "indices must be strictly increasing");
            assert!(
                a[3] <= b[1] || a[1] == b[1] && a[2] <= b[0],
                "tiles overlap: {pair:?}"
            );
        }
    }

    #[test]
    fn reflow_preserves_first_frame_and_settles_while_width_keeps_changing() {
        let old = resize_grid(350, 0);
        let new = resize_grid(351, 0);
        assert_eq!((old.columns, new.columns), (3, 4));
        let now = Instant::now();
        let mut reflow = Reflow::default();
        reflow.start(&old);
        assert!(reflow.update(&new, now));
        let old_items = old.visible().map(|i| (i, old.rect(i))).collect::<Vec<_>>();
        assert_eq!(reflow.bounds(), old_items);
        for t in 1..108 {
            let layout = resize_grid(351 + t / 2, 0);
            assert!(reflow.update(&layout, now + Duration::from_millis(t as u64)));
            check_frame(&reflow, &layout);
            if t == 35 {
                // Icons in the first row drift toward their new slots.
                let x = reflow.bounds()[2].1[0];
                assert!(new.rect(2)[0] < x && x < old.rect(2)[0]);
            }
        }
        assert!(!reflow.update(&resize_grid(407, 0), now + Transition::DURATION));
        assert!(reflow.bounds().is_empty());
    }

    #[test]
    fn hit_tracks_painted_tiles_instead_of_destination_slots() {
        let old = resize_grid(350, 0);
        let new = resize_grid(351, 0);
        let mut reflow = Reflow::default();
        reflow.start(&old);
        let now = Instant::now();
        assert!(reflow.update(&new, now));
        assert_eq!(new.hit(280, 139), Hit::Item(7));
        assert_eq!(new.hit_with_reflow(280, 139, reflow.bounds()), Hit::Item(5));
        for ms in 1..108 {
            assert!(reflow.update(&new, now + Duration::from_millis(ms)));
            let [left, top, right, bottom] = new.body;
            for &(i, [x, y, u, v]) in reflow.bounds() {
                let cx = (x.max(left) + u.min(right)) / 2;
                let cy = (y.max(top) + v.min(bottom)) / 2;
                assert_eq!(new.hit_with_reflow(cx, cy, reflow.bounds()), Hit::Item(i));
            }
        }
        assert!(!reflow.update(&new, now + Transition::DURATION));
        assert_eq!(new.hit_with_reflow(280, 139, reflow.bounds()), Hit::Item(7));
    }

    #[test]
    fn reflow_hits_respect_the_body_clip_and_empty_spaces() {
        let layout = resize_grid(351, 20);
        let partial = [(8, [-30, 10, 70, 83]), (9, [100, 10, 200, 83])];
        assert_eq!(layout.hit_with_reflow(18, 30, &partial), Hit::Collapse);
        assert_eq!(layout.hit_with_reflow(4, 50, &partial), Hit::Body);
        assert_eq!(layout.hit_with_reflow(8, 50, &partial), Hit::Item(8));
        assert_eq!(layout.hit_with_reflow(70, 50, &partial), Hit::Body);
        assert_eq!(layout.hit_with_reflow(100, 50, &partial), Hit::Item(9));
        assert_eq!(layout.hit_with_reflow(100, 83, &partial), Hit::Body);
        assert_eq!(layout.hit_with_reflow(348, 100, &partial), Hit::Scroll);
        assert_eq!(layout.hit_with_reflow(348, 270, &partial), Hit::Resize);
        assert_eq!(
            layout.intersecting_with_reflow([0, 0, 5, 83], &partial),
            Vec::<usize>::new()
        );
        assert_eq!(
            layout.intersecting_with_reflow([70, 50, 100, 80], &partial),
            Vec::<usize>::new()
        );
        assert_eq!(
            layout.intersecting_with_reflow([200, 100, 9, 20], &partial),
            vec![8, 9]
        );
    }

    #[test]
    fn reflow_marquee_uses_the_visible_row_in_both_directions() {
        let old = resize_grid(350, 0);
        let new = resize_grid(351, 0);
        let mut reflow = Reflow::default();
        reflow.start(&old);
        assert!(reflow.update(&new, Instant::now()));
        for rect in [[4, 120, 280, 149], [280, 149, 4, 120]] {
            assert_eq!(new.intersecting(rect), vec![4, 5, 6, 7]);
            assert_eq!(
                new.intersecting_with_reflow(rect, reflow.bounds()),
                vec![3, 4, 5]
            );
        }
    }

    #[test]
    fn reflow_reverses_from_the_in_flight_position() {
        let old = resize_grid(350, 0);
        let new = resize_grid(351, 0);
        let mut reflow = Reflow::default();
        reflow.start(&old);
        let start = Instant::now();
        assert!(reflow.update(&new, start));
        let mid = start + Duration::from_millis(37);
        assert!(reflow.update(&new, mid));
        let before = reflow.bounds().to_vec();
        assert!(reflow.update(&old, mid));
        assert_eq!(reflow.bounds(), before);
        for t in 1..108 {
            assert!(reflow.update(&old, mid + Duration::from_millis(t)));
            check_frame(&reflow, &old);
        }
        assert!(!reflow.update(&old, mid + Transition::DURATION));
        assert!(reflow.bounds().is_empty());
    }

    #[test]
    fn reflow_keeps_deep_scroll_anchor_without_walking_the_directory() {
        let old = resize_grid(350, 73 * 1001 + 21);
        assert_eq!(old.visible().start, 3003);
        let mut reflow = Reflow::default();
        reflow.start(&old);
        let now = Instant::now();
        for (t, width) in [351, 353, 436, 600, 513, 406, 350, 349]
            .into_iter()
            .enumerate()
        {
            let scroll = reflow.anchored_scroll(&resize_grid(width, old.scroll));
            let next = resize_grid(width, scroll);
            assert_eq!(scroll % 73, 21);
            assert!(next.visible().contains(&3003));
            assert!(reflow.update(&next, now + Duration::from_millis(17 * t as u64)));
            check_frame(&reflow, &next);
            assert!(reflow.bounds().len() <= 32);
            assert!(
                reflow
                    .bounds()
                    .iter()
                    .all(|&(i, _)| (2995..3035).contains(&i))
            );
        }
        assert_eq!(reflow.anchored_scroll(&old), old.scroll);
        reflow.clear();
        assert!(reflow.bounds().is_empty());
        assert_eq!(reflow.anchored_scroll(&resize_grid(351, 0)), 0);
    }

    #[test]
    fn reflow_skips_unchanged_columns_and_cancels_incompatible_grids() {
        let mut reflow = Reflow::default();
        let old = resize_grid(350, 0);
        let now = Instant::now();
        reflow.start(&old);
        assert!(!reflow.update(&resize_grid(330, 0), now));
        let mut few = View {
            width: 187,
            total_items: 2,
            ..Default::default()
        };
        reflow.start(&few.layout());
        few.width = 351;
        assert!(!reflow.update(&few.layout(), now));
        for view in [
            View {
                list: true,
                total_items: 10_000,
                ..Default::default()
            },
            View {
                collapsed: true,
                total_items: 10_000,
                ..Default::default()
            },
            View {
                icon_size: 64,
                total_items: 10_000,
                ..Default::default()
            },
            View {
                total_items: 12,
                ..Default::default()
            },
            View::default(),
        ] {
            reflow.start(&old);
            assert!(reflow.update(&resize_grid(351, 0), now));
            assert!(!reflow.update(&view.layout(), now));
            assert!(reflow.bounds().is_empty());
        }
    }

    #[test]
    fn reflow_clamps_bottom_anchor_on_large_resizes_and_respects_dpi() {
        for dpi in [96, 120, 144, 192] {
            let mut view = View {
                width: px(dpi, 285),
                height: px(dpi, 274),
                dpi,
                scroll: i32::MAX,
                total_items: 10_000,
                ..Default::default()
            };
            let old = view.layout();
            let mut reflow = Reflow::default();
            reflow.start(&old);
            let start = Instant::now();
            view.width = px(dpi, 1098);
            view.scroll = reflow.anchored_scroll(&view.layout());
            let large = view.layout();
            assert_eq!(large.scroll, large.max_scroll);
            assert_eq!(large.visible().end, 10_000);
            for (t, layout) in [(0, &large), (150, &old)] {
                for ms in 0..108 {
                    assert!(reflow.update(layout, start + Duration::from_millis(t + ms)));
                    check_frame(&reflow, layout);
                }
                assert!(!reflow.update(layout, start + Duration::from_millis(t + 108)));
                assert!(reflow.bounds().is_empty());
            }
            assert_eq!(reflow.anchored_scroll(&old), old.scroll);
        }
    }

    #[test]
    fn title_ink_is_distinct_from_drag_space_and_controls() {
        for dpi in [96, 120, 144, 168, 192] {
            for collapsed in [false, true] {
                let mut v = View {
                    title: "文档",
                    width: px(dpi, 330),
                    dpi,
                    collapsed,
                    locked: true,
                    total_items: 500,
                    ..Default::default()
                };
                let l = v.layout();
                let [x, _, u, _] = l.title_text;
                let y = header_height(dpi) / 2;
                assert_eq!(l.hit((x + u) / 2, y), Hit::TitleText);
                assert_eq!(l.hit(u + px(dpi, 5), y), Hit::Title);
                assert_eq!(l.hit(x + 1, 1), Hit::Title);
                assert_eq!(l.hit(x - 1, y), Hit::Collapse);
                assert_eq!(l.hit(v.width - 1, y), Hit::Menu);
                assert!(l.title_editor[2] < l.badge.unwrap()[0]);
                v.title = "非常长的标题 The long label should never conceal other header controls in the same panel";
                let long = v.layout();
                assert_eq!(long.title_text[2], long.title_editor[2]);
                assert_eq!(long.hit(long.title_text[2] - 1, y), Hit::TitleText);
                assert_eq!(long.hit(long.title_text[2], y), Hit::Title);
                if !collapsed {
                    assert_eq!(long.hit(v.width - px(dpi, 48), y), Hit::Search);
                }
            }
        }
    }
    #[test]
    fn list_and_grid_honor_the_same_icon_sizes() {
        for list in [false, true] {
            for icon_size in [16, 36, 64, 96] {
                let l = View {
                    width: 412,
                    height: 224,
                    dpi: 192,
                    list,
                    icon_size,
                    total_items: 10,
                    ..Default::default()
                }
                .layout();
                assert_eq!(l.icon, icon_size as i32 * 2);
                assert!(l.ensure_visible(9) > 0);
            }
        }
    }

    #[test]
    fn same_rectangles_for_pointer_and_marquee_at_fractional_scale() {
        for dpi in [96, 120, 144, 168, 192] {
            for list in [false, true] {
                let l = View {
                    width: 621,
                    height: 487,
                    total_items: 10000,
                    dpi,
                    list,
                    scroll: 9783,
                    ..Default::default()
                }
                .layout();
                assert!(l.visible().len() < 100);
                for i in l.visible() {
                    let [x, y, u, v] = l.rect(i);
                    for client_y in [y.max(l.body[1]), v.min(l.body[3]) - 1] {
                        assert_eq!(l.hit(x, client_y), Hit::Item(i));
                        assert_eq!(l.hit(u - 1, client_y), Hit::Item(i));
                    }
                    assert_eq!(l.intersecting([u, v, x, y]), vec![i]);
                }
            }
        }
    }

    #[test]
    fn scroll_bounds_and_keyboard() {
        let mut v = View {
            total_items: 10_000,
            ..Default::default()
        };
        let l = v.layout();
        assert_eq!(l.scroll_at(0), 0);
        assert_eq!(l.scroll_at(v.height), l.max_scroll);
        v.scroll = l.ensure_visible(9999);
        let end = v.layout();
        assert_eq!(v.scroll, l.max_scroll);
        assert!(end.visible().contains(&9999));
        assert_eq!(end.ensure_visible(0), 0);
        assert_eq!(end.ensure_visible(9999), v.scroll);
        v.total_items = 2;
        let short = v.layout();
        assert_eq!(short.scroll, 0);
        assert_eq!(short.visible(), 0..2);
    }

    #[test]
    fn header_and_footer_are_never_items() {
        let mut v = View {
            total_items: 100,
            searching: true,
            ..Default::default()
        };
        assert_eq!(v.layout().hit(1, 12), Hit::Collapse);
        assert_eq!(v.layout().hit(200, 50), Hit::Search);
        assert_eq!(v.layout().hit(359, 319), Hit::Resize);
        v.locked = true;
        assert_eq!(v.layout().hit(359, 319), Hit::Body);
        v.collapsed = true;
        assert!(v.layout().visible().is_empty());
        assert_eq!(v.layout().hit(359, 10), Hit::Menu);
    }
}
