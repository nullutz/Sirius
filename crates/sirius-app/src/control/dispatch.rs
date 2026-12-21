//! Shared transaction boundary. All mutations, including nested batch members,
//! run on an isolated candidate before publishing a single version.
use super::*;
use serde::de::DeserializeOwned;
use sirius_core::{Rect, Topology};
use sirius_index::Category;
use sirius_render::Component;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Command {
    pub tool: String,
    pub arguments: Value,
}

pub(super) fn read<T: DeserializeOwned>(v: &Value) -> Result<T, String> {
    serde_json::from_value(v.clone()).map_err(|_| tr("参数缺失、未知或类型不正确").into())
}
#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
struct Patch {
    panel_id: Option<Id>,
    title: Option<String>,
    kind: Option<String>,
    rect: Option<Rect>,
    visible: Option<bool>,
    collapsed: Option<bool>,
    locked: Option<bool>,
    list: Option<bool>,
    accent: Option<u32>,
    opacity: Option<u8>,
    radius: Option<u32>,
    icon_size: Option<u32>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Card {
    title: String,
    components: Vec<Component>,
    panel_id: Option<Id>,
}

fn create(v: &mut Workspace, t: &Topology) -> Result<Id, String> {
    if v.locked {
        return Err(tr("布局已锁定").into());
    }
    let occupied = v
        .panels
        .iter()
        .filter_map(|p| {
            let (rect, visible, parked) = v.placement(t, p.id);
            (visible && !parked).then_some(rect)
        })
        .collect::<Vec<_>>();
    let w = t.primary().work;
    let anchor = Rect {
        x: w.x + w.w / 2,
        y: w.y + w.h / 2,
        w: 1,
        h: 1,
    };
    v.new_group(t, false, anchor, &occupied)
        .ok_or_else(|| tr("无法创建，已达上限或显示器不可用").into())
}

fn patch(v: &mut Workspace, t: &Topology, op: Patch) -> Result<Id, String> {
    let id = match op.panel_id {
        Some(id) => id,
        None => create(v, t)?,
    };
    let p = v.panel(id).ok_or(tr("找不到面板"))?;
    if (p.locked && op.locked == Some(false))
        || ((p.locked || v.locked) && (op.rect.is_some() || op.visible.is_some()))
    {
        return Err(tr("布局已锁定").into());
    }
    if op.rect.is_some() || op.visible.is_some() {
        let (origin, visible, parked) = v.placement(t, id);
        if parked {
            return Err(tr("离线面板需先由用户召回").into());
        }
        let rect = op.rect.unwrap_or(origin);
        if !rect.valid() {
            return Err(tr("无效矩形").into());
        }
        let m = t.target(rect, None);
        if op.rect.is_some()
            && (rect.clamped(m.work) != rect
                || rect.w < 206 * m.dpi as i32 / 96
                || rect.h < 112 * m.dpi as i32 / 96)
        {
            return Err(tr("尺寸过小或超出工作区").into());
        }
        if op.rect.is_none() && v.layouts.resolve(t, id).is_some() {
            v.layouts.set_visible(t, id, op.visible.unwrap_or(visible));
        } else {
            v.layouts.commit(t, id, rect, op.visible.unwrap_or(visible));
        }
    }
    let p = v.panels.iter_mut().find(|p| p.id == id).unwrap();
    if op.panel_id.is_none()
        && let Some(kind_name) = op.kind.as_deref()
    {
        match kind_name {
            "virtual" => {}
            "media_player" => {
                p.kind = Kind::MediaPlayer(MediaConfig::default());
                if op.accent.is_none() {
                    p.accent = Workspace::default_accent(&p.kind);
                }
            }
            "calendar" => {
                p.kind = Kind::Calendar(CalendarConfig::default());
                if op.accent.is_none() {
                    p.accent = Workspace::default_accent(&p.kind);
                }
            }
            _ => return Err(tr("面板参数无效").into()),
        }
    }
    if let Some(s) = op.title {
        p.title = s;
    }
    p.collapsed = op.collapsed.unwrap_or(p.collapsed);
    p.locked = op.locked.unwrap_or(p.locked);
    p.list = op.list.unwrap_or(p.list);
    p.accent = op.accent.unwrap_or(p.accent);
    p.radius = op.radius.unwrap_or(p.radius);
    p.opacity = op.opacity.unwrap_or(p.opacity);
    p.icon_size = op.icon_size.unwrap_or(p.icon_size);
    Ok(id)
}
pub(super) fn organize(v: &mut Workspace, a: &Value) -> Result<Value, String> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Group {
        panel_title: String,
        extensions: Vec<String>,
    }
    let n = v.panels.len();
    let before = v.rules.len();
    v.organize();
    let groups: Vec<Group> = a.get("groups").map(read).transpose()?.unwrap_or_default();
    if groups.len() > 16 {
        return Err(tr("单次最多追加 16 条规则").into());
    }
    for group in groups {
        if !(1..=32).contains(&group.extensions.len())
            || group.extensions.iter().any(|s| {
                !(1..=32).contains(&s.len())
                    || !s
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
            })
        {
            return Err(tr("扩展名需为不带点的字母、数字、下划线或连字符").into());
        }
        let mut matches = v.panels.iter().filter(|p| {
            v.group(p.id)
                && (p.title == group.panel_title || p.display_title() == group.panel_title)
        });
        let panel = matches.next().ok_or(tr("没有找到目标分组"))?.id;
        if matches.next().is_some() {
            return Err(tr("目标名称不唯一").into());
        }
        let rule = sirius_index::Rule {
            panel,
            kind: sirius_index::RuleKind::Extension,
            pattern: group.extensions.join(",").to_ascii_lowercase(),
        };
        if !v.rules.contains(&rule) {
            v.rules.push(rule)
        }
    }
    if v.rules.len() > 128 || v.panels.len() > 128 {
        return Err(tr("超出分组或规则数量上限").into());
    }
    Ok(
        json!({"added":v.panels.len()-n,"pinned":v.pins.len(),"added_rules":v.rules.len()-before,"rules":v.rules.len(),"changes_files":false}),
    )
}

pub(super) fn save_layout_snapshot(v: &mut Workspace, name: String) -> Result<(), String> {
    if v.spaces.snapshots.contains_key(&name) {
        return Err(tr("快照名已存在").into());
    }
    let limit = crate::spaces::MAX_LAYOUT_SNAPSHOTS;
    if v.spaces.snapshots.len() >= limit {
        return Err(tf!(
            "当前工作空间已有 {limit} 份命名布局快照。请先用 get_topology_and_layout 核对名称，再用 delete_layout_snapshot 移除不再需要的快照。"
        ));
    }
    let snapshot = v.layouts.snapshot(v.panels.iter().map(|p| p.id));
    v.spaces.snapshots.insert(name, snapshot);
    Ok(())
}

pub(super) fn restore_layout_snapshot(
    v: &mut Workspace,
    t: &Topology,
    name: &str,
) -> Result<usize, String> {
    let snapshot = v.spaces.snapshots.get(name).ok_or(tr("找不到快照"))?;
    if v.locked {
        return Err(tr("布局已锁定").into());
    }
    let restored = v.layouts.restore_snapshot(
        t,
        snapshot,
        v.panels.iter().filter(|p| !p.locked).map(|p| p.id),
    );
    if restored == 0 {
        return Err(tr("没有可恢复的在线面板").into());
    }
    Ok(restored)
}

/// Never resolve a deletion by name alone. A workspace copy can contain
/// the same names, including after a switch earlier in the same batch.
pub(super) fn delete_layout_snapshot(
    v: &mut Workspace,
    workspace_id: Id,
    name: &str,
) -> Result<(), String> {
    if workspace_id != v.spaces.id {
        return Err(tr("当前工作空间与请求不符，请重新读取布局").into());
    }
    v.spaces
        .snapshots
        .remove(name)
        .ok_or(tr("找不到指定的命名布局快照"))?;
    Ok(())
}

fn apply(c: &Control, v: &mut Workspace, t: &Topology, cmd: &Command) -> Result<Value, String> {
    let tool = cmd.tool.as_str();
    let a = &cmd.arguments;
    c.authorize(tool)?;
    let mut nested = a.clone();
    if !nested.is_object()
        || nested.get("operation_id").is_some()
        || nested.get("expected_revision").is_some()
    {
        return Err(tr("子命令格式无效").into());
    }
    nested["expected_revision"] = 0.into();
    nested["operation_id"] = "batch".into();
    sirius_ipc::catalog::command(tool, nested)?;
    match tool {
        "create_workspace" => {
            let name = read(&a["name"])?;
            let template = a
                .get("template")
                .map(read::<String>)
                .transpose()?
                .unwrap_or("default".into());
            let copy = a
                .get("copy_current")
                .map(read::<bool>)
                .transpose()?
                .unwrap_or(false);
            let id = v.new_space(name, &template, copy)?;
            Ok(json!({"workspace_id":id}))
        }
        "switch_workspace" => {
            let id = read(&a["workspace_id"])?;
            v.switch(id)?;
            Ok(json!({"workspace_id":id}))
        }
        "create_panel" | "update_panel" => {
            let p: Patch = read(a)?;
            if (tool == "update_panel" && (p.panel_id.is_none() || p.kind.is_some()))
                || (tool == "create_panel" && p.title.is_none())
            {
                return Err(tr("面板参数无效").into());
            }
            let id = patch(v, t, p)?;
            Ok(json!({"panel_id":id}))
        }
        "delete_panel" => {
            let id = read(&a["panel_id"])?;
            let p = v.panel(id).ok_or(tr("找不到面板"))?;
            if p.kind == Kind::Builtin(Category::Inbox)
                || p.locked
                || v.locked
                || v.spaces.shared.contains(&id)
            {
                return Err(tr("不能远程移除收件箱、锁定或共享的面板").into());
            }
            v.remove(id);
            Ok(json!({"panel_id":id}))
        }
        "upsert_widget_content" => {
            let card: Card = read(a)?;
            sirius_render::validate_components(&card.components)?;
            for part in &card.components {
                if let Component::ActionButton { action_id, .. } = part
                    && !c.actions.contains_key(action_id)
                {
                    return Err(tr("动作尚未在本机授权").into());
                }
            }
            let id = match card.panel_id {
                Some(id)
                    if v.panel(id)
                        .is_some_and(|p| matches!(p.kind, Kind::Widget(_))) =>
                {
                    id
                }
                Some(_) => return Err(tr("仅可更新现有卡片").into()),
                None => create(v, t)?,
            };
            let p = v.panels.iter_mut().find(|p| p.id == id).unwrap();
            p.kind = Kind::Widget(card.components);
            p.title = card.title;
            Ok(json!({"panel_id":id}))
        }
        "organize_desktop_items" if a["preview"] == false => organize(v, a),
        "snapshot_layout" => {
            save_layout_snapshot(v, read(&a["name"])?)?;
            Ok(json!({"saved":true}))
        }
        "delete_layout_snapshot" => {
            let workspace_id = read(&a["workspace_id"])?;
            let name: String = read(&a["name"])?;
            delete_layout_snapshot(v, workspace_id, &name)?;
            Ok(json!({"workspace_id":workspace_id,"deleted":true}))
        }
        "restore_layout" => {
            let name: String = read(&a["name"])?;
            let restored = restore_layout_snapshot(v, t, &name)?;
            Ok(json!({"restored":restored}))
        }
        _ => Err(tr("不允许的事务命令").into()),
    }
}

pub(super) fn transact(
    c: &Control,
    session: &mut Session,
    t: &Topology,
    mut cmd: Command,
) -> Result<Value, String> {
    let args = cmd.arguments.as_object_mut().ok_or(tr("参数格式不正确"))?;
    args.remove("expected_revision");
    args.remove("operation_id");
    c.authorize(&cmd.tool)?;
    if cmd.tool == "undo_last_transaction" {
        if !session.undo() {
            return Err(tr("没有可撤销的操作").into());
        }
        return Ok(json!({"undone":true}));
    }
    let live = session.live.clone();
    let mut candidate = (*live).clone();
    let data = if cmd.tool == "batch" {
        let items: Vec<Command> = read(&cmd.arguments["commands"])?;
        if !(1..=64).contains(&items.len()) {
            return Err(tr("每批限 1 到 64 个命令").into());
        }
        let mut results = vec![];
        let mut active = t.clone();
        let mut new_spaces = BTreeMap::new();
        for item in items {
            let previous = candidate.spaces.id;
            results.push(apply(c, &mut candidate, &active, &item)?);
            if previous == candidate.spaces.id {
                let base = new_spaces.get(&previous).unwrap_or(&live);
                candidate.finish_layout(base, &active);
            } else {
                active = candidate.layouts.match_sample(&live.layouts, t)?;
                if item.tool == "create_workspace" {
                    new_spaces.insert(candidate.spaces.id, Arc::new(candidate.without_peers()));
                }
            }
        }
        Value::Array(results)
    } else {
        let result = apply(c, &mut candidate, t, &cmd)?;
        if live.spaces.id != candidate.spaces.id {
            candidate.layouts.match_sample(&live.layouts, t)?;
        } else {
            candidate.finish_layout(&live, t);
        }
        result
    };
    if !session.commit(&live, candidate)? {
        return Err(tr("没有变更，未生成可撤销的事务").into());
    }
    Ok(data)
}
pub(super) fn resource(session: &Session, t: &Topology, uri: &str) -> Result<Value, String> {
    let v = &session.live;
    let describe = |p: &Panel, details: bool| {
        let (rect, visible, parked) = v.placement(t, p.id);
        let kind = match p.kind {
            Kind::Builtin(_) => "Builtin",
            Kind::Folder(_) => "FolderPanel",
            Kind::Virtual => "VirtualPanel",
            Kind::Widget(_) => "WidgetPanel",
            Kind::MediaPlayer(_) => "MediaPlayerPanel",
            Kind::Calendar(_) => "CalendarPanel",
        };
        let mut out = json!({"panel_id":p.id,"title":p.display_title(),"type":kind,"rect":rect,"visible":visible,"parked":parked,
        "locked":p.locked,"collapsed":p.collapsed,"list":p.list,"accent":p.accent,"opacity":p.opacity,"radius":p.radius,"icon_size":p.icon_size,
        "sort":p.sort,"shared":v.spaces.shared.contains(&p.id)});
        if p.collapsed {
            let (mut header, _, _, dpi) = v.display_placement(t, p);
            header.h = sirius_render::header_height(dpi);
            out["display_rect"] = json!(header);
        }
        if details {
            match &p.kind {
                Kind::Widget(items) => out["components"] = json!(items),
                Kind::MediaPlayer(cfg) => {
                    out["media"] = json!({"show_lyrics": cfg.show_lyrics, "preferred_source": cfg.preferred_source});
                }
                Kind::Calendar(cfg) => {
                    out["calendar"] = json!({"week_starts_monday": cfg.week_starts_monday, "show_lunar": cfg.show_lunar});
                }
                _ => {}
            }
        }
        out
    };
    Ok(match uri{
        "sirius://monitors"=>Value::Array(t.monitors.iter().enumerate().map(|(i,m)|json!({"screen":i,"primary":m.primary,"dpi":m.dpi,"hz":m.hz,"work":m.work,"bounds":m.bounds})).collect()),
        "sirius://workspaces"=>Value::Array(v.spaces_list().into_iter().map(|(id,n)|json!({"workspace_id":id,"name":n,"active":id==v.spaces.id})).collect()),
        "sirius://panels"=>Value::Array(v.panels.iter().map(|p|describe(p,false)).collect()),
        "sirius://history"=>json!({"can_undo":session.can_undo(),"transactions":session.history.events}),
        _=>{
            let id=uri.strip_prefix("sirius://panels/").and_then(|s|s.parse().ok()).ok_or(tr("未知资源"))?;
            describe(v.panel(id).ok_or(tr("找不到面板"))?,true)
        }
    })
}
