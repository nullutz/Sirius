use crate::{Monitor, Topology, display::valid_id};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Default, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Registry {
    pub known: BTreeMap<String, Signature>,
    bindings: BTreeMap<String, String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Signature {
    pub name: String,
    model: String,
    serial: String,
    path: String,
    size_cm: (u8, u8),
    // An independent manual slot can describe the same hardware as an
    // automatic slot. Never let it compete with real hardware after unbinding.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    manual_only: bool,
    // A verified friendly-name -> model upgrade retains the existing ID,
    // even though its original digest used a different model string.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    upgraded: bool,
}

fn hash(text: &str) -> String {
    if text.is_empty() {
        return String::new();
    }
    let bytes = Sha256::digest(text.as_bytes());
    format!(
        "{:032x}",
        u128::from_be_bytes(bytes[..16].try_into().expect("16-byte prefix"))
    )
}

fn path_hash(path: &str) -> String {
    hash(&path.trim().to_ascii_uppercase())
}

impl From<&Monitor> for Signature {
    fn from(m: &Monitor) -> Self {
        let model = if m.model.is_empty() {
            m.name.clone()
        } else {
            m.model.clone()
        };
        Self {
            name: m.name.clone(),
            serial: if m.serial.is_empty() || model.is_empty() {
                String::new()
            } else {
                hash(&format!("{model}/{}", m.serial))
            },
            model,
            path: path_hash(&m.path),
            size_cm: m.size_cm,
            manual_only: false,
            upgraded: false,
        }
    }
}

impl Signature {
    fn automatic(&self, id: &str) -> bool {
        // Earlier versions generated user-<timestamp> without the marker.
        !self.manual_only
            && !id
                .strip_prefix("user-")
                .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    }

    fn original_serial<'a>(&'a self, id: &'a str) -> &'a str {
        // Old builds could replace the stored signature while manually bound.
        // An automatically generated serial ID still encodes its original hash.
        if self.upgraded {
            return &self.serial;
        }
        id.strip_prefix("s-")
            .filter(|s| s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit()))
            .unwrap_or(&self.serial)
    }

    fn size_matches(&self, other: &Self) -> bool {
        self.size_cm == (0, 0) || other.size_cm == (0, 0) || self.size_cm == other.size_cm
    }

    fn friendly_serial(m: &Monitor) -> String {
        if m.name.is_empty() || m.serial.is_empty() || m.name == m.model {
            String::new()
        } else {
            hash(&format!("{}/{}", m.name, m.serial))
        }
    }

    fn compatible(&self, other: &Self) -> bool {
        self.model == other.model
            && self.size_matches(other)
            && (self.serial.is_empty() || other.serial.is_empty() || self.serial == other.serial)
    }
}

const AMBIGUOUS: &str = "无法唯一识别显示器。请在设置中确认显示器绑定，原布局已保护。";

impl Registry {
    pub fn valid(&self) -> bool {
        let digest = |s: &str| s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit());
        self.known.iter().all(|(id, s)| {
            valid_id(id)
                && s.name.len() <= 512
                && s.model.len() <= 512
                && (s.path.is_empty() || digest(&s.path))
                && (s.serial.is_empty() || digest(&s.serial))
        }) && self
            .bindings
            .iter()
            .all(|(p, id)| digest(p) && valid_id(id))
            && self.bindings.values().collect::<BTreeSet<_>>().len() == self.bindings.len()
    }

    pub fn bind(&mut self, path: &str, id: &str) -> bool {
        let path = path_hash(path);
        if path.is_empty() {
            return false;
        }
        if id.is_empty() {
            return self.bindings.remove(&path).is_some();
        }
        if !valid_id(id) {
            return false;
        }
        self.bindings.retain(|_, bound| bound != id);
        self.bindings.insert(path, id.to_owned());
        true
    }

    pub fn same_bindings(&self, other: &Self) -> bool {
        self.bindings == other.bindings
    }

    pub fn remember(&mut self, t: &Topology) {
        for m in &t.monitors {
            let mut s = Signature::from(m);
            if self.bindings.get(&s.path) == Some(&m.id) {
                // Keep known evidence unchanged under an explicit override.
                // Edits to this layout must not permanently swap serials.
                s.manual_only = true;
                self.known.entry(m.id.clone()).or_insert(s);
                continue;
            }
            if let Some(k) = self.known.get(&m.id) {
                s.upgraded = k.upgraded
                    || (!k.serial.is_empty()
                        && k.model == m.name
                        && k.serial == Signature::friendly_serial(m)
                        && k.size_matches(&s));
            }
            if let Some(k) = self.known.get(&m.id)
                && k.compatible(&s)
            {
                if s.serial.is_empty() {
                    s.serial.clone_from(&k.serial);
                }
                if s.path.is_empty() {
                    s.path.clone_from(&k.path);
                }
                if s.size_cm == (0, 0) {
                    s.size_cm = k.size_cm;
                }
            }
            self.known.insert(m.id.clone(), s);
        }
    }

    /// Match the whole set in priority order. An early weak match must not
    /// consume an ID that belongs to a later monitor with a stronger match.
    pub fn identify(&self, mut monitors: Vec<Monitor>) -> Result<Topology, String> {
        let signatures: Vec<_> = monitors.iter().map(Signature::from).collect();
        let historic: Vec<_> = monitors.iter().map(Signature::friendly_serial).collect();
        let mut assigned = BTreeSet::new();
        for m in &mut monitors {
            m.id.clear();
        }
        for rank in 0..=3 {
            for (index, m) in monitors.iter_mut().enumerate() {
                if !m.id.is_empty() {
                    continue;
                }
                let s = &signatures[index];
                if rank == 1 {
                    if m.identity_conflict {
                        return Err(sirius_i18n::t("显示器标识与缓存信息不一致。请等待驱动就绪或在设置中手动绑定，原布局已保护。").into());
                    }
                    if let Some(old) =
                        self.upgrade_match(m, s, &historic[index], &historic, &signatures)?
                    {
                        if !assigned.insert(old.clone()) {
                            return Err(sirius_i18n::t(AMBIGUOUS).into());
                        }
                        m.id = old;
                        continue;
                    }
                }
                let compatible = |k: &&Signature| k.compatible(s);
                let candidates = || {
                    self.known.iter().filter(|(id, k)| {
                        k.automatic(id) && !assigned.contains(*id) && compatible(k)
                    })
                };
                let id = match rank {
                    0 => self.bindings.get(&s.path).cloned(),
                    1 if !s.serial.is_empty()
                        && signatures.iter().filter(|k| k.serial == s.serial).count() == 1 =>
                    {
                        let mut same = self
                            .known
                            .iter()
                            .filter(|(id, k)| k.automatic(id) && k.original_serial(id) == s.serial);
                        match (same.next(), same.next()) {
                            (Some((_, k)), None) if k.serial == s.serial && !k.compatible(s) => {
                                return Err(sirius_i18n::t(AMBIGUOUS).into());
                            }
                            (Some((id, _)), None) => Some(id.clone()),
                            (None, _) if candidates().next().is_none() => {
                                Some(format!("s-{}", s.serial))
                            }
                            _ => None,
                        }
                    }
                    2 if !s.path.is_empty() => {
                        let mut same = candidates().filter(|(_, k)| s.path == k.path);
                        match (same.next(), same.next()) {
                            (Some((id, _)), None) => Some(id.clone()),
                            _ => None,
                        }
                    }
                    3 => {
                        let mut known = candidates();
                        match (known.next(), known.next()) {
                            (Some((id, k)), None)
                                if !s.model.is_empty()
                                    // An unrelated port and lost or newly
                                    // appearing serial are not enough to claim
                                    // another monitor's identity by model.
                                    && s.serial.is_empty() == k.serial.is_empty()
                                    && signatures.iter().filter(compatible).count() == 1 =>
                            {
                                Some(id.clone())
                            }
                            (None, _) if !s.path.is_empty() && !s.model.is_empty() => {
                                let key = hash(&format!(
                                    "{}|{:?}|{}|{}",
                                    s.model, s.size_cm, s.serial, s.path
                                ));
                                Some(format!("m-{key}"))
                            }
                            _ => return Err(sirius_i18n::t(AMBIGUOUS).into()),
                        }
                    }
                    _ => None,
                };
                if let Some(id) = id {
                    if !assigned.insert(id.clone()) {
                        return Err(sirius_i18n::t(AMBIGUOUS).into());
                    }
                    m.id = id;
                }
            }
        }
        monitors.sort_by(|a, b| a.id.cmp(&b.id));
        let t = Topology { monitors };
        if t.valid() {
            Ok(t)
        } else {
            Err(sirius_i18n::t("显示器几何信息无效，已保护原布局。").into())
        }
    }

    /// Older drivers sometimes exposed a friendly label in place of a model.
    /// Recover that ID only with unique, corroborated evidence. Never migrate
    /// by a label alone, or treat a generic descriptor as a physical serial.
    fn upgrade_match(
        &self,
        m: &Monitor,
        current: &Signature,
        old: &str,
        historical: &[String],
        active: &[Signature],
    ) -> Result<Option<String>, String> {
        if !current.serial.is_empty()
            && self
                .known
                .iter()
                .any(|(id, k)| k.automatic(id) && k.original_serial(id) == current.serial)
        {
            return Ok(None);
        }
        let mut matched = None;
        for (id, k) in &self.known {
            if !k.automatic(id) || k.serial.is_empty() {
                continue;
            }
            if let Some(text) = m.legacy_placeholder
                && (k.model == current.model || k.model == current.name)
                && k.serial == hash(&format!("{}/{text}", k.model))
            {
                return Err(sirius_i18n::t(AMBIGUOUS).into());
            }
            if !old.is_empty() && k.model == current.name && k.model == k.name && k.serial == old {
                if k.original_serial(id) != old
                    || !k.size_matches(current)
                    || historical.iter().filter(|key| *key == old).count() != 1
                    || active.iter().filter(|s| s.serial == current.serial).count() != 1
                    || matched.is_some()
                {
                    return Err(sirius_i18n::t(AMBIGUOUS).into());
                }
                matched = Some(id.clone());
            }
        }
        Ok(matched)
    }
}
