//! Win32 panel rendering. All coordinates in the interaction API are physical client pixels.

mod backend;
mod calendar;
mod draw;
mod layout;
mod media;
mod widget;
pub use backend::{GuideStrip, Renderer, paint_drag_preview};
pub use calendar::{CalendarDay, CalendarEventView, CalendarHit, CalendarMode, CalendarView};
pub use layout::{Hit, Layout, Reflow, header_height};
pub use media::{MediaHit, MediaView};
pub use widget::{ChecklistItem, Component, WidgetTarget, validate_components};

/// An icon holds premultiplied BGRA pixels, tightly packed from the top left.
#[derive(Clone, Copy)]
pub struct Icon<'a> {
    width: u32,
    height: u32,
    pixels: &'a [u8],
    prepared: Option<u64>,
}

impl<'a> Icon<'a> {
    /// For borrowed buffers without a stable lifetime across paints.
    pub fn new(width: u32, height: u32, pixels: &'a [u8]) -> Self {
        Self {
            width,
            height,
            pixels,
            prepared: None,
        }
    }

    pub fn cached(width: u32, height: u32, pixels: &'a sirius_core::IconPixels) -> Self {
        Self {
            width,
            height,
            pixels,
            prepared: Some(pixels.fingerprint()),
        }
    }

    fn texture_key(self) -> (u32, u32, u64) {
        let key = self
            .prepared
            .unwrap_or_else(|| sirius_core::IconPixels::hash_bytes(self.pixels));
        (self.width, self.height, key)
    }
}

#[derive(Clone, Copy, Default)]
pub struct Item<'a> {
    pub name: &'a str,
    pub selected: bool,
    pub missing: bool,
    pub pinned: bool,
    pub icon: Option<Icon<'a>>,
}

#[derive(Clone, Copy)]
pub struct View<'a> {
    pub width: i32,
    pub height: i32,
    pub dpi: u32,
    pub title: &'a str,
    pub search: &'a str,
    pub searching: bool,
    pub status: &'a str,
    /// A widget replaces the file browser, including file search and selection.
    pub widget: Option<&'a [Component]>,
    pub widget_focus: Option<WidgetTarget>,
    /// Specialized Music Player applet view.
    pub media: Option<MediaView<'a>>,
    /// Specialized Perpetual Calendar applet view.
    pub calendar: Option<CalendarView<'a>>,
    /// Either the entire result set or the visible slice starting at items_offset.
    pub items: &'a [Item<'a>],
    pub items_offset: usize,
    /// During resize, each item is paired with the corresponding sorted
    /// (filtered index, client rectangle). An empty slice uses regular layout.
    pub reflow: &'a [(usize, [i32; 4])],
    pub total_items: usize,
    pub scroll: i32,
    pub list: bool,
    pub collapsed: bool,
    pub locked: bool,
    pub dark: bool,
    /// sRGB accent, encoded as 0xRRGGBB.
    pub accent: u32,
    pub opacity: u8,
    /// Corner radius in device-independent pixels.
    pub radius: u32,
    /// Icon size in device-independent pixels.
    pub icon_size: u32,
    /// Keep the selected slots in place while the drag window carries their image.
    pub dragging_selection: bool,
    pub marquee: Option<[i32; 4]>,
    pub hover: Option<Hit>,
    pub focused: Option<usize>,
    /// Synchronized brief refresh blink (mirrors native Windows desktop refresh).
    pub refresh_blink: bool,
}

impl Default for View<'_> {
    fn default() -> Self {
        Self {
            width: 360,
            height: 320,
            dpi: 96,
            title: "",
            search: "",
            searching: false,
            status: "",
            widget: None,
            widget_focus: None,
            media: None,
            calendar: None,
            items: &[],
            items_offset: 0,
            reflow: &[],
            total_items: 0,
            scroll: 0,
            list: false,
            collapsed: false,
            locked: false,
            dark: false,
            accent: 0x246dbb,
            opacity: 235,
            radius: 14,
            icon_size: 36,
            dragging_selection: false,
            marquee: None,
            hover: None,
            focused: None,
            refresh_blink: false,
        }
    }
}

impl View<'_> {
    pub fn layout(&self) -> Layout {
        Layout::new(self)
    }
}
