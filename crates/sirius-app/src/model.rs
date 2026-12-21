//! Domain commands are copy-on-write. A failed validation never mutates live state.
use serde::{Deserialize, Serialize};
use sirius_core::{Layouts, Monitor, Rect, Topology};
use sirius_index::{Category, Entry, Rule, Rules, builtin};
use sirius_storage::Validate;
mod placement;
mod shortcut;
pub(crate) use placement::{Insertion, key as item_key};
use std::{
    collections::{BTreeSet, HashMap},
    path::PathBuf,
    sync::Arc,
};

pub type Id = u64;
pub(crate) const MAX_PANELS: usize = 128;
pub use sirius_core::MIN_PANEL_DIP;
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MediaConfig {
    pub show_lyrics: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preferred_source: Option<String>,
}
impl Default for MediaConfig {
    fn default() -> Self {
        Self {
            show_lyrics: true,
            preferred_source: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CalendarConfig {
    pub week_starts_monday: bool,
    pub show_lunar: bool,
}
impl Default for CalendarConfig {
    fn default() -> Self {
        Self {
            week_starts_monday: true,
            show_lunar: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Kind {
    Builtin(Category),
    Virtual,
    Folder(PathBuf),
    Widget(Vec<sirius_render::Component>),
    MediaPlayer(MediaConfig),
    Calendar(CalendarConfig),
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum Sort {
    #[default]
    Name,
    Recent,
    Size,
    Type,
    Manual,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Panel {
    pub id: Id,
    pub title: String,
    pub kind: Kind,
    pub list: bool,
    pub sort: Sort,
    // Presentation only. Neither field grants access or overrides rules.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub order: Vec<u64>,
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    pub top: BTreeSet<u64>,
    pub collapsed: bool,
    pub locked: bool,
    pub accent: u32,
    pub opacity: u8,
    pub radius: u32,
    pub icon_size: u32,
}
impl Panel {
    /// Keep the original category key in saved profiles. A renamed panel is user data.
    pub fn display_title(&self) -> &str {
        match self.kind {
            Kind::Builtin(category) if self.title == category.label() => {
                sirius_i18n::t(category.label())
            }
            _ => &self.title,
        }
    }

    pub fn hides_when_empty(&self) -> bool {
        matches!(self.kind, Kind::Builtin(c) if c != Category::Inbox)
    }

    pub fn is_applet(&self) -> bool {
        matches!(self.kind, Kind::MediaPlayer(_) | Kind::Calendar(_))
    }

    pub fn is_custom(&self) -> bool {
        matches!(
            self.kind,
            Kind::Widget(_) | Kind::MediaPlayer(_) | Kind::Calendar(_)
        )
    }
}

impl Default for Panel {
    fn default() -> Self {
        Self {
            id: 0,
            title: String::new(),
            kind: Kind::Virtual,
            list: false,
            sort: Sort::Name,
            order: vec![],
            top: BTreeSet::new(),
            collapsed: false,
            locked: false,
            accent: 0x4177dd,
            opacity: 238,
            radius: 14,
            icon_size: 36,
        }
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Pin {
    // Persisted under the original name for schema 2 compatibility.
    // A reference assigns a group; it does not imply "always on top".
    pub panel: Id,
    pub item: Entry,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Render {
    pub hardware_acceleration: bool,
    pub dark: bool,
    pub low_power: bool,
    pub frosted: bool,
}
impl Default for Render {
    fn default() -> Self {
        Self {
            hardware_acceleration: true,
            dark: true,
            low_power: false,
            frosted: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Workspace {
    // Migration may fill in preferences, but never synthesize the eight
    // builtin groups for input of another kind. Without a panel list the
    // required Inbox is absent, so validation rejects the document.
    #[serde(default)]
    pub panels: Vec<Panel>,
    pub layouts: Layouts,
    pub rules: Vec<Rule>,
    pub pins: Vec<Pin>,
    pub locked: bool,
    pub render: Render,
    pub(crate) next: Id,
    pub spaces: crate::spaces::Spaces,
}
impl Default for Workspace {
    fn default() -> Self {
        let mut v = Self {
            panels: vec![],
            layouts: Layouts::default(),
            rules: vec![],
            pins: vec![],
            locked: false,
            render: Render::default(),
            next: 1,
            spaces: Default::default(),
        };
        v.organize();
        v
    }
}
impl Workspace {
    pub fn panel(&self, id: Id) -> Option<&Panel> {
        self.panels.iter().find(|p| p.id == id)
    }
    pub fn group(&self, id: Id) -> bool {
        self.panel(id)
            .is_some_and(|p| matches!(p.kind, Kind::Virtual | Kind::Builtin(_)))
    }
    pub fn add(&mut self, title: String, kind: Kind) -> Id {
        let id = self.next;
        self.next = self.next.saturating_add(1);
        self.layouts
            .append_to_grid(id, self.panels.iter().map(|p| p.id));
        self.panels.push(Panel {
            id,
            kind,
            title,
            ..Panel::default()
        });
        id
    }
    /// One explicit creation command writes only the new panel's placement.
    /// Anchor and occupied rectangles use physical pixels in desktop coordinates.
    pub fn new_group(
        &mut self,
        topology: &Topology,
        frozen: bool,
        anchor: Rect,
        occupied: &[Rect],
    ) -> Option<Id> {
        if frozen
            || !topology.valid()
            || self.panels.len() >= MAX_PANELS
            || self.next >= u64::MAX - 1
            || !anchor.valid()
        {
            return None;
        }
        // Reuse free display numbers, never panel IDs. Count custom and hidden names too.
        let title = (1..=self.panels.len() + 1)
            .map(|n| sirius_i18n::tf!("新建分组{n}"))
            .find(|name| self.panels.iter().all(|p| p.title.trim() != name))?;
        let screen = topology.target(anchor, None);
        let rect = group_rect(screen, anchor, occupied);
        if !self.layouts.commit(topology, self.next, rect, true) {
            return None;
        }
        Some(self.add(title, Kind::Virtual))
    }
    /// Create a specialized applet panel (Music Player or Calendar) with its
    /// ideal initial size, default accent, and non-overlapping screen placement.
    pub fn new_applet(
        &mut self,
        topology: &Topology,
        frozen: bool,
        anchor: Rect,
        occupied: &[Rect],
        title: String,
        kind: Kind,
        preferred_dip: (i32, i32),
    ) -> Option<Id> {
        if frozen
            || !topology.valid()
            || self.panels.len() >= MAX_PANELS
            || self.next >= u64::MAX - 1
            || !anchor.valid()
        {
            return None;
        }
        let screen = topology.target(anchor, None);
        let rect = applet_rect(screen, anchor, occupied, preferred_dip);
        if !self.layouts.commit(topology, self.next, rect, true) {
            return None;
        }
        let accent = Self::default_accent(&kind);
        let id = self.add(title, kind);
        if let Some(p) = self.panels.iter_mut().find(|p| p.id == id) {
            p.accent = accent;
        }
        Some(id)
    }
    pub fn default_accent(kind: &Kind) -> u32 {
        match kind {
            Kind::Builtin(category) => match category {
                Category::Apps => 0x5197ff,
                Category::Documents => 0xffad4a,
                Category::Images => 0x37bfad,
                Category::Media => 0xb999fc,
                Category::Archives => 0xdf8e6c,
                Category::Development => 0x42badc,
                Category::Folders => 0xe7b653,
                Category::Inbox => 0x849bbb,
            },
            Kind::MediaPlayer(_) => 0x9b6bff,
            Kind::Calendar(_) => 0x2fa89c,
            _ => Panel::default().accent,
        }
    }
    pub fn organize(&mut self) {
        for c in Category::ALL {
            if !self.panels.iter().any(|p| p.kind == Kind::Builtin(c)) {
                self.add(c.label().into(), Kind::Builtin(c));
                self.panels.last_mut().unwrap().accent = Self::default_accent(&Kind::Builtin(c));
            }
        }
    }
    pub fn remove(&mut self, id: Id) {
        self.remove_shared(id);
        self.layouts
            .remove_with_grid(id, self.panels.iter().map(|p| p.id));
        self.panels.retain(|p| p.id != id);
        self.rules.retain(|r| r.panel != id);
        self.pins.retain(|p| p.panel != id);
    }
    pub fn pin(&mut self, id: Id, items: Vec<Entry>) {
        let mut unique = HashMap::new();
        for e in items {
            unique.insert(e.path.clone(), e);
        }
        self.pins.retain(|p| !unique.contains_key(&p.item.path));
        self.pins
            .extend(unique.into_values().map(|item| Pin { panel: id, item }));
    }
    pub fn roots(&self, desktop: &[PathBuf]) -> BTreeSet<PathBuf> {
        let mut roots: BTreeSet<_> = desktop.iter().cloned().collect();
        for p in &self.panels {
            if let Kind::Folder(path) = &p.kind {
                roots.insert(path.clone());
            }
        }
        for pin in &self.pins {
            if let Some(dir) = pin.item.path.parent() {
                roots.insert(dir.to_owned());
            }
        }
        roots
    }
    /// Use the expanded rectangle to determine DPI. A folded panel's hidden
    /// body can extend across the vertical seam into a different monitor.
    pub(crate) fn display_placement(&self, t: &Topology, panel: &Panel) -> (Rect, bool, bool, u32) {
        let (mut rect, visible, parked) = self.placement(t, panel.id);
        let dpi = t.target(rect, None).dpi;
        if panel.collapsed
            && let Some(y) = self
                .layouts
                .folded_top(t, panel.id, sirius_render::header_height(dpi))
        {
            rect.y = y;
        }
        (rect, visible, parked, dpi)
    }
    pub fn placement(&self, t: &Topology, id: Id) -> (Rect, bool, bool) {
        if let Some(p) = self.layouts.resolve_with_minimum(t, id, MIN_PANEL_DIP) {
            return (p.rect, p.visible, p.parked);
        }
        let ordinal = self
            .panels
            .iter()
            .position(|p| p.id == id)
            .unwrap_or_default();
        let slot = self.layouts.default_slot(id, ordinal);
        (
            Self::default_rect(t, slot, self.spaces.initial_slots),
            true,
            false,
        )
    }
    pub(crate) fn default_rect(t: &Topology, slot: usize, initial_slots: Option<u8>) -> Rect {
        let m = t.primary();
        let w = m.work;
        let n = slot as i32;
        let count = initial_slots.map_or(Category::ALL.len() as i32, i32::from);
        let dip = |v: i32| v * m.dpi as i32 / 96;
        let min_width = dip(MIN_PANEL_DIP.0.into());
        let min_height = dip(MIN_PANEL_DIP.1.into());
        // Keep the usual default grid on wide screens. On a narrow physical
        // desktop prefer more rows or smaller gaps over clipped controls.
        let preferred_rows = if w.h >= dip(800) { 3 } else { 2 };
        let fit = |gap: i32| {
            let cols = ((w.w - gap) / (min_width + gap)).max(1);
            let rows = ((w.h - gap) / (min_height + gap)).max(1);
            (cols, rows)
        };
        let gap = [dip(12), dip(6), 0]
            .into_iter()
            .find(|&gap| {
                let (cols, rows) = fit(gap);
                i64::from(cols) * i64::from(rows) >= i64::from(count)
            })
            .unwrap_or(0);
        let (max_cols, max_rows) = fit(gap);
        let rows = preferred_rows
            .max((count + max_cols - 1) / max_cols)
            .min(max_rows);
        let cols = ((count + rows - 1) / rows).min(max_cols);
        let h = ((w.h - gap) / rows - gap).clamp(min_height, dip(274));
        let width = ((w.w - gap) / cols - gap).clamp(min_width, dip(330));
        let x = w.right() - (n / rows + 1) * (width + gap);
        let y = w.y + gap + (n % rows) * (h + gap);
        let offset = (n - (rows * cols).min(count)).max(0) % 8 * dip(18);
        // Preserve the original eight-cell projection for older spaces,
        // including their existing locked panels outside those eight cells.
        let (x, y) = if x < w.x || (initial_slots.is_none() && n >= count) {
            (
                w.x + (w.w - width) / 2 + offset,
                w.y + (w.h - h) / 2 + offset,
            )
        } else {
            (x, y)
        };
        Rect { x, y, w: width, h }.clamped(w)
    }
}

fn overlap(a: Rect, b: Rect) -> i64 {
    let w = (a.right().min(b.right()) - a.x.max(b.x)).max(0);
    let h = (a.bottom().min(b.bottom()) - a.y.max(b.y)).max(0);
    i64::from(w) * i64::from(h)
}

/// Try adjacent, aligned positions first. A sweep across the obstacle edges also
/// finds irregular free slots that a fixed grid (or repeated diagonal offsets) misses.
fn group_rect(screen: &Monitor, anchor: Rect, occupied: &[Rect]) -> Rect {
    let work = screen.work;
    let dip = |n: i32| (n * screen.dpi as i32 + 48) / 96;
    let gap = dip(12);
    let mut obstacles: Vec<_> = occupied
        .iter()
        .copied()
        .filter(|r| r.valid() && overlap(*r, work) > 0)
        .collect();
    if (anchor.w > 1 || anchor.h > 1) && !obstacles.contains(&anchor) && overlap(anchor, work) > 0 {
        obstacles.push(anchor);
    }
    obstacles.sort_unstable_by_key(|r| r.y);
    let desired = |w: i32, h: i32| {
        [
            (anchor.right() + gap, anchor.y),
            (anchor.x - gap - w, anchor.y),
            (anchor.x, anchor.bottom() + gap),
            (anchor.x, anchor.y - gap - h),
        ]
    };
    let distance =
        |x: i32, y: i32, a: i32, b: i32| i64::from(x - a).pow(2) + i64::from(y - b).pow(2);
    for (width, height) in [(330, 274), (268, 204), (206, 112)] {
        let (w, h) = (dip(width).min(work.w), dip(height).min(work.h));
        let targets = desired(w, h);
        for spacing in [gap, 0] {
            let mut xs = vec![work.x, work.right() - w];
            xs.extend(targets.map(|(x, _)| x.clamp(work.x, work.right() - w)));
            for p in &obstacles {
                xs.extend([p.x - w - spacing, p.right() + spacing]);
            }
            xs.sort_unstable();
            xs.dedup();
            let mut best = None;
            for x in xs
                .into_iter()
                .filter(|x| *x >= work.x && *x + w <= work.right())
            {
                // For this x, each intersecting obstacle excludes an interval of
                // top-left y coordinates. Compare the closest point in every gap.
                let mut consider = |lo: i32, hi: i32| {
                    if lo > hi {
                        return;
                    }
                    for (rank, (a, b)) in targets.iter().copied().enumerate() {
                        let y = b.clamp(lo, hi);
                        let score = (distance(x, y, a, b), rank, y, x);
                        if best.is_none_or(|prev| score < prev) {
                            best = Some(score);
                        }
                    }
                };
                let bottom = work.bottom() - h;
                let mut y = work.y;
                for p in &obstacles {
                    if x + w + spacing <= p.x || x >= p.right() + spacing {
                        continue;
                    }
                    consider(y, bottom.min(p.y - h - spacing));
                    y = y.max(p.bottom() + spacing);
                    if y > bottom {
                        break;
                    }
                }
                consider(y, bottom);
            }
            if let Some((_, _, y, x)) = best {
                return Rect { x, y, w, h };
            }
        }
    }
    // No minimum-sized free rectangle remains. Keep the new title distinguishable,
    // preserve access to existing title bars and minimize the area covered.
    let (w, h) = (dip(206).min(work.w), dip(112).min(work.h));
    let bar = dip(40);
    let candidates = desired(w, h)
        .into_iter()
        .chain([
            (work.x, work.y),
            (work.right() - w, work.y),
            (work.x, work.bottom() - h),
            (work.right() - w, work.bottom() - h),
        ])
        .chain(obstacles.iter().flat_map(|p| {
            [
                (p.x + gap, p.y + bar),
                (p.right(), p.y),
                (p.x - w, p.y),
                (p.x, p.bottom()),
                (p.x, p.y - h),
            ]
        }));
    candidates
        .map(|(x, y)| Rect { x, y, w, h }.clamped(work))
        .min_by_key(|r| {
            let mut same_origin = false;
            let mut titles = 0;
            let mut covered = 0;
            for p in &obstacles {
                same_origin |= r.x == p.x && r.y == p.y;
                titles += overlap(
                    *r,
                    Rect {
                        h: bar.min(p.h),
                        ..*p
                    },
                );
                covered += overlap(*r, *p);
            }
            (
                same_origin,
                titles,
                covered,
                distance(r.x, r.y, anchor.x, anchor.y),
            )
        })
        .unwrap_or(work)
}

fn applet_rect(screen: &Monitor, anchor: Rect, occupied: &[Rect], preferred_dip: (i32, i32)) -> Rect {
    let work = screen.work;
    let dip = |n: i32| (n * screen.dpi as i32 + 48) / 96;
    let base = group_rect(screen, anchor, occupied);
    let w = dip(preferred_dip.0).clamp(dip(MIN_PANEL_DIP.0.into()), work.w);
    let h = dip(preferred_dip.1).clamp(dip(MIN_PANEL_DIP.1.into()), work.h);
    Rect {
        x: base.x,
        y: base.y,
        w,
        h,
    }
    .clamped(work)
}

pub(crate) fn path_key(path: &std::path::Path) -> String {
    path.to_string_lossy().to_lowercase()
}

fn valid_path(path: &std::path::Path) -> bool {
    use std::path::{Component, Prefix};
    path.is_absolute()
        && !path.to_string_lossy().contains('\0')
        && matches!(path.components().next(),Some(Component::Prefix(p)) if matches!(p.kind(),Prefix::Disk(_)|Prefix::UNC(..)|Prefix::VerbatimDisk(_)|Prefix::VerbatimUNC(..)))
}
impl Validate for Workspace {
    const SCHEMA: u32 = 2;
    fn valid(&self) -> bool {
        self.valid_local() && self.valid_spaces()
    }
}
impl Workspace {
    pub(crate) fn valid_local(&self) -> bool {
        let mut ids = BTreeSet::new();
        let mut slots = BTreeSet::new();
        let mut builtin = std::collections::HashSet::new();
        self.panels.len() <= MAX_PANELS
            && self
                .spaces
                .initial_slots
                .is_none_or(|n| (Category::ALL.len() + 1..=MAX_PANELS).contains(&usize::from(n)))
            && self.rules.len() <= 128
            && self.pins.len() <= 20000
            && self.next < u64::MAX
            && self.panels.iter().enumerate().all(|(index, p)| {
                p.id > 0
                    && p.id < self.next
                    && ids.insert(p.id)
                    && slots.insert(self.layouts.default_slot(p.id, index))
                    && !p.title.trim().is_empty()
                    && p.title.len() <= 512
                    && !p.title.contains('\0')
                    && (16..=96).contains(&p.icon_size)
                    && p.opacity >= 64
                    && p.radius <= 64
                    && p.order.len() <= 1_000_000
                    && p.top.len() <= 1_000_000
                    && match &p.kind {
                        Kind::Builtin(c) => builtin.insert(*c),
                        Kind::Virtual => true,
                        Kind::Folder(path) => valid_path(path),
                        Kind::Widget(items) => sirius_render::validate_components(items).is_ok(),
                        Kind::MediaPlayer(cfg) => cfg
                            .preferred_source
                            .as_ref()
                            .is_none_or(|s| s.len() <= 256 && !s.contains('\0')),
                        Kind::Calendar(_) => true,
                    }
            })
            && builtin.contains(&Category::Inbox)
            && self.pins.iter().all(|p| {
                self.group(p.panel) && valid_path(&p.item.path) && p.item.name.len() <= 4096
            })
            && self.rules.iter().all(|r| self.group(r.panel))
            && Rules::compile(&self.rules).is_ok()
            && self.layouts.validate()
            && self.layouts.panel_ids().all(|id| ids.contains(&id))
    }
}
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Session {
    pub live: Arc<Workspace>,
    #[serde(default)]
    undo: Vec<Arc<Workspace>>,
    #[serde(default)]
    pub history: crate::control::History,
}
impl Validate for Session {
    const SCHEMA: u32 = 2;
    fn valid(&self) -> bool {
        self.undo.len() <= 16
            && self.live.valid()
            && self.undo.iter().all(|v| v.valid())
            && self.history.valid()
    }
}
impl Session {
    pub fn from_snapshot(workspace: Workspace) -> Self {
        Self {
            live: Arc::new(workspace),
            undo: vec![],
            history: Default::default(),
        }
    }
    /// Only full replacements start another document. Workspace switches
    /// and imported copies inside the same document already have remapped IDs.
    pub fn prepare_replacement(&self, next: &mut Workspace) {
        let prior = std::iter::once(&self.live)
            .chain(&self.undo)
            .filter_map(|w| w.spaces.document)
            .collect::<BTreeSet<_>>();
        next.spaces.document = (1..).find(|id| !prior.contains(id));
    }
    // Task completion is content, not a layout transaction. A layout undo must
    // neither consume a click nor roll an existing task back to an older value.
    pub fn toggle_task(&mut self, panel: Id, task: &sirius_render::ChecklistItem) {
        let document = self.live.spaces.document;
        for snapshot in std::iter::once(&mut self.live).chain(self.undo.iter_mut()) {
            if snapshot.spaces.document == document {
                Arc::make_mut(snapshot).set_task(panel, task);
            }
        }
    }
    // A layout undo cannot reverse a file-system transaction. Rebase the
    // affected references in the persisted undo chain too.
    pub fn relocate(&mut self, changes: &[sirius_automation::Relocation]) -> usize {
        if changes.is_empty() {
            return 0;
        }
        std::iter::once(&mut self.live)
            .chain(self.undo.iter_mut())
            .map(|snapshot| Arc::make_mut(snapshot).relocate(changes))
            .sum()
    }
    /// An index result changes references only. Undo must not point back at
    /// an externally renamed file, or overwrite a manual choice in a peer.
    pub fn reconcile_pins(&mut self, pins: Vec<Pin>) -> Result<bool, String> {
        let bound = self
            .live
            .pins
            .iter()
            .filter_map(|old| {
                let id = old.item.id.as_deref()?;
                (!old.item.path_bound
                    && pins.iter().any(|new| {
                        new.panel == old.panel
                            && new.item.path_bound
                            && new.item.path == old.item.path
                            && new.item.id.as_deref() == Some(id)
                    }))
                .then_some((old.item.path.as_path(), id))
            })
            .collect::<BTreeSet<_>>();
        let changes: Vec<_> = self
            .live
            .pins
            .iter()
            .filter_map(|old| {
                let id = old.item.id.as_ref()?;
                let new = pins.iter().find(|new| {
                    new.panel == old.panel
                        && new.item.id.as_ref() == Some(id)
                        && new.item.path != old.item.path
                })?;
                Some(sirius_automation::Relocation {
                    source: old.item.path.clone(),
                    target: new.item.path.clone(),
                    old_id: id.clone(),
                    new_id: id.clone(),
                })
            })
            .collect();
        let replaced: Vec<_> = self
            .live
            .pins
            .iter()
            .filter_map(|old| {
                let old_id = old.item.id.as_ref()?;
                if pins
                    .iter()
                    .any(|new| new.panel == old.panel && new.item.id.as_ref() == Some(old_id))
                {
                    return None;
                }
                let old_pk = path_key(&old.item.path);
                let old_sk = shortcut::shortcut_name_key(&old.item);
                let new = pins.iter().find(|new| {
                    new.panel == old.panel
                        && new.item.is_dir == old.item.is_dir
                        && new.item.id.is_some()
                        && new.item.id.as_ref() != Some(old_id)
                        && (path_key(&new.item.path) == old_pk
                            || (old_sk.is_some()
                                && shortcut::shortcut_name_key(&new.item) == old_sk))
                })?;
                Some((old.item.clone(), new.item.clone()))
            })
            .collect();
        let roots_changed = changes
            .iter()
            .any(|c| c.source.parent() != c.target.parent())
            || replaced
                .iter()
                .any(|(old, new)| old.path.parent() != new.path.parent());
        let mut next = (*self.live).clone();
        if !changes.is_empty() {
            next.relocate(&changes);
        }
        let reordered = !replaced.is_empty() && next.rebind_replaced(&replaced);
        next.pins = pins;
        if !bound.is_empty() {
            next.bind_paths(&bound);
        }
        next.publish_shared()?;
        for snapshot in &mut self.undo {
            if !changes.is_empty() {
                Arc::make_mut(snapshot).relocate(&changes);
            }
            if !replaced.is_empty() && next.spaces.document == snapshot.spaces.document {
                Arc::make_mut(snapshot).rebind_replaced(&replaced);
            }
            if !bound.is_empty() && next.spaces.document == snapshot.spaces.document {
                Arc::make_mut(snapshot).bind_paths(&bound);
            }
        }
        self.live = Arc::new(next);
        Ok(roots_changed || reordered)
    }
    pub fn trim_oldest_half(&mut self) -> bool {
        if self.undo.is_empty() {
            return false;
        }
        self.undo.drain(..self.undo.len().div_ceil(2));
        true
    }
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
    pub fn undo(&mut self) -> bool {
        if let Some(old) = self.undo.pop() {
            let previous = std::mem::replace(&mut self.live, old);
            Arc::make_mut(&mut self.live).reserve_ids(&previous);
            true
        } else {
            false
        }
    }
    pub fn commit(
        &mut self,
        expected: &Arc<Workspace>,
        mut next: Workspace,
    ) -> Result<bool, String> {
        if !Arc::ptr_eq(expected, &self.live) {
            return Err(sirius_i18n::t("状态已更新，请重试").into());
        }
        next.reserve_ids(&self.live);
        next.publish_shared()?;
        if !next.valid() {
            return Err(sirius_i18n::t("操作无效，请检查名称、面板、规则和引用数量。").into());
        }
        if next == *self.live {
            return Ok(false);
        }

        // Always reserve the immediately preceding workspace. Two valid
        // multi-space revisions can together exceed the usual pin budget.
        // Only older snapshots are expendable here. The writer separately
        // trims its own copy if the encoded document is too large.
        let mut count = next.pin_count() + self.live.pin_count();
        for i in (0..self.undo.len()).rev() {
            count += self.undo[i].pin_count();
            if count > 40_000 {
                self.undo.drain(..=i);
                break;
            }
        }
        self.undo.push(self.live.clone());
        if self.undo.len() > 16 {
            self.undo.remove(0);
        }
        self.live = Arc::new(next);
        Ok(true)
    }
}
#[derive(Clone, Debug)]
pub struct Row {
    pub entry: Arc<Entry>,
    pub assigned: bool,
    pub pinned: bool,
    pub missing: bool,
    /// A live item in a watched desktop root, excluding folder mirrors.
    pub desktop: bool,
}
pub type Catalog = HashMap<PathBuf, Vec<Arc<Entry>>>;
pub type Views = HashMap<Id, Vec<Row>>;

/// Index worker only. A new path needs one candidate in the complete index
/// and a current, unambiguous file identity at that path.
pub fn classify(
    s: &Workspace,
    desktop: &[PathBuf],
    files: &Catalog,
    identities_ready: bool,
) -> (Views, Vec<Pin>) {
    let rules = Rules::compile(&s.rules).unwrap_or_default();
    let mut views = Views::new();
    let mut categories = HashMap::new();
    for p in &s.panels {
        match &p.kind {
            Kind::Builtin(c) => {
                categories.insert(*c, p.id);
            }
            Kind::Folder(root) => {
                if let Some(entries) = files.get(root) {
                    views.insert(
                        p.id,
                        entries
                            .iter()
                            .map(|e| Row {
                                entry: e.clone(),
                                assigned: false,
                                pinned: false,
                                missing: false,
                                desktop: false,
                            })
                            .collect(),
                    );
                }
            }
            _ => {}
        }
    }
    let desktop_keys: std::collections::HashSet<String> =
        desktop.iter().map(|root| path_key(root)).collect();
    let is_desktop_path = |path: &std::path::Path| {
        path.parent()
            .is_some_and(|dir| desktop_keys.contains(&path_key(dir)))
    };
    // Index desktop shortcuts by lowercase filename; only read shortcut target
    // bytes when a same-name collision actually occurs across desktop roots.
    let mut shortcuts_by_name: HashMap<String, Vec<(usize, &Arc<Entry>)>> = HashMap::new();
    for (root_idx, root) in desktop.iter().enumerate() {
        for e in files.get(root).into_iter().flatten() {
            if let Some(sk) = shortcut::shortcut_name_key(e) {
                shortcuts_by_name.entry(sk).or_default().push((root_idx, e));
            }
        }
    }
    let mut shortcut_targets: HashMap<String, Option<shortcut::TargetKey>> = HashMap::new();
    let mut target_for = |e: &Entry| -> Option<shortcut::TargetKey> {
        let pk = path_key(&e.path);
        shortcut_targets
            .entry(pk)
            .or_insert_with(|| shortcut::target_key(e))
            .clone()
    };
    // For same-name shortcuts pointing to the exact same target across User and
    // Public Desktop, pick one canonical winner (newest modified, User on tie).
    let mut duplicate_shortcut_winners: HashMap<(String, shortcut::TargetKey), String> =
        HashMap::new();
    for (sk, group) in &shortcuts_by_name {
        if group.len() < 2 {
            continue;
        }
        let mut best_by_target: HashMap<shortcut::TargetKey, (u64, usize, String)> = HashMap::new();
        for &(root_idx, e) in group {
            let Some(target) = target_for(e) else {
                continue;
            };
            let pk = path_key(&e.path);
            best_by_target
                .entry(target)
                .and_modify(|(best_mod, best_idx, best_pk)| {
                    if e.modified > *best_mod
                        || (e.modified == *best_mod && root_idx < *best_idx)
                    {
                        *best_mod = e.modified;
                        *best_idx = root_idx;
                        *best_pk = pk.clone();
                    }
                })
                .or_insert((e.modified, root_idx, pk));
        }
        for (target, (_, _, winner_pk)) in best_by_target {
            duplicate_shortcut_winners.insert((sk.clone(), target), winner_pk);
        }
    }
    let mut paths = HashMap::new();
    let mut ids = HashMap::new();
    let mut reserved = std::collections::HashSet::new();
    let mut unique = std::collections::HashSet::new();
    let mut ambiguous = std::collections::HashSet::new();
    for p in &s.pins {
        reserved.insert(path_key(&p.item.path));
        if let Some(id) = p.item.id.as_ref()
            && !unique.insert(id)
        {
            ambiguous.insert(id);
        }
    }
    let mut peer_paths: Option<std::collections::HashSet<String>> = None;
    // Avoid allocating lookup tables for every desktop item unless needed.
    for e in files.values().flatten() {
        if s.pins.is_empty() {
            break;
        }
        paths.insert(path_key(&e.path), e);
        if let Some(id) = &e.id {
            ids.entry(id).and_modify(|v| *v = None).or_insert(Some(e));
        }
    }
    let mut claimed = std::collections::HashSet::new();
    let mut claimed_ids = std::collections::HashSet::new();
    let mut claimed_shortcut_targets: std::collections::HashSet<(String, shortcut::TargetKey)> =
        std::collections::HashSet::new();
    let mut seen_pin_paths = std::collections::HashSet::new();
    let mut updated = vec![];
    for pin in &s.pins {
        let pk = path_key(&pin.item.path);
        let pin_is_desktop = is_desktop_path(&pin.item.path);
        let pin_shortcut = pin_is_desktop
            .then(|| shortcut::shortcut_name_key(&pin.item))
            .flatten();
        // Drop duplicate/conflicting pins that normalize to an already-handled path.
        if !seen_pin_paths.insert(pk.clone()) {
            continue;
        }
        if identities_ready
            && let Some(sk) = pin_shortcut.as_ref()
            && let Some(live_at_path) = paths.get(&pk).copied()
            && let Some(target) = target_for(live_at_path)
            && claimed_shortcut_targets.contains(&(sk.clone(), target))
        {
            continue;
        }
        let found = paths
            .get(&pk)
            .copied()
            .filter(|e| {
                pin.item.is_dir == e.is_dir
                    && match &pin.item.id {
                        Some(id) => e.id.as_ref() == Some(id),
                        None => pin.item.size == e.size && pin.item.modified == e.modified,
                    }
            })
            .or_else(|| {
                // A partial index can make one of several hard links look unique.
                if !identities_ready || pin.item.path_bound {
                    return None;
                }
                let id = pin.item.id.as_ref()?;
                let candidate = ids.get(id).copied().flatten()?;
                let cand_pk = path_key(&candidate.path);
                // Do not let two missing hard links claim one remaining
                // name, or let a rename take another pin's destination.
                if candidate.is_dir != pin.item.is_dir
                    || ambiguous.contains(id)
                    || reserved.contains(&cand_pk)
                    || claimed.contains(&cand_pk)
                    || (s.spaces.shared.contains(&pin.panel)
                        && peer_paths
                            .get_or_insert_with(|| {
                                s.peer_pin_paths()
                                    .into_iter()
                                    .map(|p| path_key(&p))
                                    .collect()
                            })
                            .contains(&cand_pk))
                {
                    return None;
                }
                candidate.unambiguous_name().then_some(candidate)
            })
            .or_else(|| {
                // Software updaters and atomic-save editors replace a file at
                // the exact same path with a new NTFS file ID (or new casing).
                // Rebind once the complete index confirms the old ID is gone.
                if !identities_ready {
                    return None;
                }
                let old_id = pin.item.id.as_ref()?;
                if ids.contains_key(old_id) {
                    return None;
                }
                let candidate = paths.get(&pk).copied()?;
                let new_id = candidate.id.as_ref()?;
                if candidate.is_dir != pin.item.is_dir
                    || unique.contains(new_id)
                    || claimed_ids.contains(new_id)
                {
                    return None;
                }
                Some(candidate)
            })
            .or_else(|| {
                // An installer update can move a desktop shortcut between User
                // Desktop and Public Desktop while removing the old copy.
                if !identities_ready {
                    return None;
                }
                let sk = pin_shortcut.as_ref()?;
                let old_id = pin.item.id.as_ref()?;
                if ids.contains_key(old_id) {
                    return None;
                }
                let group = shortcuts_by_name.get(sk)?;
                let mut surviving = group
                    .iter()
                    .filter(|(_, e)| {
                        let cand_pk = path_key(&e.path);
                        let Some(new_id) = e.id.as_ref() else {
                            return false;
                        };
                        !reserved.contains(&cand_pk)
                            && !claimed.contains(&cand_pk)
                            && !unique.contains(new_id)
                            && !claimed_ids.contains(new_id)
                            && (!s.spaces.shared.contains(&pin.panel)
                                || !peer_paths
                                    .get_or_insert_with(|| {
                                        s.peer_pin_paths()
                                            .into_iter()
                                            .map(|p| path_key(&p))
                                            .collect()
                                    })
                                    .contains(&cand_pk))
                    })
                    .copied();
                let (_, candidate) = surviving.next()?;
                if surviving.next().is_some() {
                    return None;
                }
                Some(candidate)
            });
        let entry = found.cloned().unwrap_or_else(|| Arc::new(pin.item.clone()));
        let entry_pk = path_key(&entry.path);
        let entry_is_desktop = found.is_some() && is_desktop_path(&entry.path);
        if found.is_some() {
            claimed.insert(entry_pk.clone());
            if let Some(id) = &entry.id {
                claimed_ids.insert(id.clone());
            }
            if entry_is_desktop
                && let Some(sk) = shortcut::shortcut_name_key(&entry)
                && shortcuts_by_name
                    .get(&sk)
                    .is_some_and(|group| group.len() > 1)
                && let Some(target) = target_for(&entry)
            {
                claimed_shortcut_targets.insert((sk, target));
            }
        }
        // A directory page has no link counts. Remember coexisting names
        // only while the exact pinned path still identifies this object.
        // Unrelated partial scans must not revoke or reassign a pin.
        let replaced_in_place = found.is_some()
            && pin.item.id.is_some()
            && entry.id != pin.item.id;
        let same_path = entry_pk == pk;
        let path_bound = (!replaced_in_place && pin.item.path_bound)
            || (found.is_some()
                && same_path
                && (entry.path_bound
                    || (identities_ready
                        && entry
                            .id
                            .as_ref()
                            .is_some_and(|id| ids.get(id).is_some_and(Option::is_none)))));
        let changed = found.is_some()
            && (entry.path != pin.item.path
                || (pin.item.id.is_none() && entry.id.is_some())
                || entry.id != pin.item.id);
        let mut next = pin.clone();
        if changed {
            next.item = (*entry).clone();
        }
        next.item.path_bound = path_bound;
        updated.push(next);
        views.entry(pin.panel).or_default().push(Row {
            desktop: entry_is_desktop,
            entry,
            assigned: true,
            pinned: false,
            missing: found.is_none(),
        });
    }
    let inbox = categories[&Category::Inbox];
    for root in desktop {
        for e in files.get(root).into_iter().flatten() {
            let pk = path_key(&e.path);
            if claimed.contains(&pk) {
                continue;
            }
            if let Some(sk) = shortcut::shortcut_name_key(e)
                && shortcuts_by_name
                    .get(&sk)
                    .is_some_and(|group| group.len() > 1)
                && let Some(target) = target_for(e)
            {
                let key = (sk, target);
                if claimed_shortcut_targets.contains(&key)
                    || duplicate_shortcut_winners
                        .get(&key)
                        .is_some_and(|winner_pk| winner_pk != &pk)
                {
                    continue;
                }
            }
            let panel = rules
                .classify(e)
                .or_else(|| categories.get(&builtin(e)).copied())
                .unwrap_or(inbox);
            views.entry(panel).or_default().push(Row {
                entry: e.clone(),
                assigned: false,
                pinned: false,
                missing: false,
                desktop: true,
            });
        }
    }
    for (id, rows) in &mut views {
        s.panel(*id).unwrap().sort_rows(rows);
    }
    (views, updated)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sirius_index::RuleKind;

    fn displays() -> Topology {
        let primary = Rect {
            x: 0,
            y: 0,
            w: 1920,
            h: 1080,
        };
        let left = Rect {
            x: -2560,
            y: -120,
            w: 2560,
            h: 1440,
        };
        Topology {
            monitors: vec![
                Monitor {
                    id: "main".into(),
                    primary: true,
                    dpi: 96,
                    hz: 60.0,
                    bounds: primary,
                    work: Rect { h: 1040, ..primary },
                    ..Default::default()
                },
                Monitor {
                    id: "left".into(),
                    dpi: 144,
                    hz: 144.0,
                    bounds: left,
                    work: Rect { h: 1380, ..left },
                    ..Default::default()
                },
            ],
        }
    }

    #[test]
    fn narrow_default_desktop_keeps_all_eight_headers_accessible_at_high_dpi() {
        let s = Workspace::default();
        for (width, height, dpi) in [
            (1366, 720, 192),
            (1080, 1860, 192),
            (1024, 720, 144),
            (1920, 1032, 96),
        ] {
            let mut t = displays();
            let area = Rect {
                x: -width,
                y: -24,
                w: width,
                h: height,
            };
            t.monitors[0].bounds = area;
            t.monitors[0].work = area;
            t.monitors[0].dpi = dpi;
            let mut slots = vec![];
            for p in &s.panels {
                let (r, visible, parked) = s.placement(&t, p.id);
                assert!(visible && !parked);
                assert_eq!(r.clamped(area), r);
                assert!(r.w >= 206 * dpi as i32 / 96 && r.h >= 112 * dpi as i32 / 96);
                assert!(
                    slots.iter().all(|&prev| overlap(prev, r) == 0),
                    "{r:?} overlaps {slots:?}"
                );
                slots.push(r);
            }
            assert_eq!(s.layouts.version_count(&t), 0);
        }
    }
    #[test]
    fn adapted_panel_minimum_preserves_anchors_and_original_pixels_without_writing() {
        let mut s = Workspace::default();
        let t = displays();
        let original = Rect {
            x: 1920 - 206 - 10,
            y: 1040 - 112 - 8,
            w: 206,
            h: 112,
        };
        s.layouts.commit(&t, 1, original, true);
        let before = serde_json::to_vec(&s.layouts).unwrap();
        let mut changed = t.clone();
        changed.monitors[0].dpi = 192;
        let small = Rect {
            x: 0,
            y: 0,
            w: 980,
            h: 650,
        };
        changed.monitors[0].work = small;
        changed.monitors[0].bounds = small;
        let expected = Rect {
            x: 980 - 412 - 20,
            y: 650 - 224 - 16,
            w: 412,
            h: 224,
        };
        for _ in 0..1000 {
            assert_eq!(s.placement(&changed, 1).0, expected);
            assert_eq!(s.placement(&t, 1).0, original);
        }
        assert_eq!(serde_json::to_vec(&s.layouts).unwrap(), before);
    }
    #[test]
    fn automatic_names_skip_custom_titles_and_survive_undo_and_restart() {
        let topo = displays();
        let anchor = Rect {
            x: 800,
            y: 300,
            w: 1,
            h: 1,
        };
        let mut session = Session::default();
        let mut s = Workspace::default();
        let custom = s.add(" 新建分组2 ".into(), Kind::Folder(r"C:\Work".into()));
        let one = s.new_group(&topo, false, anchor, &[]).unwrap();
        assert_eq!(s.panel(one).unwrap().title, "新建分组1");
        let three = s
            .new_group(&topo, false, anchor, &[s.placement(&topo, one).0])
            .unwrap();
        assert_eq!(s.panel(three).unwrap().title, "新建分组3");
        let old = session.live.clone();
        assert!(session.commit(&old, s).unwrap());
        let mut next = (*session.live).clone();
        next.remove(one);
        let new_id = next.new_group(&topo, false, anchor, &[]).unwrap();
        assert_eq!(next.panel(new_id).unwrap().title, "新建分组1");
        assert!(new_id > three);
        assert_eq!(next.panel(custom).unwrap().title, " 新建分组2 ");
        let old = session.live.clone();
        session.commit(&old, next).unwrap();
        let mut session: Session =
            serde_json::from_str(&serde_json::to_string(&session).unwrap()).unwrap();
        assert!(session.valid());
        assert!(session.undo());
        assert!(session.live.panel(one).is_some());
        assert!(session.live.panel(new_id).is_none());
        let mut s = (*session.live).clone();
        let four = s.new_group(&topo, false, anchor, &[]).unwrap();
        assert!(four > new_id);
        assert_eq!(s.panel(four).unwrap().title, "新建分组4");
    }

    #[test]
    fn new_group_stays_near_trigger_on_high_dpi_secondary_without_changing_other_layouts() {
        let topo = displays();
        let single = Topology {
            monitors: vec![topo.primary().clone()],
        };
        let mut s = Workspace::default();
        let first = Rect {
            x: 20,
            y: 10,
            w: 250,
            h: 290,
        };
        assert!(s.layouts.commit(&single, 1, first, true));
        let source = Rect {
            x: -1800,
            y: 25,
            w: 450,
            h: 300,
        };
        assert!(s.layouts.commit(&topo, 1, source, true));
        let mut occupied = vec![source];
        for n in 0..8 {
            let id = s.new_group(&topo, false, source, &occupied).unwrap();
            let p = s.layouts.resolve(&topo, id).unwrap();
            assert_eq!(p.monitor_id, "left");
            assert!(p.visible && !p.parked);
            assert_eq!(p.rect, p.rect.clamped(topo.monitors[1].work));
            assert!(occupied.iter().all(|r| overlap(*r, p.rect) == 0));
            if n == 0 {
                assert_eq!(
                    p.rect,
                    Rect {
                        x: source.right() + 18,
                        y: source.y,
                        w: 495,
                        h: 411
                    }
                );
            }
            occupied.push(p.rect);
        }
        assert_eq!(s.placement(&single, 1).0, first);
        assert_eq!(s.placement(&topo, 1).0, source);
        assert!(s.valid());
    }

    #[test]
    fn placement_finds_a_narrow_slot_and_keeps_title_reachable_if_full() {
        let topo = displays();
        let m = topo.primary();
        let point = Rect {
            x: 1919,
            y: 1079,
            w: 1,
            h: 1,
        };
        let a = Rect {
            x: 0,
            y: 0,
            w: 710,
            h: 1040,
        };
        let b = Rect {
            x: 925,
            y: 0,
            w: 995,
            h: 1040,
        };
        let slot = group_rect(m, point, &[a, b]);
        assert!(slot.x >= a.right() && slot.right() <= b.x);
        assert_eq!(slot, slot.clamped(m.work));
        let full = group_rect(m, point, &[m.work]);
        assert_eq!(full, full.clamped(m.work));
        assert!(full.y >= 40);
        assert_ne!(full, m.work);
    }

    #[test]
    fn frozen_invalid_or_full_creation_never_mutates_state() {
        let topo = displays();
        let point = Rect {
            x: 100,
            y: 100,
            w: 1,
            h: 1,
        };
        let mut s = Workspace::default();
        let initial = s.clone();
        assert_eq!(s.new_group(&topo, true, point, &[]), None);
        assert_eq!(s.new_group(&Topology::default(), false, point, &[]), None);
        assert_eq!(s.new_group(&topo, false, Rect::default(), &[]), None);
        assert_eq!(s, initial);
        while s.panels.len() < MAX_PANELS {
            s.add("用户分组".into(), Kind::Virtual);
        }
        let full = s.clone();
        assert_eq!(s.new_group(&topo, false, point, &[]), None);
        assert_eq!(s, full);
    }
    #[test]
    fn automatic_rename_respects_reserved_destinations_in_all_shared_spaces() {
        use std::fs;
        for in_peer in [false, true] {
            let tmp = tempfile::tempdir().unwrap();
            let root = tmp.path().to_owned();
            let a = root.join("a.txt");
            let b = root.join("b.txt");
            fs::write(&a, "A").unwrap();
            fs::write(&b, "B").unwrap();
            let mut s = Workspace::default();
            let panel = s.add("共享".into(), Kind::Virtual);
            s.spaces.shared.insert(panel);
            s.pin(panel, vec![Entry::read(&a).unwrap()]);
            if in_peer {
                s.new_space("B".into(), "default", false).unwrap();
            }
            let local = s.add("专用".into(), Kind::Virtual);
            s.pin(local, vec![Entry::read(&b).unwrap()]);
            s.switch(1).unwrap();
            assert!(s.valid());
            fs::rename(&b, root.join("backup")).unwrap();
            fs::rename(&a, &b).unwrap();
            let files = Catalog::from([(root.clone(), vec![Arc::new(Entry::read(&b).unwrap())])]);
            let (views, pins) = classify(&s, &[root], &files, true);
            assert_eq!(pins, s.pins, "reserved in peer = {in_peer}");
            assert!(views[&panel][0].missing);
            assert_eq!(
                views
                    .values()
                    .flatten()
                    .filter(|r| !r.assigned && r.entry.path == b)
                    .count(),
                1
            );
        }
    }

    #[test]
    fn a_new_alias_is_remembered_by_undo_and_workspace_copies_only_for_that_file() {
        use std::fs;
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().to_owned();
        let [a, b, old] = ["a.txt", "b.png", "old"].map(|name| root.join(name));
        fs::write(&a, "old object").unwrap();
        let mut w = Workspace::default();
        w.pin(1, vec![Entry::read(&a).unwrap()]);
        let mut session = Session::from_snapshot(w);
        fs::rename(&a, &old).unwrap();
        fs::write(&a, "original").unwrap();
        let base = session.live.clone();
        let mut next = (*base).clone();
        next.pin(1, vec![Entry::read(&a).unwrap()]);
        let peer = next.new_space("副本".into(), "default", true).unwrap();
        next.switch(1).unwrap();
        session.commit(&base, next).unwrap();
        let base = session.live.clone();
        let mut next = (*base).clone();
        next.locked = true;
        session.commit(&base, next).unwrap();
        fs::hard_link(&a, &b).unwrap();
        let mut files = Catalog::from([(
            root.clone(),
            vec![
                Arc::new(Entry::read(&a).unwrap()),
                Arc::new(Entry::read(&b).unwrap()),
            ],
        )]);
        let desktop = std::slice::from_ref(&root);
        let pins = classify(&session.live, desktop, &files, true).1;
        session.reconcile_pins(pins).unwrap();
        fs::remove_file(&a).unwrap();
        files.get_mut(&root).unwrap().remove(0);
        for _ in 0..2 {
            assert!(session.valid());
            let mut copy = (*session.live).clone();
            copy.switch(peer).unwrap();
            for state in [&*session.live, &copy] {
                assert!(state.pins[0].item.path_bound);
                assert_eq!(classify(state, desktop, &files, true).1, state.pins);
            }
            assert!(session.undo());
        }
        assert!(!session.live.pins[0].item.path_bound);
        assert_eq!(session.live.pins[0].item.id, Entry::read(&old).unwrap().id);
    }

    #[test]
    fn a_deleted_pin_must_not_steal_a_surviving_hard_link_after_restart() {
        use std::fs;
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().to_owned();
        let a = root.join("pin.txt");
        let b = root.join("separate.pdf");
        fs::write(&a, "same").unwrap();
        fs::hard_link(&a, &b).unwrap();
        let mut workspace = Workspace::default();
        workspace.pin(1, vec![Entry::read(&a).unwrap()]);
        let saved = serde_json::to_vec(&workspace).unwrap();
        fs::remove_file(&a).unwrap();
        let loaded: Workspace = serde_json::from_slice(&saved).unwrap();
        let files = Catalog::from([(root.clone(), vec![Arc::new(Entry::read(&b).unwrap())])]);
        let (views, pins) = classify(&loaded, &[root], &files, true);
        assert_eq!(pins[0].item.path, a, "a deleted link is not a rename");
        assert!(views[&1][0].missing);
        assert!(
            views
                .values()
                .flatten()
                .any(|r| !r.assigned && !r.missing && r.entry.path == b)
        );
        assert_eq!(fs::read_to_string(b).unwrap(), "same");
    }

    #[test]
    fn two_old_hard_links_cannot_both_claim_a_single_new_name() {
        use std::fs;
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().to_owned();
        let [a, b, c] = ["a.txt", "b.txt", "c.txt"].map(|name| root.join(name));
        fs::write(&a, "same").unwrap();
        fs::hard_link(&a, &b).unwrap();
        let mut s = Workspace::default();
        s.pin(1, vec![Entry::read(&a).unwrap(), Entry::read(&b).unwrap()]);
        fs::remove_file(&b).unwrap();
        fs::rename(&a, &c).unwrap();
        let files = Catalog::from([(root.clone(), vec![Arc::new(Entry::read(&c).unwrap())])]);
        let (views, pins) = classify(&s, &[root], &files, true);
        assert_eq!(pins, s.pins);
        assert_eq!(views[&1].iter().filter(|r| r.missing).count(), 2);
    }

    #[test]
    fn verified_external_rename_survives_undo_restart_and_unshared_copies() {
        let tmp = tempfile::tempdir().unwrap();
        let [a, b] = ["a.txt", "b.txt"].map(|f| tmp.path().join(f));
        std::fs::write(&a, "same").unwrap();
        let mut w = Workspace::default();
        w.pin(1, vec![Entry::read(&a).unwrap()]);
        let second = w.new_space("副本".into(), "default", true).unwrap();
        w.switch(1).unwrap();
        let mut session = Session::from_snapshot(w);
        let base = session.live.clone();
        let mut next = (*base).clone();
        next.locked = true;
        session.commit(&base, next).unwrap();
        std::fs::rename(a, &b).unwrap();
        let root = tmp.path().to_owned();
        let files = Catalog::from([(root.clone(), vec![Arc::new(Entry::read(&b).unwrap())])]);
        let (_, pins) = classify(&session.live, &[root], &files, true);
        assert!(!session.reconcile_pins(pins).unwrap());
        let mut loaded: Session =
            serde_json::from_slice(&serde_json::to_vec(&session).unwrap()).unwrap();
        assert!(loaded.valid());
        assert!(loaded.undo());
        assert_eq!(loaded.live.pins[0].item.path, b);
        Arc::make_mut(&mut loaded.live).switch(second).unwrap();
        assert_eq!(loaded.live.pins[0].item.path, b);
    }

    #[test]
    fn pin_without_an_id_only_upgrades_an_unchanged_snapshot() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().to_owned();
        let path = root.join("a.txt");
        std::fs::write(&path, "original").unwrap();
        let mut item = Entry::read(&path).unwrap();
        item.id = None;
        let mut w = Workspace::default();
        w.pin(1, vec![item]);
        let scan = || {
            let files =
                Catalog::from([(root.clone(), vec![Arc::new(Entry::read(&path).unwrap())])]);
            classify(&w, std::slice::from_ref(&root), &files, true)
        };
        assert!(scan().1[0].item.id.is_some());
        std::fs::write(&path, "different").unwrap();
        let (views, pins) = scan();
        assert_eq!(pins, w.pins);
        assert!(views[&1][0].missing);
    }

    #[test]
    fn same_path_replacement_auto_recovers_pin_order_top_and_undo() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().to_owned();
        let shortcut = root.join("App.lnk");
        let sibling = root.join("Other.lnk");
        std::fs::write(&shortcut, "v1").unwrap();
        std::fs::write(&sibling, "sibling").unwrap();
        let old_entry = Entry::read(&shortcut).unwrap();
        let other_entry = Entry::read(&sibling).unwrap();
        assert!(old_entry.id.is_some());

        let mut w = Workspace::default();
        let group = w.add("Apps".into(), Kind::Virtual);
        w.pin(group, vec![old_entry.clone(), other_entry.clone()]);
        {
            let panel = w.panels.iter_mut().find(|p| p.id == group).unwrap();
            panel.sort = Sort::Manual;
            panel.order = vec![item_key(&other_entry), item_key(&old_entry)];
            panel.set_top(&old_entry, true);
        }
        let peer = w.new_space("副本".into(), "default", true).unwrap();
        w.switch(1).unwrap();
        let mut session = Session::from_snapshot(w);
        let base = session.live.clone();
        let mut next = (*base).clone();
        next.locked = true;
        session.commit(&base, next).unwrap();

        // Simulate a software updater replacing the shortcut at the exact same path
        // with a new NTFS file ID (delete + recreate).
        std::fs::remove_file(&shortcut).unwrap();
        std::fs::write(&shortcut, "v2-updated").unwrap();
        let new_entry = Entry::read(&shortcut).unwrap();
        assert_ne!(new_entry.id, old_entry.id);

        let files = Catalog::from([(
            root.clone(),
            vec![Arc::new(new_entry.clone()), Arc::new(other_entry.clone())],
        )]);
        // Partial scan must not prematurely rebind.
        let (partial_views, partial_pins) = classify(&session.live, &[root.clone()], &files, false);
        assert_eq!(partial_pins, session.live.pins);
        assert!(partial_views[&group].iter().any(|r| r.missing && r.entry.path == shortcut));

        // Complete scan automatically recovers the pin without duplicating it into Apps/Inbox.
        let (views, pins) = classify(&session.live, &[root.clone()], &files, true);
        assert!(views[&group].iter().all(|r| !r.missing));
        assert_eq!(
            views
                .values()
                .flatten()
                .filter(|r| r.entry.path == shortcut)
                .count(),
            1
        );
        fn app_pin<'a>(list: &'a [Pin], path: &std::path::Path) -> &'a Pin {
            list.iter()
                .find(|p| p.item.path == path)
                .expect("App.lnk pin")
        }
        assert_eq!(app_pin(&pins, &shortcut).item.id, new_entry.id);

        // Reconciling migrates order & top keys across active space, peer space and undo.
        assert!(session.reconcile_pins(pins).unwrap());
        let check_panel = |ws: &Workspace, panel_id: Id| {
            let panel = ws.panel(panel_id).unwrap();
            assert_eq!(panel.order, vec![item_key(&other_entry), item_key(&new_entry)]);
            assert!(panel.top.contains(&item_key(&new_entry)));
            assert!(!panel.top.contains(&item_key(&old_entry)));
            assert_eq!(app_pin(&ws.pins, &shortcut).item.id, new_entry.id);
        };
        check_panel(&session.live, group);
        assert!(session.undo());
        check_panel(&session.live, group);
        Arc::make_mut(&mut session.live).switch(peer).unwrap();
        let peer_group = app_pin(&session.live.pins, &shortcut).panel;
        check_panel(&session.live, peer_group);

        // Safety: replacing a file with a directory at the same path must NOT auto-rebind.
        std::fs::remove_file(&shortcut).unwrap();
        std::fs::create_dir(&shortcut).unwrap();
        let dir_entry = Entry::read(&shortcut).unwrap();
        assert!(dir_entry.is_dir);
        let dir_files = Catalog::from([(
            root.clone(),
            vec![Arc::new(dir_entry), Arc::new(other_entry)],
        )]);
        let (dir_views, _) = classify(&session.live, &[root], &dir_files, true);
        assert!(
            dir_views[&peer_group]
                .iter()
                .any(|r| r.missing && r.entry.path == shortcut)
        );
    }

    #[test]
    fn cross_desktop_duplicate_shortcuts_merge_and_migrate_without_hiding_real_files() {
        let tmp = tempfile::tempdir().unwrap();
        let user = tmp.path().join("user_desktop");
        let public = tmp.path().join("public_desktop");
        std::fs::create_dir(&user).unwrap();
        std::fs::create_dir(&public).unwrap();
        let desktop = vec![user.clone(), public.clone()];

        let make_url = |path: &std::path::Path, url: &str| {
            std::fs::write(path, format!("[InternetShortcut]\r\nURL={url}\r\n")).unwrap();
        };
        let user_lnk = user.join("Logitech G HUB.url");
        let pub_lnk = public.join("Logitech G HUB.url");
        let user_other = user.join("Custom.url");
        let pub_other = public.join("Custom.url");
        let user_doc = user.join("notes.txt");
        let pub_doc = public.join("notes.txt");
        make_url(&user_lnk, "file:///C:/Program%20Files/LGHUB/lghub.exe");
        make_url(&pub_lnk, "file:///C:/Program%20Files/LGHUB/lghub.exe");
        // Same-name shortcuts pointing to DIFFERENT targets must both stay visible.
        make_url(&user_other, "https://user.example.com");
        make_url(&pub_other, "https://public.example.com");
        std::fs::write(&user_doc, "user-notes").unwrap();
        std::fs::write(&pub_doc, "public-notes").unwrap();

        let mut u_entry = Entry::read(&user_lnk).unwrap();
        let mut p_entry = Entry::read(&pub_lnk).unwrap();
        // Public shortcut was freshly created by an updater.
        u_entry.modified = 100;
        p_entry.modified = 200;
        let u_other = Entry::read(&user_other).unwrap();
        let p_other = Entry::read(&pub_other).unwrap();
        let u_doc = Entry::read(&user_doc).unwrap();
        let p_doc = Entry::read(&pub_doc).unwrap();

        let files = Catalog::from([
            (
                user.clone(),
                vec![
                    Arc::new(u_entry.clone()),
                    Arc::new(u_other),
                    Arc::new(u_doc),
                ],
            ),
            (
                public.clone(),
                vec![
                    Arc::new(p_entry.clone()),
                    Arc::new(p_other),
                    Arc::new(p_doc),
                ],
            ),
        ]);

        // Unpinned: same-name + same-target shortcuts across User/Public merge
        // into the newer copy, while different-target shortcuts and real docs stay both visible.
        let mut w = Workspace::default();
        let (views, _) = classify(&w, &desktop, &files, true);
        let gh_rows: Vec<_> = views
            .values()
            .flatten()
            .filter(|r| r.entry.name.eq_ignore_ascii_case("Logitech G HUB.url"))
            .collect();
        assert_eq!(gh_rows.len(), 1);
        assert_eq!(gh_rows[0].entry.path, pub_lnk);
        let custom_rows: Vec<_> = views
            .values()
            .flatten()
            .filter(|r| r.entry.name == "Custom.url")
            .collect();
        assert_eq!(custom_rows.len(), 2);
        let doc_rows: Vec<_> = views
            .values()
            .flatten()
            .filter(|r| r.entry.name == "notes.txt")
            .collect();
        assert_eq!(doc_rows.len(), 2);

        // Pinned on User Desktop: shadows the same-target duplicate on Public Desktop.
        let group = w.add("常用".into(), Kind::Virtual);
        w.pin(group, vec![u_entry.clone()]);
        let (views, pins) = classify(&w, &desktop, &files, true);
        let gh_rows: Vec<_> = views
            .values()
            .flatten()
            .filter(|r| r.entry.name.eq_ignore_ascii_case("Logitech G HUB.url"))
            .collect();
        assert_eq!(gh_rows.len(), 1);
        assert_eq!(gh_rows[0].entry.path, user_lnk);
        assert!(!gh_rows[0].missing);
        assert_eq!(pins.len(), 1);

        // Updater deletes User Desktop copy and leaves Public Desktop copy:
        // pin automatically migrates instead of becoming a broken reference.
        std::fs::remove_file(&user_lnk).unwrap();
        let migrated_files = Catalog::from([
            (user.clone(), vec![]),
            (public.clone(), vec![Arc::new(p_entry.clone())]),
        ]);
        let mut session = Session::from_snapshot(w);
        let (views, pins) = classify(&session.live, &desktop, &migrated_files, true);
        assert_eq!(views[&group].len(), 1);
        assert!(!views[&group][0].missing);
        assert_eq!(views[&group][0].entry.path, pub_lnk);
        assert_eq!(pins[0].item.path, pub_lnk);
        assert_eq!(pins[0].item.id, p_entry.id);
        assert!(session.reconcile_pins(pins).unwrap());
        assert_eq!(session.live.pins[0].item.path, pub_lnk);
    }

    #[test]
    fn duplicate_and_case_variant_pins_deduplicate_cleanly() {
        let tmp = tempfile::tempdir().unwrap();
        let user = tmp.path().join("user");
        let public = tmp.path().join("public");
        std::fs::create_dir(&user).unwrap();
        std::fs::create_dir(&public).unwrap();
        let desktop = vec![user.clone(), public.clone()];

        let user_lnk = user.join("Logitech G Hub.url");
        let pub_lnk = public.join("Logitech G HUB.url");
        let shortcut_body = "[InternetShortcut]\r\nURL=file:///C:/LGHUB/lghub.exe\r\n";
        std::fs::write(&user_lnk, shortcut_body).unwrap();
        std::fs::write(&pub_lnk, shortcut_body).unwrap();
        let u_entry = Entry::read(&user_lnk).unwrap();
        let p_entry = Entry::read(&pub_lnk).unwrap();

        let mut w = Workspace::default();
        let group = w.add("应用".into(), Kind::Virtual);
        // Simulate duplicate cross-desktop pins existing in workspace state.
        w.pins.push(Pin {
            panel: group,
            item: u_entry.clone(),
        });
        w.pins.push(Pin {
            panel: group,
            item: p_entry.clone(),
        });
        let files = Catalog::from([
            (user.clone(), vec![Arc::new(u_entry)]),
            (public.clone(), vec![Arc::new(p_entry)]),
        ]);
        let mut session = Session::from_snapshot(w);
        let (views, pins) = classify(&session.live, &desktop, &files, true);
        assert_eq!(views[&group].len(), 1);
        assert_eq!(pins.len(), 1);
        session.reconcile_pins(pins).unwrap();
        assert_eq!(session.live.pins.len(), 1);

        // Updater changes filename casing while replacing the shortcut in place.
        std::fs::remove_file(&user_lnk).unwrap();
        let recased = user.join("LOGITECH G HUB.url");
        std::fs::write(&recased, shortcut_body).unwrap();
        let recased_entry = Entry::read(&recased).unwrap();
        let recased_files = Catalog::from([
            (user.clone(), vec![Arc::new(recased_entry.clone())]),
            (public.clone(), vec![]),
        ]);
        let (views, pins) = classify(&session.live, &desktop, &recased_files, true);
        assert_eq!(views[&group].len(), 1);
        assert!(!views[&group][0].missing);
        assert_eq!(pins[0].item.path, recased);
        assert_eq!(pins[0].item.id, recased_entry.id);
    }

    #[test]
    fn desktop_rows_exclude_external_and_missing_pins_and_folder_mirrors() {
        let desktop = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        let item = |dir: &std::path::Path, name: &str| {
            let path = dir.join(name);
            std::fs::write(&path, name).unwrap();
            Entry::read(&path).unwrap()
        };
        let pinned = item(desktop.path(), "pinned.txt");
        let plain = item(desktop.path(), "ordinary.txt");
        let missing = item(desktop.path(), "missing.txt");
        let external = item(other.path(), "external.txt");
        let mut s = Workspace::default();
        let group = s.add("Pinned".into(), Kind::Virtual);
        let root = desktop.path().to_owned();
        let mirror = s.add("Mirror".into(), Kind::Folder(root.clone()));
        s.pin(group, vec![pinned.clone(), external.clone(), missing]);
        let files = Catalog::from([
            (root.clone(), vec![Arc::new(pinned), Arc::new(plain)]),
            (other.path().to_owned(), vec![Arc::new(external)]),
        ]);
        let (views, _) = classify(&s, &[root], &files, true);
        let pins = &views[&group];
        assert_eq!(pins.len(), 3);
        for row in pins {
            assert!(row.assigned);
            assert!(!row.pinned);
            assert_eq!(row.desktop, row.entry.name == "pinned.txt");
            assert_eq!(row.missing, row.entry.name == "missing.txt");
        }
        assert!(views[&mirror].iter().all(|row| !row.desktop));
        let ordinary = views
            .values()
            .flatten()
            .find(|r| !r.assigned && r.desktop)
            .unwrap();
        assert_eq!(ordinary.entry.name, "ordinary.txt");
    }

    #[test]
    fn priority_rename_unpin_delete_are_virtual() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().to_owned();
        let path = root.join("a.txt");
        std::fs::write(&path, "unchanged").unwrap();
        let mut s = Workspace::default();
        let id = s.add("Pinned".into(), Kind::Virtual);
        s.rules.push(Rule {
            panel: 1,
            kind: RuleKind::Extension,
            pattern: "txt".into(),
        });
        s.pin(id, vec![Entry::read(&path).unwrap()]);
        let b = root.join("b.txt");
        std::fs::rename(&path, &b).unwrap();
        let files = Catalog::from([(root.clone(), vec![Arc::new(Entry::read(&b).unwrap())])]);
        let (views, pins) = classify(&s, std::slice::from_ref(&root), &files, true);
        assert_eq!(views[&id][0].entry.path, b);
        assert_eq!(pins[0].item.path, b);
        s.remove(id);
        assert!(s.valid());
        assert_eq!(classify(&s, &[root], &files, true).0[&1].len(), 1);
        assert_eq!(std::fs::read_to_string(b).unwrap(), "unchanged");
    }
    #[test]
    fn a_checkbox_does_not_edit_an_unrelated_pre_import_document() {
        use sirius_render::{ChecklistItem, Component};
        let task = ChecklistItem {
            id: "test".into(),
            text: "核对结果".into(),
            checked: false,
        };
        let load = |title: &str| {
            let mut ws = Workspace::default();
            let panel = ws.add(
                title.to_owned(),
                Kind::Widget(vec![Component::Checklist {
                    items: vec![task.clone()],
                }]),
            );
            (ws, panel)
        };
        let (before, id) = load("原工作");
        let (mut after, other) = load("导入");
        assert_eq!(id, other);
        let mut session = Session::from_snapshot(before);
        let base = session.live.clone();
        session.prepare_replacement(&mut after);
        session.commit(&base, after).unwrap();
        let mut session: Session =
            serde_json::from_slice(&serde_json::to_vec(&session).unwrap()).unwrap();
        let base = session.live.clone();
        let mut next = (*base).clone();
        next.locked = true;
        session.commit(&base, next).unwrap();
        session.toggle_task(other, &task);
        let checked = |s: &Session| {
            let Kind::Widget(v) = &s.live.panel(id).unwrap().kind else {
                panic!()
            };
            let Component::Checklist { items } = &v[0] else {
                panic!()
            };
            items[0].checked
        };
        assert!(checked(&session));
        assert!(session.undo() && checked(&session));
        assert!(
            session.undo() && !checked(&session),
            "a click crossed a snapshot replacement"
        );
    }

    #[test]
    fn pin_heavy_workspaces_keep_the_last_complete_undo_after_restart() {
        use sirius_storage::Store;
        let pins = (0..10_001)
            .map(|i| Pin {
                panel: 1,
                item: Entry {
                    path: format!(r"C:\fixture\{i}.txt").into(),
                    name: format!("{i}.txt"),
                    is_dir: false,
                    size: 0,
                    modified: 0,
                    id: None,
                    path_bound: false,
                    type_icon_only: false,
                },
            })
            .collect();
        let mut workspace = Workspace {
            pins,
            ..Default::default()
        };
        workspace.new_space("副本".into(), "default", true).unwrap();
        assert_eq!(workspace.pin_count(), 20_002);
        assert!(workspace.valid());

        let mut session = Session::from_snapshot(workspace);
        let base = session.live.clone();
        let mut next = (*base).clone();
        next.panels[0].title = "修改后".into();
        assert!(session.commit(&base, next).unwrap());
        assert!(session.can_undo());
        let latest = session.live.clone();
        let mut moved = (*latest).clone();
        let id = moved.panels[0].id;
        let rect = Rect {
            x: -1200,
            y: 80,
            w: 500,
            h: 360,
        };
        assert!(moved.layouts.commit(&displays(), id, rect, true));
        assert!(session.commit(&latest, moved).unwrap());
        assert_eq!(session.undo.len(), 1);
        assert!(Arc::ptr_eq(&session.undo[0], &latest));

        let tmp = tempfile::tempdir().unwrap();
        let (mut store, _) = Store::<Session>::open(tmp.path().into()).unwrap();
        store.save(1, &session).unwrap();
        store.close().unwrap();
        let (store, loaded) = Store::<Session>::open(tmp.path().into()).unwrap();
        let mut reopened = loaded.value.unwrap();
        assert!(reopened.undo());
        assert!(reopened.live == latest);
        assert!(!reopened.can_undo());
        store.close().unwrap();
    }

    #[test]
    fn rejects_stale_invalid_and_persists_undo() {
        let mut s = Session::default();
        let old = s.live.clone();
        let mut next = (*old).clone();
        next.remove(8);
        assert!(s.commit(&old, next).is_err());
        let mut next = (*old).clone();
        next.locked = true;
        assert!(s.commit(&old, next.clone()).unwrap());
        assert!(s.commit(&old, next).is_err());
        let data = serde_json::to_string(&s).unwrap();
        let mut loaded: Session = serde_json::from_str(&data).unwrap();
        assert!(loaded.undo());
        assert_eq!(loaded.live, old);
    }
    #[test]
    fn importing_session_history_as_workspace_must_not_reset_to_defaults() {
        use sirius_storage::Store;
        let tmp = tempfile::tempdir().unwrap();
        let (mut store, _) = Store::<Session>::open(tmp.path().into()).unwrap();
        let mut w = Workspace::default();
        w.panels[0].title = "保留工作区".into();
        store.save(1, &Session::from_snapshot(w.clone())).unwrap();
        store.save(2, &Session::default()).unwrap();
        store.close().unwrap();
        let backup = tmp.path().join("history/00000000000000000001.json");
        assert_eq!(*sirius_storage::import::<Session>(&backup).unwrap().live, w);
        for source in [backup, tmp.path().join("workspaces/default.json")] {
            assert!(sirius_storage::import::<Workspace>(&source).is_err());
        }
    }

    #[test]
    fn importing_workspace_requires_panels_even_when_preferences_are_optional() {
        #[derive(Serialize, Deserialize)]
        #[serde(transparent)]
        struct Legacy(serde_json::Value);
        impl Validate for Legacy {
            fn valid(&self) -> bool {
                true
            }
        }
        let tmp = tempfile::tempdir().unwrap();
        let write = |name: &str, value| {
            let path = tmp.path().join(name);
            sirius_storage::export(&path, 1, &Legacy(value)).unwrap();
            path
        };
        let mut w = Workspace::default();
        w.panels[0].title = "旧版标题".into();
        let mut legacy = serde_json::to_value(&w).unwrap();
        for field in ["render", "spaces"] {
            legacy.as_object_mut().unwrap().remove(field);
        }
        let older = write("Sirius.json", legacy);
        assert_eq!(sirius_storage::import::<Workspace>(&older).unwrap(), w);
        let template = serde_json::json!({
            "format":"sirius.workflow.v1",
            "on_enter":"editor",
            "on_checklist_complete":null
        });
        let other = write("Sirius-Workflow.json", template.clone());
        assert!(sirius_storage::import::<Workspace>(&other).is_err());
        let invalid = write("wrong-session.json", serde_json::json!({"live":template}));
        assert!(sirius_storage::import::<Session>(&invalid).is_err());
        let empty = write("empty.json", serde_json::json!({}));
        assert!(sirius_storage::import::<Workspace>(&empty).is_err());
    }

    #[test]
    fn frosted_is_opt_in_and_survives_low_power() {
        let mut render: Render = serde_json::from_str(r#"{"low_power":true}"#).unwrap();
        assert!(!render.frosted);
        render.frosted = true;
        let saved = serde_json::to_string(&render).unwrap();
        assert_eq!(serde_json::from_str::<Render>(&saved).unwrap(), render);
    }

    #[test]
    fn old_preferences_default_to_hardware() {
        assert!(
            serde_json::from_str::<Workspace>("{}")
                .unwrap()
                .render
                .hardware_acceleration
        );
    }
}
