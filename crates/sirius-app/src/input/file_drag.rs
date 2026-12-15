//! A local drop uses the release event even when the mouse crossed several
//! panels before the Shell could start an OLE drag on its worker.
use super::*;

impl App {
    #[cfg(test)]
    pub(crate) fn drag_preview_hwnd(&self) -> Option<HWND> {
        self.drag.as_ref()?.image.as_ref().map(|image| image.hwnd())
    }

    fn file_target(&self, point: POINT) -> (Option<Id>, bool) {
        // Do not hit a panel through Explorer or another application.
        let h = unsafe { WindowFromPoint(point) };
        let group = self.panels.iter().find_map(|(&id, p)| {
            (p.h == h && p.shown && !p.failed && self.state().group(id)).then_some(id)
        });
        // While Sirius owns the desktop, crossing wallpaper between panels
        // should not hand a file to Explorer or interrupt the drag image.
        let external = group.is_none()
            && !self.between_groups(point)
            && !(self.takeover.is_some() && desktop_return::is_desktop_background(h));
        (group, external)
    }

    fn between_groups(&self, point: POINT) -> bool {
        // Keep capture across the gutters in a tiled panel layout.
        self.panels
            .iter()
            .filter(|(id, p)| {
                if !p.shown || p.failed || !self.state().group(**id) {
                    return false;
                }
                let r = footprint(p.rect, p.cfg.collapsed, p.dpi);
                let gap = 24 * p.dpi as i32 / 96;
                (r.x - gap..r.x + r.w + gap).contains(&point.x)
                    && (r.y - gap..r.y + r.h + gap).contains(&point.y)
                    && !((r.x..r.x + r.w).contains(&point.x) && (r.y..r.y + r.h).contains(&point.y))
            })
            .nth(1)
            .is_some()
    }

    pub(super) fn file_motion(&mut self, source: Id, point: POINT, release: bool) {
        let (group, external) = self.file_target(point);
        let location = group.and_then(|id| self.panels[&id].drop_at(point).map(|at| (id, at)));
        let Some(Drag {
            gesture: Gesture::Files(file),
            image,
            ..
        }) = self.drag.as_mut()
        else {
            return;
        };
        if release {
            if let Some((id, at)) = location
                && let Some(entries) = file.drag_entries(&self.panels[&source])
            {
                let target = pins::Target::for_drop(self, id, at.index);
                self.sink.pin_items(target, entries);
            }
            return;
        }

        if let Some(preview) = image {
            let dpi = self
                .topo
                .target(
                    Rect {
                        x: point.x,
                        y: point.y,
                        w: 1,
                        h: 1,
                    },
                    None,
                )
                .dpi;
            let origin = self.panels.get_mut(&source).unwrap();
            let visible = preview.follow(point, dpi, origin, &self.icons);
            if !visible {
                *image = None;
            }
            if origin.drag_origin != visible {
                origin.drag_origin = visible;
                repaint(origin.h);
            }
        }
        let marker = location
            .as_ref()
            .and_then(|(id, at)| at.marker.map(|line| (*id, line)));
        if let Some(old) = file.marker
            && marker.is_none_or(|(id, _)| old != id)
            && let Some(panel) = self.panels.get_mut(&old)
        {
            panel.marquee = None;
            repaint(panel.h);
        }
        file.marker = marker.map(|(id, _)| id);
        if let Some((id, line)) = marker
            && let Some(panel) = self.panels.get_mut(&id)
            && panel.marquee != Some(line)
        {
            // The existing viewport-clipped selection outline also makes
            // a narrow insertion caret, without affecting item selection.
            panel.marquee = Some(line);
            repaint(panel.h);
        }
        if self.diagnostic {
            return;
        }
        if external
            && file.shell_pending.is_none()
            && let Some(entries) = file.drag_entries(&self.panels[&source])
        {
            let ticket = Arc::new(());
            file.shell_pending = Some(ticket.clone());
            self.sink.drag_items(entries, ticket);
        }
    }

    /// A prior drag's worker must never capture a subsequent mouse press.
    pub(crate) fn claim_shell_drag(&mut self, ticket: &Arc<()>) -> bool {
        let Some(drag) = self.drag.as_mut() else {
            return false;
        };
        let Gesture::Files(file) = &mut drag.gesture else {
            return false;
        };
        if !file
            .shell_pending
            .as_ref()
            .is_some_and(|t| Arc::ptr_eq(t, ticket))
        {
            return false;
        }
        file.shell_pending = None;
        let source = drag.id;
        let button = if unsafe { GetSystemMetrics(SM_SWAPBUTTON) } != 0 {
            VK_RBUTTON
        } else {
            VK_LBUTTON
        };
        let point = cursor();
        if !self
            .panels
            .get(&source)
            .is_some_and(|p| (unsafe { GetCapture() == p.h }) && file.selected(p))
            || unsafe { GetAsyncKeyState(button as i32) } >= 0
            || !self.file_target(point).1
        {
            return false;
        }
        self.cancel_drag();
        true
    }
}
