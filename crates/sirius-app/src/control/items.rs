//! A virtual move changes a pin, never the file. Resolve only against the
//! current workspace's indexed groups. Never interpret a supplied name as a path.
use super::*;
use sirius_index::{Category, Entry, Rules};
use sirius_storage::Validate;
use std::collections::{HashMap, HashSet};

#[cfg(test)]
mod tests;

pub(super) fn is_change(name: &str) -> bool {
    matches!(
        name,
        "move_desktop_items"
            | "reorder_desktop_items"
            | "pin_desktop_items"
            | "unpin_desktop_items"
            | "reset_desktop_items"
    )
}

struct Index {
    live: Arc<Workspace>,
    rows: BTreeMap<Id, Vec<Row>>,
    salt: [u8; 32],
}

struct Outcome {
    data: Value,
    edit: Option<Workspace>,
}

// A shortcut may be referred to by its displayed base name. Keep both matches
// if a literal file or another shortcut has that name.
fn alias(entry: &Entry) -> Option<&str> {
    let (stem, ext) = entry.name.rsplit_once('.')?;
    (!entry.is_dir
        && !stem.is_empty()
        && (ext.eq_ignore_ascii_case("lnk") || ext.eq_ignore_ascii_case("url")))
    .then_some(stem)
}

fn kind(entry: &Entry) -> &'static str {
    if entry.is_dir {
        "folder"
    } else if alias(entry).is_some() {
        "shortcut"
    } else {
        "file"
    }
}

fn group<'a>(live: &'a Workspace, id: &Value, title: &Value) -> Result<Option<&'a Panel>, String> {
    let panel = if let Some(id) = id.as_u64() {
        live.panel(id).ok_or(tr("找不到指定面板"))?
    } else if let Some(title) = title.as_str() {
        // Existing scripts can still use the original built-in names. Never
        // silently select a panel when a localized label collides with a custom name.
        let mut found = live
            .panels
            .iter()
            .filter(|p| p.title == title || p.display_title() == title);
        let panel = found.next().ok_or(tr("找不到指定面板"))?;
        if found.next().is_some() {
            return Err(tr("面板重名，请改用面板 ID").into());
        }
        panel
    } else {
        return Ok(None);
    };
    if !live.group(panel.id) {
        return Err(tr("仅支持内置和虚拟分组，不能整理文件夹镜像或卡片").into());
    }
    Ok(Some(panel))
}

impl Index {
    // A path distinguishes hard links. The file identity (or the index's
    // fallback fingerprint) distinguishes successive occupants of that path.
    fn item_id(&self, entry: &Entry) -> String {
        let mut h = Sha256::new();
        h.update(self.salt);
        h.update(self.live.spaces.id.to_le_bytes());
        h.update(entry.path.as_os_str().as_encoded_bytes());
        h.update([0, u8::from(entry.is_dir), u8::from(entry.id.is_some())]);
        if let Some(id) = &entry.id {
            h.update(id);
        } else {
            h.update(entry.size.to_le_bytes());
            h.update(entry.modified.to_le_bytes());
        }
        hex(&h.finalize())
    }

    fn query(&self, a: &Value) -> Result<Value, String> {
        let panel = group(&self.live, &a["panel_id"], &a["panel_title"])?;
        let offset = a["offset"].as_u64().unwrap_or(0) as usize;
        let limit = a["limit"].as_u64().unwrap_or(50) as usize;
        let mode = a["match"].as_str().unwrap_or("contains");
        let query = a["query"].as_str().unwrap_or_default();
        let lower = query.to_lowercase();
        let matches = |name: &str| match mode {
            "exact" => name == query,
            "prefix" => name.to_lowercase().starts_with(&lower),
            "suffix" => name.to_lowercase().ends_with(&lower),
            _ => query.is_empty() || name.to_lowercase().contains(&lower),
        };
        let mut items = Vec::new();
        let mut total = 0;
        for (&id, rows) in &self.rows {
            if panel.is_some_and(|p| p.id != id) {
                continue;
            }
            let p = self.live.panel(id).ok_or(tr("找不到分组"))?;
            for (position, row) in rows.iter().enumerate() {
                let entry = &row.entry;
                // Missing pins may come from an imported document. Never
                // surface arbitrary stored text as a file name.
                if entry
                    .path
                    .file_name()
                    .is_none_or(|n| n.to_string_lossy() != entry.name)
                {
                    continue;
                }
                if a["pinned"].as_bool().is_some_and(|v| v != row.pinned)
                    || a["assigned"].as_bool().is_some_and(|v| v != row.assigned)
                    || a["kind"].as_str().is_some_and(|v| v != kind(entry))
                    || !(matches(&entry.name) || alias(entry).is_some_and(matches))
                {
                    continue;
                }
                total += 1;
                if total <= offset || items.len() == limit {
                    continue;
                }
                let mut item = json!({
                    "name":entry.name, "item_id":self.item_id(entry), "kind":kind(entry),
                    "panel_id":id, "panel_title":p.display_title(), "pinned":row.pinned,
                    "position":position, "assigned":row.assigned,
                    "missing":row.missing, "desktop":row.desktop,
                    "shared":self.live.spaces.shared.contains(&id)
                });
                if let Some(stem) = alias(entry) {
                    item["alias"] = stem.into();
                }
                items.push(item);
            }
        }
        let end = offset.saturating_add(items.len());
        Ok(
            json!({"workspace_id":self.live.spaces.id, "items":items, "total":total,
            "next_offset":(end < total).then_some(end)}),
        )
    }

    fn automatic_panel(&self, rules: &Rules, entry: &Entry) -> Option<&Panel> {
        let builtin = |category| {
            self.live
                .panels
                .iter()
                .find(|p| p.kind == Kind::Builtin(category))
        };
        rules
            .classify(entry)
            .and_then(|id| self.live.panel(id))
            .or_else(|| builtin(sirius_index::builtin(entry)))
            .or_else(|| builtin(Category::Inbox))
    }

    fn change(&self, a: &Value, tool: &str) -> Result<Outcome, String> {
        let live = &self.live;
        if a["workspace_id"].as_u64() != Some(live.spaces.id) {
            return Err(tr("工作空间已改变，请重新查询图标").into());
        }
        if live.locked {
            return Err(tr("布局已锁定").into());
        }
        let preview = a["preview"].as_bool().ok_or(tr("缺少 preview"))?;
        let items = a["items"].as_array().ok_or(tr("缺少 items"))?;
        // Index only requested names. Resolve the entire batch against one
        // immutable view, including swaps and mixed destination panels.
        let mut names = HashMap::new();
        for item in items {
            names.insert(item["name"].as_str().ok_or(tr("缺少图标名"))?, Vec::new());
        }
        for (&id, rows) in &self.rows {
            for row in rows {
                for name in std::iter::once(row.entry.name.as_str()).chain(alias(&row.entry)) {
                    if let Some(hits) = names.get_mut(name) {
                        hits.push((id, row));
                    }
                }
            }
        }
        let rules = Rules::compile(&live.rules)?;
        let mut seen = HashSet::new();
        let mut entries = Vec::new();
        let mut changes = Vec::new();
        let mut report = Vec::new();
        for (i, item) in items.iter().enumerate() {
            let index = i + 1;
            let from = group(live, &item["source_panel_id"], &item["source_panel_title"])?;
            let wanted = item["item_id"].as_str();
            let hits = &names[item["name"].as_str().ok_or(tr("缺少图标名"))?];
            let mut matching = hits.iter().filter(|(id, row)| {
                from.is_none_or(|p| p.id == *id)
                    && wanted.is_none_or(|w| w == self.item_id(&row.entry))
            });
            let &(source, row) = matching.next().ok_or_else(|| {
                tf!("第 {index} 项没有精确匹配的图标，请用 search_desktop_items 重新查询")
            })?;
            if matching.next().is_some() {
                return Err(tf!(
                    "第 {index} 项有重名图标，请指定 source_panel_id 或 item_id"
                ));
            }
            if row.missing || !seen.insert(&row.entry.path) {
                return Err(tf!("第 {index} 项已失效或重复选择"));
            }
            let target = match tool {
                "move_desktop_items" => Some(
                    group(live, &item["target_panel_id"], &item["target_panel_title"])?
                        .ok_or(tr("缺少目标分组"))?,
                ),
                "reset_desktop_items" if !row.assigned => {
                    return Err(tf!("第 {index} 项没有手工归组"));
                }
                "reset_desktop_items" if !row.desktop => None,
                "reset_desktop_items" => Some(
                    self.automatic_panel(&rules, &row.entry)
                        .ok_or(tr("没有可用的自动分组"))?,
                ),
                "pin_desktop_items" if row.pinned => return Err(tf!("第 {index} 项已置顶")),
                "unpin_desktop_items" if !row.pinned => {
                    return Err(tf!("第 {index} 项尚未置顶"));
                }
                "pin_desktop_items" | "unpin_desktop_items" | "reorder_desktop_items" => {
                    live.panel(source)
                }
                _ => return Err(tr("不支持的图标操作").into()),
            };
            if live.panel(source).is_none_or(|p| p.locked) || target.is_some_and(|p| p.locked) {
                return Err(tf!("第 {index} 项的来源或目标面板已锁定"));
            }
            let dest = target.map(|p| p.id);
            report.push(json!({
                "name":row.entry.name, "item_id":self.item_id(&row.entry),
                "source_panel_id":source, "target_panel_id":dest,
                "was_pinned":row.pinned, "was_assigned":row.assigned,
                "position":null,"pinned":false,"assigned":false,
                "source_shared":live.spaces.shared.contains(&source),
                "target_shared":dest.is_some_and(|id| live.spaces.shared.contains(&id))
            }));
            entries.push(row.entry.clone());
            changes.push((
                source,
                row,
                dest,
                item["position"].as_u64().map(|n| n as usize),
            ));
        }

        // As for drag/drop, re-open every literal selection on the worker.
        // No request may displace a missing pin whose path has been reused.
        let verified = sirius_shell::verify_selection(&entries).map_err(|e| e.to_string())?;
        let mut next = (**live).clone();
        let mut pins = HashMap::new();
        for (i, pin) in live.pins.iter().enumerate() {
            pins.entry(&pin.item.path)
                .and_modify(|slot| *slot = None)
                .or_insert(Some(i));
        }
        // Keep automatic rows out of the assignment list during ordinary
        // reordering. Preview and commit use the same ordering code as drag.
        let mut moves = BTreeMap::<Id, Vec<Insertion>>::new();
        let mut resets = BTreeMap::<Id, Vec<Arc<Entry>>>::new();
        let mut after = BTreeMap::<Id, Vec<Row>>::new();
        let mut selected = HashMap::new();
        for (i, (entry, (source, row, dest, position))) in
            verified.into_iter().zip(changes).enumerate()
        {
            match (pins.get(&entry.path), row.assigned) {
                (Some(Some(idx)), true) if live.pins[*idx].panel == source => {}
                (None, false) => {}
                _ => return Err(tr("引用存在冲突，请先在本机核对失效或重复的引用").into()),
            }
            match tool {
                "pin_desktop_items" | "unpin_desktop_items" => {
                    next.panels
                        .iter_mut()
                        .find(|p| p.id == source)
                        .ok_or(tr("面板不可用"))?
                        .set_top(&row.entry, tool == "pin_desktop_items");
                }
                "reset_desktop_items" => resets.entry(source).or_default().push(row.entry.clone()),
                _ => moves
                    .entry(dest.ok_or(tr("缺少目标分组"))?)
                    .or_default()
                    .push(Insertion {
                        entry,
                        position,
                        assign: tool == "move_desktop_items",
                    }),
            }
            if let Some(id) = dest {
                let rows = after.entry(id).or_insert_with(|| {
                    self.rows
                        .get(&id)
                        .into_iter()
                        .flatten()
                        .filter(|r| !seen.contains(&r.entry.path))
                        .cloned()
                        .collect()
                });
                let mut updated = row.clone();
                updated.assigned = match tool {
                    "move_desktop_items" => true,
                    "reset_desktop_items" => false,
                    _ => row.assigned,
                };
                selected.insert(&row.entry.path, i);
                rows.push(updated);
            }
        }
        if !moves.is_empty() {
            let views = self
                .rows
                .iter()
                .map(|(&id, rows)| (id, rows.as_slice()))
                .collect();
            next.place_batch(moves, &views, false)?;
        }
        for (id, items) in resets {
            next.reset_items(id, &items);
        }
        for (id, mut rows) in after {
            next.panel(id).ok_or(tr("面板不可用"))?.sort_rows(&mut rows);
            for (position, row) in rows.iter().enumerate() {
                if let Some(&i) = selected.get(&row.entry.path) {
                    report[i]["position"] = position.into();
                    report[i]["pinned"] = row.pinned.into();
                    report[i]["assigned"] = row.assigned.into();
                }
            }
        }
        if preview {
            next.publish_shared()?;
            if !next.valid() {
                return Err(tr("操作超出工作空间限制").into());
            }
        }
        Ok(Outcome {
            data: json!({"workspace_id":live.spaces.id, "preview":preview,
                "changes_files":false, "count":report.len(), "items":report}),
            edit: (!preview).then_some(next),
        })
    }
}

impl App {
    pub(super) fn start_items(
        &mut self,
        cmd: Command,
        call: Call,
        receipt: Option<(String, String)>,
    ) -> Result<Option<Value>, String> {
        if !self.ready || self.drag.is_some() {
            return Err(tr("请等待桌面索引和拖动完成后重新查询").into());
        }
        let base = self.session.live.clone();
        let revision = self.revision;
        let epoch = self.control.item_epoch;
        let mut rows = BTreeMap::new();
        for panel in &base.panels {
            if base.group(panel.id) {
                let canvas = self.panels.get(&panel.id).ok_or(tr("面板索引不完整"))?;
                rows.insert(panel.id, canvas.rows.clone());
            }
        }
        let index = Index {
            live: base.clone(),
            rows,
            salt: Sha256::digest(self.control.token.as_bytes()).into(),
        };
        let Command { tool, arguments } = cmd;
        let change = is_change(&tool);
        let tool_name = tool.clone();
        self.worker(
            move || {
                if change {
                    index.change(&arguments, &tool_name)
                } else {
                    index
                        .query(&arguments)
                        .map(|data| Outcome { data, edit: None })
                }
            },
            move |app, result| {
                let finish = || -> Result<(), String> {
                    app.check_call(&call)?;
                    app.control.authorize(&tool)?;
                    if app.control.item_epoch != epoch
                        || !app.ready
                        || app.drag.is_some()
                        || revision != app.revision
                        || !Arc::ptr_eq(&base, &app.session.live)
                    {
                        return Err(tr("图标索引或工作空间发生变化，请重新查询").into());
                    }
                    let Outcome { data, edit } = result?;
                    if let Some(next) = edit {
                        let receipt = receipt.ok_or(tr("缺少写入信息"))?;
                        app.check_editable()?;
                        if app.save_error || app.control.in_flight() {
                            return Err(tr("有操作尚未保存，请稍后重试").into());
                        }
                        if !app.session.commit(&base, next)? {
                            return Err(tr("没有可提交的图标变更").into());
                        }
                        app.record_write(&tool, base, receipt, call.channel.clone(), data);
                    } else {
                        let _ = call.channel.send(success(revision, data));
                    }
                    Ok(())
                };
                if let Err(e) = finish() {
                    let _ = call.channel.send(fail(&e));
                }
            },
        );
        Ok(None)
    }
}
