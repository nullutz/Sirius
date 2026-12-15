//! Immutable receipts, sealed to the local user's DPAPI profile. Publish only
//! after a full write and flush, using a no-replace rename in a pinned directory.
use super::*;
use serde::de::DeserializeOwned;
use std::{
    fs::File,
    io::{Read, Write},
    ptr,
};
use windows_sys::Win32::{Foundation::LocalFree, Security::Cryptography::*};

pub(super) fn nonce() -> Result<String> {
    let mut data = [0u8; 16];
    if unsafe {
        BCryptGenRandom(
            ptr::null_mut(),
            data.as_mut_ptr(),
            16,
            BCRYPT_USE_SYSTEM_PREFERRED_RNG,
        )
    } < 0
    {
        return Err(tr("无法分配安全事务编号").into());
    }
    Ok(format!("{:032x}", u128::from_le_bytes(data)))
}
fn valid_id(s: &str) -> bool {
    s.len() == 32
        && s.bytes()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
}

fn seal(mut bytes: Vec<u8>, encrypt: bool) -> Result<Vec<u8>> {
    let blob = CRYPT_INTEGER_BLOB {
        cbData: bytes.len() as u32,
        pbData: bytes.as_mut_ptr(),
    };
    let mut out = CRYPT_INTEGER_BLOB::default();
    unsafe {
        let ok = if encrypt {
            CryptProtectData(
                &blob,
                ptr::null(),
                ptr::null(),
                ptr::null(),
                ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        } else {
            CryptUnprotectData(
                &blob,
                ptr::null_mut(),
                ptr::null(),
                ptr::null(),
                ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        };
        if ok == 0 {
            return Err(tr("文件事务日志保护或完整性校验失败").into());
        }
        let result = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_owned();
        LocalFree(out.pbData.cast());
        Ok(result)
    }
}

const MAX_RECORD: u64 = 32 * 1024 * 1024;
pub(super) struct Journal {
    _lock: File,
    pub dir: Directory,
}
struct Completed {
    plan: Plan,
    targets: Vec<(usize, Identity)>,
}
#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
pub(super) struct CopyReceipt {
    pub token: String,
    pub identity: Identity,
}
impl CopyReceipt {
    pub fn name(&self) -> String {
        format!("{PREFIX}{}.part", self.token)
    }
}
impl Journal {
    /// A repair never creates a log directory, lock file, receipt or plan.
    pub fn read_only(path: &Path) -> Result<Option<Self>> {
        validate(path)?;
        match std::fs::symlink_metadata(path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.to_string()),
            Ok(_) => {}
        }
        let dir = Directory::open(path, false)?;
        let lock_name = format!("{PREFIX}exclusive.lock");
        if !dir.exists(&lock_name)? {
            for entry in std::fs::read_dir(path).map_err(|e| e.to_string())? {
                let entry = entry.map_err(|e| e.to_string())?;
                if entry
                    .file_name()
                    .to_str()
                    .is_some_and(|s| s.starts_with(PREFIX) && s.ends_with(".done"))
                {
                    return Err(tr("文件事务日志缺少锁文件，请检查日志目录").into());
                }
            }
            return Ok(None);
        }
        let lock = dir
            .file(&lock_name, Mode::Destination)
            .map_err(|e| tf!("文件操作日志忙或不可用（{e}）"))?;
        Ok(Some(Self { _lock: lock, dir }))
    }

    pub fn open(path: &Path) -> Result<Self> {
        let dir = Directory::open(path, true)?;
        let lock = dir
            .file(&format!("{PREFIX}exclusive.lock"), Mode::Lock)
            .map_err(|e| tf!("文件操作日志忙或不可用（{e}）"))?;
        Ok(Self { _lock: lock, dir })
    }
    fn write(&self, name: &str, record: &impl Serialize) -> Result<()> {
        let raw = serde_json::to_vec(&(name, record)).map_err(|e| e.to_string())?;
        let sealed = seal(raw, true)?;
        if sealed.len() as u64 > MAX_RECORD {
            return Err(tr("事务记录过大").into());
        }
        let mut tmp = self
            .dir
            .file(&format!("{PREFIX}{}.tmp", nonce()?), Mode::New)?;
        tmp.write_all(&sealed)
            .and_then(|()| tmp.sync_all())
            .map_err(|e| e.to_string())?;
        self.dir.rename(&tmp, name)?;
        tmp.sync_all().map_err(|e| e.to_string())
    }
    fn read<T: DeserializeOwned>(&self, name: &str) -> Result<T> {
        let file = self.dir.file(name, Mode::Read)?;
        let mut bytes = Vec::new();
        file.take(MAX_RECORD + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        if bytes.is_empty() || bytes.len() as u64 > MAX_RECORD {
            return Err(tr("事务记录长度无效").into());
        }
        let data = seal(bytes, false)?;
        let (actual, value): (String, T) =
            serde_json::from_slice(&data).map_err(|_| tr("文件事务日志格式无效"))?;
        if actual != name {
            return Err(tr("文件事务编号与内容不匹配").into());
        }
        Ok(value)
    }
    fn plan(&self, id: &str) -> Result<Plan> {
        let plan: Plan = self.read(&format!("{PREFIX}{id}.plan"))?;
        if plan.version != 1
            || plan.id != id
            || !valid_id(id)
            || plan.items.is_empty()
            || plan.items.len() > LIMIT
        {
            return Err(tr("文件事务版本、编号或数量无效").into());
        }
        let mut identities = HashSet::new();
        for i in &plan.items {
            validate(&i.source)?;
            validate(&i.target)?;
            if !identities.insert(i.stamp.id) {
                return Err(tr("文件事务存在重复源").into());
            }
        }
        Ok(plan)
    }
    fn finished(&self, id: &str) -> Result<bool> {
        let name = format!("{PREFIX}{id}.done");
        if !self.dir.exists(&name)? {
            return Ok(false);
        }
        self.completed_plan(id)?;
        Ok(true)
    }
    // Both recovery and pin repair must agree about what counts as a
    // completed transaction. DPAPI authenticates each file in isolation,
    // not the relationship between a receipt and its plan.
    fn completed_plan(&self, id: &str) -> Result<Completed> {
        let r: Report = self.read(&format!("{PREFIX}{id}.done"))?;
        if r.id != id || r.cancelled || r.moved.saturating_add(r.skipped) > LIMIT {
            return Err(tr("无效的文件事务完成记录").into());
        }
        let plan = self.plan(id)?;
        let skipped = plan.items.iter().filter(|i| i.skipped).count();
        if r.skipped != skipped || r.moved != plan.items.len() - skipped {
            return Err(tf!("事务 {id} 的完成记录与文件移动计划不一致"));
        }
        let mut targets = Vec::with_capacity(r.moved);
        for (index, item) in plan.items.iter().enumerate() {
            if item.skipped {
                continue;
            }
            let target = if item.cross_volume {
                self.copy(id, index)?
                    .ok_or_else(|| tf!("已完成的跨卷事务 {id} 第 {} 项缺少复制凭据", index + 1))?
                    .identity
            } else {
                item.stamp.id
            };
            if !item.stamp.id.valid_on(item.source_dir) || !target.valid_on(item.target_dir) {
                return Err(tr("文件移动日志中的身份信息无效").into());
            }
            targets.push((index, target));
        }
        Ok(Completed { plan, targets })
    }

    // Process one sealed plan at a time. Never materialize a full history
    // containing file names and digests in memory.
    pub fn completed(
        &self,
        path: &Path,
        mut visit: impl FnMut(&Item, Identity) -> Result<()>,
    ) -> Result<()> {
        let mut count = 0;
        let mut items = 0;
        for entry in std::fs::read_dir(path).map_err(|e| e.to_string())? {
            let filename = entry.map_err(|e| e.to_string())?.file_name();
            let Some(id) = filename
                .to_str()
                .and_then(|s| s.strip_prefix(PREFIX))
                .and_then(|s| s.strip_suffix(".done"))
            else {
                continue;
            };
            if !valid_id(id) {
                return Err(tr("文件事务完成记录编号无效").into());
            }
            count += 1;
            if count > 4096 {
                return Err(tr("完成记录超过 4096 笔，已停止核对，请手动重新定位").into());
            }
            let Completed { plan, targets } = self.completed_plan(id)?;
            items += plan.items.len();
            if items > 100_000 {
                return Err(tr("历史文件条目超过 10 万项，已停止核对，请手动重新定位").into());
            }
            for (index, target) in targets {
                visit(&plan.items[index], target)?;
            }
        }
        Ok(())
    }
    pub fn pending(&self, path: &Path) -> Result<Vec<Preview>> {
        let mut plans = Vec::new();
        let mut path_bytes = 0;
        let mut items = 0;
        for entry in std::fs::read_dir(path).map_err(|e| e.to_string())? {
            let filename = entry.map_err(|e| e.to_string())?.file_name();
            let Some(log_name) = filename.to_str().and_then(|s| s.strip_prefix(PREFIX)) else {
                continue;
            };
            let sidecar = if let Some(copy) = log_name.strip_suffix(".copy") {
                let (id, index) = copy.split_once('-').ok_or(tr("复制凭据名称无效"))?;
                if !index
                    .parse::<usize>()
                    .is_ok_and(|i| i < LIMIT && i.to_string() == index)
                {
                    return Err(tr("复制凭据项目编号无效").into());
                }
                Some(id)
            } else {
                log_name.strip_suffix(".done")
            };
            if let Some(id) = sidecar
                && (!valid_id(id) || !self.dir.exists(&format!("{PREFIX}{id}.plan"))?)
            {
                return Err(tr("回执或复制凭据缺少对应的文件移动计划，请检查日志目录").into());
            }
            let Some(id) = log_name.strip_suffix(".plan") else {
                continue;
            };
            if !valid_id(id) {
                return Err(tr("文件事务日志编号无效").into());
            }
            if !self.finished(id)? {
                let plan = self.plan(id)?;
                items += plan.items.len();
                for item in &plan.items {
                    path_bytes += item.source.as_os_str().len() + item.target.as_os_str().len();
                }
                if plans.len() >= 4096 || items > 100_000 || path_bytes > 16 * 1024 * 1024 {
                    return Err(tr("待恢复的文件事务过多，已停止读取，请检查日志目录").into());
                }
                plans.push(Preview {
                    plan,
                    recovery: true,
                });
            }
        }
        plans.sort_by(|a, b| a.id().cmp(b.id()));
        Ok(plans)
    }
    pub fn begin(&self, preview: &Preview) -> Result<()> {
        let id = preview.id();
        if self.finished(id)? {
            return Err(tr("文件事务已完成，请勿重复执行").into());
        }
        if preview.recovery {
            if self.plan(id)? != preview.plan {
                return Err(tr("文件事务日志已改变").into());
            }
        } else {
            self.write(&format!("{PREFIX}{id}.plan"), &preview.plan)?;
        }
        Ok(())
    }
    pub fn copy(&self, id: &str, index: usize) -> Result<Option<CopyReceipt>> {
        let name = format!("{PREFIX}{id}-{index}.copy");
        if !self.dir.exists(&name)? {
            return Ok(None);
        }
        let receipt: CopyReceipt = self.read(&name)?;
        if !valid_id(&receipt.token) {
            return Err(tr("临时文件凭据无效").into());
        }
        Ok(Some(receipt))
    }
    pub fn started_copy(&self, id: &str, index: usize, receipt: &CopyReceipt) -> Result<()> {
        self.write(&format!("{PREFIX}{id}-{index}.copy"), receipt)
    }
    pub fn finish(&self, report: &Report) -> Result<()> {
        self.write(&format!("{PREFIX}{}.done", report.id), report)
    }
}
