//! UI-thread drag visual. The cursor remains a normal arrow; its hotspot
//! is also the sole input to insertion and drop hit testing.
use super::*;
use std::time::Duration;

pub(super) struct DragImage {
    window: HWND,
    index: usize,
    count: usize,
    hotspot: (i32, i32),
    source_size: i32,
    size: i32,
    icon: Option<Arc<sirius_shell::Icon>>,
    last_lookup: Option<Instant>,
}

fn hotspot([x, y, r, b]: [i32; 4], (px, py): (i32, i32)) -> (i32, i32) {
    // Preserve the exact grab point inside the bitmap. When the text or
    // padding was grabbed, center the icon under the pointer instead.
    if (x..r).contains(&px) && (y..b).contains(&py) {
        (px - x, py - y)
    } else {
        ((r - x) / 2, (b - y) / 2)
    }
}

impl DragImage {
    pub(super) fn new(
        panel: &Canvas,
        index: usize,
        client: (i32, i32),
        count: usize,
    ) -> Option<Self> {
        let bounds = panel.icon_bounds(index)?;
        let source_size = bounds[2] - bounds[0];
        if source_size <= 0 {
            return None;
        }
        let window = window(
            DRAG_IMAGE,
            WS_POPUP,
            WS_EX_TOOLWINDOW | WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE,
        )
        .ok()?;
        Some(Self {
            window,
            index,
            count,
            hotspot: hotspot(bounds, client),
            source_size,
            size: 0,
            icon: None,
            last_lookup: None,
        })
    }

    #[cfg(test)]
    pub(super) fn hwnd(&self) -> HWND {
        self.window
    }

    // Only upload pixels on first display, monitor DPI changes, or when the
    // real Shell icon replaces a placeholder. Ordinary pointer samples move a
    // retained layered window without re-decoding or painting anything.
    pub(super) fn follow(&mut self, at: POINT, dpi: u32, source: &Canvas, icons: &Icons) -> bool {
        let size = ((source.cfg.icon_size * dpi.clamp(48, 768) + 48) / 96).clamp(16, 768) as i32;
        let initial = self.size == 0;
        let mut upload = size != self.size;
        if self.icon.is_none()
            && self
                .last_lookup
                .is_none_or(|t| t.elapsed() >= Duration::from_millis(80))
        {
            self.icon = source.drag_icon(icons, self.index);
            self.last_lookup = Some(Instant::now());
            upload |= self.icon.is_some();
        }
        if upload {
            let icon = self.icon.as_ref().map(|bitmap| {
                sirius_render::Icon::cached(bitmap.width, bitmap.height, &bitmap.pixels)
            });
            if sirius_render::paint_drag_preview(native(self.window), icon, size, self.count)
                .is_err()
            {
                return false;
            }
            self.size = size;
        }
        let offset = |v: i32| (v * size + self.source_size / 2) / self.source_size;
        let flags = SWP_NOACTIVATE
            | SWP_NOOWNERZORDER
            | SWP_NOSIZE
            | if initial {
                SWP_SHOWWINDOW
            } else {
                SWP_NOZORDER
            };
        unsafe {
            SetWindowPos(
                self.window,
                HWND_TOPMOST,
                at.x - offset(self.hotspot.0),
                at.y - offset(self.hotspot.1),
                0,
                0,
                flags,
            ) != 0
        }
    }
}

impl Drop for DragImage {
    fn drop(&mut self) {
        unsafe {
            DestroyWindow(self.window);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retain_grab_point_or_center_over_a_label() {
        let b = [12, 30, 60, 78];
        assert_eq!(hotspot(b, (23, 56)), (11, 26));
        assert_eq!(hotspot(b, (15, 94)), (24, 24));
        assert_eq!(hotspot(b, (64, 54)), (24, 24));
    }
}
