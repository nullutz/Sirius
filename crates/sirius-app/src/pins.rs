//! Pending filesystem work belongs to the user's original workspace. The
//! user can switch, import, undo, or repin while a slow volume is responding.
use super::*;
use sirius_index::Entry;
use std::collections::HashSet;
use std::path::Path;

const STALE: &str = "工作空间、分组或相关图标已改变，本次操作已取消。请重新选择。";

pub(crate) struct Target {
    panel: Id,
    generation: u64,
    base: Arc<Workspace>,
    replace: Option<PathBuf>,
    // A positional drop is meaningful only in the sequence the user saw.
    // Appends can still commute with unrelated drops.
    insertion: Option<(usize, Vec<Row>)>,
}

fn insertion_index(
    slot: usize,
    seen: &[Row],
    rows: &[Row],
    entries: &[Entry],
) -> Result<usize, &'static str> {
    if slot > rows.len()
        || seen.len() != rows.len()
        || !seen.iter().zip(rows).all(|(a, b)| {
            panel::same_item(a, b) && a.pinned == b.pinned && a.assigned == b.assigned
        })
    {
        return Err(sirius_i18n::t(STALE));
    }
    // Count only rows that will remain in front after removing the selection.
    // This also handles non-contiguous and filtered same-panel selections.
    let moving: HashSet<_> = entries.iter().map(|e| &e.path).collect();
    Ok(rows[..slot]
        .iter()
        .filter(|r| !moving.contains(&r.entry.path))
        .count())
}

#[test]
fn insertion_excludes_selected_rows_and_refuses_a_changed_target() {
    let temp = tempfile::tempdir().unwrap();
    let rows = (0..6)
        .map(|i| {
            let path = temp.path().join(i.to_string());
            std::fs::write(&path, b"item").unwrap();
            Row {
                entry: Arc::new(Entry::read(&path).unwrap()),
                assigned: i == 1,
                pinned: false,
                missing: false,
                desktop: true,
            }
        })
        .collect::<Vec<_>>();
    let selection = [(*rows[1].entry).clone(), (*rows[3].entry).clone()];
    for (slot, position) in [0, 1, 1, 2, 2, 3, 4].into_iter().enumerate() {
        assert_eq!(
            insertion_index(slot, &rows, &rows, &selection),
            Ok(position)
        );
    }
    let mut changed = rows.clone();
    changed.swap(0, 1);
    assert!(insertion_index(2, &rows, &changed, &selection).is_err());
    assert!(insertion_index(2, &rows, &rows[..2], &selection).is_err());
}

impl Target {
    pub(crate) fn capture(app: &App, panel: Id, replace: Option<PathBuf>) -> Self {
        Self {
            panel,
            generation: app.sink.pin_generation(),
            base: app.session.live.clone(),
            replace,
            insertion: None,
        }
    }

    pub(crate) fn for_drop(app: &App, panel: Id, index: Option<usize>) -> Self {
        let mut target = Self::capture(app, panel, None);
        target.insertion = index.map(|slot| (slot, app.panels[&panel].rows.clone()));
        target
    }

    fn verify(&self, app: &App, entries: &[Entry]) -> Result<(), &'static str> {
        let live = app.state();
        if !app.running
            || entries.is_empty()
            || self.generation != app.sink.pin_generation()
            || self.base.spaces.id != live.spaces.id
            || !self.base.group(self.panel)
            || !live.group(self.panel)
            || self.base.spaces.shared.contains(&self.panel)
                != live.spaces.shared.contains(&self.panel)
            || self.replace.as_ref().is_some_and(|path| {
                entries.len() != 1
                    || !live
                        .pins
                        .iter()
                        .any(|p| p.panel == self.panel && p.item.path == *path)
            })
        {
            return Err(sirius_i18n::t(STALE));
        }
        // Two unrelated drops may complete in either order. Only the paths
        // that this operation can remove or replace must remain unchanged.
        if !Arc::ptr_eq(&self.base, &app.session.live) {
            // The model may already reflect a sort or pin edit while the
            // previously painted rows are still waiting for their new scan.
            if self.insertion.is_some() {
                let old = self.base.panel(self.panel).ok_or(sirius_i18n::t(STALE))?;
                let new = live.panel(self.panel).ok_or(sirius_i18n::t(STALE))?;
                if old.sort != new.sort || old.order != new.order || old.top != new.top {
                    return Err(sirius_i18n::t(STALE));
                }
            }
            let paths: HashSet<&Path> = entries
                .iter()
                .map(|e| e.path.as_path())
                .chain(self.replace.as_deref())
                .collect();
            let affected = |p: &&Pin| paths.contains(p.item.path.as_path());
            if !self
                .base
                .pins
                .iter()
                .filter(affected)
                .eq(live.pins.iter().filter(affected))
            {
                return Err(sirius_i18n::t(STALE));
            }
        }
        Ok(())
    }
}

impl App {
    pub(crate) fn read_paths(&self, id: Id, paths: Vec<PathBuf>, replace: Option<PathBuf>) {
        let target = Target::capture(self, id, replace);
        self.sink.read_paths(target, paths);
    }

    pub(crate) fn accept_pins(
        &mut self,
        target: Target,
        entries: Vec<Entry>,
    ) -> Result<(), String> {
        target.verify(self, &entries)?;
        let base = self.session.live.clone();
        let mut next = (*base).clone();
        if let Some(path) = target.replace {
            next.replace_item(
                target.panel,
                &path,
                entries.into_iter().next().ok_or(sirius_i18n::t(STALE))?,
            )?;
        } else {
            let rows = self.group_view(target.panel);
            let position = target
                .insertion
                .map(|(slot, seen)| insertion_index(slot, &seen, &rows, &entries))
                .transpose()?;
            next.place_items(target.panel, entries, position, &rows)?;
        }
        self.publish_edit(base, next);
        Ok(())
    }
}
