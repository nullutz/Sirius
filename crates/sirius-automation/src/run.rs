use super::*;
use journal::{CopyReceipt, Journal};
#[cfg(test)]
thread_local! {
    pub(super) static AT_COMMIT: std::cell::Cell<Option<Box<dyn FnOnce()>>> = const { std::cell::Cell::new(None) };
}
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom, Write},
};

struct Locked {
    _origin: Directory,
    destination: Directory,
    source: Option<File>,
    copy: Option<CopyReceipt>,
    staging: Option<(File, u64)>,
    published: Option<File>,
}

fn prepare(
    log: &Journal,
    grants: &[Grant],
    preview: &Preview,
    index: usize,
    item: &Item,
) -> Result<Locked> {
    let origin = parent(grants, &item.source)?;
    let destination = parent(grants, &item.target)?;
    if origin.id() != item.source_dir
        || destination.id() != item.target_dir
        || (origin.volume != destination.volume) != item.cross_volume
    {
        return Err(tr("源目录、目标目录或所在卷已改变").into());
    }
    if [&origin, &destination]
        .iter()
        .any(|d| d.ids.contains(&log.dir.id()))
    {
        return Err(tr("文件事务日志目录不能参与移动").into());
    }
    let copy = if item.cross_volume && preview.recovery {
        log.copy(preview.id(), index)?
    } else {
        None
    };
    let mut source_present = true;
    let published = if destination.exists(name(&item.target))? {
        if !preview.recovery {
            return Err(tr("预览后目标已被占用").into());
        }
        source_present = origin.exists(name(&item.source))?;
        // A recovered cross-volume target can have reached its final name
        // just before the process died, without the post-rename flush.
        let mode = if item.cross_volume && source_present {
            Mode::Published
        } else {
            Mode::Destination
        };
        let file = destination.file(name(&item.target), mode)?;
        let expected = if item.cross_volume {
            native::simple_stream(&file)?;
            copy.as_ref()
                .ok_or(tr("目标缺少本事务的复制凭据"))?
                .identity
        } else {
            item.stamp.id
        };
        verify(&file, expected, &item.stamp)?;
        Some(file)
    } else {
        None
    };
    let staging = if let Some(receipt) = &copy {
        let tmp = receipt.name();
        if published.is_some() {
            if destination.exists(&tmp)? {
                return Err(tr("目标和临时文件同时存在，请人工检查").into());
            }
            None
        } else {
            let file = destination.file(&tmp, Mode::Stage)?;
            if native::identity(&file)? != receipt.identity {
                return Err(tr("临时文件已被替换").into());
            }
            native::simple_stream(&file)?;
            Some(file)
        }
    } else {
        None
    };
    let source = if !source_present {
        None
    } else {
        if published.is_some() && !item.cross_volume {
            return Err(tr("原位置已有新文件，请人工检查").into());
        }
        let file = origin.file(name(&item.source), Mode::Source)?;
        if item.cross_volume {
            native::simple_stream(&file)?;
        }
        if native::stamp(&file)? != item.stamp {
            return Err(tr("源文件已改变，请重新预览").into());
        }
        Some(file)
    };
    let staging = if let Some(stage) = staging {
        let file = source.as_ref().ok_or(tr("缺少续传源文件"))?;
        let offset = verify_prefix(file, &stage)?;
        Some((stage, offset))
    } else {
        None
    };
    Ok(Locked {
        _origin: origin,
        destination,
        source,
        copy,
        staging,
        published,
    })
}

fn verify(file: &File, identity: Identity, expected: &Stamp) -> Result<Stamp> {
    let actual = native::stamp(file)?;
    if actual.id != identity || !actual.matches_bytes(expected) {
        return Err(tr("目标文件标识或内容不一致，已停止操作").into());
    }
    Ok(actual)
}

/// Check every interrupted copy before moving even the first item in the
/// batch. Both handles stay exclusive until publication and source retirement.
pub(super) fn verify_prefix(mut src: &File, mut stage: &File) -> Result<u64> {
    let offset = stage.metadata().map_err(|e| e.to_string())?.len();
    if offset > src.metadata().map_err(|e| e.to_string())?.len() {
        return Err(tr("已有临时文件长于源文件，拒绝续传").into());
    }
    let mut prefix = offset;
    let mut left = vec![0u8; 128 * 1024];
    let mut right = vec![0u8; left.len()];
    src.rewind()
        .and_then(|()| stage.rewind())
        .map_err(|e| e.to_string())?;
    while prefix > 0 {
        let len = prefix.min(left.len() as u64) as usize;
        src.read_exact(&mut left[..len])
            .and_then(|()| stage.read_exact(&mut right[..len]))
            .map_err(|_| tr("已有临时文件长度或内容不一致"))?;
        if left[..len] != right[..len] {
            return Err(tr("临时文件内容已改变，拒绝续传").into());
        }
        prefix -= len as u64;
    }
    Ok(offset)
}

pub(super) fn append(mut src: &File, mut stage: &File, offset: u64) -> Result<()> {
    // Never truncate, and never overwrite a prefix that changed after
    // preflight. The full output digest is checked again before publishing.
    if stage.seek(SeekFrom::End(0)).map_err(|e| e.to_string())? != offset {
        return Err(tr("临时文件长度已改变，拒绝续传").into());
    }
    src.seek(SeekFrom::Start(offset))
        .map_err(|e| e.to_string())?;
    let mut left = vec![0u8; 128 * 1024];
    loop {
        let len = src.read(&mut left).map_err(|e| e.to_string())?;
        if len == 0 {
            break;
        }
        stage.write_all(&left[..len]).map_err(|e| e.to_string())?;
    }
    native::copy_times(src, stage)?;
    stage.sync_all().map_err(|e| e.to_string())
}

fn perform(
    log: &Journal,
    id: &str,
    index: usize,
    item: &Item,
    locked: Locked,
) -> Result<Relocation> {
    let Locked {
        _origin,
        destination,
        source,
        copy,
        staging,
        published,
    } = locked;
    let relocation = |old: Identity, target: &File| -> Result<Relocation> {
        Ok(Relocation {
            source: item.source.clone(),
            target: item.target.clone(),
            old_id: old.index_id(),
            new_id: native::identity(target)?.index_id(),
        })
    };
    let Some(source) = source else {
        // Recovery after source retirement. The original handle ID was
        // authenticated by the plan. prepare verified and locked the exact
        // published file, including its ID, digest and destination directory.
        return relocation(
            item.stamp.id,
            published.as_ref().ok_or(tr("缺少已核实的目标文件"))?,
        );
    };
    let original = item.stamp.id;
    if !item.cross_volume {
        #[cfg(test)]
        if let Some(intervene) = AT_COMMIT.take() {
            intervene();
        }
        item.stamp.check_metadata(&source)?;
        destination.rename(&source, name(&item.target))?;
        return relocation(original, &source);
    }
    item.stamp.check_metadata(&source)?;
    // Only this transaction's output, proven by a separately sealed file ID,
    // can justify retiring the source after a crash.
    let (target, expected) = if let Some(target) = published {
        (target, copy.ok_or(tr("缺少跨卷凭据"))?.identity)
    } else {
        let (stage, offset, receipt) =
            if let (Some((file, offset)), Some(receipt)) = (staging, copy) {
                (file, offset, receipt)
            } else {
                let token = journal::nonce()?;
                let stage = destination.file(&format!("{PREFIX}{token}.part"), Mode::New)?;
                let receipt = CopyReceipt {
                    token,
                    identity: native::identity(&stage)?,
                };
                log.started_copy(id, index, &receipt)?;
                (stage, 0, receipt)
            };
        append(&source, &stage, offset)?;
        verify(&stage, receipt.identity, &item.stamp)?;
        native::simple_stream(&stage)?;
        native::simple_stream(&source)?;
        destination.rename(&stage, name(&item.target))?;
        (stage, receipt.identity)
    };
    // Both handles remain exclusive through closing the original. The private
    // retire operation is unreachable for a same-volume rename or an unproven copy.
    target
        .sync_all()
        .map_err(|e| tf!("目标文件未确认写入，已保留原件（{e}）"))?;
    native::simple_stream(&source)?;
    native::simple_stream(&target)?;
    if native::stamp(&source)? != item.stamp {
        return Err(tr("复制期间源文件已改变，已保留原件").into());
    }
    let published = verify(&target, expected, &item.stamp)?;
    #[cfg(test)]
    if let Some(intervene) = AT_COMMIT.take() {
        intervene();
    }
    let moved = relocation(original, &target)?;
    native::retire(source, &item.stamp, &target, &published)?;
    drop(target);
    Ok(moved)
}

pub(super) fn execute(log_dir: &Path, grants: &[Grant], preview: Preview) -> Result<Report> {
    let id = preview.id();
    let log = Journal::open(log_dir)?;
    let mut locked = Vec::new();
    for (index, item) in preview.plan.items.iter().enumerate() {
        if !item.skipped {
            let files = prepare(&log, grants, &preview, index, item)
                .map_err(|e| tf!("第 {} 项复核失败，未执行本次移动。{e}", index + 1))?;
            locked.push((index, files));
        }
    }
    log.begin(&preview)?;
    let mut report = Report {
        id: id.to_owned(),
        moved: locked.len(),
        skipped: preview.plan.items.len() - locked.len(),
        cancelled: false,
        relocations: Vec::with_capacity(locked.len()),
    };
    for (index, files) in locked {
        let moved = perform(&log, id, index, &preview.plan.items[index], files).map_err(|e| {
            tf!(
                "事务 {id} 在第 {} 项中断，已保留日志，请核对后恢复。{e}",
                index + 1
            )
        })?;
        report.relocations.push(moved);
    }
    log.finish(&report)
        .map_err(|e| tf!("文件操作已执行，事务 {id} 完成记录未确认。请复核恢复记录。{e}"))?;
    Ok(report)
}
