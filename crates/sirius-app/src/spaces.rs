//! The active space remains in the RC4 fields. Parked spaces never contain
//! other spaces, application preferences or access grants.
use crate::model::*;
use serde::{Deserialize, Serialize};
use sirius_core::{Layouts, Rect, Topology};
use sirius_i18n::{t as tr, tf};
use sirius_index::{Category, Rule, RuleKind};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Spaces {
    pub id: Id,
    pub name: String,
    // Local identity boundary within the current undo chain. A full import
    // always receives a new value, regardless of the source's identifiers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) document: Option<u32>,
    next: Id,
    others: BTreeMap<Id, Arc<Space>>,
    pub shared: BTreeSet<Id>,
    pub snapshots: BTreeMap<String, Layouts>,
    // Reserve a stable number of cells at creation. Counting live panels
    // would move the survivors on every deletion or change of sharing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) initial_slots: Option<u8>,
}
impl Default for Spaces {
    fn default() -> Self {
        Self {
            id: 1,
            name: "Default".into(),
            document: None,
            next: 2,
            others: Default::default(),
            shared: Default::default(),
            snapshots: Default::default(),
            initial_slots: None,
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
struct Space {
    name: String,
    panels: Vec<Panel>,
    pins: Vec<Pin>,
    rules: Vec<Rule>,
    layouts: Layouts,
    locked: bool,
    snapshots: BTreeMap<String, Layouts>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    initial_slots: Option<u8>,
}
pub const TEMPLATES: [(&str, &str); 5] = [
    ("default", "日常"),
    ("coding", "开发"),
    ("research", "研究"),
    ("design", "设计"),
    ("clean", "极简"),
];
pub(crate) const MAX_SPACES: usize = 32;
pub(crate) const MAX_LAYOUT_SNAPSHOTS: usize = 16;
const NAME_BYTES: usize = 128;
#[cfg(test)]
mod tests;

pub(crate) fn valid_name(n: &str) -> bool {
    !n.trim().is_empty() && n.len() <= NAME_BYTES && !n.chars().any(char::is_control)
}
impl Workspace {
    /// An observed alias remains ambiguous across layout undo and inactive
    /// copies. Never mark a replacement that only shares its path or ID.
    pub(crate) fn bind_paths(&mut self, names: &BTreeSet<(&std::path::Path, &str)>) {
        let matches = |p: &Pin| {
            !p.item.path_bound
                && p.item
                    .id
                    .as_deref()
                    .is_some_and(|id| names.contains(&(p.item.path.as_path(), id)))
        };
        let apply = |pins: &mut [Pin]| {
            for pin in pins {
                if matches(pin) {
                    pin.item.path_bound = true;
                }
            }
        };
        apply(&mut self.pins);
        for space in self.spaces.others.values_mut() {
            if space.pins.iter().any(matches) {
                apply(&mut Arc::make_mut(space).pins);
            }
        }
    }

    /// Rebind pins and migrate manual ordering/top-pin keys when a file is
    /// replaced in place at the same path (e.g. software updates or atomic saves).
    pub(crate) fn rebind_replaced(&mut self, replacements: &[(sirius_index::Entry, sirius_index::Entry)]) -> bool {
        let apply = |panels: &mut [Panel], pins: &mut [Pin]| -> bool {
            let mut changed_order = false;
            for (old, new) in replacements {
                let old_pk = crate::model::path_key(&old.path);
                let old_key = crate::model::item_key(old);
                let new_key = crate::model::item_key(new);
                for pin in pins.iter_mut() {
                    if crate::model::path_key(&pin.item.path) == old_pk
                        && pin.item.is_dir == old.is_dir
                        && pin.item.id == old.id
                    {
                        let panel_id = pin.panel;
                        pin.item = new.clone();
                        if let Some(panel) = panels.iter_mut().find(|p| p.id == panel_id) {
                            changed_order |= panel.remap_key(old_key, new_key);
                        }
                    }
                }
            }
            changed_order
        };
        let reordered = apply(&mut self.panels, &mut self.pins);
        for space in self.spaces.others.values_mut() {
            let affected = space.pins.iter().any(|pin| {
                replacements.iter().any(|(old, _)| {
                    crate::model::path_key(&pin.item.path) == crate::model::path_key(&old.path)
                        && pin.item.is_dir == old.is_dir
                        && pin.item.id == old.id
                })
            });
            if affected {
                let s = Arc::make_mut(space);
                apply(&mut s.panels, &mut s.pins);
            }
        }
        reordered
    }

    fn take_space(&mut self) -> Space {
        use std::mem::take;
        Space {
            name: take(&mut self.spaces.name),
            panels: take(&mut self.panels),
            pins: take(&mut self.pins),
            rules: take(&mut self.rules),
            layouts: take(&mut self.layouts),
            locked: self.locked,
            snapshots: take(&mut self.spaces.snapshots),
            initial_slots: self.spaces.initial_slots,
        }
    }
    fn load(&mut self, id: Id, space: Space) {
        self.spaces.id = id;
        self.spaces.name = space.name;
        self.panels = space.panels;
        self.pins = space.pins;
        self.rules = space.rules;
        self.layouts = space.layouts;
        self.locked = space.locked;
        self.spaces.snapshots = space.snapshots;
        self.spaces.initial_slots = space.initial_slots;
    }
    pub fn set_task(&mut self, panel: Id, task: &sirius_render::ChecklistItem) {
        use sirius_render::Component;
        let update = |panels: &mut [Panel]| {
            if let Some(Panel {
                kind: Kind::Widget(v),
                ..
            }) = panels.iter_mut().find(|p| p.id == panel)
            {
                for c in v.iter_mut() {
                    if let Component::Checklist { items } = c
                        && let Some(item) = items
                            .iter_mut()
                            .find(|i| i.id == task.id && i.text == task.text)
                    {
                        item.checked = !task.checked;
                        crate::workspace_ui::recalc(v);
                        break;
                    }
                }
            }
        };
        update(&mut self.panels);
        for other in self.spaces.others.values_mut() {
            if other.panels.iter().any(|p| p.id == panel) {
                update(&mut Arc::make_mut(other).panels)
            }
        }
    }
    /// Only follow verified file movements. A missing pin at the destination
    /// may refer to a different file, even if the two names are identical.
    pub fn relocate(&mut self, changes: &[sirius_automation::Relocation]) -> usize {
        let by_source = changes
            .iter()
            .map(|r| ((&r.source, &r.old_id), r))
            .collect::<BTreeMap<_, _>>();
        let targets = changes.iter().map(|r| &r.target).collect::<BTreeSet<_>>();
        let shared = &self.spaces.shared;
        // A completed chain A -> B -> C can match separate stale pins at A
        // and B. Refuse to merge them, including when only a peer workspace
        // has the conflicting pin. All copies of a shared pin must agree.
        let mut claimed = BTreeMap::new();
        let mut ambiguous = BTreeSet::new();
        let mut all_paths = BTreeSet::new();
        let lookup = |p: &Pin| by_source.get(&(&p.item.path, p.item.id.as_ref()?)).copied();
        for pin in std::iter::once(&self.pins)
            .chain(self.spaces.others.values().map(|s| &s.pins))
            .flatten()
        {
            if targets.contains(&pin.item.path) {
                all_paths.insert(pin.item.path.clone());
            }
            if let Some(r) = lookup(pin)
                && let Some(other) = claimed.insert(&r.target, r)
                && other != r
            {
                ambiguous.insert(&r.target);
            }
        }
        let updates = |pins: &[Pin]| {
            let occupied = pins
                .iter()
                .filter(|p| all_paths.contains(&p.item.path))
                .map(|p| &p.item.path)
                .collect::<BTreeSet<_>>();
            pins.iter()
                .enumerate()
                .filter_map(|(i, p)| {
                    let r = lookup(p)?;
                    if ambiguous.contains(&r.target)
                        || occupied.contains(&r.target)
                        || (shared.contains(&p.panel) && all_paths.contains(&r.target))
                    {
                        return None;
                    }
                    Some((i, r))
                })
                .collect::<Vec<_>>()
        };
        let apply = |pins: &mut [Pin], items: Vec<(usize, &sirius_automation::Relocation)>| {
            for (i, r) in items {
                let file = &mut pins[i].item;
                file.path.clone_from(&r.target);
                file.id = Some(r.new_id.clone());
                file.name = file
                    .path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
            }
        };
        let active = updates(&self.pins);
        let mut count = active.len();
        apply(&mut self.pins, active);
        for space in self.spaces.others.values_mut() {
            let items = updates(&space.pins);
            if !items.is_empty() {
                count += items.len();
                apply(&mut Arc::make_mut(space).pins, items);
            }
        }
        count
    }
    pub fn spaces_list(&self) -> Vec<(Id, String)> {
        let mut out = vec![(self.spaces.id, self.spaces.name.clone())];
        out.extend(
            self.spaces
                .others
                .iter()
                .map(|(&id, v)| (id, v.name.clone())),
        );
        out.sort_unstable_by_key(|k| k.0);
        out
    }
    /// Layout history belongs to a space and display set, independent of
    /// content undo. Match by stable space ID even mid-batch.
    pub fn finish_layout(&mut self, previous: &Self, t: &Topology) {
        let (base, original_panels, initial_slots) = if previous.spaces.id == self.spaces.id {
            (
                &previous.layouts,
                &previous.panels,
                previous.spaces.initial_slots,
            )
        } else if let Some(other) = previous.spaces.others.get(&self.spaces.id) {
            (&other.layouts, &other.panels, other.initial_slots)
        } else {
            return;
        };
        let ids = original_panels
            .iter()
            .map(|p| p.id)
            .filter(|id| self.panels.iter().any(|p| p.id == *id));
        self.layouts.finish_edit_with_defaults(t, base, ids, |id| {
            let index = original_panels.iter().position(|p| p.id == id)?;
            // The absence of a placement lets an empty category disappear.
            // An explicit "show" must keep it visible even in the same slot.
            if original_panels[index].hides_when_empty() {
                return None;
            }
            Some(Self::default_rect(
                t,
                base.default_slot(id, index),
                initial_slots,
            ))
        });
    }

    pub fn restore_geometry(&mut self, t: &Topology, depth: usize) -> bool {
        !self.locked
            && self.layouts.restore_panels(
                t,
                depth,
                self.panels.iter().filter(|p| !p.locked).map(|p| p.id),
            )
    }

    pub fn reserve_ids(&mut self, old: &Self) {
        self.next = self.next.max(old.next);
        self.spaces.next = self.spaces.next.max(old.spaces.next);
    }
    pub(crate) fn peer_pin_paths(&self) -> BTreeSet<&std::path::PathBuf> {
        self.spaces
            .others
            .values()
            .flat_map(|s| &s.pins)
            .filter(|p| !self.spaces.shared.contains(&p.panel))
            .map(|p| &p.item.path)
            .collect()
    }
    pub(crate) fn same_pin_scope(&self, other: &Self) -> bool {
        let (a, b) = (&self.spaces, &other.spaces);
        a.id == b.id
            && a.shared == b.shared
            && (a.shared.is_empty()
                || (a.others.len() == b.others.len()
                    && a.others.iter().all(|(id, space)| {
                        b.others
                            .get(id)
                            .is_some_and(|peer| Arc::ptr_eq(space, peer) || space.pins == peer.pins)
                    })))
    }
    pub fn pin_count(&self) -> usize {
        self.pins.len()
            + self
                .spaces
                .others
                .values()
                .map(|s| s.pins.len())
                .sum::<usize>()
    }
    fn snapshots_valid(&self) -> bool {
        self.spaces.snapshots.len() <= MAX_LAYOUT_SNAPSHOTS
            && self
                .spaces
                .snapshots
                .iter()
                .all(|(n, l)| valid_name(n) && l.validate())
    }
    pub fn valid_spaces(&self) -> bool {
        let d = &self.spaces;
        if d.others.len() >= MAX_SPACES
            || d.next == Id::MAX
            || d.others.contains_key(&d.id)
            || !self.snapshots_valid()
            || self.pin_count() > 40_000
        {
            return false;
        }
        let mut names = BTreeSet::new();
        if !self.spaces_list().into_iter().all(|(id, n)| {
            id > 0 && id < d.next && valid_name(&n) && names.insert(n.trim().to_lowercase())
        }) {
            return false;
        }
        if !d.shared.iter().all(|&id| {
            self.panel(id)
                .is_some_and(|p| !matches!(p.kind, Kind::Builtin(_)))
        }) {
            return false;
        }
        let mut used: BTreeSet<_> = self.panels.iter().map(|p| p.id).collect();
        d.others.iter().all(|(&id, s)| {
            let mut tmp = Workspace {
                next: self.next,
                ..Default::default()
            };
            tmp.load(id, (**s).clone());
            tmp.valid_local()
                && tmp.snapshots_valid()
                && tmp
                    .panels
                    .iter()
                    .all(|p| d.shared.contains(&p.id) || used.insert(p.id))
                && d.shared.iter().all(|&id| tmp.panel(id) == self.panel(id))
                && self
                    .pins
                    .iter()
                    .filter(|p| d.shared.contains(&p.panel))
                    .eq(tmp.pins.iter().filter(|p| d.shared.contains(&p.panel)))
        })
    }
    pub fn publish_shared(&mut self) -> Result<(), String> {
        let shared = &self.spaces.shared;
        if shared.is_empty() {
            return Ok(());
        }
        let pins = self
            .pins
            .iter()
            .filter(|p| shared.contains(&p.panel))
            .collect::<Vec<_>>();
        let paths = pins.iter().map(|p| &p.item.path).collect::<BTreeSet<_>>();
        for space in self.spaces.others.values_mut() {
            if space
                .pins
                .iter()
                .any(|p| !shared.contains(&p.panel) && paths.contains(&p.item.path))
            {
                return Err(tf!(
                    "「{}」已将同一文件固定到其他分组。请先取消该固定。",
                    space.name
                ));
            }
            for panel in self.panels.iter().filter(|p| shared.contains(&p.id)) {
                if let Some(i) = space.panels.iter().position(|p| p.id == panel.id) {
                    if &space.panels[i] != panel {
                        Arc::make_mut(space).panels[i] = panel.clone();
                    }
                } else {
                    let other = Arc::make_mut(space);
                    other
                        .layouts
                        .append_to_grid(panel.id, other.panels.iter().map(|p| p.id));
                    other.panels.push(panel.clone());
                }
            }
            if !space
                .pins
                .iter()
                .filter(|p| shared.contains(&p.panel))
                .eq(pins.iter().copied())
            {
                let other = Arc::make_mut(space);
                other.pins.retain(|p| !shared.contains(&p.panel));
                other.pins.extend(pins.iter().copied().cloned());
            }
        }
        Ok(())
    }
    pub fn remove_shared(&mut self, id: Id) {
        if self.spaces.shared.remove(&id) {
            for s in self.spaces.others.values_mut() {
                let s = Arc::make_mut(s);
                s.layouts
                    .remove_with_grid(id, s.panels.iter().map(|p| p.id));
                s.panels.retain(|p| p.id != id);
                s.pins.retain(|p| p.panel != id);
                s.rules.retain(|r| r.panel != id);
            }
        }
    }
    pub fn switch(&mut self, id: Id) -> Result<(), String> {
        if self.spaces.id == id {
            return Ok(());
        }
        self.publish_shared()?;
        let next = self.spaces.others.remove(&id).ok_or(tr("找不到工作空间"))?;
        let current = self.take_space();
        self.spaces.others.insert(self.spaces.id, Arc::new(current));
        self.load(id, Arc::unwrap_or_clone(next));
        Ok(())
    }
    pub fn without_peers(&self) -> Self {
        let mut one = self.clone();
        one.spaces.others.clear();
        one.spaces.shared.clear();
        one
    }
    // Templates always keep a route for otherwise unclassified desktop files.
    fn template(&self, which: &str) -> Result<Self, String> {
        let mut v = Self {
            layouts: self.layouts.empty_profiles(),
            next: self.next,
            ..Default::default()
        };
        v.panels.clear();
        if which == "clean" {
            v.add(
                Category::Inbox.label().into(),
                Kind::Builtin(Category::Inbox),
            );
        } else {
            v.organize();
            let rules: &[(&str, &str)] = match which {
                "default" => &[],
                "coding" => &[
                    ("源代码", "rs,go,py,c,cpp,h,js,ts,java,kt"),
                    ("项目配置", "json,yaml,toml,ini,xml"),
                ],
                "research" => &[
                    ("文献", "pdf,epub,djvu"),
                    ("研究数据", "csv,tsv,xls,xlsx,parquet"),
                    ("论文", "tex,bib,docx"),
                ],
                "design" => &[
                    ("设计源文件", "psd,ai,fig,sketch,blend"),
                    ("导出素材", "svg,png,webp,jpg"),
                ],
                _ => return Err(tr("未知工作空间模板").into()),
            };
            for &(title, types) in rules {
                let panel = v.add(tr(title).into(), Kind::Virtual);
                v.rules.push(Rule {
                    panel,
                    kind: RuleKind::Extension,
                    pattern: types.into(),
                });
            }
        }
        // Every ordinary template already contains the eight built-ins.
        // Its additional rule destinations and any shared panels need their
        // own cells before the first explicit layout is ever saved.
        let count = v.panels.len() + self.spaces.shared.len();
        if count > MAX_PANELS {
            return Err(tr("模板和共享面板超过 128 个，请先减少共享面板").into());
        }
        v.spaces.initial_slots = (count > Category::ALL.len()).then_some(count as u8);
        Ok(v)
    }
    pub fn new_space(&mut self, name: String, template: &str, copy: bool) -> Result<Id, String> {
        let mut source = if copy {
            self.without_peers()
        } else {
            self.template(template)?
        };
        if copy {
            source.remap_from(self.next, &self.spaces.shared);
        }
        self.insert_space(source, name)
    }
    pub fn import_space(&mut self, mut source: Self, name: String) -> Result<Id, String> {
        source.remap_from(self.next, &BTreeSet::new());
        self.insert_space(source, name)
    }
    fn remap_from(&mut self, mut next: Id, keep: &BTreeSet<Id>) {
        let mut ids = BTreeMap::new();
        for panel in &mut self.panels {
            let old = panel.id;
            if !keep.contains(&old) {
                panel.id = next;
                next = next.saturating_add(1);
            }
            ids.insert(old, panel.id);
        }
        self.layouts.remap(&ids);
        for snapshot in self.spaces.snapshots.values_mut() {
            snapshot.remap(&ids)
        }
        for rule in &mut self.rules {
            rule.panel = ids[&rule.panel];
        }
        for pin in &mut self.pins {
            pin.panel = ids[&pin.panel];
        }
        self.next = next;
    }
    pub(crate) fn suggested_space_name(&self, title: &str, copy: bool) -> String {
        let used = self
            .spaces_list()
            .into_iter()
            .map(|(_, name)| name.trim().to_lowercase())
            .collect::<BTreeSet<_>>();
        let suffix = if copy {
            format!(" {}", tr("副本"))
        } else {
            String::new()
        };
        let mut n = 1;
        loop {
            let tail = if n == 1 {
                suffix.clone()
            } else {
                format!("{suffix} {n}")
            };
            let end = title.floor_char_boundary(NAME_BYTES - tail.len());
            let name = format!("{}{tail}", title[..end].trim());
            if !used.contains(&name.to_lowercase()) {
                return name;
            }
            n += 1;
        }
    }
    pub(crate) fn check_space_name(&self, name: &str, except: Option<Id>) -> Result<(), String> {
        if !valid_name(name) {
            return Err(tr("工作空间名称为空、过长或含有控制字符").into());
        }
        let key = name.trim().to_lowercase();
        if self
            .spaces_list()
            .iter()
            .any(|(id, n)| Some(*id) != except && n.trim().to_lowercase() == key)
        {
            return Err(tr("已有同名工作空间，请换一个名称").into());
        }
        Ok(())
    }
    fn insert_space(&mut self, mut source: Self, name: String) -> Result<Id, String> {
        self.check_space_name(&name, None)?;
        if self.spaces.others.len() >= MAX_SPACES - 1 {
            return Err(tr("最多支持 32 个工作空间").into());
        }
        let id = self.spaces.next;
        self.spaces.next = id.saturating_add(1);
        self.next = source.next.max(self.next);
        source.spaces.name = name.trim().to_owned();
        self.spaces.others.insert(id, Arc::new(source.take_space()));
        self.switch(id)?;
        Ok(id)
    }
    pub fn remove_space(&mut self, id: Id) -> Result<(), String> {
        if self.spaces.others.remove(&id).is_none() {
            return Err(tr("只能移除未使用的工作空间").into());
        }
        Ok(())
    }
    /// Use a single grid transaction, leave locked, hidden and offline panels untouched.
    pub fn tile(&mut self, t: &Topology, ids: &[Id]) -> Result<(), String> {
        if self.locked || !t.valid() {
            return Err(tr("布局已锁定或显示器不可用").into());
        }
        let mut updates = vec![];
        for m in &t.monitors {
            let mut list = vec![];
            let mut obstacles = vec![];
            for p in &self.panels {
                let (r, visible, parked) = self.placement(t, p.id);
                if !visible || parked || t.target(r, None).id != m.id {
                    continue;
                }
                if !p.locked && ids.contains(&p.id) {
                    list.push(p.id)
                } else if ids.contains(&p.id) {
                    obstacles.push(r)
                }
            }
            if list.is_empty() {
                continue;
            }
            let slots = tile_grid(m.work, m.dpi, list.len(), &obstacles)
                .ok_or(tr("空余区域不足，请先隐藏部分面板或解除位置锁定"))?;
            updates.extend(list.into_iter().zip(slots).map(|(id, r)| (id, r, true)));
        }
        if updates.is_empty() {
            return Err(tr("没有可排列的面板").into());
        }
        self.layouts.arrange(t, &updates);
        Ok(())
    }
}

/// Prefer the normal spacing. Before rejecting a crowded desktop, shrink
/// the margins, never the minimum panel dimensions or locked obstacles.
fn tile_grid(work: Rect, dpi: u32, count: usize, obstacles: &[Rect]) -> Option<Vec<Rect>> {
    let dip = |n: u16| i32::from(n) * dpi as i32 / 96;
    let (min_w, min_h) = (dip(MIN_PANEL_DIP.0), dip(MIN_PANEL_DIP.1));
    for gap in [dip(10), dip(5), 0] {
        let cols_max = ((work.w - gap) / (min_w + gap)).min(MAX_PANELS as i32);
        let rows_max = ((work.h - gap) / (min_h + gap)).min(MAX_PANELS as i32);
        let mut best = None;
        for cols in 1..=cols_max {
            for rows in 1..=rows_max {
                if cols * rows < count as i32 {
                    continue;
                }
                let w = (work.w - gap) / cols - gap;
                let h = (work.h - gap) / rows - gap;
                let score = i64::from(w) * i64::from(h) - i64::from(w - h).pow(2) / 3;
                if best.as_ref().is_some_and(|(old, _)| *old >= score) {
                    continue;
                }
                let slots = (0..cols * rows)
                    .map(|i| Rect {
                        x: work.x + gap + i % cols * (w + gap),
                        y: work.y + gap + i / cols * (h + gap),
                        w,
                        h,
                    })
                    .filter(|r| {
                        obstacles.iter().all(|o| {
                            r.right() <= o.x
                                || o.right() <= r.x
                                || r.bottom() <= o.y
                                || o.bottom() <= r.y
                        })
                    })
                    .take(count)
                    .collect::<Vec<_>>();
                if slots.len() == count {
                    best = Some((score, slots));
                }
            }
        }
        if let Some((_, slots)) = best {
            return Some(slots);
        }
    }
    None
}
