//! Adaptive layout and hit geometry for the specialized Perpetual Calendar panel.
use crate::layout::px;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CalendarMode {
    #[default]
    Month,
    MonthPicker,
    YearPicker,
    DayDetail,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CalendarHit {
    Prev,
    Next,
    TitlePicker,
    Today,
    AddEvent,
    Sync,
    BackToMonth,
    Day(usize),
    PickMonth(u8),
    PickYear(i32),
    EventToggle(usize),
    EventEdit(usize),
}

#[derive(Clone, Copy, Default)]
pub struct CalendarDay<'a> {
    pub year: i32,
    pub month: u8,
    pub day: u8,
    pub in_month: bool,
    pub is_today: bool,
    pub is_selected: bool,
    pub is_weekend: bool,
    pub lunar: &'a str,
    pub is_festival: bool,
    pub event_count: u16,
    pub category_colors: [u32; 4],
    pub category_len: u8,
}

#[derive(Clone, Copy, Default)]
pub struct CalendarEventView<'a> {
    pub index: usize,
    pub title: &'a str,
    pub time_label: &'a str,
    pub category_label: &'a str,
    pub source_label: &'a str,
    pub color: u32,
    pub completed: bool,
    pub readonly: bool,
}

#[derive(Clone, Copy, Default)]
pub struct CalendarView<'a> {
    pub view_year: i32,
    pub view_month: u8,
    pub selected_date: (i32, u8, u8),
    pub selected_header: &'a str,
    pub selected_lunar: &'a str,
    pub mode: CalendarMode,
    pub week_starts_monday: bool,
    pub show_lunar: bool,
    pub weekdays: [&'a str; 7],
    pub days: &'a [CalendarDay<'a>],
    pub events: &'a [CalendarEventView<'a>],
    pub category_legend: &'a [(&'a str, u32)],
    pub syncing: bool,
    pub has_subscriptions: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CalendarSplit {
    Compact,
    TallSplit,
    WideSplit,
}

#[derive(Clone, Debug)]
pub(crate) struct CalendarLayout {
    pub split: CalendarSplit,
    pub show_calendar: bool,
    pub show_detail: bool,
    pub divider: Option<[i32; 4]>,
    // Calendar section
    pub nav_prev: [i32; 4],
    pub nav_title: [i32; 4],
    pub nav_next: [i32; 4],
    pub nav_today: [i32; 4],
    pub nav_sync: Option<[i32; 4]>,
    pub nav_add: Option<[i32; 4]>,
    pub weekday_row: [i32; 4],
    pub grid_area: [i32; 4],
    pub legend_area: Option<[i32; 4]>,
    // Detail section
    pub detail_hero: [i32; 4],
    pub detail_back: Option<[i32; 4]>,
    pub detail_header: [i32; 4],
    pub detail_lunar: Option<[i32; 4]>,
    pub detail_add: [i32; 4],
    pub events_viewport: [i32; 4],
    pub event_row_height: i32,
    pub event_row_gap: i32,
    pub content_height: i32,
    pub max_scroll: i32,
    pub scroll: i32,
    pub year_base: i32,
    pub mode: CalendarMode,
    pub day_count: usize,
    pub event_hits: Vec<(usize, bool)>,
}

impl CalendarLayout {
    pub fn compute(body: [i32; 4], dpi: u32, scroll: i32, view: &CalendarView<'_>) -> Self {
        let dip = |d| px(dpi, d);
        let pad = dip(6);
        let area = [
            body[0] + pad,
            body[1] + dip(2),
            (body[2] - pad).max(body[0] + pad + 1),
            (body[3] - dip(4)).max(body[1] + dip(2) + 1),
        ];
        let bw = (area[2] - area[0]).max(1);
        let bh = (area[3] - area[1]).max(1);
        let bw_dip = bw * 96 / dpi.clamp(48, 768) as i32;
        let bh_dip = bh * 96 / dpi.clamp(48, 768) as i32;

        let split = if bw_dip >= 440 {
            CalendarSplit::WideSplit
        } else if bh_dip >= 340 {
            CalendarSplit::TallSplit
        } else {
            CalendarSplit::Compact
        };

        let show_calendar = split != CalendarSplit::Compact || view.mode != CalendarMode::DayDetail;
        let show_detail = split != CalendarSplit::Compact || view.mode == CalendarMode::DayDetail;
        // If a compact panel was expanded to DayDetail and then resized wider/taller,
        // automatically show the Month grid alongside the detail pane.
        let effective_mode = if split != CalendarSplit::Compact && view.mode == CalendarMode::DayDetail
        {
            CalendarMode::Month
        } else {
            view.mode
        };

        let (cal_area, detail_area, divider) = match split {
            CalendarSplit::Compact => (area, area, None),
            CalendarSplit::TallSplit => {
                let cal_h = (bh * 56 / 100).clamp(dip(186), bh - dip(118));
                let div_y = area[1] + cal_h + dip(4);
                (
                    [area[0], area[1], area[2], area[1] + cal_h],
                    [area[0], div_y + dip(5), area[2], area[3]],
                    Some([area[0] + dip(4), div_y, area[2] - dip(4), div_y + dip(1)]),
                )
            }
            CalendarSplit::WideSplit => {
                let cal_w = (bw * 56 / 100).clamp(dip(236), bw - dip(176));
                let div_x = area[0] + cal_w + dip(6);
                (
                    [area[0], area[1], area[0] + cal_w, area[3]],
                    [div_x + dip(7), area[1], area[2], area[3]],
                    Some([div_x, area[1] + dip(4), div_x + dip(1), area[3] - dip(4)]),
                )
            }
        };

        // Calendar nav bar
        let nav_h = dip(30);
        let btn = dip(26);
        let ny = cal_area[1];
        let nav_prev = [cal_area[0], ny + dip(2), cal_area[0] + btn, ny + dip(2) + btn];

        let mut right_edge = cal_area[2];
        let nav_add = (!show_detail).then(|| {
            let r = [right_edge - btn, ny + dip(2), right_edge, ny + dip(2) + btn];
            right_edge -= btn + dip(4);
            r
        });
        let nav_sync = view.has_subscriptions.then(|| {
            let r = [right_edge - btn, ny + dip(2), right_edge, ny + dip(2) + btn];
            right_edge -= btn + dip(4);
            r
        });
        let today_w = dip(36);
        let nav_today = [
            (right_edge - today_w).max(nav_prev[2] + dip(4)),
            ny + dip(3),
            right_edge,
            ny + dip(27),
        ];
        right_edge = nav_today[0] - dip(4);

        let nav_next = [
            (right_edge - btn).max(nav_prev[2] + dip(24)),
            ny + dip(2),
            right_edge.max(nav_prev[2] + dip(24) + btn),
            ny + dip(2) + btn,
        ];
        let nav_title = [
            nav_prev[2] + dip(2),
            ny + dip(2),
            nav_next[0] - dip(2),
            ny + dip(2) + btn,
        ];

        let weekday_h = dip(22);
        let weekday_row = [
            cal_area[0],
            ny + nav_h + dip(4),
            cal_area[2],
            ny + nav_h + dip(4) + weekday_h,
        ];

        let cal_h_dip = (cal_area[3] - cal_area[1]) * 96 / dpi.clamp(48, 768) as i32;
        let show_legend = !view.category_legend.is_empty()
            && effective_mode == CalendarMode::Month
            && cal_h_dip >= 250
            && (cal_area[2] - cal_area[0]) >= dip(220);
        let legend_h = if show_legend { dip(22) } else { 0 };
        let legend_area = show_legend.then_some([
            cal_area[0],
            cal_area[3] - legend_h,
            cal_area[2],
            cal_area[3],
        ]);
        let grid_top = if effective_mode == CalendarMode::Month {
            weekday_row[3] + dip(4)
        } else {
            ny + nav_h + dip(6)
        };
        let grid_bottom = (cal_area[3] - legend_h - if show_legend { dip(4) } else { 0 })
            .max(grid_top + dip(30));
        let grid_area = [cal_area[0], grid_top, cal_area[2], grid_bottom];

        // Detail pane geometry (with elevated hero card)
        let dy = detail_area[1];
        let has_lunar = !view.selected_lunar.is_empty()
            && (detail_area[3] - detail_area[1]) >= dip(116);
        let hero_h = if has_lunar { dip(56) } else { dip(38) };
        let detail_add = [
            detail_area[2] - btn - dip(8),
            dy + (hero_h - btn) / 2,
            detail_area[2] - dip(8),
            dy + (hero_h + btn) / 2,
        ];
        let detail_back = (split == CalendarSplit::Compact && view.mode == CalendarMode::DayDetail)
            .then_some([
                detail_area[0] + dip(6),
                dy + dip(6),
                detail_area[0] + dip(68),
                dy + dip(6) + dip(24),
            ]);
        let header_left = detail_back.map_or(detail_area[0] + dip(10), |b| b[2] + dip(6));
        let header_right = (detail_add[0] - dip(6)).max(header_left + 1);
        let detail_header = [header_left, dy + dip(6), header_right, dy + dip(30)];
        let detail_lunar = has_lunar.then_some([
            detail_area[0] + dip(10),
            dy + dip(32),
            detail_add[0] - dip(6),
            dy + dip(50),
        ]);
        let list_top = dy + hero_h + dip(8);
        let events_viewport = [
            detail_area[0],
            list_top.min(detail_area[3]),
            detail_area[2],
            detail_area[3],
        ];
        let event_row_height = dip(54);
        let event_row_gap = dip(7);
        let content_height = if show_detail && !view.events.is_empty() {
            (view.events.len() as i32) * (event_row_height + event_row_gap)
        } else {
            0
        };
        let viewport_h = (events_viewport[3] - events_viewport[1]).max(0);
        let max_scroll = if show_detail && viewport_h > 0 {
            (content_height - viewport_h).max(0)
        } else {
            0
        };
        let scroll = scroll.clamp(0, max_scroll);
        let year_base = (view.view_year / 12) * 12;

        Self {
            split,
            show_calendar,
            show_detail,
            divider,
            nav_prev,
            nav_title,
            nav_next,
            nav_today,
            nav_sync,
            nav_add,
            weekday_row,
            grid_area,
            legend_area,
            detail_hero: [detail_area[0], dy, detail_area[2], dy + hero_h],
            detail_back,
            detail_header,
            detail_lunar,
            detail_add,
            events_viewport,
            event_row_height,
            event_row_gap,
            content_height,
            max_scroll,
            scroll,
            year_base,
            mode: effective_mode,
            day_count: view.days.len(),
            event_hits: view.events.iter().map(|e| (e.index, e.readonly)).collect(),
        }
    }

    pub fn day_rect(&self, index: usize) -> [i32; 4] {
        let row = (index / 7) as i32;
        let col = (index % 7) as i32;
        let gw = self.grid_area[2] - self.grid_area[0];
        let gh = self.grid_area[3] - self.grid_area[1];
        let x0 = self.grid_area[0] + gw * col / 7;
        let x1 = self.grid_area[0] + gw * (col + 1) / 7;
        let y0 = self.grid_area[1] + gh * row / 6;
        let y1 = self.grid_area[1] + gh * (row + 1) / 6;
        [x0, y0, x1, y1]
    }

    pub fn picker_cell_rect(&self, index: usize) -> [i32; 4] {
        let row = (index / 3) as i32;
        let col = (index % 3) as i32;
        let gw = self.grid_area[2] - self.grid_area[0];
        let gh = self.grid_area[3] - self.grid_area[1];
        let x0 = self.grid_area[0] + gw * col / 3;
        let x1 = self.grid_area[0] + gw * (col + 1) / 3;
        let y0 = self.grid_area[1] + gh * row / 4;
        let y1 = self.grid_area[1] + gh * (row + 1) / 4;
        [x0, y0, x1, y1]
    }

    pub fn event_rect(&self, index: usize) -> [i32; 4] {
        let step = self.event_row_height + self.event_row_gap;
        let y = self.events_viewport[1] + (index as i32) * step - self.scroll;
        [
            self.events_viewport[0],
            y,
            self.events_viewport[2],
            y + self.event_row_height,
        ]
    }

    pub fn event_toggle_rect(&self, card: [i32; 4], dpi: u32) -> [i32; 4] {
        let dip = |d| px(dpi, d);
        let mid = (card[1] + card[3]) / 2;
        [card[0] + dip(10), mid - dip(9), card[0] + dip(28), mid + dip(9)]
    }

    pub fn hit(&self, x: i32, y: i32, dpi: u32) -> Option<CalendarHit> {
        let in_rect = |r: [i32; 4]| (r[0]..r[2]).contains(&x) && (r[1]..r[3]).contains(&y);

        if self.show_calendar {
            if in_rect(self.nav_prev) {
                return Some(CalendarHit::Prev);
            }
            if in_rect(self.nav_next) {
                return Some(CalendarHit::Next);
            }
            if in_rect(self.nav_title) {
                return Some(CalendarHit::TitlePicker);
            }
            if in_rect(self.nav_today) {
                return Some(CalendarHit::Today);
            }
            if let Some(r) = self.nav_sync
                && in_rect(r)
            {
                return Some(CalendarHit::Sync);
            }
            if let Some(r) = self.nav_add
                && in_rect(r)
            {
                return Some(CalendarHit::AddEvent);
            }
            if in_rect(self.grid_area) {
                match self.mode {
                    CalendarMode::Month => {
                        let gw = (self.grid_area[2] - self.grid_area[0]).max(1);
                        let gh = (self.grid_area[3] - self.grid_area[1]).max(1);
                        let col = (((x - self.grid_area[0]) * 7) / gw).clamp(0, 6) as usize;
                        let row = (((y - self.grid_area[1]) * 6) / gh).clamp(0, 5) as usize;
                        let idx = row * 7 + col;
                        if idx < self.day_count {
                            return Some(CalendarHit::Day(idx));
                        }
                    }
                    CalendarMode::MonthPicker => {
                        let gw = (self.grid_area[2] - self.grid_area[0]).max(1);
                        let gh = (self.grid_area[3] - self.grid_area[1]).max(1);
                        let col = (((x - self.grid_area[0]) * 3) / gw).clamp(0, 2) as usize;
                        let row = (((y - self.grid_area[1]) * 4) / gh).clamp(0, 3) as usize;
                        return Some(CalendarHit::PickMonth((row * 3 + col + 1) as u8));
                    }
                    CalendarMode::YearPicker => {
                        let gw = (self.grid_area[2] - self.grid_area[0]).max(1);
                        let gh = (self.grid_area[3] - self.grid_area[1]).max(1);
                        let col = (((x - self.grid_area[0]) * 3) / gw).clamp(0, 2) as usize;
                        let row = (((y - self.grid_area[1]) * 4) / gh).clamp(0, 3) as usize;
                        return Some(CalendarHit::PickYear(self.year_base + (row * 3 + col) as i32));
                    }
                    CalendarMode::DayDetail => {}
                }
            }
        }

        if self.show_detail {
            if let Some(r) = self.detail_back
                && in_rect(r)
            {
                return Some(CalendarHit::BackToMonth);
            }
            if in_rect(self.detail_add) {
                return Some(CalendarHit::AddEvent);
            }
            if in_rect(self.events_viewport) {
                for (i, &(ev_index, readonly)) in self.event_hits.iter().enumerate() {
                    let card = self.event_rect(i);
                    if card[3] <= self.events_viewport[1] {
                        continue;
                    }
                    if card[1] >= self.events_viewport[3] {
                        break;
                    }
                    if in_rect(card) {
                        if !readonly && in_rect(self.event_toggle_rect(card, dpi)) {
                            return Some(CalendarHit::EventToggle(ev_index));
                        }
                        return Some(CalendarHit::EventEdit(ev_index));
                    }
                }
            }
        }

        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calendar_layout_adapts_across_compact_tall_and_wide_breakpoints() {
        let days = vec![CalendarDay::default(); 42];
        let view = CalendarView {
            view_year: 2026,
            view_month: 12,
            days: &days,
            ..Default::default()
        };
        let compact = CalendarLayout::compute([8, 44, 310, 290], 96, 0, &view);
        assert_eq!(compact.split, CalendarSplit::Compact);
        assert!(compact.show_calendar && !compact.show_detail);

        let detail = CalendarLayout::compute(
            [8, 44, 310, 290],
            96,
            0,
            &CalendarView {
                mode: CalendarMode::DayDetail,
                ..view
            },
        );
        assert!(!detail.show_calendar && detail.show_detail);
        assert!(detail.detail_back.is_some());

        let tall = CalendarLayout::compute([8, 44, 340, 440], 96, 0, &view);
        assert_eq!(tall.split, CalendarSplit::TallSplit);
        assert!(tall.show_calendar && tall.show_detail);

        let wide = CalendarLayout::compute([8, 44, 540, 320], 96, 0, &view);
        assert_eq!(wide.split, CalendarSplit::WideSplit);
        assert!(wide.show_calendar && wide.show_detail);
    }
}
