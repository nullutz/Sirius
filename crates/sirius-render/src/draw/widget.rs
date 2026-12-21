use super::*;
use crate::{Component, widget::Tone};
use sirius_i18n::t;

pub(super) fn button_ink(fill: Color) -> Color {
    let channel = |c: f32| {
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    let luminance = 0.2126 * channel(fill.r) + 0.7152 * channel(fill.g) + 0.0722 * channel(fill.b);
    rgba(if luminance > 0.18 { 0x090c10 } else { 0xffffff }, 1.)
}

impl Canvas {
    pub(super) fn widget(&self, v: &View<'_>, l: &Layout, p: &Palette, data: &[Component]) {
        let dip = |d| px(v.dpi, d);
        let Some(flow) = &l.widget else { return };
        if flow.rows.is_empty() {
            self.text(
                inset(l.body, dip(8)),
                Font::Center,
                t("无法显示此卡片"),
                p.warning,
            );
            return;
        }
        for row in &flow.rows {
            let area @ [x, y, right, bottom] = row.rect(l.body, l.scroll);
            if y >= l.body[3] {
                break;
            }
            if bottom <= l.body[1] {
                continue;
            }
            let mid = (y + bottom) / 2;
            let hover = row.target.is_some_and(|t| v.hover == Some(Hit::Widget(t)));
            let focus = row.target.is_some() && v.widget_focus == row.target;
            let accent = if hover {
                mix(p.accent, p.foreground, 0.18)
            } else {
                p.accent
            };
            match &data[row.component] {
                Component::ProgressBar { value } => {
                    let left = x + dip(4);
                    let end = (right - dip(55)).max(left);
                    let radius = dip(4);
                    let track = [left, mid - radius, end, mid + radius];
                    self.surface(track, radius, Some(p.border), None);
                    let amount = ((end - left) as f64 * value).round() as i32;
                    if amount > 0 {
                        self.surface(
                            [left, mid - radius, left + amount, mid + radius],
                            radius.min(amount / 2),
                            Some(p.accent),
                            None,
                        );
                    }
                }
                Component::Checklist { items } => {
                    let Some((_, Some(i))) = row.target else {
                        continue;
                    };
                    self.surface(
                        inset(area, 1),
                        dip(7),
                        hover.then_some(p.hover),
                        focus.then_some(p.accent),
                    );
                    let box_area = [x + dip(5), mid - dip(8), x + dip(21), mid + dip(8)];
                    if items[i].checked {
                        self.surface(box_area, dip(4), Some(accent), None);
                        self.text(box_area, Font::SmallGlyph, "\u{e73e}", button_ink(accent));
                    } else {
                        self.surface(
                            box_area,
                            dip(4),
                            None,
                            Some(if hover { p.accent } else { p.muted }),
                        );
                    }
                }
                Component::ActionButton { .. } => {
                    self.surface(
                        inset(area, 1),
                        dip(8),
                        Some(accent),
                        focus.then_some(p.foreground),
                    );
                    if focus {
                        self.surface(inset(area, dip(3)), dip(6), None, Some(button_ink(accent)));
                    }
                }
                Component::Divider {} => {
                    self.surface(
                        [x + dip(4), mid, right - dip(4), mid + dip(1)],
                        0,
                        Some(p.border),
                        None,
                    );
                }
                Component::Status { level, .. } => {
                    let (symbol, color) = match level.as_str() {
                        "success" => (
                            "\u{e73e}",
                            rgba(if v.dark { 0x63d4a2 } else { 0x0a714b }, 1.),
                        ),
                        "warning" => (
                            "\u{e7ba}",
                            rgba(if v.dark { 0xffca69 } else { 0x945807 }, 1.),
                        ),
                        "error" => ("\u{e711}", p.warning),
                        _ => ("\u{e946}", p.accent),
                    };
                    let mark = [x + dip(1), mid - dip(9), x + dip(19), mid + dip(9)];
                    self.surface(mark, dip(9), Some(Color { a: 0.14, ..color }), None);
                    self.text(mark, Font::SmallGlyph, symbol, color);
                }
                _ => {}
            }
            for label in &row.labels {
                let color = match label.tone {
                    Tone::Normal => p.foreground,
                    Tone::Muted => p.muted,
                    Tone::Accent => p.accent,
                    Tone::Button => button_ink(accent),
                };
                let origin = Vector2 {
                    x: (x + label.x) as f32,
                    y: (y + (bottom - y - label.height) / 2) as f32,
                };
                unsafe {
                    self.brush.SetColor(&color);
                    self.target.DrawTextLayout(
                        origin,
                        &label.layout,
                        &self.brush,
                        D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT | D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    );
                }
            }
        }
    }
}
