//! Both backends render exactly the same immutable view. Keep text formats and
//! visible bitmaps local to their Direct2D render target.
mod calendar;
mod media;
mod widget;
use crate::{Hit, Icon, Layout, View, layout::px};
use sirius_i18n::{Language, current, t};
use std::collections::HashMap;
use windows::{
    Win32::Graphics::{
        Direct2D::{Common::*, *},
        DirectWrite::*,
        Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM,
    },
    core::{HSTRING, Result, w},
};
use windows_numerics::{Matrix3x2, Vector2};

const TITLE_SIZE: f32 = 14.;

// Keep measuring, rendering and card wrapping on the same DirectWrite
// locale. The symbols in the control strip always keep their LTR order.
pub(crate) fn reading_direction(format: &IDWriteTextFormat, language: Language) -> Result<()> {
    if language == Language::Ar {
        unsafe {
            format.SetReadingDirection(DWRITE_READING_DIRECTION_RIGHT_TO_LEFT)?;
        }
    }
    Ok(())
}

/// Measure with the same DirectWrite family, weight and scale used by the
/// header. Cache the result so pointer motion never rebuilds a text layout.
pub(crate) fn title_width(title: &str, dpi: u32) -> i32 {
    if title.is_empty() {
        return 0;
    }
    thread_local! {
        static WIDTHS:std::cell::RefCell<Vec<(String,u32,Language,i32)>>=const {std::cell::RefCell::new(Vec::new())};
    }
    let language = current();
    if let Some(width) = WIDTHS.with_borrow(|widths| {
        widths
            .iter()
            .find(|(s, d, lang, _)| s == title && *d == dpi && *lang == language)
            .map(|e| e.3)
    }) {
        return width;
    }
    let measured = (|| -> Result<i32> {
        unsafe {
            let factory: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let format = factory.CreateTextFormat(
                w!("Segoe UI Variable Text"),
                None,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                TITLE_SIZE * dpi.clamp(48, 768) as f32 / 96.,
                &HSTRING::from(language.code()),
            )?;
            reading_direction(&format, language)?;
            format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            let text: Vec<_> = title.encode_utf16().take(1024).collect();
            let line = factory.CreateTextLayout(&text, &format, 65536., 1024.)?;
            let mut metrics = DWRITE_TEXT_METRICS::default();
            line.GetMetrics(&mut metrics)?;
            Ok(metrics.width.ceil() as i32)
        }
    })()
    .unwrap_or_else(|_| px(dpi, 14) * title.chars().take(1024).count() as i32);
    WIDTHS.with_borrow_mut(|widths| {
        if widths.len() >= 128 {
            widths.remove(0);
        }
        widths.push((title.to_owned(), dpi, language, measured));
    });
    measured
}

pub(crate) const PIXEL_FORMAT: D2D1_PIXEL_FORMAT = D2D1_PIXEL_FORMAT {
    format: DXGI_FORMAT_B8G8R8A8_UNORM,
    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
};

type Color = D2D1_COLOR_F;
type Bounds = [i32; 4];

fn rgba(rgb: u32, a: f32) -> Color {
    Color {
        r: ((rgb >> 16) & 255) as f32 / 255.,
        g: ((rgb >> 8) & 255) as f32 / 255.,
        b: (rgb & 255) as f32 / 255.,
        a,
    }
}

fn mix(base: Color, tint: Color, amount: f32) -> Color {
    let f = |b: f32, t: f32| b * (1. - amount) + t * amount;
    Color {
        r: f(base.r, tint.r),
        g: f(base.g, tint.g),
        b: f(base.b, tint.b),
        a: base.a,
    }
}

fn rect([x, y, u, v]: Bounds) -> D2D_RECT_F {
    D2D_RECT_F {
        left: x as f32,
        top: y as f32,
        right: u as f32,
        bottom: v as f32,
    }
}
fn inset([x, y, u, v]: Bounds, d: i32) -> Bounds {
    [x + d, y + d, u - d, v - d]
}

struct Palette {
    foreground: Color,
    muted: Color,
    accent: Color,
    background: Color,
    warning: Color,
    hover: Color,
    border: Color,
    selection: Color,
}

impl Palette {
    fn new(v: &View<'_>) -> Self {
        let themed = |light, dark| if v.dark { dark } else { light };
        let ink = themed(0x19202a, 0xf6f8fc);
        let accent = rgba(v.accent, 1.);
        let primary = mix(accent, rgba(ink, 1.), if v.dark { 0.42 } else { 0.25 });
        let background = mix(
            rgba(themed(0xf8fafc, 0x181b21), v.opacity as f32 / 255.),
            accent,
            0.085,
        );
        Self {
            foreground: rgba(ink, 1.),
            muted: rgba(ink, 0.68),
            accent: primary,
            background,
            warning: rgba(themed(0xac352b, 0xff9681), 1.),
            hover: rgba(ink, if v.dark { 0.09 } else { 0.06 }),
            border: rgba(ink, 0.15),
            selection: Color {
                a: if v.dark { 0.27 } else { 0.19 },
                ..primary
            },
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Font {
    Title,
    List,
    Grid,
    Counter,
    Glyph,
    SmallGlyph,
    Center,
    Small,
    SmallCenter,
    BoldCenter,
    BoldList,
    LargeGlyph,
    MicroCenter,
}

struct Fonts {
    dpi: u32,
    language: Language,
    factory: IDWriteFactory,
    formats: Vec<IDWriteTextFormat>,
    labels: HashMap<String, PreparedText>,
    header: HashMap<String, PreparedText>,
    #[cfg(test)]
    uncached: bool,
}

struct PreparedText {
    shape: (Font, i32, i32),
    layout: IDWriteTextLayout,
    generation: u64,
}

const MAX_LABELS: usize = 48;
const MAX_HEADER: usize = 8;

impl Fonts {
    fn new(dpi: u32) -> Result<Self> {
        let language = current();
        let locale = HSTRING::from(language.code());
        unsafe {
            let factory: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let mut formats = Vec::new();
            for (face, size, center, wrap, semibold, symbol) in [
                (Font::Title, TITLE_SIZE, false, false, true, false),
                (Font::List, 13., false, false, false, false),
                (Font::Grid, 12., true, true, false, false),
                (Font::Counter, 11.5, true, false, true, false),
                (Font::Glyph, 14., true, false, false, true),
                (Font::SmallGlyph, 11., true, false, false, true),
                (Font::Center, 13., true, true, false, false),
                (Font::Small, 11., false, false, false, false),
                (Font::SmallCenter, 10.5, true, false, false, false),
                (Font::BoldCenter, 13., true, false, true, false),
                (Font::BoldList, 13.5, false, false, true, false),
                (Font::LargeGlyph, 18., true, false, false, true),
                (Font::MicroCenter, 9.0, true, false, false, false),
            ] {
                debug_assert_eq!(face as usize, formats.len());
                let family = if symbol {
                    w!("Segoe Fluent Icons")
                } else {
                    w!("Segoe UI Variable Text")
                };
                let weight = if semibold {
                    DWRITE_FONT_WEIGHT_SEMI_BOLD
                } else {
                    DWRITE_FONT_WEIGHT_NORMAL
                };
                let f = factory.CreateTextFormat(
                    family,
                    None,
                    weight,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    size * dpi.clamp(48, 768) as f32 / 96.,
                    &locale,
                )?;
                if !symbol {
                    reading_direction(&f, language)?;
                }
                f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
                // Reserve two lines even for fonts with tall CJK line metrics.
                if matches!(face, Font::Grid) {
                    let scale = dpi.clamp(48, 768) as f32 / 96.;
                    f.SetLineSpacing(
                        DWRITE_LINE_SPACING_METHOD_UNIFORM,
                        14. * scale,
                        11.5 * scale,
                    )?;
                }
                if center {
                    f.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
                }
                f.SetWordWrapping(if wrap {
                    DWRITE_WORD_WRAPPING_EMERGENCY_BREAK
                } else {
                    DWRITE_WORD_WRAPPING_NO_WRAP
                })?;
                if !symbol {
                    let ellipsis = factory.CreateEllipsisTrimmingSign(&f)?;
                    f.SetTrimming(
                        &DWRITE_TRIMMING {
                            granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                            ..Default::default()
                        },
                        &ellipsis,
                    )?;
                }
                formats.push(f);
            }
            Ok(Self {
                dpi,
                language,
                factory,
                formats,
                labels: HashMap::new(),
                header: HashMap::new(),
                #[cfg(test)]
                uncached: false,
            })
        }
    }

    /// Scrolling changes the origin but not the wrapping. Keep the controls
    /// separate so a file matching the title cannot displace its layout.
    /// Rebuilding Fonts on DPI changes drops both caches.
    fn label(
        &mut self,
        name: &str,
        shape: (Font, i32, i32),
        generation: u64,
        header: bool,
    ) -> Option<&IDWriteTextLayout> {
        #[cfg(test)]
        if self.uncached {
            return None;
        }
        let (face, width, height) = shape;
        if name.is_empty() || name.len() > 1024 || width <= 0 || height <= 0 {
            return None;
        }
        let (entries, limit) = if header {
            (&mut self.header, MAX_HEADER)
        } else {
            (&mut self.labels, MAX_LABELS)
        };
        if entries.get(name).is_none_or(|e| e.shape != shape) {
            if entries.len() >= limit {
                return None;
            }
            let wide: Vec<_> = name.encode_utf16().collect();
            let layout = unsafe {
                self.factory.CreateTextLayout(
                    &wide,
                    &self.formats[face as usize],
                    width as f32,
                    height as f32,
                )
            }
            .ok()?;
            entries.insert(
                name.to_owned(),
                PreparedText {
                    shape,
                    layout,
                    generation,
                },
            );
        }
        let entry = entries.get_mut(name)?;
        entry.generation = generation;
        Some(&entry.layout)
    }
}

struct CachedIcon {
    bitmap: ID2D1Bitmap,
    generation: u64,
    bytes: usize,
}

pub(crate) struct Canvas {
    brush: ID2D1SolidColorBrush,
    icons: HashMap<(u32, u32, u64), CachedIcon>,
    generation: u64,
    fonts: Fonts,
    target: ID2D1RenderTarget,
    alpha_hit_test: bool,
    #[cfg(test)]
    pub(crate) plain_scroll: bool,
}

impl Canvas {
    #[cfg(test)]
    pub(crate) fn label_cache_probe(&mut self, disable: bool) -> usize {
        self.fonts.uncached = disable;
        self.fonts.labels.len()
    }

    #[cfg(test)]
    pub(crate) fn header_entries(&self) -> usize {
        self.fonts.header.len()
    }

    #[cfg(test)]
    pub(crate) fn retained_items(&self) -> (usize, usize, usize) {
        (
            self.icons.len(),
            self.fonts.labels.len(),
            self.fonts.header.len(),
        )
    }

    fn optimize_scroll(&self) -> bool {
        #[cfg(test)]
        if self.plain_scroll || self.fonts.uncached {
            return false;
        }
        true
    }

    pub(crate) fn new(target: ID2D1RenderTarget, alpha_hit_test: bool) -> Result<Self> {
        let brush = unsafe {
            target.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            target.CreateSolidColorBrush(&rgba(0, 1.), None)?
        };
        Ok(Self {
            target,
            alpha_hit_test,
            brush,
            icons: HashMap::new(),
            generation: 0,
            fonts: Fonts::new(96)?,
            #[cfg(test)]
            plain_scroll: false,
        })
    }

    fn surface(&self, b: Bounds, radius: i32, fill: Option<Color>, line: Option<Color>) {
        if b[0] >= b[2] || b[1] >= b[3] {
            return;
        }
        let shape = D2D1_ROUNDED_RECT {
            rect: rect(b),
            radiusX: radius as f32,
            radiusY: radius as f32,
        };
        unsafe {
            if let Some(color) = fill {
                self.brush.SetColor(&color);
                self.target.FillRoundedRectangle(&shape, &self.brush);
            }
            if let Some(color) = line {
                self.brush.SetColor(&color);
                self.target
                    .DrawRoundedRectangle(&shape, &self.brush, 1., None);
            }
        }
    }

    fn text(&self, b: Bounds, face: Font, value: &str, color: Color) {
        if value.is_empty() || b[0] >= b[2] || b[1] >= b[3] {
            return;
        }
        let wide: Vec<_> = value.encode_utf16().take(1024).collect();
        unsafe {
            self.brush.SetColor(&color);
            self.target.DrawText(
                &wide,
                &self.fonts.formats[face as usize],
                &rect(b),
                &self.brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP | D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }
    }

    fn prepared(&mut self, b: Bounds, face: Font, value: &str, color: Color, header: bool) {
        let [x, y, right, bottom] = b;
        if let Some(layout) = self.fonts.label(
            value,
            (face, right - x, bottom - y),
            self.generation,
            header,
        ) {
            unsafe {
                self.brush.SetColor(&color);
                self.target.DrawTextLayout(
                    Vector2 {
                        x: x as f32,
                        y: y as f32,
                    },
                    layout,
                    &self.brush,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP | D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
                );
            }
        } else {
            self.text(b, face, value, color);
        }
    }

    fn ensure_bitmap(&mut self, icon: Icon<'_>) -> Option<ID2D1Bitmap> {
        let (w, h) = (icon.width, icon.height);
        if !(1..=512).contains(&w)
            || !(1..=512).contains(&h)
            || icon.pixels.len() != (w * h * 4) as usize
        {
            return None;
        }
        let key = icon.texture_key();
        let cached = match self.icons.entry(key) {
            std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
            std::collections::hash_map::Entry::Vacant(e) => {
                let bitmap = unsafe {
                    self.target.CreateBitmap(
                        D2D_SIZE_U {
                            width: w,
                            height: h,
                        },
                        Some(icon.pixels.as_ptr().cast()),
                        w * 4,
                        &D2D1_BITMAP_PROPERTIES {
                            pixelFormat: PIXEL_FORMAT,
                            dpiX: 96.,
                            dpiY: 96.,
                        },
                    )
                };
                let Ok(bitmap) = bitmap else {
                    return None;
                };
                e.insert(CachedIcon {
                    bitmap,
                    generation: self.generation,
                    bytes: icon.pixels.len(),
                })
            }
        };
        cached.generation = self.generation;
        Some(cached.bitmap.clone())
    }

    fn bitmap(&mut self, icon: Icon<'_>, mut b: Bounds, opacity: f32) -> bool {
        // Never pass malformed icon data or unbounded dimensions to Direct2D.
        let (w, h) = (icon.width, icon.height);
        let Some(bitmap) = self.ensure_bitmap(icon) else {
            return false;
        };
        if w > h {
            let pad = (b[3] - b[1]) * (w - h) as i32 / (2 * w) as i32;
            b[1] += pad;
            b[3] -= pad;
        } else {
            let pad = (b[2] - b[0]) * (h - w) as i32 / (2 * h) as i32;
            b[0] += pad;
            b[2] -= pad;
        }
        unsafe {
            self.target.DrawBitmap(
                &bitmap,
                Some(&rect(b)),
                opacity,
                D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                None,
            );
        }
        true
    }

    pub(crate) fn drag_preview(
        &mut self,
        icon: Option<Icon<'_>>,
        pixels: i32,
        count: usize,
    ) -> Result<()> {
        unsafe {
            self.target.BeginDraw();
            self.target.Clear(Some(&rgba(0, 0.)));
        }
        let side = pixels as f32;
        if !icon.is_some_and(|image| self.bitmap(image, [0, 0, pixels, pixels], 0.85)) {
            // Reuse the panel's file glyph. The shadow keeps it visible over
            // light surfaces without adding a rectangular background.
            let scale = side / 18.;
            unsafe {
                self.target.SetTransform(&Matrix3x2::scale(scale, scale));
            }
            self.text([0, 1, 18, 19], Font::Glyph, "\u{e8a5}", rgba(0x142542, 0.8));
            self.text([0, 0, 18, 18], Font::Glyph, "\u{e8a5}", rgba(0xf8fbff, 0.9));
        }
        if count > 1 {
            let (width, label) = match count {
                2..=9 => (18, count.to_string()),
                10..=99 => (22, count.to_string()),
                _ => (28, "99+".to_owned()),
            };
            let scale = (side / 44.).max(0.75).min(side / (width + 2) as f32);
            let offset =
                Matrix3x2::translation(side - (width + 1) as f32 * scale, side - 19. * scale);
            unsafe {
                self.target
                    .SetTransform(&(Matrix3x2::scale(scale, scale) * offset));
            }
            let badge = [0, 0, width, 18];
            let white = rgba(0xffffff, 1.);
            self.surface(badge, 9, Some(rgba(0x0753b5, 0.97)), Some(white));
            self.text(badge, Font::Counter, &label, white);
        }
        unsafe {
            self.target.SetTransform(&Matrix3x2::identity());
            self.target.EndDraw(None, None)
        }
    }

    fn header(&mut self, v: &View<'_>, l: &Layout, p: &Palette) {
        let dip = |n| px(v.dpi, n);
        let (w, h, b) = (l.width, l.header, l.button);
        let label = |canvas: &mut Self, bounds, face, value: &str, color| {
            if l.max_scroll > 0 && canvas.optimize_scroll() {
                canvas.prepared(bounds, face, value, color, true);
            } else {
                canvas.text(bounds, face, value, color);
            }
        };
        let mut control = |x, hit, glyph: &str| {
            let area = [x, (h - b) / 2, x + b, (h + b) / 2];
            if v.hover == Some(hit)
                || (hit == Hit::Collapse && v.hover == Some(Hit::Title))
                || (hit == Hit::Search && v.searching)
            {
                self.surface(inset(area, dip(2)), dip(7), Some(p.hover), None);
            }
            let color = if hit == Hit::Collapse || (hit == Hit::Search && v.searching) {
                p.accent
            } else {
                p.foreground
            };
            label(self, area, Font::Glyph, glyph, color);
        };
        control(
            0,
            Hit::Collapse,
            if l.collapsed { "\u{e76c}" } else { "\u{e70d}" },
        );
        control(w - b, Hit::Menu, "\u{e712}");
        let mut end = w - b;
        let is_custom = v.widget.is_some() || v.media.is_some() || v.calendar.is_some();
        if !l.collapsed && !is_custom {
            control(w - 2 * b, Hit::Search, "\u{e721}");
            end -= b;
        }
        if v.locked {
            label(
                self,
                [end - dip(21), 0, end, h],
                Font::SmallGlyph,
                "\u{e72e}",
                p.muted,
            );
        }
        if let Some(bounds) = l.badge {
            self.surface(bounds, dip(10), Some(p.selection), None);
            label(
                self,
                bounds,
                Font::Counter,
                &l.count.to_string(),
                p.foreground,
            );
        }
        if v.hover == Some(Hit::TitleText) {
            let [x, y, u, z] = l.title_text;
            self.surface(
                [x - dip(4), y, (u + dip(2)).min(l.title_editor[2]), z],
                dip(5),
                Some(p.hover),
                None,
            );
        }
        label(
            self,
            [b, 0, l.title_editor[2], h],
            Font::Title,
            v.title,
            p.foreground,
        );
        if l.collapsed {
            return;
        }
        let media_frosted = v.media.as_ref().is_some_and(|m| m.backdrop_artwork.is_some());
        if !media_frosted {
            self.surface([dip(12), h - 1, w - dip(12), h], 0, Some(p.border), None);
        } else {
            self.surface(
                [dip(14), h - 1, w - dip(14), h],
                0,
                Some(rgba(if v.dark { 0xffffff } else { 0x000000 }, 0.08)),
                None,
            );
        }
        if !is_custom && (v.searching || !v.search.is_empty()) {
            let bounds = [dip(10), h + dip(4), w - dip(10), l.body[1] - dip(2)];
            self.surface(bounds, dip(7), Some(p.hover), Some(p.accent));
            let active;
            let (txt, ink) = if v.search.is_empty() {
                (t("▏搜索文件名"), p.muted)
            } else if v.searching {
                active = format!("{}▏", v.search);
                (active.as_str(), p.foreground)
            } else {
                (v.search, p.foreground)
            };
            self.text(
                [dip(18), bounds[1], w - dip(52), bounds[3]],
                Font::List,
                txt,
                ink,
            );
            self.text(
                [w - dip(48), bounds[1], w - dip(12), bounds[3]],
                Font::Counter,
                "Esc",
                p.muted,
            );
        }
    }

    fn item(
        &mut self,
        v: &View<'_>,
        l: &Layout,
        p: &Palette,
        i: usize,
        area: Bounds,
        item: &crate::Item<'_>,
    ) {
        let dip = |v0| px(v.dpi, v0);
        let [x, y, u, bottom] = area;
        if item.selected && v.dragging_selection {
            let slot = Color {
                a: p.selection.a * 0.45,
                ..p.selection
            };
            self.surface(inset(area, dip(1)), dip(7), Some(slot), None);
            return;
        }
        let fill = if item.selected {
            Some(p.selection)
        } else if v.hover == Some(Hit::Item(i)) {
            Some(p.hover)
        } else {
            None
        };
        self.surface(
            inset(area, dip(1)),
            dip(7),
            fill,
            (v.focused == Some(i)).then_some(p.accent),
        );
        let bounds = l.icon_bounds(area, v.list, v.dpi);
        // A row can expose only a strip of padding. Skip the expensive
        // bitmap hashing, texture work and text shaping outside the clip.
        // The selection background and badge may still intersect the body.
        let clip = self.optimize_scroll();
        let visible = |b: Bounds| !clip || (b[1] < l.body[3] && b[3] > l.body[1]);
        if visible(bounds)
            && !v.refresh_blink
            && !item
                .icon
                .is_some_and(|ico| self.bitmap(ico, bounds, if item.missing { 0.42 } else { 1. }))
        {
            self.surface(bounds, dip(5), Some(p.hover), None);
            self.text(bounds, Font::Glyph, "\u{e8a5}", p.muted);
        }
        let (name_bounds, face) = if v.list {
            ([bounds[2] + dip(10), y, u - dip(7), bottom], Font::List)
        } else {
            (
                [x + dip(4), bounds[3] + dip(1), u - dip(4), bottom - dip(2)],
                Font::Grid,
            )
        };
        let mut ink = if item.missing {
            p.warning
        } else {
            p.foreground
        };
        if v.refresh_blink {
            ink.a *= 0.35;
        }
        if visible(name_bounds) {
            self.prepared(name_bounds, face, item.name, ink, false);
        }
        if !v.refresh_blink && (item.missing || item.pinned) {
            let marker = [
                bounds[2] - dip(11),
                bounds[3] - dip(14),
                bounds[2] + dip(5),
                bounds[3] + dip(2),
            ];
            self.surface(
                marker,
                dip(8),
                Some(Color {
                    a: 1.,
                    ..p.background
                }),
                Some(p.border),
            );
            let (symbol, ink) = if item.missing {
                ("\u{e7ba}", p.warning)
            } else {
                ("\u{e718}", p.accent)
            };
            self.text(marker, Font::SmallGlyph, symbol, ink);
        }
    }

    fn content(&mut self, v: &View<'_>, l: &Layout, p: &Palette) {
        let dip = |n| px(v.dpi, n);
        if l.body[3] <= l.body[1] {
            return;
        }
        unsafe {
            self.target
                .PushAxisAlignedClip(&rect(l.body), D2D1_ANTIALIAS_MODE_ALIASED);
        }
        if let Some(m) = &v.media {
            self.media(v, l, p, m);
        } else if let Some(c) = &v.calendar {
            self.calendar(v, l, p, c);
        } else if let Some(data) = v.widget {
            self.widget(v, l, p, data);
        } else if l.count == 0 {
            let hint = if !v.status.is_empty() {
                v.status
            } else if !v.search.is_empty() {
                t("未找到匹配的文件")
            } else {
                t("暂无项目")
            };
            self.text(inset(l.body, dip(8)), Font::Center, hint, p.muted);
        } else if v.reflow.is_empty() {
            for i in l.visible() {
                if let Some(item) = i.checked_sub(v.items_offset).and_then(|n| v.items.get(n)) {
                    self.item(v, l, p, i, l.rect(i), item);
                }
            }
        } else {
            for (&(i, area), item) in v.reflow.iter().zip(v.items) {
                self.item(v, l, p, i, area, item);
            }
        }
        if v.widget.is_none()
            && v.media.is_none()
            && v.calendar.is_none()
            && let Some([x, y, u, w]) = v.marquee
        {
            self.surface(
                [x.min(u), y.min(w), x.max(u), y.max(w)],
                dip(2),
                Some(p.selection),
                Some(p.accent),
            );
        }
        unsafe {
            self.target.PopAxisAlignedClip();
        }
        if let Some(thumb) = l.thumb {
            self.surface(
                thumb,
                dip(2),
                Some(if v.hover == Some(Hit::Scroll) {
                    p.accent
                } else {
                    p.muted
                }),
                None,
            );
        }
    }

    // A search box and a status message can occupy the full viewport at
    // minimum height. The footer and resize affordance still have space.
    fn footer(&self, v: &View<'_>, l: &Layout, p: &Palette) {
        let dip = |n| px(v.dpi, n);
        if l.status > 0 {
            self.text(
                [l.body[0], l.body[3], l.body[2], l.body[3] + l.status],
                Font::List,
                v.status,
                p.muted,
            );
        }
        if !l.locked {
            for d in [12, 16] {
                let (x, y) = (l.width - dip(5), l.height - dip(5));
                unsafe {
                    self.brush.SetColor(&p.muted);
                    self.target.DrawLine(
                        Vector2 {
                            x: (l.width - dip(d)) as f32,
                            y: y as f32,
                        },
                        Vector2 {
                            x: x as f32,
                            y: (l.height - dip(d)) as f32,
                        },
                        &self.brush,
                        dip(1).max(1) as f32,
                        None,
                    );
                }
            }
        }
    }

    pub(crate) fn draw(&mut self, v: &View<'_>) -> Result<()> {
        let l = v.layout();
        if self.fonts.dpi != v.dpi || self.fonts.language != current() {
            self.fonts = Fonts::new(v.dpi)?;
        }
        self.generation = self.generation.wrapping_add(1);
        let p = Palette::new(v);
        let radius = px(v.dpi, v.radius.min(64) as i32)
            .min(l.width / 2)
            .min(l.height / 2);
        unsafe {
            self.target.BeginDraw();
            self.target.Clear(Some(&rgba(0, 0.)));
        }
        // A large radius can put both resize strokes outside the background.
        // ULW hit-tests individual alpha values in software mode. Bridge the
        // gaps under the strokes with the same one-unit alpha as the GPU mask,
        // leaving the outermost corner transparent.
        if self.alpha_hit_test && !l.locked && !l.collapsed && radius > px(v.dpi, 14) {
            let rim = px(v.dpi, 4);
            self.surface(
                [
                    l.width - l.grip,
                    l.height - l.grip,
                    l.width - rim,
                    l.height - rim,
                ],
                0,
                Some(rgba(0, 1. / 255.)),
                None,
            );
        }
        if let Some(m) = &v.media
            && !l.collapsed
            && let Some(bg_art) = m.backdrop_artwork
        {
            self.draw_media_backdrop(v, &l, &p, bg_art, radius);
        } else {
            self.surface(
                [1, 1, l.width - 1, l.height - 1],
                radius,
                Some(p.background),
                Some(p.border),
            );
        }
        self.header(v, &l, &p);
        if !l.collapsed {
            self.content(v, &l, &p);
            self.footer(v, &l, &p);
        }
        let result = unsafe { self.target.EndDraw(None, None) };
        self.fonts
            .labels
            .retain(|_, e| e.generation == self.generation);
        self.fonts
            .header
            .retain(|_, e| e.generation == self.generation);
        // Remove scrolled-out textures immediately and cap the retained cache.
        // Keep GPU textures warm across the brief refresh blink frame so the
        // reveal pass avoids re-uploading unchanged icons.
        if !v.refresh_blink {
            let mut budget = 8 * 1024 * 1024;
            self.icons.retain(|_, entry| {
                if entry.generation != self.generation || entry.bytes > budget {
                    return false;
                }
                budget -= entry.bytes;
                true
            });
        }
        result
    }
}
