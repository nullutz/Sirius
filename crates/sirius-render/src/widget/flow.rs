//! DirectWrite measures the same text layouts that Direct2D draws. Positions
//! are relative to the unscrolled body, so scrolling needs no text shaping.
use super::{Component, WidgetTarget, validate_components};
use crate::layout::px;
use sirius_i18n::{Language, current};
use std::{cell::RefCell, collections::VecDeque, rc::Rc};
use windows::{
    Win32::Graphics::DirectWrite::*,
    core::{HSTRING, Result, w},
};

#[derive(Clone, Copy)]
pub(crate) enum Tone {
    Normal,
    Muted,
    Accent,
    Button,
}

pub(crate) struct Label {
    pub layout: IDWriteTextLayout,
    pub tone: Tone,
    pub x: i32,
    pub height: i32,
}

pub(crate) struct Row {
    pub component: usize,
    pub target: Option<WidgetTarget>,
    pub labels: Vec<Label>,
    bounds: [i32; 4],
}
impl Row {
    pub fn rect(&self, body: [i32; 4], scroll: i32) -> [i32; 4] {
        let [x, y, u, v] = self.bounds;
        let top = body[1] - scroll;
        [x + body[0], y + top, u + body[0], v + top]
    }
}

#[derive(Default)]
pub(crate) struct Flow {
    pub rows: Vec<Row>,
    pub height: i32,
}

struct Cached {
    language: Language,
    dpi: u32,
    width: i32,
    data: Vec<Component>,
    flow: Rc<Flow>,
}

impl Flow {
    pub fn get(data: &[Component], width: i32, dpi: u32) -> Rc<Self> {
        let language = current();
        thread_local! {
            static CACHE: RefCell<VecDeque<Cached>> = const { RefCell::new(VecDeque::new()) };
        }
        if let Some(hit) = CACHE.with_borrow(|entries| {
            entries
                .iter()
                .find(|e| {
                    e.width == width && e.dpi == dpi && e.language == language && e.data == data
                })
                .map(|e| e.flow.clone())
        }) {
            return hit;
        }
        if validate_components(data).is_err() {
            return Rc::default();
        }
        let Ok(layout) = Self::measure(data, width, dpi) else {
            return Rc::default();
        };
        let flow = Rc::new(layout);
        CACHE.with_borrow_mut(|entries| {
            entries.truncate(7);
            entries.push_front(Cached {
                language,
                dpi,
                width,
                data: data.to_vec(),
                flow: flow.clone(),
            });
        });
        flow
    }

    fn measure(data: &[Component], body_width: i32, dpi: u32) -> Result<Self> {
        let dip = |d| px(dpi, d);
        let fonts = Typesetter::new(dpi)?;
        let left = dip(5);
        let width = (body_width - left - dip(1)).max(1);
        let pad = dip(4);
        let mut rows = Vec::new();
        let mut y = dip(5);
        for (index, component) in data.iter().enumerate() {
            let mut push = |target, labels: Vec<Label>, min_height, padding| {
                let text_height = labels.iter().map(|l| l.height).max().unwrap_or(0);
                let h = dip(min_height).max(text_height + dip(padding) * 2);
                rows.push(Row {
                    component: index,
                    target,
                    labels,
                    bounds: [left, y, left + width, y + h],
                });
                y += h + dip(2);
            };
            let full = |s: &str, style| fonts.label(s, pad, width - 2 * pad, style, Tone::Normal);
            match component {
                Component::Header { text } => push(None, vec![full(text, Style::Heading)?], 29, 4),
                Component::Text { text } => push(None, vec![full(text, Style::Markdown)?], 24, 3),
                Component::KeyValue { key, value } => {
                    let mid = width * 43 / 100;
                    push(
                        None,
                        vec![
                            fonts.label(key, pad, mid - 2 * pad, Style::Plain, Tone::Muted)?,
                            fonts.label(
                                value,
                                mid + pad,
                                width - mid - 2 * pad,
                                Style::Value,
                                Tone::Normal,
                            )?,
                        ],
                        27,
                        3,
                    );
                }
                Component::ProgressBar { value } => {
                    let amount = format!("{:.0}%", value * 100.);
                    push(
                        None,
                        vec![fonts.label(
                            &amount,
                            width - dip(51),
                            dip(47),
                            Style::Value,
                            Tone::Accent,
                        )?],
                        28,
                        3,
                    );
                }
                Component::Checklist { items } => {
                    for (item, task) in items.iter().enumerate() {
                        let (style, tone) = if task.checked {
                            (Style::Done, Tone::Muted)
                        } else {
                            (Style::Plain, Tone::Normal)
                        };
                        let offset = dip(31);
                        push(
                            Some((index, Some(item))),
                            vec![fonts.label(
                                &task.text,
                                offset,
                                width - offset - pad,
                                style,
                                tone,
                            )?],
                            32,
                            5,
                        );
                    }
                }
                Component::ActionButton { label, .. } => {
                    let side = dip(10);
                    push(
                        Some((index, None)),
                        vec![fonts.label(
                            label,
                            side,
                            width - 2 * side,
                            Style::Button,
                            Tone::Button,
                        )?],
                        35,
                        7,
                    );
                }
                Component::Divider {} => push(None, vec![], 13, 0),
                Component::Status { text, .. } => {
                    let offset = dip(23);
                    push(
                        None,
                        vec![fonts.label(
                            text,
                            offset,
                            width - offset - pad,
                            Style::Plain,
                            Tone::Normal,
                        )?],
                        26,
                        4,
                    );
                }
            }
            y += dip(2);
        }
        Ok(Self {
            rows,
            height: y + dip(2),
        })
    }
}

#[derive(Clone, Copy)]
enum Style {
    Plain,
    Heading,
    Value,
    Markdown,
    Done,
    Button,
}

struct Typesetter {
    factory: IDWriteFactory,
    normal: IDWriteTextFormat,
    heading: IDWriteTextFormat,
}

impl Typesetter {
    fn new(dpi: u32) -> Result<Self> {
        let language = current();
        let locale = HSTRING::from(language.code());
        unsafe {
            let factory: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let font = |size, weight| {
                let f = factory.CreateTextFormat(
                    w!("Segoe UI Variable Text"),
                    None,
                    weight,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    size * dpi.clamp(48, 768) as f32 / 96.,
                    &locale,
                )?;
                crate::draw::reading_direction(&f, language)?;
                f.SetWordWrapping(DWRITE_WORD_WRAPPING_EMERGENCY_BREAK)?;
                Ok::<_, windows::core::Error>(f)
            };
            Ok(Self {
                normal: font(13., DWRITE_FONT_WEIGHT_NORMAL)?,
                heading: font(15., DWRITE_FONT_WEIGHT_SEMI_BOLD)?,
                factory,
            })
        }
    }

    fn label(&self, s: &str, x: i32, width: i32, style: Style, tone: Tone) -> Result<Label> {
        let font = if matches!(style, Style::Heading) {
            &self.heading
        } else {
            &self.normal
        };
        let (wide, spans) = if matches!(style, Style::Markdown) {
            markdown(s)
        } else {
            (s.encode_utf16().collect(), Vec::new())
        };
        unsafe {
            let layout =
                self.factory
                    .CreateTextLayout(&wide, font, width.max(1) as f32, 8_000_000.)?;
            let all = DWRITE_TEXT_RANGE {
                startPosition: 0,
                length: wide.len() as u32,
            };
            match style {
                Style::Button | Style::Value => {
                    layout.SetFontWeight(DWRITE_FONT_WEIGHT_SEMI_BOLD, all)?;
                    layout.SetTextAlignment(if matches!(style, Style::Button) {
                        DWRITE_TEXT_ALIGNMENT_CENTER
                    } else {
                        DWRITE_TEXT_ALIGNMENT_TRAILING
                    })?;
                }
                Style::Done => layout.SetStrikethrough(true, all)?,
                _ => {}
            }
            for (mark, range) in spans {
                match mark {
                    "**" => layout.SetFontWeight(DWRITE_FONT_WEIGHT_BOLD, range)?,
                    "*" => layout.SetFontStyle(DWRITE_FONT_STYLE_ITALIC, range)?,
                    "~~" => layout.SetStrikethrough(true, range)?,
                    _ => layout.SetFontFamilyName(w!("Consolas"), range)?,
                }
            }
            let mut metrics = DWRITE_TEXT_METRICS::default();
            layout.GetMetrics(&mut metrics)?;
            let height = metrics.height.ceil() as i32;
            layout.SetMaxHeight(height.max(1) as f32)?;
            Ok(Label {
                layout,
                tone,
                x,
                height,
            })
        }
    }
}

/// Only inline emphasis, strikethrough, code and bullets. No links, embedded
/// resources, markup engine or command dispatch. Ranges use UTF-16 offsets.
fn markdown(text: &str) -> (Vec<u16>, Vec<(&'static str, DWRITE_TEXT_RANGE)>) {
    let mut wide = Vec::new();
    let mut spans = Vec::new();
    for (i, mut line) in text.split('\n').enumerate() {
        if i != 0 {
            wide.push(b'\n' as u16);
        }
        if let Some(rest) = line.strip_prefix("- ").or_else(|| line.strip_prefix("* ")) {
            wide.extend("• ".encode_utf16());
            line = rest;
        }
        while !line.is_empty() {
            if let Some((mark, body, rest)) = ["**", "~~", "`", "*"].into_iter().find_map(|mark| {
                let (body, rest) = line.strip_prefix(mark)?.split_once(mark)?;
                (!body.is_empty()).then_some((mark, body, rest))
            }) {
                let start = wide.len();
                wide.extend(body.encode_utf16());
                spans.push((
                    mark,
                    DWRITE_TEXT_RANGE {
                        startPosition: start as u32,
                        length: (wide.len() - start) as u32,
                    },
                ));
                line = rest;
            } else {
                let ch = line.chars().next().unwrap();
                wide.extend_from_slice(ch.encode_utf16(&mut [0; 2]));
                line = &line[ch.len_utf8()..];
            }
        }
    }
    (wide, spans)
}

#[test]
fn markdown_styles_follow_utf16_offsets_and_unknown_markup_is_literal() {
    let (text, spans) = markdown("- 🌟**粗体** *斜体* ~~完成~~ `raw`\n<a> [x](url)");
    assert_eq!(
        String::from_utf16(&text).unwrap(),
        "• 🌟粗体 斜体 完成 raw\n<a> [x](url)"
    );
    assert_eq!(spans.len(), 4);
    assert_eq!((spans[0].1.startPosition, spans[0].1.length), (4, 2));
    for ((_, r), expected) in spans.iter().zip(["粗体", "斜体", "完成", "raw"]) {
        let start = r.startPosition as usize;
        assert_eq!(
            String::from_utf16(&text[start..start + r.length as usize]).unwrap(),
            expected
        );
    }
}
