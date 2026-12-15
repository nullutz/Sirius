//! Consent-gated, journalled file moves on local Windows volumes.
//! Public previews are intentionally single-use and cannot be deserialized.
use serde::{Deserialize, Serialize};
use sirius_i18n::{t as tr, tf};
use std::path::{Path, PathBuf};

type Result<T> = std::result::Result<T, String>;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MoveRequest {
    pub source: PathBuf,
    pub target: PathBuf,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum Conflict {
    Abort,
    Skip,
    Rename,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Report {
    pub id: String,
    pub moved: usize,
    pub skipped: usize,
    pub cancelled: bool,
    /// In-process pin updates only. Omitted from both the completion receipt
    /// and the response returned to external clients.
    #[serde(skip)]
    pub relocations: Vec<Relocation>,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Relocation {
    pub source: PathBuf,
    pub target: PathBuf,
    pub old_id: String,
    pub new_id: String,
}

impl std::fmt::Debug for Relocation {
    fn fmt(&self, fmt: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        fmt.debug_struct("Relocation").finish_non_exhaustive()
    }
}

mod dpapi;
mod journal;
mod native;
mod repair;
mod run;

pub use dpapi::{protect_local_preferences, unprotect_local_preferences};
pub use repair::completed_relocations;

use native::{Directory, Identity, Mode, Stamp};
use std::collections::HashSet;

const PREFIX: &str = ".sirius-move-";
const LIMIT: usize = 100;

fn leaf(name: &str) -> bool {
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    let device = matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$" | "CLOCK$"
    ) || ["COM", "LPT"].iter().any(|s| {
        stem.strip_prefix(s).is_some_and(|n| {
            matches!(
                n,
                "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
    });
    !device && !name.is_empty() && !name.ends_with(['.',' ']) && name.encode_utf16().count()<=255
        && !name.chars().any(|c| c.is_control() || matches!(c,
            '\\'|'/'|':'|'*'|'?'|'"'|'<'|'>'|'|'|'\u{061c}'|'\u{200e}'|'\u{200f}'|'\u{2028}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
}

// Validate the literal string before Path::components can normalize "." or "//".
fn validate(path: &Path) -> Result<&str> {
    let raw = path.to_str().ok_or(tr("无效的文件名编码"))?;
    let bytes = raw.as_bytes();
    if bytes.len() < 4
        || !bytes[0].is_ascii_alphabetic()
        || bytes[1..3] != *b":\\"
        || raw.encode_utf16().count() > 32700
        || raw[3..]
            .split('\\')
            .any(|n| !leaf(n) || n.to_ascii_lowercase().starts_with(PREFIX))
    {
        return Err(tr(
            "仅允许本地盘符下的规范绝对路径，禁止根目录、特殊设备、隐藏数据流及保留名称",
        )
        .into());
    }
    Ok(raw)
}
fn name(path: &Path) -> &str {
    path.file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default()
}

/// Issue only after a trusted local directory picker. Store with machine-local
/// permissions, never in a workspace export or an automation request.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Grant {
    path: PathBuf,
    root: Identity,
    volume: String,
}
/// Keeps the granted directory and each ancestor open without delete
/// sharing. Hold this guard through the external application's creation.
#[must_use]
pub struct DirectoryLock {
    _directory: Directory,
}
impl Grant {
    pub fn pin(&self) -> Result<DirectoryLock> {
        let dir = Directory::open(&self.path, false)?;
        if self.volume != dir.volume || self.root != dir.id() {
            return Err(tr("授权目录已更改，请重新选择目录").into());
        }
        Ok(DirectoryLock { _directory: dir })
    }
    pub fn authorize(path: &Path) -> Result<Self> {
        let dir = Directory::open(path, false)?;
        Ok(Self {
            path: path.into(),
            root: dir.id(),
            volume: dir.volume,
        })
    }
    pub fn path(&self) -> &Path {
        &self.path
    }
}

fn parent(grants: &[Grant], path: &Path) -> Result<Directory> {
    validate(path)?;
    let p = path.parent().ok_or(tr("文件缺少父目录"))?;
    let grant = grants
        .iter()
        .filter(|g| p.starts_with(&g.path))
        .max_by_key(|g| g.path.components().count())
        .ok_or(tr("路径不在已授权目录内"))?;
    let depth = validate(&grant.path)?[3..].split('\\').count();
    let dir = Directory::open(p, false)?;
    if grant.volume != dir.volume || dir.ids.get(depth) != Some(&grant.root) {
        return Err(tr("授权目录已改变，请撤销原授权并重新选择目录").into());
    }
    Ok(dir)
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct Item {
    source: PathBuf,
    target: PathBuf,
    skipped: bool,
    cross_volume: bool,
    source_dir: Identity,
    target_dir: Identity,
    stamp: Stamp,
}
#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
struct Plan {
    version: u32,
    id: String,
    items: Vec<Item>,
}
#[derive(Debug, Serialize)]
pub struct Preview {
    #[serde(flatten)]
    plan: Plan,
    recovery: bool,
}
impl Preview {
    pub fn id(&self) -> &str {
        &self.plan.id
    }
    pub fn redacted(&self) -> serde_json::Value {
        let items = self
            .plan
            .items
            .iter()
            .map(|i| {
                serde_json::json!({
                    "source":name(&i.source),"target":name(&i.target),
                    "skipped":i.skipped,"cross_volume":i.cross_volume
                })
            })
            .collect::<Vec<_>>();
        serde_json::json!({"id":self.id(),"items":items})
    }
    /// For the trusted confirmation surface only. Never return this to an AI client.
    pub fn summary(&self) -> String {
        let n = self.plan.items.iter().filter(|i| !i.skipped).count();
        let mut text = if self.recovery {
            tr("恢复未完成的文件移动，已完成的项目将先核对并跳过。").to_owned()
        } else {
            tr("确认移动以下文件？").to_owned()
        };
        text.push_str(&tf!(
            "\n事务 {}\n共 {} 项，移动 {} 项，跳过 {} 项。",
            self.id(),
            self.plan.items.len(),
            n,
            self.plan.items.len() - n
        ));
        if self.plan.items.iter().any(|i| i.cross_volume && !i.skipped) {
            text.push_str(tr("\n跨卷移动按目标目录继承权限，复制并校验后移除原文件。"));
        }
        text.push_str(tr("\n不会覆盖现有文件。文件移动不属于布局撤销。"));
        for (index, item) in self.plan.items.iter().enumerate() {
            let kind = if item.skipped {
                tr("跳过冲突")
            } else if item.cross_volume {
                tr("跨卷移动")
            } else {
                tr("移动")
            };
            text.push_str(&tf!(
                "\n\n{}. {}（{} 字节）\n{}\n→ {}",
                index + 1,
                kind,
                item.stamp.len,
                item.source.display(),
                item.target.display()
            ));
        }
        text
    }
}

fn numbered(requested: &Path, n: usize) -> Result<PathBuf> {
    let stem = requested
        .file_stem()
        .and_then(|s| s.to_str())
        .ok_or(tr("目标文件名无效"))?;
    let mut suffix = format!(" ({n})");
    if let Some(ext) = requested.extension().and_then(|s| s.to_str()) {
        suffix.push('.');
        suffix.push_str(ext);
    }
    // Respect both limits in validate(). Only shorten the stem. Never split
    // a surrogate pair, change an extension, or silently choose a new name
    // after the user has approved the preview.
    let prefix =
        validate(requested)?.encode_utf16().count() - name(requested).encode_utf16().count();
    let mut available = (32700 - prefix)
        .min(255)
        .saturating_sub(suffix.encode_utf16().count());
    let mut result = String::new();
    for ch in stem.chars() {
        if ch.len_utf16() > available {
            break;
        }
        available -= ch.len_utf16();
        result.push(ch);
    }
    if result.is_empty() {
        return Err(
            tr("路径或扩展名过长，无法保留文件名并追加编号。请选择较短的目标名称。").into(),
        );
    }
    result.push_str(&suffix);
    let candidate = requested.with_file_name(result);
    validate(&candidate)?;
    Ok(candidate)
}

fn destination(
    dir: &Directory,
    requested: &Path,
    taken: &mut HashSet<(Identity, String)>,
    conflict: Conflict,
) -> Result<(PathBuf, bool)> {
    let mut candidate = requested.to_owned();
    for n in 2..=1001 {
        let key = (dir.id(), name(&candidate).to_uppercase());
        if !taken.contains(&key) && !dir.exists(name(&candidate))? {
            taken.insert(key);
            return Ok((candidate, false));
        }
        match conflict {
            Conflict::Abort => return Err(tr("目标已存在或批次内重名，未移动任何文件").into()),
            Conflict::Skip => return Ok((requested.to_owned(), true)),
            Conflict::Rename => candidate = numbered(requested, n)?,
        }
    }
    Err(tr("目标重名过多，请选择其他文件名").into())
}

pub fn preview(grants: &[Grant], requests: &[MoveRequest], conflict: Conflict) -> Result<Preview> {
    if requests.is_empty() || requests.len() > LIMIT {
        return Err(tr("每次文件移动限 1 至 100 项").into());
    }
    let mut items = Vec::new();
    let mut sources = HashSet::new();
    let mut taken = HashSet::new();
    for request in requests {
        let src = parent(grants, &request.source)?;
        let dst = parent(grants, &request.target)?;
        if src.id() == dst.id() && name(&request.source).eq_ignore_ascii_case(name(&request.target))
        {
            return Err(tr("源文件与目标相同").into());
        }
        let file = src.file(name(&request.source), Mode::Read)?;
        let cross_volume = src.volume != dst.volume;
        if cross_volume {
            native::simple_stream(&file)?;
        }
        let stamp = native::stamp(&file)?;
        if !sources.insert(stamp.id) {
            return Err(tr("批次中源文件重复").into());
        }
        let (target, skipped) = destination(&dst, &request.target, &mut taken, conflict)?;
        items.push(Item {
            source: request.source.clone(),
            target,
            skipped,
            cross_volume,
            source_dir: src.id(),
            target_dir: dst.id(),
            stamp,
        });
    }
    Ok(Preview {
        plan: Plan {
            version: 1,
            id: journal::nonce()?,
            items,
        },
        recovery: false,
    })
}

/// Return interrupted operations for local inspection. This never moves a file.
pub fn pending(log_dir: &Path) -> Result<Vec<Preview>> {
    journal::Journal::open(log_dir)?.pending(log_dir)
}

/// Call confirm from a trusted, interactive UI for this preview, including recovery.
/// No grant, path lookup or source digest from the preview is trusted after consent.
pub fn execute(
    log_dir: &Path,
    grants: &[Grant],
    preview: Preview,
    confirm: impl FnOnce(&Preview) -> bool,
) -> Result<Report> {
    if !confirm(&preview) {
        return Ok(Report {
            id: preview.plan.id,
            moved: 0,
            skipped: 0,
            cancelled: true,
            relocations: Vec::new(),
        });
    }
    run::execute(log_dir, grants, preview)
}

#[cfg(test)]
mod tests;
