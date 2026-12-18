//! Per-group order and "always on top" are presentation preferences. They
//! never change the desktop index, identify files for I/O or override rules.
use super::*;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashSet},
    path::Path,
};

#[cfg(test)]
mod tests;

// Keep a rename on the same volume in its slot. A hard link needs its name
// too. For volumes without file IDs, use a path as a presentation hint.
pub(crate) fn key(e: &Entry) -> u64 {
    let mut hash = Sha256::new();
    hash.update([e.is_dir as u8, e.id.is_some() as u8]);
    if let Some(id) = &e.id {
        hash.update(id);
    }
    if e.id.is_none() || e.path_bound {
        hash.update(e.path.as_os_str().as_encoded_bytes());
    }
    u64::from_le_bytes(hash.finalize()[..8].try_into().unwrap())
}

impl Panel {
    pub(crate) fn sort_rows(&self, rows: &mut [Row]) {
        let ranks: HashMap<_, _> = if self.sort == Sort::Manual {
            self.order
                .iter()
                .enumerate()
                .map(|(i, &k)| (k, i as u64))
                .collect()
        } else {
            HashMap::new()
        };
        for row in rows.iter_mut() {
            row.pinned = !self.top.is_empty() && self.top.contains(&key(&row.entry));
        }
        rows.sort_by_cached_key(|row| {
            let e = &row.entry;
            (
                !row.pinned,
                match self.sort {
                    Sort::Recent => !e.modified,
                    Sort::Size => !e.size,
                    Sort::Manual => ranks.get(&key(e)).copied().unwrap_or(u64::MAX),
                    Sort::Name | Sort::Type => 0,
                },
                if self.sort == Sort::Type {
                    e.path
                        .extension()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .to_lowercase()
                } else {
                    String::new()
                },
                e.name.to_lowercase(),
            )
        });
    }

    pub(crate) fn remember_order(&mut self, rows: &[Row]) {
        self.order = rows.iter().map(|row| key(&row.entry)).collect();
        self.sort = Sort::Manual;
    }

    pub(crate) fn set_top(&mut self, entry: &Entry, enabled: bool) {
        if enabled {
            self.top.insert(key(entry));
        } else {
            self.top.remove(&key(entry));
        }
    }

    fn forget(&mut self, keys: &HashSet<u64>) {
        self.order.retain(|k| !keys.contains(k));
        self.top.retain(|k| !keys.contains(k));
    }

    pub(crate) fn remap_key(&mut self, old: u64, new: u64) -> bool {
        if old == new {
            return false;
        }
        let mut changed = false;
        if self.order.contains(&old) {
            self.order.retain(|&k| k != new);
            for k in &mut self.order {
                if *k == old {
                    *k = new;
                    changed = true;
                }
            }
        }
        if self.top.remove(&old) {
            self.top.insert(new);
            changed = true;
        }
        changed
    }
}

pub(crate) struct Insertion {
    pub entry: Entry,
    pub position: Option<usize>,
    // Reordering an automatic row within its group must not freeze its rule.
    pub assign: bool,
}

impl Workspace {
    pub(crate) fn place_items(
        &mut self,
        id: Id,
        entries: Vec<Entry>,
        position: Option<usize>,
        rows: &[Row],
    ) -> Result<(), String> {
        let existing = rows
            .iter()
            .map(|row| &row.entry.path)
            .collect::<HashSet<_>>();
        let moves = entries
            .into_iter()
            .enumerate()
            .map(|(i, entry)| Insertion {
                assign: !existing.contains(&entry.path),
                entry,
                position: position.map(|n| n.saturating_add(i)),
            })
            .collect();
        self.place_batch(
            BTreeMap::from([(id, moves)]),
            &BTreeMap::from([(id, rows)]),
            true,
        )
    }

    // All insertions use the same pre-edit view. Remove the entire selection
    // first so a swap or a group drag cannot displace a later source.
    pub(crate) fn place_batch(
        &mut self,
        moves: BTreeMap<Id, Vec<Insertion>>,
        views: &BTreeMap<Id, &[Row]>,
        group_drag: bool,
    ) -> Result<(), String> {
        let mut selected = HashMap::new();
        let mut moved_keys = HashSet::new();
        for (&id, items) in &moves {
            if !self.group(id) {
                return Err(sirius_i18n::t("目标不是可用分组").into());
            }
            for item in items {
                if selected.insert(&item.entry.path, (id, item)).is_some()
                    || !moved_keys.insert(key(&item.entry))
                {
                    return Err(sirius_i18n::t("选择含有重复或无法区分的图标").into());
                }
            }
        }
        let mut existing = HashSet::new();
        for pin in &self.pins {
            if let Some((_, item)) = selected.get(&pin.item.path) {
                let e = &item.entry;
                if !existing.insert(&pin.item.path)
                    || pin.item.is_dir != e.is_dir
                    || match &pin.item.id {
                        Some(id) => Some(id) != e.id.as_ref(),
                        None => pin.item.size != e.size || pin.item.modified != e.modified,
                    }
                {
                    return Err(sirius_i18n::t("引用存在冲突，请先核对失效或重复的引用").into());
                }
            }
        }
        let top = self
            .panels
            .iter()
            .flat_map(|p| &p.top)
            .filter(|k| moved_keys.contains(k))
            .copied()
            .collect::<HashSet<_>>();
        let mut orders = BTreeMap::new();
        let mut changed = false;
        for (&id, items) in &moves {
            // An empty group may have no entry in the classified catalog.
            let old: Vec<_> = views
                .get(&id)
                .copied()
                .unwrap_or_default()
                .iter()
                .map(|r| key(&r.entry))
                .collect();
            let mut sorted: Vec<_> = old
                .iter()
                .copied()
                .filter(|k| !moved_keys.contains(k))
                .collect();
            let panel = self.panel(id).ok_or(sirius_i18n::t("目标分组已移除"))?;
            let mut pinned = sorted.iter().filter(|k| panel.top.contains(k)).count();
            let mut next_in_block = 0;
            for item in items {
                let k = key(&item.entry);
                // A GUI multiselection is a block. If its leading item was
                // clamped past pinned rows, following items must not overtake it.
                let at = item.position.unwrap_or(sorted.len()).max(next_in_block);
                let index = if top.contains(&k) {
                    let at = at.min(pinned);
                    pinned += 1;
                    at
                } else {
                    at.clamp(pinned, sorted.len())
                };
                sorted.insert(index, k);
                if group_drag {
                    next_in_block = index + 1;
                }
            }
            changed |= sorted != old;
            orders.insert(id, sorted);
        }
        if group_drag && !changed {
            return Ok(());
        }
        let new_items: Vec<_> = moves
            .iter()
            .flat_map(|(&id, items)| {
                items
                    .iter()
                    .filter(|m| m.assign && !existing.contains(&m.entry.path))
                    .map(move |m| Pin {
                        panel: id,
                        item: m.entry.clone(),
                    })
            })
            .collect();
        for pin in &mut self.pins {
            if let Some(&(id, item)) = selected.get(&pin.item.path) {
                pin.panel = id;
                pin.item.path_bound |= item.entry.path_bound;
            }
        }
        self.pins.extend(new_items);
        for p in &mut self.panels {
            p.forget(&moved_keys);
            if let Some(order) = orders.remove(&p.id) {
                p.sort = Sort::Manual;
                p.top
                    .extend(order.iter().filter(|k| top.contains(k)).copied());
                p.order = order;
            }
        }
        Ok(())
    }

    pub(crate) fn reset_items(&mut self, id: Id, entries: &[Arc<Entry>]) {
        let paths = entries.iter().map(|e| &e.path).collect::<HashSet<_>>();
        self.pins
            .retain(|p| p.panel != id || !paths.contains(&p.item.path));
        if let Some(panel) = self.panels.iter_mut().find(|p| p.id == id) {
            panel.forget(&entries.iter().map(|e| key(e)).collect());
        }
    }

    pub(crate) fn replace_item(
        &mut self,
        id: Id,
        path: &Path,
        new_entry: Entry,
    ) -> Result<(), String> {
        if self
            .pins
            .iter()
            .any(|p| p.item.path == new_entry.path && (p.panel != id || p.item.path != path))
        {
            return Err(sirius_i18n::t("所选图标已有其他引用").into());
        }
        let pin = self
            .pins
            .iter_mut()
            .find(|p| p.panel == id && p.item.path == path)
            .ok_or(sirius_i18n::t("待修复的引用不存在"))?;
        let old = key(&pin.item);
        let new = key(&new_entry);
        pin.item = new_entry;
        if old != new
            && let Some(panel) = self.panels.iter_mut().find(|p| p.id == id)
        {
            panel.remap_key(old, new);
        }
        Ok(())
    }
}
