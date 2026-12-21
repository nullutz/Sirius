//! Direct2D rendering for the specialized Perpetual Calendar panel:
//! elevated glass navigation, quick year/month switcher, lunar & warm solar-term
//! labels, rich category density visuals + micro-pill counts, and polished
//! scrollable day schedule cards.
use super::*;
use crate::{CalendarHit, CalendarMode, CalendarView, Hit};
use sirius_i18n::{t, tf};
use windows::Win32::Graphics::Direct2D::D2D1_ELLIPSE;
use windows_numerics::Vector2;

impl Canvas {
    pub(super) fn calendar(&mut self, v: &View<'_>, l: &Layout, p: &Palette, c: &CalendarView<'_>) {
        let Some(cl) = &l.calendar else { return };

        if let Some(div) = cl.divider {
            self.surface(
                div,
                0,
                Some(Color {
                    a: p.border.a * 0.75,
                    ..p.border
                }),
                None,
            );
        }

        if cl.show_calendar {
            self.calendar_nav(v, p, c, cl);
            match cl.mode {
                CalendarMode::Month => {
                    self.calendar_weekdays(v, p, c, cl);
                    self.calendar_days(v, p, c, cl);
                    if let Some(leg) = cl.legend_area {
                        self.calendar_legend(v, p, c, leg);
                    }
                }
                CalendarMode::MonthPicker => self.calendar_month_picker(v, p, c, cl),
                CalendarMode::YearPicker => self.calendar_year_picker(v, p, c, cl),
                CalendarMode::DayDetail => {}
            }
        }

        if cl.show_detail {
            self.calendar_detail(v, p, c, cl);
        }
    }

    fn calendar_nav(
        &self,
        v: &View<'_>,
        p: &Palette,
        c: &CalendarView<'_>,
        cl: &crate::calendar::CalendarLayout,
    ) {
        let dip = |d| px(v.dpi, d);
        let nav_btn = |rect: [i32; 4], glyph: &str, hit: CalendarHit, active: bool| {
            let hovered = v.hover == Some(Hit::Calendar(hit));
            let fill = if hovered {
                Some(p.selection)
            } else if active {
                Some(Color {
                    a: if v.dark { 0.24 } else { 0.14 },
                    ..p.accent
                })
            } else {
                Some(Color {
                    a: p.hover.a * 0.65,
                    ..p.hover
                })
            };
            let border = if hovered || active {
                Some(Color { a: 0.55, ..p.accent })
            } else {
                None
            };
            self.surface(rect, dip(8), fill, border);
            self.text(
                rect,
                Font::SmallGlyph,
                glyph,
                if active || hovered {
                    p.accent
                } else {
                    p.foreground
                },
            );
        };
        nav_btn(cl.nav_prev, "\u{e76b}", CalendarHit::Prev, false);
        nav_btn(cl.nav_next, "\u{e76c}", CalendarHit::Next, false);

        // Clickable Year / Month title pill with chevron cue
        let title_hovered = v.hover == Some(Hit::Calendar(CalendarHit::TitlePicker));
        let title_active = matches!(cl.mode, CalendarMode::MonthPicker | CalendarMode::YearPicker);
        self.surface(
            cl.nav_title,
            dip(8),
            Some(if title_hovered {
                p.selection
            } else if title_active {
                Color {
                    a: if v.dark { 0.22 } else { 0.13 },
                    ..p.accent
                }
            } else {
                Color {
                    a: p.hover.a * 0.55,
                    ..p.hover
                }
            }),
            (title_hovered || title_active).then_some(Color { a: 0.5, ..p.accent }),
        );
        let heading = match cl.mode {
            CalendarMode::Month => format!("{} ▾", tf!("{0}年{1}月", c.view_year, c.view_month)),
            CalendarMode::MonthPicker => format!("{} ▾", tf!("{}年", c.view_year)),
            CalendarMode::YearPicker => format!("{}–{}", cl.year_base, cl.year_base + 11),
            CalendarMode::DayDetail => String::new(),
        };
        self.text(
            cl.nav_title,
            Font::BoldCenter,
            &heading,
            if title_hovered || title_active {
                p.accent
            } else {
                p.foreground
            },
        );

        // Today pill
        let today_hovered = v.hover == Some(Hit::Calendar(CalendarHit::Today));
        self.surface(
            cl.nav_today,
            dip(11),
            Some(if today_hovered {
                p.accent
            } else {
                Color {
                    a: if v.dark { 0.20 } else { 0.12 },
                    ..p.accent
                }
            }),
            Some(Color { a: 0.45, ..p.accent }),
        );
        self.text(
            cl.nav_today,
            Font::SmallCenter,
            t("今"),
            if today_hovered {
                super::widget::button_ink(p.accent)
            } else {
                p.accent
            },
        );

        if let Some(sr) = cl.nav_sync {
            nav_btn(sr, "\u{e895}", CalendarHit::Sync, c.syncing);
        }
        if let Some(ar) = cl.nav_add {
            let add_hover = v.hover == Some(Hit::Calendar(CalendarHit::AddEvent));
            self.surface(
                ar,
                dip(8),
                Some(if add_hover {
                    mix(p.accent, rgba(0xffffff, 1.0), 0.16)
                } else {
                    p.accent
                }),
                None,
            );
            self.text(
                ar,
                Font::SmallGlyph,
                "\u{e710}",
                super::widget::button_ink(p.accent),
            );
        }
    }

    fn calendar_weekdays(
        &self,
        v: &View<'_>,
        p: &Palette,
        c: &CalendarView<'_>,
        cl: &crate::calendar::CalendarLayout,
    ) {
        let dip = |d| px(v.dpi, d);
        self.surface(
            cl.weekday_row,
            dip(6),
            Some(Color {
                a: p.hover.a * 0.55,
                ..p.hover
            }),
            None,
        );
        let gw = cl.weekday_row[2] - cl.weekday_row[0];
        for (col, label) in c.weekdays.iter().enumerate() {
            let x0 = cl.weekday_row[0] + gw * col as i32 / 7;
            let x1 = cl.weekday_row[0] + gw * (col as i32 + 1) / 7;
            let weekend = if c.week_starts_monday {
                col >= 5
            } else {
                col == 0 || col == 6
            };
            self.text(
                [x0, cl.weekday_row[1], x1, cl.weekday_row[3]],
                Font::SmallCenter,
                label,
                if weekend { p.accent } else { p.muted },
            );
        }
    }

    fn calendar_days(
        &self,
        v: &View<'_>,
        p: &Palette,
        c: &CalendarView<'_>,
        cl: &crate::calendar::CalendarLayout,
    ) {
        let dip = |d| px(v.dpi, d);
        let avg_cell_h_dip =
            ((cl.grid_area[3] - cl.grid_area[1]) / 6 - dip(2)) * 96 / v.dpi.clamp(48, 768) as i32;
        let allow_lunar = c.show_lunar && avg_cell_h_dip >= 32;
        let festival_ink = if v.dark {
            rgba(0xf5b041, 0.95)
        } else {
            rgba(0xd97706, 0.96)
        };

        for (idx, day) in c.days.iter().take(42).enumerate() {
            let cell = inset(cl.day_rect(idx), dip(1));
            let cell_w = cell[2] - cell[0];
            let cell_h = cell[3] - cell[1];
            let hovered = v.hover == Some(Hit::Calendar(CalendarHit::Day(idx)));

            // Visual busyness density card wash
            let primary_cat = if day.category_len > 0 {
                rgba(day.category_colors[0], 1.0)
            } else {
                p.accent
            };
            let density_fill = if day.in_month && day.event_count > 0 {
                let alpha = match day.event_count {
                    1..=2 => if v.dark { 0.11 } else { 0.08 },
                    3..=4 => if v.dark { 0.19 } else { 0.14 },
                    _ => if v.dark { 0.28 } else { 0.21 },
                };
                Some(Color {
                    a: alpha,
                    ..primary_cat
                })
            } else {
                None
            };
            let fill = if day.is_selected {
                Some(Color {
                    a: if v.dark { 0.26 } else { 0.18 },
                    ..p.accent
                })
            } else if hovered {
                Some(p.hover)
            } else {
                density_fill
            };
            let border = if day.is_selected {
                Some(p.accent)
            } else if day.is_today {
                Some(Color { a: 0.62, ..p.accent })
            } else if day.in_month && day.event_count >= 3 {
                Some(Color {
                    a: if v.dark { 0.34 } else { 0.28 },
                    ..primary_cat
                })
            } else {
                None
            };
            self.surface(cell, dip(8), fill, border);

            // Day number layout
            let show_lunar = allow_lunar && !day.lunar.is_empty();
            let has_dots = day.category_len > 0 || day.event_count > 0;
            let num_top = cell[1] + dip(2);
            let num_h = if show_lunar {
                (cell_h * 42 / 100).clamp(dip(13), dip(17))
            } else if has_dots {
                (cell_h - dip(11)).max(dip(14))
            } else {
                cell_h - dip(4)
            };
            let num_rect = [cell[0], num_top, cell[2], num_top + num_h];
            let num_str = day.day.to_string();

            if day.is_today {
                let cx = (num_rect[0] + num_rect[2]) as f32 * 0.5;
                let cy = (num_rect[1] + num_rect[3]) as f32 * 0.5;
                let max_r = if show_lunar { dip(8) } else { dip(10) } as f32;
                let tr = max_r.min(num_h as f32 * 0.48);
                unsafe {
                    self.brush.SetColor(&p.accent);
                    self.target.FillEllipse(
                        &D2D1_ELLIPSE {
                            point: Vector2 { x: cx, y: cy },
                            radiusX: tr,
                            radiusY: tr,
                        },
                        &self.brush,
                    );
                }
                self.text(
                    num_rect,
                    Font::Counter,
                    &num_str,
                    super::widget::button_ink(p.accent),
                );
            } else {
                let ink = if !day.in_month {
                    Color {
                        a: p.muted.a * 0.38,
                        ..p.muted
                    }
                } else if day.is_weekend {
                    Color {
                        a: 0.92,
                        ..p.accent
                    }
                } else {
                    p.foreground
                };
                self.text(
                    num_rect,
                    if day.is_selected {
                        Font::Counter
                    } else {
                        Font::Grid
                    },
                    &num_str,
                    ink,
                );
            }

            // Sleek micro-pill busy count badge in top-right when >= 2 events
            if day.in_month && day.event_count >= 2 && cell_w >= dip(30) {
                let count_text = if day.event_count > 9 {
                    "9+".to_owned()
                } else {
                    day.event_count.to_string()
                };
                let bw = if day.event_count > 9 { dip(16) } else { dip(12) };
                let badge = [
                    cell[2] - bw - dip(2),
                    cell[1] + dip(2),
                    cell[2] - dip(2),
                    cell[1] + dip(12),
                ];
                let badge_bg = Color {
                    a: if day.event_count >= 3 {
                        if v.dark { 0.30 } else { 0.20 }
                    } else if v.dark {
                        0.18
                    } else {
                        0.12
                    },
                    ..primary_cat
                };
                self.surface(badge, dip(5), Some(badge_bg), None);
                self.text(
                    badge,
                    Font::MicroCenter,
                    &count_text,
                    if day.event_count >= 3 {
                        primary_cat
                    } else {
                        p.muted
                    },
                );
            }

            // Lunar / festival sub-label
            if show_lunar {
                let ly0 = num_rect[3];
                let ly1 = (cell[3] - if has_dots { dip(7) } else { dip(2) }).max(ly0 + dip(9));
                let lcolor = if !day.in_month {
                    Color {
                        a: p.muted.a * 0.34,
                        ..p.muted
                    }
                } else if day.is_festival {
                    festival_ink
                } else {
                    Color {
                        a: p.muted.a * 0.78,
                        ..p.muted
                    }
                };
                self.text(
                    [cell[0], ly0, cell[2], ly1],
                    Font::MicroCenter,
                    day.lunar,
                    lcolor,
                );
            }

            // Category visual indicators at bottom of cell (mini pill for 1 cat, crisp dots for 2-4)
            if has_dots {
                let n = (day.category_len as usize).clamp(1, 4);
                let alpha = if day.in_month { 0.96 } else { 0.35 };
                if n == 1 {
                    let color = if day.category_len > 0 {
                        rgba(day.category_colors[0], alpha)
                    } else {
                        Color { a: alpha, ..p.accent }
                    };
                    let pw = dip(12).min((cell_w - dip(8)).max(dip(6)));
                    let ph = dip(3).max(3);
                    let mx = (cell[0] + cell[2]) / 2;
                    let by = cell[3] - dip(5);
                    self.surface(
                        [mx - pw / 2, by, mx + pw / 2, by + ph],
                        ph / 2,
                        Some(color),
                        None,
                    );
                } else {
                    let dot_r = dip(2).max(2) as f32;
                    let step = dot_r * 2.8;
                    let total_w = (n as f32 - 1.0) * step;
                    let start_x = (cell[0] + cell[2]) as f32 * 0.5 - total_w * 0.5;
                    let dot_y = (cell[3] - dip(4)) as f32;
                    for i in 0..n {
                        let color = if i < day.category_len as usize {
                            rgba(day.category_colors[i], alpha)
                        } else {
                            Color { a: alpha, ..p.accent }
                        };
                        unsafe {
                            self.brush.SetColor(&color);
                            self.target.FillEllipse(
                                &D2D1_ELLIPSE {
                                    point: Vector2 {
                                        x: start_x + i as f32 * step,
                                        y: dot_y,
                                    },
                                    radiusX: dot_r,
                                    radiusY: dot_r,
                                },
                                &self.brush,
                            );
                        }
                    }
                }
            }
        }
    }

    fn calendar_legend(&self, v: &View<'_>, p: &Palette, c: &CalendarView<'_>, area: [i32; 4]) {
        let dip = |d| px(v.dpi, d);
        let n = c.category_legend.len().min(6);
        if n == 0 {
            return;
        }
        let gap = dip(4);
        let chip_w = ((area[2] - area[0] - gap * (n as i32 - 1)) / n as i32).max(dip(24));
        let mid_y = (area[1] + area[3]) as f32 * 0.5;
        let dot_r = dip(3).max(2) as f32;
        for (i, &(name, rgb)) in c.category_legend.iter().take(n).enumerate() {
            let x0 = area[0] + i as i32 * (chip_w + gap);
            let x1 = (x0 + chip_w).min(area[2]);
            let chip = [x0, area[1] + dip(1), x1, area[3] - dip(1)];
            self.surface(
                chip,
                dip(9),
                Some(rgba(rgb, if v.dark { 0.13 } else { 0.09 })),
                None,
            );
            unsafe {
                self.brush.SetColor(&rgba(rgb, 0.96));
                self.target.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 {
                            x: x0 as f32 + dip(7) as f32,
                            y: mid_y,
                        },
                        radiusX: dot_r,
                        radiusY: dot_r,
                    },
                    &self.brush,
                );
            }
            self.text(
                [x0 + dip(13), chip[1], x1 - dip(3), chip[3]],
                Font::MicroCenter,
                name,
                p.foreground,
            );
        }
    }

    fn calendar_month_picker(
        &self,
        v: &View<'_>,
        p: &Palette,
        c: &CalendarView<'_>,
        cl: &crate::calendar::CalendarLayout,
    ) {
        let dip = |d| px(v.dpi, d);
        for m in 1..=12u8 {
            let cell = inset(cl.picker_cell_rect((m - 1) as usize), dip(4));
            let active = m == c.view_month;
            let hovered = v.hover == Some(Hit::Calendar(CalendarHit::PickMonth(m)));
            let fill = if active {
                Some(p.accent)
            } else if hovered {
                Some(p.selection)
            } else {
                Some(p.hover)
            };
            self.surface(cell, dip(9), fill, Some(p.border));
            let label = tf!("{}月", m);
            self.text(
                cell,
                Font::BoldCenter,
                &label,
                if active {
                    super::widget::button_ink(p.accent)
                } else {
                    p.foreground
                },
            );
        }
    }

    fn calendar_year_picker(
        &self,
        v: &View<'_>,
        p: &Palette,
        c: &CalendarView<'_>,
        cl: &crate::calendar::CalendarLayout,
    ) {
        let dip = |d| px(v.dpi, d);
        for i in 0..12 {
            let yr = cl.year_base + i as i32;
            let cell = inset(cl.picker_cell_rect(i), dip(4));
            let active = yr == c.view_year;
            let hovered = v.hover == Some(Hit::Calendar(CalendarHit::PickYear(yr)));
            let fill = if active {
                Some(p.accent)
            } else if hovered {
                Some(p.selection)
            } else {
                Some(p.hover)
            };
            self.surface(cell, dip(9), fill, Some(p.border));
            self.text(
                cell,
                Font::BoldCenter,
                &yr.to_string(),
                if active {
                    super::widget::button_ink(p.accent)
                } else {
                    p.foreground
                },
            );
        }
    }

    fn calendar_detail(
        &self,
        v: &View<'_>,
        p: &Palette,
        c: &CalendarView<'_>,
        cl: &crate::calendar::CalendarLayout,
    ) {
        let dip = |d| px(v.dpi, d);

        // Elevated glass date hero header card
        self.surface(
            cl.detail_hero,
            dip(11),
            Some(Color {
                a: if v.dark { 0.14 } else { 0.08 },
                ..p.accent
            }),
            Some(Color {
                a: if v.dark { 0.28 } else { 0.22 },
                ..p.accent
            }),
        );

        // Compact back button
        if let Some(br) = cl.detail_back {
            let hovered = v.hover == Some(Hit::Calendar(CalendarHit::BackToMonth));
            self.surface(
                br,
                dip(8),
                Some(if hovered { p.selection } else { p.hover }),
                Some(p.border),
            );
            self.text(br, Font::SmallCenter, t("← 月历"), p.accent);
        }

        // Selected day title + lunar subtitle
        self.text(
            cl.detail_header,
            Font::BoldList,
            c.selected_header,
            p.foreground,
        );
        if let Some(lr) = cl.detail_lunar {
            let sub = if !c.events.is_empty() {
                format!("{}  ·  {}", c.selected_lunar, c.events.len())
            } else {
                c.selected_lunar.to_owned()
            };
            self.text(lr, Font::Small, &sub, p.muted);
        }

        // Prominent filled circular/rounded accent Add Event button
        let add_hovered = v.hover == Some(Hit::Calendar(CalendarHit::AddEvent));
        let add_bg = if add_hovered {
            mix(p.accent, rgba(0xffffff, 1.0), 0.18)
        } else {
            p.accent
        };
        self.surface(cl.detail_add, dip(10), Some(add_bg), None);
        self.text(
            cl.detail_add,
            Font::SmallGlyph,
            "\u{e710}",
            super::widget::button_ink(p.accent),
        );

        let vp = cl.events_viewport;
        if vp[3] <= vp[1] {
            return;
        }
        unsafe {
            self.target
                .PushAxisAlignedClip(&rect(vp), D2D1_ANTIALIAS_MODE_ALIASED);
        }

        if c.events.is_empty() {
            // Friendly illustrated empty state
            let cx = (vp[0] + vp[2]) as f32 * 0.5;
            let cy = (vp[1] + vp[3]) as f32 * 0.5 - dip(14) as f32;
            let vh = vp[3] - vp[1];
            if vh >= dip(92) {
                let halo_r = dip(20) as f32;
                unsafe {
                    self.brush.SetColor(&Color {
                        a: if v.dark { 0.14 } else { 0.10 },
                        ..p.accent
                    });
                    self.target.FillEllipse(
                        &D2D1_ELLIPSE {
                            point: Vector2 { x: cx, y: cy },
                            radiusX: halo_r,
                            radiusY: halo_r,
                        },
                        &self.brush,
                    );
                }
                let ib = [
                    (cx - halo_r) as i32,
                    (cy - halo_r) as i32,
                    (cx + halo_r) as i32,
                    (cy + halo_r) as i32,
                ];
                self.text(ib, Font::LargeGlyph, "\u{e787}", p.accent);
                self.text(
                    [vp[0] + dip(8), (cy + halo_r) as i32 + dip(6), vp[2] - dip(8), vp[3]],
                    Font::SmallCenter,
                    t("当日暂无日程 · 点右上角 + 添加"),
                    p.muted,
                );
            } else {
                self.text(
                    inset(vp, dip(8)),
                    Font::SmallCenter,
                    t("当日暂无日程 · 点右上角 + 添加"),
                    p.muted,
                );
            }
        } else {
            for (i, ev) in c.events.iter().enumerate() {
                let card = cl.event_rect(i);
                if card[3] <= vp[1] {
                    continue;
                }
                if card[1] >= vp[3] {
                    break;
                }
                let edit_hover = v.hover == Some(Hit::Calendar(CalendarHit::EventEdit(ev.index)));
                let toggle_hover =
                    v.hover == Some(Hit::Calendar(CalendarHit::EventToggle(ev.index)));
                let cat_color = rgba(ev.color, 1.0);
                let card_bg = if edit_hover || toggle_hover {
                    p.selection
                } else {
                    Color {
                        a: if v.dark {
                            if ev.completed { 0.07 } else { 0.13 }
                        } else if ev.completed {
                            0.05
                        } else {
                            0.09
                        },
                        ..cat_color
                    }
                };
                let card_border = if edit_hover || toggle_hover {
                    Color { a: 0.65, ..cat_color }
                } else {
                    Color {
                        a: if v.dark { 0.24 } else { 0.18 },
                        ..cat_color
                    }
                };
                self.surface(card, dip(10), Some(card_bg), Some(card_border));

                // Sleek rounded-cap left vertical category accent strip
                self.surface(
                    [card[0] + dip(4), card[1] + dip(8), card[0] + dip(8), card[3] - dip(8)],
                    dip(2),
                    Some(Color {
                        a: if ev.completed { 0.45 } else { 0.96 },
                        ..cat_color
                    }),
                    None,
                );

                // Completion toggle box (local) or glowing category ring (synced read-only)
                let box_r = cl.event_toggle_rect(card, v.dpi);
                if ev.readonly {
                    let cx = (box_r[0] + box_r[2]) as f32 * 0.5;
                    let cy = (box_r[1] + box_r[3]) as f32 * 0.5;
                    unsafe {
                        self.brush.SetColor(&Color { a: 0.22, ..cat_color });
                        self.target.FillEllipse(
                            &D2D1_ELLIPSE {
                                point: Vector2 { x: cx, y: cy },
                                radiusX: dip(7) as f32,
                                radiusY: dip(7) as f32,
                            },
                            &self.brush,
                        );
                        self.brush.SetColor(&cat_color);
                        self.target.FillEllipse(
                            &D2D1_ELLIPSE {
                                point: Vector2 { x: cx, y: cy },
                                radiusX: dip(3) as f32,
                                radiusY: dip(3) as f32,
                            },
                            &self.brush,
                        );
                    }
                } else if ev.completed {
                    self.surface(box_r, dip(5), Some(cat_color), None);
                    self.text(
                        box_r,
                        Font::SmallGlyph,
                        "\u{e73e}",
                        super::widget::button_ink(cat_color),
                    );
                } else {
                    self.surface(
                        box_r,
                        dip(5),
                        Some(Color {
                            a: if toggle_hover { 0.18 } else { 0.06 },
                            ..cat_color
                        }),
                        Some(if toggle_hover { cat_color } else { p.muted }),
                    );
                }

                // Title & pill-styled meta row (time pill + category · source)
                let text_l = box_r[2] + dip(8);
                let text_r = card[2] - dip(10);
                let mid = card[1] + (card[3] - card[1]) * 52 / 100;
                self.text(
                    [text_l, card[1] + dip(5), text_r, mid],
                    if ev.completed {
                        Font::List
                    } else {
                        Font::BoldList
                    },
                    ev.title,
                    if ev.completed { p.muted } else { p.foreground },
                );

                // Tinted time badge pill + category/source text
                let meta_top = mid + dip(1);
                let meta_bot = card[3] - dip(6);
                let mut cursor_x = text_l;
                if !ev.time_label.is_empty() {
                    let est_w = (ev.time_label.chars().count() as i32 * dip(6) + dip(14))
                        .clamp(dip(38), (text_r - text_l).min(dip(96)));
                    let pill = [cursor_x, meta_top, (cursor_x + est_w).min(text_r), meta_bot];
                    self.surface(
                        pill,
                        dip(6),
                        Some(Color {
                            a: if v.dark { 0.22 } else { 0.14 },
                            ..cat_color
                        }),
                        None,
                    );
                    self.text(
                        pill,
                        Font::MicroCenter,
                        ev.time_label,
                        if v.dark {
                            mix(cat_color, rgba(0xffffff, 1.0), 0.35)
                        } else {
                            cat_color
                        },
                    );
                    cursor_x = pill[2] + dip(6);
                }
                if cursor_x < text_r - dip(10) {
                    let tail = if !ev.source_label.is_empty() {
                        format!("{} · {}", ev.category_label, ev.source_label)
                    } else {
                        ev.category_label.to_owned()
                    };
                    self.text([cursor_x, meta_top, text_r, meta_bot], Font::Small, &tail, p.muted);
                }
            }
        }

        unsafe {
            self.target.PopAxisAlignedClip();
        }
    }
}
