//! Use a fixed pixel footprint for the duration of one drag. Measuring the
//! newly scaled HWND on the following tick can turn a majority on screen B
//! back into one on A without the mouse moving a single pixel.
use super::*;
use sirius_core::Monitor;

pub(super) fn footprint(mut rect: Rect, collapsed: bool, dpi: u32) -> Rect {
    if collapsed {
        rect.h = sirius_render::header_height(dpi);
    }
    rect
}

fn dip(value: u16, dpi: u32) -> i32 {
    i32::from(value) * dpi as i32 / 96
}

fn mul_div(n: i32, to: i32, from: i32) -> i32 {
    ((i64::from(n) * i64::from(to) + i64::from(from / 2)) / i64::from(from)) as i32
}

fn moved(origin: Rect, grip: (i32, i32), dpi: u32, screen: &Monitor, pt: POINT) -> Rect {
    let scale = |n| mul_div(n, screen.dpi as i32, dpi as i32);
    let dimension = |n, minimum, limit| {
        let min = dip(minimum, screen.dpi);
        // A minimum of 206 DIP is 257 px at 125%. Converting 257 px
        // down with integer division gives 205, and repeated crossings
        // accumulate the error. Keep minimum-sized panels at the minimum.
        let px = if n == dip(minimum, dpi) {
            min
        } else {
            scale(n).max(min)
        };
        px.min(limit)
    };
    let w = dimension(origin.w, MIN_PANEL_DIP.0, screen.work.w);
    let h = dimension(origin.h, MIN_PANEL_DIP.1, screen.work.h);
    let x = if screen.work.w < scale(origin.w) {
        // On a much narrower target, keep a right-hand grip inside the panel.
        mul_div(grip.0, w, origin.w)
    } else {
        scale(grip.0)
    };
    let y = scale(grip.1).min(sirius_render::header_height(screen.dpi) - 1);
    Rect {
        x: pt.x - x.min(w - 1),
        y: pt.y - y,
        w,
        h,
    }
}

impl Drag {
    pub(super) fn preview<'a>(
        &self,
        topology: &'a Topology,
        pt: POINT,
        collapsed: bool,
    ) -> (&'a Monitor, Rect) {
        let prev = Some(self.target.as_str());
        let mut r = self.origin;
        if self.gesture == Gesture::Resize {
            let target = topology.target(r, prev);
            let work = target.work;
            r.w = (r.w + (pt.x - self.start.x))
                .max(dip(MIN_PANEL_DIP.0, self.start_dpi))
                .min((work.right() - r.x).max(1));
            r.h = (r.h + (pt.y - self.start.y))
                .max(dip(MIN_PANEL_DIP.1, self.start_dpi))
                .min((work.bottom() - r.y).max(1));
            return (target, r);
        }
        r.x = pt.x - self.client.0;
        r.y = pt.y - self.client.1;
        let screen = topology.target(footprint(r, collapsed, self.start_dpi), prev);
        if screen.dpi != self.start_dpi || r.w > screen.work.w || r.h > screen.work.h {
            r = moved(self.origin, self.client, self.start_dpi, screen, pt);
        }
        (screen, r)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn destination(dpi: u32) -> Monitor {
        Monitor {
            dpi,
            work: Rect {
                x: -1920,
                y: -1080,
                w: 1920,
                h: 1080,
            },
            ..Default::default()
        }
    }

    #[test]
    fn fractional_grips_and_minimums_are_stable_in_both_directions() {
        let dpis = [96, 120, 144, 168, 192];
        let cursor = POINT { x: -915, y: -311 };
        for from in dpis {
            for to in dpis {
                let origin = Rect {
                    w: dip(MIN_PANEL_DIP.0, from),
                    h: dip(MIN_PANEL_DIP.1, from),
                    ..Default::default()
                };
                let end = moved(origin, (99, 23), from, &destination(to), cursor);
                assert_eq!(end.w, dip(MIN_PANEL_DIP.0, to));
                assert_eq!(end.h, dip(MIN_PANEL_DIP.1, to));
                let back = moved(end, (99, 23), to, &destination(from), cursor);
                assert_eq!((back.w, back.h), (origin.w, origin.h));
                for grip in 48..(origin.w - 48) {
                    let r = moved(origin, (grip, 23), from, &destination(to), cursor);
                    let x = cursor.x - r.x;
                    assert!(2 * (x * from as i32 - grip * to as i32).abs() <= from as i32);
                }
                // Fractional coordinates are rounded once. The last input
                // pixel on a tall title must remain inside a shorter one.
                for grab in 0..sirius_render::header_height(from) {
                    let r = moved(origin, (99, grab), from, &destination(to), cursor);
                    let y = cursor.y - r.y;
                    assert!((0..sirius_render::header_height(to)).contains(&y));
                    assert!((y * from as i32 - grab * to as i32).abs() <= from as i32);
                }
            }
        }
    }

    #[test]
    fn narrow_work_area_constrains_the_preview_around_the_grip() {
        let mut corner = destination(192);
        corner.work.w = 360;
        corner.work.h = 213;
        let origin = Rect {
            x: 240,
            y: 89,
            w: 600,
            h: 390,
        };
        let pt = POINT { x: -1600, y: -1010 };
        let r = moved(origin, (500, 25), 96, &corner, pt);
        assert_eq!((r.w, r.h), (360, 213));
        assert_eq!((pt.x - r.x, pt.y - r.y), (300, 50));
    }
}
