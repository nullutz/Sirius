use crate::{Monitor, Rect, Topology, display::valid_id, identity::Registry};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

/// The panel size used by both the UI and the projection checked at commit.
pub const MIN_PANEL_DIP: (u16, u16) = (206, 112);

/// Store one Layouts per workspace, separately from panel definitions and file references.
#[derive(Clone, Default, Debug, PartialEq, Serialize, Deserialize)]
pub struct Layouts {
    registry: Registry,
    profiles: BTreeMap<String, Profile>,
    // A missing entry keeps the pre-upgrade, order-based automatic grid.
    // A deletion only needs to store slots that now differ from that order.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    default_slots: BTreeMap<u64, u8>,
    revision: u64,
}

type Placements = BTreeMap<u64, Placement>;

#[derive(Clone, Default, Debug, PartialEq, Serialize, Deserialize)]
struct Profile {
    revision: u64,
    current: Placements,
    previous: VecDeque<Placements>,
    // Missing rows in old snapshots are ambiguous. New snapshots record
    // exactly which existing panels used the automatic grid at the time.
    #[serde(default, skip_serializing_if = "VecDeque::is_empty")]
    previous_defaults: VecDeque<BTreeSet<u64>>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Placement {
    monitor_id: String,
    original: Rect,
    work: Rect,
    dpi: u32,
    normalized: [i32; 4],
    anchor: [Anchor; 2],
    visible: bool,
    // A taskbar can resize one axis of the work area during a DPI switch.
    // Old placements have no way to distinguish that from a mode change.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    screen: Option<[i32; 2]>,
    // Only needed after moving at a different scale, resolution or work
    // area. Always carry one original size, never a chain of projections.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    size_source: Option<SizeSource>,
    // The expanded rectangle must fit the work area. A folded title may
    // sit below its lowest legal top without changing that rectangle.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    folded: Option<Header>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct SizeSource {
    pixels: [i32; 2],
    work: [i32; 2],
    dpi: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    screen: Option<[i32; 2]>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
struct Header {
    y: i32,
    h: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
enum Anchor {
    Start,
    Relative,
    End,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Resolved {
    pub monitor_id: String,
    pub rect: Rect,
    pub visible: bool,
    /// When parked, rect is only a suggested temporary recall position.
    pub parked: bool,
}

const UNIT: i64 = 1_000_000;
const KEEP: usize = 5;
const GRID_CAPACITY: usize = 128;

fn ratio(n: i32, d: i32) -> i32 {
    ((n as i64 * UNIT + d as i64 / 2) / d as i64) as i32
}
fn pixels(fraction: i32, total: i32) -> i32 {
    ((fraction as i64 * total as i64 + UNIT / 2) / UNIT) as i32
}

fn scaled(value: i32, from: u32, to: u32) -> i32 {
    ((i64::from(value) * i64::from(to) + i64::from(from / 2)) / i64::from(from)) as i32
}

impl SizeSource {
    fn valid(self) -> bool {
        let valid = |[w, h]: [i32; 2]| Rect { x: 0, y: 0, w, h }.valid();
        let fits = |a: [i32; 2], b: [i32; 2]| a[0] <= b[0] && a[1] <= b[1];
        (24..=1536).contains(&self.dpi)
            && valid(self.work)
            && valid(self.pixels)
            && fits(self.pixels, self.work)
            && self.screen.is_none_or(|s| valid(s) && fits(self.work, s))
    }

    fn project(self, m: &Monitor, min_dip: (u16, u16)) -> [i32; 2] {
        let same_mode = self.screen == Some([m.bounds.w, m.bounds.h]);
        let axis = |i: usize, available: i32, minimum: u16| {
            let value = self.pixels[i];
            let old = self.work[i];
            // A DPI switch scales both axes together even if it also changes
            // the taskbar. At unchanged DPI, reserve space for a new taskbar
            // or opposite edge anchors can push adjacent tiles over each other.
            let logical_size = same_mode && (self.dpi != m.dpi || available >= old);
            let projected = if logical_size || old == available {
                scaled(value, self.dpi, m.dpi)
            } else {
                pixels(ratio(value, old), available)
            };
            // Apply limits before anchoring without changing the size source.
            let min = i32::from(minimum) * m.dpi as i32 / 96;
            projected.max(min).min(available)
        };
        [axis(0, m.work.w, min_dip.0), axis(1, m.work.h, min_dip.1)]
    }
}

impl Placement {
    fn new(m: &Monitor, r: Rect, visible: bool) -> Self {
        let w = m.work;
        let r = r.clamped(w);
        let anchor = |start: i32, end: i32| {
            let margin = (24 * m.dpi / 96) as i32;
            if start <= margin && start <= end {
                Anchor::Start
            } else if end <= margin {
                Anchor::End
            } else {
                Anchor::Relative
            }
        };
        Self {
            monitor_id: m.id.clone(),
            original: r,
            work: w,
            dpi: m.dpi,
            normalized: [
                ratio(r.x - w.x, w.w),
                ratio(r.y - w.y, w.h),
                ratio(r.w, w.w),
                ratio(r.h, w.h),
            ],
            anchor: [
                anchor(r.x - w.x, w.right() - r.right()),
                anchor(r.y - w.y, w.bottom() - r.bottom()),
            ],
            visible,
            screen: Some([m.bounds.w, m.bounds.h]),
            size_source: None,
            folded: None,
        }
    }

    fn size(&self) -> SizeSource {
        SizeSource {
            pixels: [self.original.w, self.original.h],
            work: [self.work.w, self.work.h],
            dpi: self.dpi,
            screen: self.screen,
        }
    }

    fn valid(&self) -> bool {
        if !valid_id(&self.monitor_id)
            || !self.work.valid()
            || !self.original.valid()
            || self.original.clamped(self.work) != self.original
            || !self.size().valid()
        {
            return false;
        }
        let [w, h] = self.screen.unwrap_or([self.work.w, self.work.h]);
        let m = Monitor {
            id: self.monitor_id.clone(),
            dpi: self.dpi,
            work: self.work,
            bounds: Rect { w, h, ..self.work },
            ..Default::default()
        };
        let mut canonical = Self::new(&m, self.original, self.visible);
        canonical.screen = self.screen;
        if let Some(source) = self.size_source {
            if self.screen.is_none()
                || !source.valid()
                || source.project(&m, MIN_PANEL_DIP) != self.size().pixels
            {
                return false;
            }
            canonical.size_source = Some(source);
        }
        if let Some(title) = self.folded {
            if self.original.bottom() != self.work.bottom()
                || !(1..=self.original.h).contains(&title.h)
                || title.y <= self.original.y
                || title.y > self.work.bottom() - title.h
            {
                return false;
            }
            canonical.folded = self.folded;
        }
        *self == canonical
    }

    fn resolve(&self, t: &Topology, min_dip: (u16, u16)) -> Resolved {
        let on = t.monitors.iter().find(|m| m.id == self.monitor_id);
        let m = on.unwrap_or_else(|| t.primary());
        Resolved {
            monitor_id: self.monitor_id.clone(),
            rect: self.project(m, min_dip),
            // The fallback has no reliable identities. Temporarily project panels on
            // the primary screen, but never assign fallback IDs to persisted data.
            parked: on.is_none() && !m.id.starts_with("protected-"),
            visible: self.visible,
        }
    }

    fn project(&self, m: &Monitor, min_dip: (u16, u16)) -> Rect {
        let work = m.work;
        let r = self.original;
        if self.work.w == work.w && self.work.h == work.h && self.dpi == m.dpi {
            // A primary-screen switch can change just the virtual desktop
            // origin. Translate the exact pixels, including any temporary
            // minimum already accounted for at the last placement.
            Rect {
                x: work.x + (r.x - self.work.x),
                y: work.y + (r.y - self.work.y),
                ..r
            }
        } else {
            let scale = |v: i32| scaled(v, self.dpi, m.dpi);
            let [nx, ny, ..] = self.normalized;
            let [w, h] = self
                .size_source
                .unwrap_or_else(|| self.size())
                .project(m, min_dip);
            let x = match self.anchor[0] {
                Anchor::Start => work.x + scale(r.x - self.work.x),
                Anchor::Relative => work.x + pixels(nx, work.w),
                Anchor::End => work.right() - scale(self.work.right() - r.right()) - w,
            };
            let y = match self.anchor[1] {
                Anchor::Start => work.y + scale(r.y - self.work.y),
                Anchor::Relative => work.y + pixels(ny, work.h),
                Anchor::End => work.bottom() - scale(self.work.bottom() - r.bottom()) - h,
            };
            Rect { x, y, w, h }.clamped(work)
        }
    }
}

impl Layouts {
    pub fn identify(&self, monitors: Vec<Monitor>) -> Result<Topology, String> {
        self.registry.identify(monitors)
    }

    /// A template starts without placements, but retains the user's display
    /// identities even if the first edit happens after a restart or hotplug.
    pub fn empty_profiles(&self) -> Self {
        Self {
            registry: self.registry.clone(),
            ..Default::default()
        }
    }

    pub fn same_bindings(&self, other: &Self) -> bool {
        self.registry.same_bindings(&other.registry)
    }

    /// The stable IDs are assigned by each workspace. Reuse the last raw
    /// display sample, never another workspace's binding decisions.
    pub fn match_sample(&self, previous: &Self, sample: &Topology) -> Result<Topology, String> {
        if !sample.valid() {
            return Err(sirius_i18n::t("显示器身份尚未确认").into());
        }
        if self.registry == previous.registry {
            return Ok(sample.clone());
        }
        self.identify(sample.monitors.clone())
    }

    pub fn bind(&mut self, path: &str, id: &str) -> bool {
        self.registry.bind(path, id)
    }

    pub fn known_monitors(&self) -> Vec<(String, String)> {
        self.registry
            .known
            .iter()
            .map(|(id, k)| (id.clone(), k.name.clone()))
            .collect()
    }

    /// Active placements may only reference panels that exist in the workspace.
    /// Historical snapshots can still contain since-deleted panel IDs.
    pub fn panel_ids(&self) -> impl Iterator<Item = u64> + '_ {
        self.profiles
            .values()
            .flat_map(|p| p.current.keys().copied())
            .chain(self.default_slots.keys().copied())
    }

    /// Automatic placement is local to the workspace and shared by all its
    /// display combinations, including ones that have no explicit profile.
    pub fn default_slot(&self, panel: u64, ordinal: usize) -> usize {
        self.default_slots
            .get(&panel)
            .copied()
            .map_or(ordinal, usize::from)
    }

    /// Called before appending a panel. Reuse the first free slot without
    /// disturbing an existing panel's current or historical default.
    pub fn append_to_grid(&mut self, panel: u64, existing: impl Iterator<Item = u64>) {
        if self.default_slots.is_empty() {
            return;
        }
        let mut occupied = [false; GRID_CAPACITY];
        let mut next = 0;
        for (index, id) in existing.enumerate() {
            if let Some(slot) = occupied.get_mut(self.default_slot(id, index)) {
                *slot = true;
            }
            next += 1;
        }
        if let Some(slot) = occupied.iter().position(|taken| !taken)
            && slot != next
        {
            self.default_slots.insert(panel, slot as u8);
        }
    }

    /// Retain every survivor's slot, even for an explicitly placed panel:
    /// a later history restore can put that panel back on the automatic grid.
    pub fn remove_with_grid(&mut self, panel: u64, existing: impl Iterator<Item = u64>) {
        let mut next = 0;
        for (index, id) in existing.enumerate() {
            if id == panel {
                continue;
            }
            let slot = self.default_slot(id, index);
            if slot == next {
                self.default_slots.remove(&id);
            } else if slot < GRID_CAPACITY {
                self.default_slots.insert(id, slot as u8);
            }
            next += 1;
        }
        self.remove(panel);
    }

    pub fn validate(&self) -> bool {
        let mut slots = BTreeSet::new();
        self.registry.valid()
            && self.default_slots.iter().all(|(&id, &slot)| {
                id > 0 && usize::from(slot) < GRID_CAPACITY && slots.insert(slot)
            })
            && self.profiles.iter().all(|(key, profile)| {
                let mut ids = BTreeSet::new();
                key.split(',').is_sorted()
                    && key.split(',').all(|group| group.split('+').is_sorted())
                    && key
                        .split([',', '+'])
                        .all(|id| self.registry.known.contains_key(id) && ids.insert(id))
                    && ids.len() <= 128
                    && (1..=self.revision).contains(&profile.revision)
                    && profile.previous.len() <= KEEP
                    && profile.previous_defaults.len() <= profile.previous.len()
                    && profile.previous_defaults.iter().zip(&profile.previous).all(
                        |(ids, placements)| {
                            ids.len() <= 128
                                && ids
                                    .iter()
                                    .all(|id| *id != 0 && !placements.contains_key(id))
                        },
                    )
                    && std::iter::once(&profile.current)
                        .chain(&profile.previous)
                        .all(|placements| {
                            placements.iter().all(|(id, p)| {
                                *id != 0
                                    && p.valid()
                                    && self.registry.known.contains_key(&p.monitor_id)
                            })
                        })
            })
    }

    /// Prefer exact profile, then the most similar topology, then most recent user edit.
    fn sources<'a>(&'a self, t: &Topology) -> Vec<&'a Profile> {
        let active = t.key();
        let mut sources = self.profiles.iter().collect::<Vec<_>>();
        sources.sort_by_cached_key(|(key, p)| {
            let ids = key.split([',', '+']);
            let shared = ids
                .clone()
                .filter(|id| t.monitors.iter().any(|m| m.id == *id))
                .count();
            std::cmp::Reverse((
                **key == active,
                shared,
                std::cmp::Reverse(ids.count()),
                p.revision,
            ))
        });
        sources.into_iter().map(|(_, p)| p).collect()
    }

    /// Pure projection: automatic display changes never create or update a profile.
    pub fn resolve(&self, t: &Topology, panel: u64) -> Option<Resolved> {
        self.resolve_with_minimum(t, panel, (1, 1))
    }

    /// A minimum applies only when adapting to a different work area or DPI.
    /// Returning to the original geometry always restores the exact pixels.
    pub fn resolve_with_minimum(
        &self,
        t: &Topology,
        panel: u64,
        min_dip: (u16, u16),
    ) -> Option<Resolved> {
        Some(self.placement(t, panel)?.resolve(t, min_dip))
    }

    fn placement(&self, t: &Topology, panel: u64) -> Option<&Placement> {
        if t.monitors.is_empty() {
            return None;
        }
        if let Some(profile) = self.profiles.get(&t.key()) {
            // An absent entry in an existing profile means "use that profile's
            // default". Importing another profile's later edits would be a leak.
            profile.current.get(&panel)
        } else {
            self.sources(t)
                .into_iter()
                .find_map(|p| p.current.get(&panel))
        }
    }

    /// An optional display-only Y for a folded header near the lower edge.
    /// The normal placement remains the full, on-screen expanded rectangle.
    pub fn folded_top(&self, t: &Topology, panel: u64, height: i32) -> Option<i32> {
        let p = self.placement(t, panel)?;
        let m = t
            .monitors
            .iter()
            .find(|m| m.id == p.monitor_id)
            .unwrap_or_else(|| t.primary());
        Self::project_header(p, m, height)
    }

    /// Read a placement from the last known profile, even if the only
    /// remaining work area belongs to a different or unidentified output.
    /// The destination supplies pixels only, never visibility or identity.
    pub fn project_onto(
        &self,
        source: &Topology,
        panel: u64,
        target: &Monitor,
        min_dip: (u16, u16),
        header: Option<i32>,
    ) -> Option<Rect> {
        if !target.work.valid() || !(24..=1536).contains(&target.dpi) {
            return None;
        }
        let p = self.placement(source, panel)?;
        Some(Self::project_panel(p, target, min_dip, header))
    }

    fn project_panel(
        p: &Placement,
        target: &Monitor,
        min_dip: (u16, u16),
        header: Option<i32>,
    ) -> Rect {
        let mut rect = p.project(target, min_dip);
        if let Some(y) = header.and_then(|h| Self::project_header(p, target, h)) {
            rect.y = y;
        }
        rect
    }

    fn project_header(p: &Placement, m: &Monitor, height: i32) -> Option<i32> {
        let title = p.folded?;
        let work = m.work;
        if !work.valid() || height < 1 {
            return None;
        }
        let bottom = work.bottom() - height.clamp(1, work.h);
        let gap = p.work.bottom() - title.y - title.h;
        let y = if gap <= (24 * p.dpi / 96) as i32 {
            bottom - scaled(gap, p.dpi, m.dpi)
        } else {
            let offset = title.y - p.work.y;
            work.y
                + if work.h == p.work.h {
                    offset
                } else {
                    pixels(ratio(offset, p.work.h), work.h)
                }
        };
        Some(y.clamp(work.y, bottom))
    }

    fn checkpoint(&mut self, key: &str, current: Placements) {
        self.revision = self.revision.saturating_add(1);
        let p = self.profiles.entry(key.to_string()).or_default();
        if p.revision > 0 {
            p.previous.push_front(std::mem::take(&mut p.current));
            if !p.previous_defaults.is_empty() {
                p.previous_defaults.push_front(BTreeSet::new());
                p.previous_defaults.truncate(KEEP);
            }
        }
        p.previous.truncate(KEEP);
        p.current = current;
        p.revision = self.revision;
    }

    /// Turn the low-level writes of a single UI/CLI action into one user
    /// revision. The caller supplies surviving IDs from before the action.
    /// A panel created by the action cannot have a previous position.
    pub fn finish_edit(
        &mut self,
        t: &Topology,
        original: &Self,
        surviving: impl Iterator<Item = u64>,
    ) {
        self.finish_edit_with_defaults(t, original, surviving, |_| None);
    }

    /// A visibility toggle may temporarily turn an automatic panel into an
    /// explicit placement. Forget that row only if the action returns it to
    /// its original grid rectangle, screen, scale and visibility.
    pub fn finish_edit_with_defaults(
        &mut self,
        t: &Topology,
        original: &Self,
        surviving: impl Iterator<Item = u64>,
        default_rect: impl Fn(u64) -> Option<Rect>,
    ) {
        if self.revision <= original.revision || !t.valid() {
            return;
        }
        let key = t.key();
        let Some(profile) = self.profiles.get_mut(&key) else {
            return;
        };
        if profile.revision <= original.revision {
            return;
        }
        let surviving = surviving.collect::<BTreeSet<_>>();
        let mut before = original.inherited(t);
        before.retain(|id, _| surviving.contains(id));
        profile.current.retain(|id, row| {
            before.contains_key(id)
                || !surviving.contains(id)
                || default_rect(*id)
                    .is_none_or(|rect| *row != Placement::new(t.primary(), rect, true))
        });
        let prior = original.profiles.get(&key);
        if before == profile.current {
            // A batch that moves a panel out and back must not consume
            // history or freeze the inherited projection of a new topology.
            if let Some(old) = prior {
                profile.clone_from(old);
                profile.current = before;
            } else {
                self.profiles.remove(&key);
            }
            self.revision = self
                .profiles
                .values()
                .map(|p| p.revision)
                .max()
                .unwrap_or(0)
                .max(original.revision);
            if self.revision == original.revision {
                // Undo incidental remember() calls, never a user's bindings.
                self.registry.known.clone_from(&original.registry.known);
            }
            return;
        }
        profile.previous = prior.map(|p| p.previous.clone()).unwrap_or_default();
        profile.previous_defaults = prior
            .map(|p| p.previous_defaults.clone())
            .unwrap_or_default();
        let mut defaults = BTreeSet::new();
        let mut changed = false;
        for id in surviving {
            changed |= before.get(&id) != profile.current.get(&id);
            if !before.contains_key(&id) {
                defaults.insert(id);
            }
        }
        if changed {
            profile.previous.push_front(before);
            profile.previous.truncate(KEEP);
            if !defaults.is_empty() || !profile.previous_defaults.is_empty() {
                profile.previous_defaults.push_front(defaults);
                profile.previous_defaults.truncate(KEEP);
            }
        }
    }

    fn inherited(&self, t: &Topology) -> Placements {
        if let Some(profile) = self.profiles.get(&t.key()) {
            return profile.current.clone();
        }
        let mut current = Placements::new();
        for source in self.sources(t) {
            for (id, old) in &source.current {
                current.entry(*id).or_insert_with(|| old.clone());
            }
        }
        current
    }

    /// Preserve the original rectangle and screen even while a panel is parked
    /// or temporarily constrained by DPI changes.
    pub fn set_visible(&mut self, t: &Topology, panel: u64, visible: bool) -> bool {
        if !t.valid() {
            return false;
        }
        let mut current = self.inherited(t);
        let Some(p) = current.get_mut(&panel) else {
            return false;
        };
        if p.visible == visible {
            return false;
        }
        p.visible = visible;
        self.registry.remember(t);
        self.checkpoint(&t.key(), current);
        true
    }

    /// For explicit user decisions only. Snapshot all inherited placements on first edit
    /// so subsequent changes on a different screen set cannot affect this profile.
    pub fn commit(&mut self, t: &Topology, panel: u64, rect: Rect, visible: bool) -> bool {
        self.commit_rect(t, panel, rect, visible, None)
    }

    /// Choose the screen using only the visible title. Keep a separate
    /// expanded placement so opening it never selects the monitor below.
    pub fn commit_folded(
        &mut self,
        t: &Topology,
        panel: u64,
        rect: Rect,
        visible: bool,
        height: i32,
    ) -> bool {
        if !(1..=rect.h).contains(&height) {
            return false;
        }
        self.commit_rect(t, panel, rect, visible, Some(height))
    }

    fn commit_rect(
        &mut self,
        t: &Topology,
        panel: u64,
        rect: Rect,
        visible: bool,
        header: Option<i32>,
    ) -> bool {
        if panel == 0 || !t.valid() || !rect.valid() {
            return false;
        }
        let key = t.key();
        let prev = self.placement(t, panel);
        let new = Self::edited_placement(t, prev, rect, visible, header);
        if self.profiles.contains_key(&key) && prev == Some(&new) {
            return false;
        }
        let mut current = self.inherited(t);
        current.insert(panel, new);
        self.registry.remember(t);
        self.checkpoint(&key, current);
        true
    }

    fn edited_placement(
        t: &Topology,
        previous: Option<&Placement>,
        rect: Rect,
        visible: bool,
        header: Option<i32>,
    ) -> Placement {
        let visible_rect = Rect {
            h: header.unwrap_or(rect.h),
            ..rect
        };
        // Mirrored outputs share pixels. Preserve each panel's physical
        // owner on a tie, including when tiling several panels together.
        let m = t.target(visible_rect, previous.map(|p| p.monitor_id.as_str()));
        // Snapping back must not turn rounding or a temporary minimum
        // size into a new baseline. An explicit expanded placement can
        // still reset the independent position of a folded header.
        if let Some(old) = previous
            && old.monitor_id == m.id
            && (old.folded.is_none() || header.is_some())
            && Self::project_panel(old, m, MIN_PANEL_DIP, header) == rect
        {
            return Placement {
                visible,
                ..old.clone()
            };
        }
        let mut new = Placement::new(m, rect, visible);
        if let Some(old) = previous.filter(|p| p.monitor_id == m.id) {
            // A move commits position and anchors. Do not reinterpret the
            // temporary minimum, clamping or rounding as a user resize.
            let source = old.size_source.unwrap_or_else(|| old.size());
            let here = new.size();
            // Once a legacy placement is moved at its original geometry,
            // we can use the now-known output dimensions for future moves.
            let adapted =
                source.work != here.work || source.dpi != here.dpi || source.pixels != here.pixels;
            if adapted && source.project(m, MIN_PANEL_DIP) == [rect.w, rect.h] {
                new.size_source = Some(source);
            }
        }
        let title = visible_rect.clamped(m.work);
        if header.is_some() && title.y > new.original.y {
            new.folded = Some(Header {
                y: title.y,
                h: title.h,
            });
        }
        new
    }

    /// Copy a space, never aliasing panel IDs or reintroducing deleted IDs.
    pub fn remap(&mut self, map: &BTreeMap<u64, u64>) {
        self.default_slots = std::mem::take(&mut self.default_slots)
            .into_iter()
            .filter_map(|(id, slot)| Some((*map.get(&id)?, slot)))
            .collect();
        for p in self.profiles.values_mut() {
            for ids in &mut p.previous_defaults {
                *ids = ids.iter().filter_map(|id| map.get(id).copied()).collect();
            }
            for items in std::iter::once(&mut p.current).chain(&mut p.previous) {
                *items = std::mem::take(items)
                    .into_iter()
                    .filter_map(|(id, pos)| Some((*map.get(&id)?, pos)))
                    .collect();
            }
        }
    }

    /// Commit a user layout action as one profile revision, or leave it untouched.
    pub fn arrange(&mut self, t: &Topology, changes: &[(u64, Rect, bool)]) -> bool {
        let mut seen = BTreeSet::new();
        if !t.valid()
            || changes.is_empty()
            || changes.iter().any(|&(id, rect, _)| {
                id == 0
                    || !seen.insert(id)
                    || !rect.valid()
                    || !t.monitors.iter().any(|m| rect.clamped(m.work) == rect)
            })
        {
            return false;
        }
        let mut current = self.inherited(t);
        for &(id, rect, visible) in changes {
            let row = Self::edited_placement(t, current.get(&id), rect, visible, None);
            current.insert(id, row);
        }
        let key = t.key();
        if self
            .profiles
            .get(&key)
            .is_some_and(|p| p.current == current)
        {
            return false;
        }
        self.registry.remember(t);
        self.checkpoint(&key, current);
        true
    }

    pub fn remove(&mut self, panel: u64) {
        self.default_slots.remove(&panel);
        // Deletion belongs to workspace undo, not to geometry history. In
        // particular it must not evict usable versions on disconnected screens.
        for profile in self.profiles.values_mut() {
            profile.current.remove(&panel);
        }
    }

    pub fn version_count(&self, t: &Topology) -> usize {
        self.profiles
            .get(&t.key())
            .map_or(0, |p| p.previous.len() + 1)
    }

    /// A complete slot map identifies which panels belonged to the snapshot.
    /// A missing placement for one of these panels means automatic layout,
    /// including automatic hiding of empty groups. A later panel has no slot
    /// in this snapshot and must keep its current position.
    pub fn snapshot(&self, panels: impl Iterator<Item = u64>) -> Self {
        let mut snapshot = self.clone();
        snapshot.default_slots = panels
            .enumerate()
            .map(|(ordinal, id)| (id, self.default_slot(id, ordinal) as u8))
            .collect();
        // A named restore creates one new edit, never imports the undo chain.
        for profile in snapshot.profiles.values_mut() {
            profile.previous.clear();
            profile.previous_defaults.clear();
        }
        snapshot
    }

    /// Restore matching online rows from a named snapshot. Re-projecting the
    /// rectangles and committing them would discard folded offsets and change
    /// the original scale, anchors and screen identity of inherited placements.
    pub fn restore_snapshot(
        &mut self,
        t: &Topology,
        snapshot: &Self,
        editable: impl Iterator<Item = u64>,
    ) -> usize {
        if !t.valid() {
            return 0;
        }
        let mut current = self.inherited(t);
        let mut count = 0;
        let mut changed = false;
        let online = |row: &Placement| t.monitors.iter().any(|m| m.id == row.monitor_id);
        for id in editable {
            // An older snapshot may put a now-parked panel on an online
            // monitor, or on the automatic grid. Neither is a user recall.
            if current.get(&id).is_some_and(|row| !online(row)) {
                continue;
            }
            if let Some(row) = snapshot.placement(t, id) {
                if !online(row) {
                    continue;
                }
                count += 1;
                if current.get(&id) != Some(row) {
                    current.insert(id, row.clone());
                    changed = true;
                }
            } else if snapshot.default_slots.contains_key(&id) {
                count += 1;
                changed |= current.remove(&id).is_some();
            }
        }
        if changed {
            self.registry.remember(t);
            self.checkpoint(&t.key(), current);
        }
        count
    }

    /// Restore geometry only. Panels created later keep their own placements;
    /// deleted panels cannot be resurrected by an old layout.
    pub fn restore_previous(&mut self, t: &Topology, depth: usize) -> bool {
        let Some(profile) = self.profiles.get(&t.key()) else {
            return false;
        };
        let ids: Vec<_> = profile.current.keys().copied().collect();
        self.restore_panels(t, depth, ids.into_iter())
    }

    /// Accept IDs from the live panel definitions. A missing current row
    /// might be a default, a locked panel or a deleted panel.
    pub fn restore_panels(
        &mut self,
        t: &Topology,
        depth: usize,
        editable: impl Iterator<Item = u64>,
    ) -> bool {
        let key = t.key();
        let Some(p) = self.profiles.get(&key) else {
            return false;
        };
        if !t.valid() || depth == 0 {
            return false;
        }
        let Some(old) = p.previous.get(depth - 1) else {
            return false;
        };
        let mut current = p.current.clone();
        let defaults = p.previous_defaults.get(depth - 1);
        for id in editable {
            if let Some(src) = old.get(&id) {
                current.insert(id, src.clone());
            } else if defaults.is_some_and(|ids| ids.contains(&id)) {
                current.remove(&id);
            }
        }
        if p.current == current {
            return false;
        }
        self.checkpoint(&key, current);
        true
    }
}

#[cfg(test)]
mod folded_tests {
    use super::*;

    fn screen(id: &str, y: i32, dpi: u32) -> Monitor {
        let bounds = Rect {
            x: 0,
            y,
            w: 1920,
            h: 1080,
        };
        Monitor {
            id: id.into(),
            name: id.into(),
            path: id.into(),
            bounds,
            work: bounds,
            dpi,
            hz: 60.,
            primary: y == 0,
            ..Default::default()
        }
    }

    #[test]
    fn named_snapshots_preserve_sources_after_projection_and_skip_nonparticipants() {
        let mut t = Topology {
            monitors: vec![screen("main", 0, 144), screen("other", -1080, 96)],
        };
        let mut original = Layouts::default();
        let r = Rect {
            x: 1531,
            y: 550,
            w: 389,
            h: 313,
        };
        let remote = Rect { y: -980, ..r };
        assert!(original.commit(&t, 1, r, true));
        assert!(original.commit(&t, 2, remote, true));
        let snapshot = original.snapshot([1, 2, 3].into_iter());
        assert!(snapshot.validate());
        t.monitors.pop();
        t.monitors[0].dpi = 96;
        let mut live = original.clone();
        let moved = Rect { x: 18, y: 28, ..r };
        for id in 1..=4 {
            assert!(live.commit(&t, id, moved, true));
        }
        // Offline snapshot row 2 and subsequently created row 4 stay put.
        assert_eq!(live.restore_snapshot(&t, &snapshot, 1..=4), 2);
        assert!(live.resolve(&t, 3).is_none());
        for id in [2, 4] {
            assert_eq!(live.resolve(&t, id).unwrap().rect, moved);
        }
        assert_eq!(
            live.resolve(&t, 1).unwrap().rect,
            original.resolve(&t, 1).unwrap().rect
        );
        t.monitors[0].dpi = 144;
        assert_eq!(live.resolve(&t, 1).unwrap().rect, r);
        assert!(live.validate());
    }

    #[test]
    fn legacy_snapshots_visibility_and_history_retain_the_correct_folded_drop() {
        let topo = Topology {
            monitors: vec![screen("top", -1080, 96), screen("bottom", 0, 144)],
        };
        let source = Rect {
            x: 210,
            y: -700,
            w: 300,
            h: 280,
        };
        let mut old = Layouts::default();
        assert!(old.commit(&topo, 4, source, true));
        let legacy = serde_json::to_string(&old).unwrap();
        assert!(!legacy.contains("folded"));
        let mut layouts: Layouts = serde_json::from_str(&legacy).unwrap();
        assert_eq!(layouts, old);
        assert_eq!(layouts.folded_top(&topo, 4, 42), None);

        let drop = Rect { y: -48, ..source };
        assert_eq!(topo.target(drop, None).id, "bottom");
        assert!(layouts.commit_folded(&topo, 4, drop, true, 42));
        layouts.finish_edit(&topo, &old, [4].into_iter());
        assert!(layouts.validate());
        assert_eq!(layouts.version_count(&topo), 2);
        let expanded = layouts.resolve(&topo, 4).unwrap();
        assert_eq!(expanded.monitor_id, "top");
        assert_eq!(expanded.rect, Rect { y: -280, ..source });
        assert_eq!(layouts.folded_top(&topo, 4, 42), Some(-48));
        assert!(!layouts.commit_folded(&topo, 4, drop, true, 42));
        assert!(layouts.set_visible(&topo, 4, false));
        assert!(!layouts.resolve(&topo, 4).unwrap().visible);
        assert_eq!(layouts.folded_top(&topo, 4, 42), Some(-48));
        let snapshot = serde_json::to_vec(&layouts).unwrap();
        layouts = serde_json::from_slice(&snapshot).unwrap();
        assert!(layouts.restore_previous(&topo, 1));
        assert_eq!(layouts.resolve(&topo, 4), Some(expanded));
        assert!(layouts.commit(&topo, 4, source, true));
        assert_eq!(layouts.folded_top(&topo, 4, 42), None);
        assert!(layouts.restore_previous(&topo, 1));
        assert_eq!(layouts.folded_top(&topo, 4, 42), Some(-48));
        layouts.remap(&BTreeMap::from([(4, 10)]));
        assert_eq!(layouts.folded_top(&topo, 10, 42), Some(-48));
        assert!(layouts.validate());
    }

    #[test]
    fn folded_projection_respects_dpi_taskbar_parking_and_invalid_titles() {
        let topo = Topology {
            monitors: vec![screen("top", -1080, 96), screen("bottom", 0, 144)],
        };
        let mut layouts = Layouts::default();
        let drop = Rect {
            x: 210,
            y: -48,
            w: 300,
            h: 280,
        };
        for height in [0, -1, 281] {
            assert!(!layouts.commit_folded(&topo, 4, drop, true, height));
        }
        assert!(layouts.commit_folded(&topo, 4, drop, true, 42));
        let saved = layouts.clone();
        let mut fallback = screen("protected-0", 0, 192);
        // Use the original placement's 6px bottom margin even though the
        // surviving GDI view supplies no persistent display identifier.
        let on_screen = layouts
            .project_onto(&topo, 4, &fallback, (206, 112), Some(84))
            .unwrap();
        assert_eq!(on_screen.y, 1080 - 12 - 84);
        assert_eq!((on_screen.w, on_screen.h), (600, 560));
        fallback.dpi = 0;
        assert_eq!(
            layouts.project_onto(&topo, 4, &fallback, (206, 112), None),
            None
        );
        assert_eq!(layouts, saved);
        let mut projected = topo.clone();
        projected.monitors[0].work.h -= 40;
        projected.monitors[0].dpi = 192;
        // End anchor scales the original six-pixel margin with DPI.
        assert_eq!(layouts.folded_top(&projected, 4, 84), Some(-40 - 12 - 84));
        projected.monitors.remove(0);
        assert!(layouts.resolve(&projected, 4).unwrap().parked);
        assert_eq!(layouts.folded_top(&projected, 4, 63), Some(1080 - 9 - 63));
        assert_eq!(layouts.folded_top(&topo, 4, 42), Some(-48));
        assert_eq!(layouts, saved);
        for header in [
            Header { y: -42, h: 43 },
            Header { y: -47, h: 0 },
            Header { y: -280, h: 42 },
        ] {
            layouts
                .profiles
                .get_mut(&topo.key())
                .unwrap()
                .current
                .get_mut(&4)
                .unwrap()
                .folded = Some(header);
            assert!(!layouts.validate());
        }
    }
}
