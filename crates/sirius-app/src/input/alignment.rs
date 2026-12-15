//! Panel alignment is visual until release. Preview and commit use the same
//! edge solver, always from the unsnapped pointer position on the target DPI.
use super::*;
use sirius_core::Monitor;
use sirius_render::GuideStrip;

pub(crate) fn snap_distance(dpi: u32) -> i32 {
    (4 * dpi.clamp(48, 768) as i32 + 48) / 96
}

pub(super) struct Plan {
    pub(super) rect: Rect,
    lines: [Option<Rect>; 2],
}

impl Drag {
    pub(super) fn alignment(&mut self, panels: &BTreeMap<Id, Canvas>, target: &Monitor) -> Plan {
        let raw = footprint(self.pending, panels[&self.id].cfg.collapsed, target.dpi);
        // Keep capacity between frames, but recheck visibility and folding
        // on each sample, including a release ahead of the compositor tick.
        let peers = &mut self.snap_peers;
        peers.clear();
        peers.extend(
            panels
                .iter()
                .filter(|(id, p)| **id != self.id && p.shown && !p.failed)
                .map(|(_, p)| footprint(p.rect, p.cfg.collapsed, p.dpi))
                .filter(|&r| r.clamped(target.bounds) == r),
        );
        if self.gesture == Gesture::Resize {
            // Keep the existing resize gesture separate from title-bar guides.
            return Plan {
                rect: raw.snapped(target.work, peers, 10 * target.dpi as i32 / 96),
                lines: [None; 2],
            };
        }
        plan(raw, target.work, peers, target.dpi)
    }
}

fn plan(raw: Rect, work: Rect, peers: &[Rect], dpi: u32) -> Plan {
    let threshold = snap_distance(dpi);
    let rect = raw.snapped(work, peers, threshold);
    let thickness = 3 * ((dpi.clamp(48, 768) as i32 + 48) / 96);
    let guide = |vertical: bool| {
        // A work-area clamp alone must not advertise an alignment when the
        // pointer is well beyond the monitor. Only show reachable peer edges.
        let edges = |r: Rect| {
            if vertical {
                [r.x, r.right()]
            } else {
                [r.y, r.bottom()]
            }
        };
        let span = |r: Rect| {
            if vertical {
                (r.y, r.bottom())
            } else {
                (r.x, r.right())
            }
        };
        let [start, end] = edges(work);
        if end - start < thickness || edges(rect)[0].abs_diff(edges(raw)[0]) > threshold as u32 {
            return None;
        }
        for at in edges(rect) {
            let mut aligned = peers
                .iter()
                .copied()
                .filter(|&p| edges(p).contains(&at))
                .peekable();
            if aligned.peek().is_none() {
                continue;
            }
            let (from, to) = aligned
                .map(span)
                .fold(span(rect), |(a, b), (c, d)| (a.min(c), b.max(d)));
            let (min, max) = span(work);
            let from = (from - 2 * thickness).max(min);
            let to = (to + 2 * thickness).min(max);
            let cross = (at - thickness / 2).clamp(start, end - thickness);
            return Some(if vertical {
                Rect {
                    x: cross,
                    y: from,
                    w: thickness,
                    h: to - from,
                }
            } else {
                Rect {
                    x: from,
                    y: cross,
                    w: to - from,
                    h: thickness,
                }
            });
        }
        None
    };
    Plan {
        rect,
        lines: [guide(true), guide(false)],
    }
}

#[derive(Default)]
pub(super) struct Guides([Option<GuideWindow>; 2]);

impl Guides {
    pub(super) fn update(&mut self, plan: Plan, work: Rect) {
        for (index, rect) in plan.lines.into_iter().enumerate() {
            let slot = &mut self.0[index];
            let Some(rect) = rect else {
                if let Some(guide) = slot
                    && guide.last.take().is_some()
                {
                    unsafe {
                        ShowWindow(guide.hwnd, SW_HIDE);
                    }
                }
                continue;
            };
            let vertical = index == 0;
            let (thickness, capacity) = if vertical {
                (rect.w, work.h)
            } else {
                (rect.h, work.w)
            };
            if slot
                .as_ref()
                .is_none_or(|g| g.thickness != thickness || g.capacity < capacity)
            {
                *slot = GuideWindow::new(vertical, thickness, capacity);
            }
            if let Some(guide) = slot
                && !guide.place(rect, vertical)
            {
                *slot = None;
            }
        }
    }

    #[cfg(test)]
    pub(super) fn handles(&self) -> [Option<HWND>; 2] {
        self.0.each_ref().map(|slot| slot.as_ref().map(|g| g.hwnd))
    }
}

struct GuideWindow {
    hwnd: HWND,
    strip: GuideStrip,
    thickness: i32,
    capacity: i32,
    last: Option<Rect>,
}

impl GuideWindow {
    fn new(vertical: bool, thickness: i32, capacity: i32) -> Option<Self> {
        let strip = GuideStrip::new(vertical, thickness, capacity).ok()?;
        let hwnd = window(
            DRAG_IMAGE,
            WS_POPUP,
            WS_EX_TOOLWINDOW | WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE,
        )
        .ok()?;
        Some(Self {
            hwnd,
            strip,
            thickness,
            capacity,
            last: None,
        })
    }

    fn place(&mut self, rect: Rect, vertical: bool) -> bool {
        if self.last == Some(rect) {
            return true;
        }
        let span = |r: Rect| if vertical { r.h } else { r.w };
        if self.last.map(span) != Some(span(rect))
            && self.strip.show(native(self.hwnd), span(rect)).is_err()
        {
            return false;
        }
        let flags = SWP_NOSIZE
            | SWP_NOACTIVATE
            | SWP_NOOWNERZORDER
            | if self.last.is_none() {
                SWP_SHOWWINDOW
            } else {
                SWP_NOZORDER
            };
        if unsafe { SetWindowPos(self.hwnd, HWND_TOPMOST, rect.x, rect.y, 0, 0, flags) } == 0 {
            return false;
        }
        self.last = Some(rect);
        true
    }
}

impl Drop for GuideWindow {
    fn drop(&mut self) {
        unsafe {
            DestroyWindow(self.hwnd);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WORK: Rect = Rect {
        x: -1920,
        y: -1080,
        w: 1920,
        h: 1080,
    };
    const PEER: Rect = Rect {
        x: -1100,
        y: -730,
        w: 300,
        h: 220,
    };

    #[test]
    fn narrow_threshold_scales_on_negative_coordinate_monitors() {
        for (dpi, px) in [(96, 4), (120, 5), (144, 6), (192, 8)] {
            let raw = Rect {
                x: PEER.right() + px,
                y: PEER.y - px,
                ..PEER
            };
            let snapped = plan(raw, WORK, &[PEER], dpi);
            assert_eq!(
                snapped.rect,
                Rect {
                    x: PEER.right(),
                    ..PEER
                }
            );
            let vertical = snapped.lines[0].unwrap();
            let horizontal = snapped.lines[1].unwrap();
            assert_eq!(vertical.x + vertical.w / 2, PEER.right());
            assert_eq!(horizontal.y + horizontal.h / 2, PEER.y);
            assert!(horizontal.x < PEER.x && horizontal.right() > snapped.rect.right());
            let far = Rect {
                x: raw.x + 1,
                y: raw.y - 1,
                ..raw
            };
            let free = plan(far, WORK, &[PEER], dpi);
            assert_eq!(free.rect, far);
            assert_eq!(free.lines, [None; 2]);
        }
    }

    #[test]
    fn closest_edges_can_belong_to_different_panels() {
        let left = Rect {
            x: -1600,
            y: -358,
            ..PEER
        };
        let right = Rect {
            x: -450,
            y: -353,
            ..PEER
        };
        let raw = Rect {
            x: -798,
            y: -355,
            ..PEER
        };
        let both = plan(raw, WORK, &[PEER, left, right], 96);
        assert_eq!(
            both.rect,
            Rect {
                x: PEER.right(),
                y: right.y,
                ..raw
            }
        );
        let horizontal = both.lines[1].unwrap();
        assert!(horizontal.x > left.right() && horizontal.right() > right.right());
        assert_eq!(horizontal.y + horizontal.h / 2, right.y);
        let x_only = plan(raw, WORK, &[PEER], 96);
        assert_eq!(x_only.rect.y, raw.y);
        assert_eq!(x_only.lines[1], None);
    }

    #[test]
    fn folded_title_and_work_boundary_use_only_visible_edges() {
        let header = footprint(PEER, true, 96);
        let upper = Rect {
            x: PEER.x + 25,
            y: PEER.y - header.h + 3,
            ..header
        };
        let folded = plan(upper, WORK, &[header], 96);
        assert_eq!(folded.rect.bottom(), PEER.y);
        assert_eq!(folded.rect.h, header.h);
        assert_eq!(folded.lines[0], None);
        let at_edge = Rect {
            x: -343,
            y: -940,
            w: 343,
            ..PEER
        };
        let near = Rect {
            x: -304,
            y: -460,
            ..PEER
        };
        let edge = plan(near, WORK, &[at_edge], 96);
        assert_eq!(edge.rect.right(), WORK.right());
        assert_eq!(edge.lines[0].unwrap().right(), WORK.right());
        assert_eq!(plan(near, WORK, &[], 96).lines, [None; 2]);
        let beyond = Rect { x: -250, ..near };
        assert_eq!(plan(beyond, WORK, &[at_edge], 96).lines, [None; 2]);
    }
}
