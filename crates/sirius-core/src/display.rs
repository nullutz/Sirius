use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub fn valid(self) -> bool {
        const LIMIT: i32 = 1 << 20;
        (-LIMIT..=LIMIT).contains(&self.x)
            && (-LIMIT..=LIMIT).contains(&self.y)
            && (1..=LIMIT).contains(&self.w)
            && (1..=LIMIT).contains(&self.h)
    }

    pub fn right(self) -> i32 {
        self.x.saturating_add(self.w)
    }
    pub fn bottom(self) -> i32 {
        self.y.saturating_add(self.h)
    }

    fn area(self, other: Self) -> i64 {
        let w = self
            .right()
            .min(other.right())
            .saturating_sub(self.x.max(other.x));
        let h = self
            .bottom()
            .min(other.bottom())
            .saturating_sub(self.y.max(other.y));
        i64::from(w.max(0)) * i64::from(h.max(0))
    }

    pub fn clamped(self, work: Self) -> Self {
        if !work.valid() {
            return self;
        }
        let w = self.w.clamp(1, work.w);
        let h = self.h.clamp(1, work.h);
        Self {
            x: self.x.clamp(work.x, work.right() - w),
            y: self.y.clamp(work.y, work.bottom() - h),
            w,
            h,
        }
    }

    /// Snap the two axes independently, using the closest edge within the threshold.
    pub fn snapped(self, work: Self, others: &[Self], distance: i32) -> Self {
        let mut r = self.clamped(work);
        if !work.valid() || distance <= 0 {
            return r;
        }
        let mut dx = None;
        let mut dy = None;
        let choose = |best: &mut Option<i32>, v: i32| {
            if v.abs() <= distance && best.is_none_or(|n| v.abs() < n.abs()) {
                *best = Some(v);
            }
        };
        choose(&mut dx, work.x - r.x);
        choose(&mut dx, work.right() - r.right());
        choose(&mut dy, work.y - r.y);
        choose(&mut dy, work.bottom() - r.bottom());
        for p in others.iter().filter(|p| p.valid()) {
            for x in [p.x, p.right()] {
                choose(&mut dx, x - r.x);
                choose(&mut dx, x - r.right());
            }
            for y in [p.y, p.bottom()] {
                choose(&mut dy, y - r.y);
                choose(&mut dy, y - r.bottom());
            }
        }
        r.x += dx.unwrap_or(0);
        r.y += dy.unwrap_or(0);
        r.clamped(work)
    }
}

/// One physical target. Cloned targets occupy the same desktop rectangle.
/// Path, adapter and output are transient hints, never profile identifiers.
#[derive(Clone, Default, Debug, PartialEq)]
pub struct Monitor {
    pub id: String,
    pub name: String,
    pub model: String,
    pub path: String,
    pub serial: String,
    /// Transient evidence only. A conflicting sample may still be listed
    /// for explicit binding, but cannot be matched automatically.
    pub identity_conflict: bool,
    /// Old releases treated these manufacturer placeholders as serials.
    pub legacy_placeholder: Option<&'static str>,
    pub size_cm: (u8, u8),
    pub bounds: Rect,
    pub work: Rect,
    pub dpi: u32,
    pub hz: f64,
    pub primary: bool,
    pub adapter: i64,
    pub output: u32,
}

pub(crate) fn valid_id(id: &str) -> bool {
    (1..=96).contains(&id.len())
        && !id.starts_with("protected-")
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
}

#[derive(Clone, Default, Debug, PartialEq)]
pub struct Topology {
    pub monitors: Vec<Monitor>,
}

impl Topology {
    pub fn valid(&self) -> bool {
        let mut ids = BTreeSet::new();
        let mut paths = BTreeSet::new();
        let Some(p) = self.monitors.iter().find(|m| m.primary) else {
            return false;
        };
        self.monitors.len() <= 128
            && self.monitors.iter().enumerate().all(|(index,m)| {
                valid_id(&m.id)
                    && m.name.len() <= 512
                    && m.model.len() <= 512
                    && ids.insert(&m.id)
                    && (m.path.trim().is_empty() || paths.insert(m.path.trim().to_ascii_uppercase()))
                    && m.bounds.valid()
                    && m.work.valid()
                    && m.work.clamped(m.bounds) == m.work
                    && (24..=1536).contains(&m.dpi)
                    && (1.0..=4000.0).contains(&m.hz)
                    && (!m.primary || m.bounds == p.bounds)
                    // A clone group shares one logical desktop source. A
                    // transiently mismatched work area must not become a key.
                    && self.monitors[..index].iter().all(|other| {
                        other.bounds != m.bounds || (other.work == m.work
                            && other.primary == m.primary && other.dpi == m.dpi)
                    })
            })
    }

    /// Call on a validated sample (including the protected fallback).
    pub fn primary(&self) -> &Monitor {
        self.monitors
            .iter()
            .find(|m| m.primary)
            .unwrap_or_else(|| &self.monitors[0])
    }

    pub fn target(&self, rect: Rect, prev: Option<&str>) -> &Monitor {
        self.monitors
            .iter()
            .max_by_key(|m| (rect.area(m.bounds), Some(m.id.as_str()) == prev, m.primary))
            .expect("target requires a non-empty topology")
    }

    /// Canonical ordering only uses physical identity and clone relationships.
    pub fn key(&self) -> String {
        let mut groups = std::collections::BTreeMap::new();
        for m in &self.monitors {
            let b = m.bounds;
            groups
                .entry((b.x, b.y, b.w, b.h))
                .or_insert_with(Vec::new)
                .push(m.id.as_str());
        }
        let mut ids = groups
            .into_values()
            .map(|mut g| {
                g.sort_unstable();
                g.join("+")
            })
            .collect::<Vec<_>>();
        ids.sort_unstable();
        ids.join(",")
    }
}
