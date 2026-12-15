//! Keep only the last submitted hit geometry. Copy visible file identities
//! lazily, immediately before replacing rows or changing their filter.
use super::*;

#[derive(Default)]
pub(super) struct Submitted {
    layout: Option<Layout>,
    widget_revision: u64,
    bounds: Vec<(usize, [i32; 4])>,
    files: Option<Vec<(usize, Row)>>,
}

impl Canvas {
    pub(super) fn submitted(&mut self, layout: Layout) {
        self.submitted.layout = Some(layout);
        self.submitted.widget_revision = self.widget_revision;
        self.submitted.files = None;
        self.submitted.bounds.clear();
        self.submitted
            .bounds
            .extend_from_slice(self.reflow.bounds());
    }

    pub(super) fn changing_rows(&mut self) {
        let Some(layout) = self.submitted.layout.as_ref() else {
            return;
        };
        if self.submitted.files.is_some() {
            return;
        }
        let keep = |i| self.row(i).cloned().map(|row| (i, row));
        self.submitted.files = Some(if self.submitted.bounds.is_empty() {
            layout.visible().filter_map(keep).collect()
        } else {
            self.submitted
                .bounds
                .iter()
                .filter_map(|&(i, _)| keep(i))
                .collect()
        });
    }

    // A marquee can reach any visible tile. Matching the blank start
    // point alone would authorize selecting newly scanned, unpainted rows.
    pub(crate) fn marquee_ready(&self) -> bool {
        let frame = &self.submitted;
        let Some(old) = &frame.layout else {
            return false;
        };
        let current = self.pointer_layout();
        old.viewport() == current.viewport()
            && old.visible() == current.visible()
            && old.columns == current.columns
            && old.row_height == current.row_height
            && old.scroll == current.scroll
            && frame.bounds == self.reflow.bounds()
            && frame.files.as_ref().is_none_or(|rows| {
                rows.iter()
                    .all(|(i, previous)| self.row(*i).is_some_and(|row| same_item(previous, row)))
            })
    }

    pub(crate) fn current_target(&self, x: i32, y: i32, hit: Hit) -> bool {
        if !self.shown || self.failed {
            return false;
        }
        let frame = &self.submitted;
        let Some(layout) = &frame.layout else {
            return false;
        };
        match (layout.hit_with_reflow(x, y, &frame.bounds), hit) {
            (Hit::Item(old), Hit::Item(new)) => match &frame.files {
                None => old == new,
                Some(rows) => rows
                    .iter()
                    .find(|r| r.0 == old)
                    .zip(self.row(new))
                    .is_some_and(|((_, previous), current)| same_item(previous, current)),
            },
            (Hit::Widget(old), Hit::Widget(new)) => {
                old == new && frame.widget_revision == self.widget_revision
            }
            (old, new) => old == new,
        }
    }
}
