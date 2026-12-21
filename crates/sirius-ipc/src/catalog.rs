//! Shared discovery catalog. The app is authoritative for authorization and
//! validation, including nested commands and writes already in flight.
use serde_json::{Value, json};
use sirius_i18n::{Language, t, tf, translate};
use std::sync::OnceLock;

const LIST_ITEMS: &str = "list_desktop_items";
const SEARCH_ITEMS: &str = "search_desktop_items";
const MOVE_ITEMS: &str = "move_desktop_items";
const REORDER_ITEMS: &str = "reorder_desktop_items";
const PIN_ITEMS: &str = "pin_desktop_items";
const UNPIN_ITEMS: &str = "unpin_desktop_items";
const RESET_ITEMS: &str = "reset_desktop_items";
const ICON_WRITES: [&str; 5] = [
    MOVE_ITEMS,
    REORDER_ITEMS,
    PIN_ITEMS,
    UNPIN_ITEMS,
    RESET_ITEMS,
];
const MAX_POSITION: u64 = 1_000_000;

pub const RESOURCES: [(&str, &str); 4] = [
    ("sirius://monitors", "显示器拓扑"),
    ("sirius://workspaces", "工作空间"),
    ("sirius://panels", "面板概要"),
    ("sirius://history", "操作历史"),
];
pub fn valid_resource(uri: &str) -> bool {
    RESOURCES.iter().any(|(u, _)| *u == uri)
        || uri
            .strip_prefix("sirius://panels/")
            .is_some_and(|id| id.bytes().all(|b| b.is_ascii_digit()) && id.parse::<u64>().is_ok())
}

fn object(properties: Value, required: &[&str]) -> Value {
    json!({"type":"object","properties":properties,"required":required,"additionalProperties":false})
}
fn components() -> Value {
    let text = json!({"type":"string"});
    let id = json!({"type":"string","pattern":"^[a-zA-Z0-9._-]{1,64}$"});
    let item = object(
        json!({"id":id,"text":text,"checked":{"type":"boolean"}}),
        &["id", "text", "checked"],
    );
    json!({"type":"array","minItems":1,"maxItems":64,"items":{"oneOf":[
        object(json!({"type":{"enum":["Header","Text"]},"text":text}),&["type","text"]),
        object(json!({"type":{"const":"KeyValue"},"key":text,"value":text}),&["type","key","value"]),
        object(json!({"type":{"const":"ProgressBar"},"value":{"type":"number","minimum":0,"maximum":1}}),&["type","value"]),
        object(json!({"type":{"const":"Checklist"},"items":{"type":"array","minItems":1,"maxItems":128,"items":item}}),&["type","items"]),
        object(json!({"type":{"const":"ActionButton"},"action_id":id,"label":text}),&["type","action_id","label"]),
        object(json!({"type":{"const":"Status"},"text":text,"level":{"enum":["info","success","warning","error"],"default":"info"}}),&["type","text"]),
        object(json!({"type":{"const":"Divider"}}),&["type"])
    ]}})
}

fn panel() -> Value {
    let pos = json!({"type":"integer","minimum":i32::MIN,"maximum":i32::MAX});
    let size = json!({"type":"integer","minimum":1,"maximum":i32::MAX});
    let flag = json!({"type":"boolean"});
    json!({
        "title":{"type":"string","minLength":1},
        "rect":object(json!({"x":pos,"y":pos,"w":size,"h":size}),&["x","y","w","h"]),
        "visible":flag,"collapsed":flag,"locked":flag,"list":flag,
        "accent":{"type":"integer","minimum":0,"maximum":u32::MAX},
        "opacity":{"type":"integer","minimum":64,"maximum":255},
        "icon_size":{"type":"integer","minimum":16,"maximum":96},
        "radius":{"type":"integer","minimum":0,"maximum":64}
    })
}

fn desktop_filters(lang: Language) -> Value {
    json!({
        "panel_id":{"type":"integer","minimum":1},
        "panel_title":{"type":"string","minLength":1,"maxLength":512,"description":translate(lang, "唯一的完整分组标题，与 panel_id 二选一，可都省略。")},
        "assigned":{"type":"boolean","description":translate(lang, "按是否手工指定分组筛选。")},
        "pinned":{"type":"boolean","description":translate(lang, "按是否在面板内置顶筛选。")},
        "kind":{"type":"string","enum":["file","folder","shortcut"]},
        "offset":{"type":"integer","minimum":0,"default":0},
        "limit":{"type":"integer","minimum":1,"maximum":200,"default":50}
    })
}

fn icon_name() -> Value {
    json!({"type":"string","minLength":1,"maxLength":4096,"pattern":r#"^[^\\/:*?"<>|\u0000-\u001f]+$"#})
}

fn desktop_change(lang: Language, tool: &str) -> Value {
    let id = json!({"type":"integer","minimum":1});
    let title = json!({"type":"string","minLength":1,"maxLength":512,"description":translate(lang, "完整且唯一的分组标题")});
    let mut fields = json!({
        "name":icon_name(),
        "item_id":{"type":"string","pattern":"^[0-9a-f]{64}$","description":translate(lang, "查询返回的标识，可区分重名图标并校验身份。")},
        "source_panel_id":id,"source_panel_title":title
    });
    if tool == MOVE_ITEMS {
        fields["target_panel_id"] = id.clone();
        fields["target_panel_title"] = title;
    }
    if matches!(tool, MOVE_ITEMS | REORDER_ITEMS) {
        fields["position"] = json!({
            "type":"integer","minimum":0,"maximum":MAX_POSITION,
            "description":translate(lang, "面板内从 0 开始的插入位置。先移出本次选择的全部图标，再按输入顺序逐项插入。")
        });
    }
    let required: &[&str] = if tool == REORDER_ITEMS {
        &["name", "position"]
    } else {
        &["name"]
    };
    let mut item = object(fields, required);
    item["not"] = json!({"required":["source_panel_id","source_panel_title"]});
    if tool == MOVE_ITEMS {
        item["oneOf"] =
            json!([{"required":["target_panel_id"]},{"required":["target_panel_title"]}]);
    }
    json!({
        "workspace_id":id,
        "preview":{"type":"boolean","description":translate(lang, "true 仅预览，false 需提交 expected_revision 和 operation_id。")},
        "items":{"type":"array","minItems":1,"maxItems":100,"items":item}
    })
}

fn build(lang: Language) -> Vec<Value> {
    let text = json!({"type":"string","minLength":1});
    let number = json!({"type":"integer","minimum":0});
    let mut tools = Vec::new();
    let mut add = |name: &str,
                   description: &str,
                   access: u8,
                   mut fields: Value,
                   required: &[&str]| {
        let mut required = required.to_vec();
        let read_only = access == 0 || matches!(name, LIST_ITEMS | SEARCH_ITEMS);
        let previewable = fields.get("preview").is_some();
        if !read_only {
            fields["expected_revision"] = json!({"type":"integer","minimum":0,"description":translate(lang, "读取最新布局返回的 revision")});
            fields["operation_id"] = json!({"type":"string","minLength":1,"description":translate(lang, "每次事务唯一，网络重试沿用原值")});
            if !previewable {
                required.extend(["expected_revision", "operation_id"]);
            }
        }
        let mut schema = object(fields, &required);
        if previewable {
            schema["if"] = json!({"properties":{"preview":{"const":false}}});
            schema["then"] = json!({"required":["expected_revision","operation_id"]});
        }
        if matches!(name, LIST_ITEMS | SEARCH_ITEMS) {
            schema["not"] = json!({"required":["panel_id","panel_title"]});
        }
        tools.push(
            json!({"name":name,"description":description,"inputSchema":schema,
            "annotations":{"readOnlyHint":read_only,"openWorldHint":access>=3}}),
        );
    };
    add(
        "get_topology_and_layout",
        translate(
            lang,
            "读取显示器和当前布局。返回 workspace_id 和当前工作空间的命名布局快照名称列表 snapshots，写入前先获取 revision。",
        ),
        0,
        json!({}),
        &[],
    );
    add(
        "list_workspaces",
        translate(lang, "列出可用工作空间。"),
        0,
        json!({}),
        &[],
    );
    add(
        "create_workspace",
        translate(lang, "创建工作空间，可选择模板或复制当前布局。"),
        2,
        json!({
            "name":text,"template":{"enum":["default","coding","research","design","clean"]},"copy_current":{"type":"boolean"}
        }),
        &["name"],
    );
    add(
        "switch_workspace",
        translate(lang, "切换工作空间。"),
        2,
        json!({"workspace_id":number}),
        &["workspace_id"],
    );
    let mut create = panel();
    create["kind"] = json!({"type":"string","enum":["virtual","media_player","calendar"],"default":"virtual"});
    add(
        "create_panel",
        translate(lang, "创建分组面板。"),
        2,
        create,
        &["title"],
    );
    let mut update = panel();
    update["panel_id"] = number.clone();
    add(
        "update_panel",
        translate(lang, "更新指定面板的标题、外观、位置或状态。"),
        2,
        update,
        &["panel_id"],
    );
    add(
        "delete_panel",
        translate(lang, "移除面板，保留磁盘文件。"),
        2,
        json!({"panel_id":number}),
        &["panel_id"],
    );
    add(
        "upsert_widget_content",
        translate(
            lang,
            "创建声明式卡片，指定 panel_id 时替换卡片内容。任务 id 在卡片内唯一，按钮只引用已授权的动作。",
        ),
        1,
        json!({
            "title":text,"panel_id":number,"components":components()
        }),
        &["title", "components"],
    );
    add(
        LIST_ITEMS,
        translate(
            lang,
            "L2 只读。分页列出当前工作空间内置和虚拟分组的图标。返回 workspace_id、items、total 和 next_offset。每项含 name、item_id、panel_id、position（面板内从 0 开始的顺序）、assigned（手工归组）和 pinned（置顶），不含路径。",
        ),
        2,
        desktop_filters(lang),
        &[],
    );
    let mut search = desktop_filters(lang);
    search["query"] = icon_name();
    search["match"] =
        json!({"type":"string","enum":["exact","contains","prefix","suffix"],"default":"contains"});
    add(
        SEARCH_ITEMS,
        translate(
            lang,
            "L2 只读。按图标名检索，分页和返回字段同 list_desktop_items。exact 区分大小写，匹配完整名称或 .lnk、.url 的无后缀别名。包含、前缀、后缀搜索忽略大小写。请勿传路径。",
        ),
        2,
        search,
        &["query"],
    );
    for (name, action) in [
        (
            MOVE_ITEMS,
            translate(
                lang,
                "移入指定内置或虚拟分组，支持同组调序。每项用目标面板 ID 或唯一标题指定。position 省略时追加，移动默认不置顶。",
            ),
        ),
        (
            REORDER_ITEMS,
            translate(
                lang,
                "在各自的来源面板内手动调序。每项必须提供 position，无需指定目标面板。",
            ),
        ),
        (
            PIN_ITEMS,
            translate(lang, "在当前面板内置顶图标，保留分组归属。"),
        ),
        (
            UNPIN_ITEMS,
            translate(
                lang,
                "取消置顶，图标留在当前面板。要恢复自动分类，请用 reset_desktop_items。",
            ),
        ),
        (
            RESET_ITEMS,
            translate(
                lang,
                "解除手工归组。桌面图标恢复自动分类，非桌面项只移除引用。",
            ),
        ),
    ] {
        add(
            name,
            &translate(lang,
                "L2。{action}精确匹配完整名称或快捷方式无后缀别名，区分大小写。建议先查询 item_id。整批原子执行，不能嵌入 batch，不改磁盘文件。"
            ).replace("{action}", action),
            2,
            desktop_change(lang, name),
            &["workspace_id", "preview", "items"],
        );
    }
    add(
        "organize_desktop_items",
        translate(
            lang,
            "预览或执行虚拟整理。可按目标分组唯一名称追加扩展名规则。已有手工归组和规则优先。preview=true 只读，false 要求 expected_revision 和 operation_id。",
        ),
        2,
        json!({"preview":{"type":"boolean"},"groups":{"type":"array","maxItems":16,
        "items":object(json!({"panel_title":text,"extensions":{"type":"array","minItems":1,"maxItems":32,"items":{"type":"string","pattern":"^[a-zA-Z0-9_-]{1,32}$"}}}),&["panel_title","extensions"])}}),
        &["preview"],
    );
    add(
        "snapshot_layout",
        translate(
            lang,
            "在当前工作空间按名称保存布局快照，最多 16 份。同名不覆盖。",
        ),
        2,
        json!({"name":text}),
        &["name"],
    );
    add(
        "restore_layout",
        translate(lang, "按名称恢复布局快照。"),
        2,
        json!({"name":text}),
        &["name"],
    );
    add(
        "delete_layout_snapshot",
        translate(
            lang,
            "删除当前工作空间的一份命名布局快照，可撤销。先用 get_topology_and_layout 核对 workspace_id 和 snapshots 中的完整名称。不会删除磁盘文件或修改当前布局。",
        ),
        2,
        json!({"workspace_id":{"type":"integer","minimum":1},"name":text}),
        &["workspace_id", "name"],
    );
    add(
        "undo_last_transaction",
        translate(lang, "撤销上次可撤销的布局事务。文件移动另行恢复。"),
        2,
        json!({}),
        &[],
    );
    let command = object(
        json!({"tool":text,"arguments":{"type":"object"}}),
        &["tool", "arguments"],
    );
    add(
        "batch",
        translate(
            lang,
            "原子提交一组布局修改。仅在外层提供修订号和操作标识，不允许嵌套、动作或文件操作。",
        ),
        2,
        json!({
            "commands":{"type":"array","minItems":1,"maxItems":64,"items":command}
        }),
        &["commands"],
    );
    add(
        "list_actions",
        translate(lang, "列出授权范围内的已注册动作。"),
        0,
        json!({}),
        &[],
    );
    add(
        "run_action",
        translate(lang, "请求触发已授权动作。仅支持已注册的 action_id。"),
        4,
        json!({
            "action_id":{"type":"string","pattern":"^[a-zA-Z0-9._-]{1,64}$"}
        }),
        &["action_id"],
    );
    let file = object(json!({"root_id":number,"name":text}), &["root_id", "name"]);
    add(
        "preview_move",
        translate(
            lang,
            "在已授权目录之间预览文件移动。只传目录编号和文件名。重名时默认中止，可选择跳过或自动编号。确认后仍会复核，不覆盖文件。",
        ),
        0,
        json!({
            "files":{"type":"array","minItems":1,"maxItems":100,"items":file},"destination_id":number,
            "conflict":{"type":"string","enum":["abort","skip","rename"],"default":"abort",
                "description":translate(lang, "abort 中止整批，skip 跳过冲突，rename 自动追加序号。以预览返回的实际目标名称为准。")}
        }),
        &["files", "destination_id"],
    );
    add(
        "confirm_move",
        translate(lang, "提交预览，需用户在本机再次确认，随后复核文件。"),
        3,
        json!({"preview_id":text}),
        &["preview_id"],
    );
    tools
}

pub fn tools() -> &'static [Value] {
    // Each discovery response is built in one language, even during a preference change.
    static TOOLS: [OnceLock<Vec<Value>>; Language::ALL.len()] =
        [const { OnceLock::new() }; Language::ALL.len()];
    let lang = sirius_i18n::current();
    TOOLS[lang as usize].get_or_init(|| build(lang))
}
pub fn tool(name: &str) -> Option<&'static Value> {
    tools().iter().find(|v| v["name"] == name)
}

fn check_fields(args: &Value, schema: &Value) -> Result<(), String> {
    let actual = args.as_object().ok_or(t("arguments 必须为 JSON 对象"))?;
    if actual
        .keys()
        .any(|key| schema["properties"].get(key).is_none())
    {
        return Err(t("存在不支持的参数，请检查 schema").into());
    }
    for key in schema["required"].as_array().unwrap() {
        let key = key.as_str().unwrap();
        if !actual.contains_key(key) {
            return Err(tf!("缺少参数 {key}"));
        }
    }
    Ok(())
}

fn valid_text(value: &Value, max_bytes: usize) -> bool {
    value.as_str().is_some_and(|s| {
        s.len() <= max_bytes && !s.trim().is_empty() && !s.contains(char::is_control)
    })
}

fn check_icon_name(value: &Value) -> Result<(), String> {
    if !valid_text(value, 4096)
        || value.as_str().is_some_and(|s| {
            matches!(s.trim(), "." | "..")
                || s.contains(['\\', '/', ':', '*', '?', '"', '<', '>', '|'])
        })
    {
        return Err(t("请传入非空图标名称或搜索词，不能包含路径或通配符").into());
    }
    Ok(())
}

fn check_panel(args: &Value, id: &str, title: &str, required: bool) -> Result<(), String> {
    match (args.get(id), args.get(title)) {
        (None, None) if !required => Ok(()),
        (Some(n), None) if n.as_u64().is_some_and(|i| i > 0) => Ok(()),
        (None, Some(s)) if valid_text(s, 512) => Ok(()),
        _ => Err(tf!("请用正整数 {id} 或非空 {title} 指定一个分组")),
    }
}

fn check_filters(args: &Value) -> Result<(), String> {
    check_panel(args, "panel_id", "panel_title", false)?;
    if ["pinned", "assigned"]
        .iter()
        .any(|key| args.get(key).is_some_and(|v| !v.is_boolean()))
        || args
            .get("kind")
            .is_some_and(|v| !matches!(v.as_str(), Some("file" | "folder" | "shortcut")))
    {
        return Err(
            t("pinned 和 assigned 必须为布尔值，kind 仅支持 file、folder 或 shortcut").into(),
        );
    }
    if args
        .get("offset")
        .is_some_and(|v| v.as_u64().and_then(|n| usize::try_from(n).ok()).is_none())
        || args
            .get("limit")
            .is_some_and(|v| !matches!(v.as_u64(), Some(1..=200)))
    {
        return Err(t("offset 必须为非负整数，limit 必须为 1 到 200 的整数").into());
    }
    if let Some(query) = args.get("query") {
        check_icon_name(query)?;
    }
    if args
        .get("match")
        .is_some_and(|v| !matches!(v.as_str(), Some("exact" | "contains" | "prefix" | "suffix")))
    {
        return Err(t("match 仅支持 exact、contains、prefix 或 suffix").into());
    }
    Ok(())
}

fn check_desktop_change(args: &Value, schema: &Value, moving: bool) -> Result<(), String> {
    if args["workspace_id"].as_u64().is_none_or(|id| id == 0) || !args["preview"].is_boolean() {
        return Err(t("workspace_id 必须为正整数，preview 必须为布尔值").into());
    }
    if args.get("expected_revision").is_some_and(|v| !v.is_u64())
        || args
            .get("operation_id")
            .is_some_and(|v| !valid_text(v, 128))
    {
        return Err(t("expected_revision 或 operation_id 无效").into());
    }
    let items = args["items"]
        .as_array()
        .filter(|items| (1..=100).contains(&items.len()))
        .ok_or(t("items 必须是含 1 到 100 个图标的数组"))?;
    for item in items {
        check_fields(item, &schema["properties"]["items"]["items"])?;
        check_icon_name(&item["name"])?;
        if item.get("item_id").is_some_and(|v| {
            v.as_str().is_none_or(|s| {
                s.len() != 64
                    || !s
                        .bytes()
                        .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
            })
        }) {
            return Err(t("item_id 必须是查询返回的 64 位小写十六进制标识").into());
        }
        check_panel(item, "source_panel_id", "source_panel_title", false)?;
        if item
            .get("position")
            .is_some_and(|v| !matches!(v.as_u64(), Some(0..=MAX_POSITION)))
        {
            return Err(tf!("position 必须为 0 到 {MAX_POSITION} 的整数"));
        }
        if moving {
            check_panel(item, "target_panel_id", "target_panel_title", true)?;
        }
    }
    Ok(())
}

/// Validate the bridge envelope and icon selectors before dispatch. The
/// application checks grants, workspace identity and the current index.
pub fn command(name: &str, args: Value) -> Result<Value, String> {
    if name == "read_resource" {
        if args.as_object().is_none_or(|a| a.len() != 1)
            || !args["uri"].as_str().is_some_and(valid_resource)
        {
            return Err(t("资源 URI 无效").into());
        }
    } else {
        let schema = &tool(name).ok_or(t("不支持的工具"))?["inputSchema"];
        check_fields(&args, schema)?;
        match name {
            LIST_ITEMS | SEARCH_ITEMS => check_filters(&args)?,
            name if ICON_WRITES.contains(&name) => {
                check_desktop_change(&args, schema, name == MOVE_ITEMS)?
            }
            "batch"
                if args["commands"].as_array().is_some_and(|commands| {
                    commands.iter().any(|cmd| {
                        cmd["tool"].as_str().is_some_and(|name| {
                            matches!(name, LIST_ITEMS | SEARCH_ITEMS) || ICON_WRITES.contains(&name)
                        })
                    })
                }) =>
            {
                return Err(t("图标查询和整理需单独调用，不能嵌入 batch").into());
            }
            _ => {}
        }
        if name == "preview_move"
            && let Some(conflict) = args.get("conflict")
            && !matches!(conflict.as_str(), Some("abort" | "skip" | "rename"))
        {
            return Err(t("conflict 仅支持 abort、skip 或 rename").into());
        }
        if name == "delete_layout_snapshot"
            && (args["workspace_id"].as_u64().is_none_or(|id| id == 0)
                || args["name"].as_str().is_none_or(|s| s.trim().is_empty()))
        {
            return Err(t("删除命名布局快照需要有效的工作空间编号和完整名称").into());
        }
        let write = schema["properties"].get("operation_id").is_some() && args["preview"] != true;
        if write
            && (!args["expected_revision"].is_u64()
                || args["operation_id"]
                    .as_str()
                    .is_none_or(|id| id.trim().is_empty()))
        {
            return Err(t("写操作要求 expected_revision 和 operation_id").into());
        }
    }
    Ok(json!({"tool":name,"arguments":args}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn localized_descriptions_preserve_the_tool_contract() {
        fn strip_descriptions(value: &mut Value) {
            match value {
                Value::Array(values) => values.iter_mut().for_each(strip_descriptions),
                Value::Object(fields) => {
                    if let Some(text) = fields.remove("description") {
                        let text = text.as_str().unwrap();
                        assert!(!text.is_empty() && !text.contains("{action}"));
                    }
                    fields.values_mut().for_each(strip_descriptions);
                }
                _ => {}
            }
        }
        let contract = |lang| {
            let mut tools = build(lang);
            tools.iter_mut().for_each(strip_descriptions);
            tools
        };
        let original = contract(Language::ZhCn);
        for lang in Language::ALL {
            assert_eq!(contract(lang), original);
        }
    }

    #[test]
    fn icon_queries_are_read_only_with_bounded_filters() {
        for name in [LIST_ITEMS, SEARCH_ITEMS] {
            let t = tool(name).unwrap();
            assert_eq!(t["annotations"]["readOnlyHint"], true);
            let props = &t["inputSchema"]["properties"];
            assert!(props.get("operation_id").is_none());
            assert_eq!(props["limit"]["default"], 50);
            assert_eq!(props["offset"]["default"], 0);
            let base = if name == LIST_ITEMS {
                json!({})
            } else {
                json!({"query":"研发"})
            };
            assert!(command(name, base.clone()).is_ok());
            for (field, value) in [
                ("panel_id", json!(0)),
                ("panel_id", json!("1")),
                ("panel_title", json!("   ")),
                ("panel_title", json!("中".repeat(171))),
                ("kind", json!("directory")),
                ("pinned", json!(0)),
                ("assigned", json!("true")),
                ("offset", json!(-1)),
                ("offset", json!(1.5)),
                ("limit", json!(0)),
                ("limit", json!(201)),
                ("limit", json!("1")),
                ("path", json!("file")),
                ("expected_revision", json!(1)),
            ] {
                let mut bad = base.clone();
                bad[field] = value;
                assert!(command(name, bad).is_err(), "{name} accepted {field}");
            }
            let batch = json!({"commands":[{"tool":name,"arguments":base}],"operation_id":"batch","expected_revision":0});
            assert!(command("batch", batch).is_err());
            let mut both = base;
            both["panel_id"] = json!(1);
            both["panel_title"] = json!("工作");
            assert!(command(name, both).is_err());
        }
        assert!(command(LIST_ITEMS, json!({"query":"test"})).is_err());
        assert!(command(SEARCH_ITEMS, json!({})).is_err());
        for query in [
            json!(null),
            json!(" "),
            json!("../file"),
            json!("C:\\test"),
            json!("*"),
        ] {
            assert!(command(SEARCH_ITEMS, json!({"query":query})).is_err());
        }
        assert!(command(SEARCH_ITEMS, json!({"query":"a","match":"regex"})).is_err());
        for mode in ["contains", "prefix", "suffix", "exact"] {
            let args = json!({"query":"报告 1.txt","match":mode,"kind":"file","panel_id":1,"assigned":true,"pinned":false,"offset":0,"limit":200});
            assert_eq!(
                command(SEARCH_ITEMS, args.clone()).unwrap()["arguments"],
                args
            );
        }
    }

    #[test]
    fn icon_changes_require_a_valid_workspace_and_write_metadata() {
        for name in ICON_WRITES {
            let t = tool(name).unwrap();
            assert_eq!(t["annotations"]["readOnlyHint"], false);
            let schema = &t["inputSchema"];
            assert_eq!(
                schema["required"],
                json!(["workspace_id", "preview", "items"])
            );
            assert_eq!(
                schema["then"]["required"],
                json!(["expected_revision", "operation_id"])
            );
            let mut icon =
                json!({"name":" 研发 + Dev","item_id":"a9".repeat(32),"source_panel_id":7});
            if name == MOVE_ITEMS {
                icon["target_panel_title"] = json!("常用");
            } else if name == REORDER_ITEMS {
                icon["position"] = json!(0);
            }
            let mut args = json!({"workspace_id":5,"items":[icon],"preview":true});
            assert_eq!(command(name, args.clone()).unwrap()["arguments"], args);
            for (field, value) in [
                ("workspace_id", json!(0)),
                ("workspace_id", json!(1.5)),
                ("preview", json!("false")),
                ("preview", json!(null)),
                ("items", json!({})),
                ("items", json!([])),
                ("items", json!([null])),
                ("items", json!(vec![icon.clone(); 101])),
                ("operation_id", json!(" ")),
                ("operation_id", json!("a".repeat(129))),
                ("expected_revision", json!(-1)),
                ("all", json!(true)),
            ] {
                let mut bad = args.clone();
                bad[field] = value;
                assert!(command(name, bad).is_err(), "{name} accepted {field}");
            }
            args["preview"] = json!(false);
            assert!(command(name, args.clone()).is_err());
            args["operation_id"] = json!("op1");
            assert!(command(name, args.clone()).is_err());
            args["expected_revision"] = json!(0);
            assert!(command(name, args.clone()).is_ok());
            let batch = json!({"commands":[{"tool":name,"arguments":{"workspace_id":5,"preview":false,"items":[icon]}}],"operation_id":"batch","expected_revision":0});
            assert!(command("batch", batch).is_err());
        }
    }

    #[test]
    fn only_move_and_reorder_accept_positions_and_only_reorder_requires_them() {
        for name in ICON_WRITES {
            let schema = &tool(name).unwrap()["inputSchema"]["properties"]["items"]["items"];
            let positioned = matches!(name, MOVE_ITEMS | REORDER_ITEMS);
            assert_eq!(schema["properties"].get("position").is_some(), positioned);
            if positioned {
                assert_eq!(schema["properties"]["position"]["maximum"], MAX_POSITION);
            }
            let mut item = json!({"name":"编辑器","source_panel_id":9});
            if name == MOVE_ITEMS {
                item["target_panel_id"] = json!(9);
            }
            let check = |item: &Value| {
                command(
                    name,
                    json!({"workspace_id":1,"items":[item],"preview":true}),
                )
                .is_ok()
            };
            assert_eq!(check(&item), name != REORDER_ITEMS);
            for value in [0, 1, MAX_POSITION] {
                item["position"] = json!(value);
                assert_eq!(check(&item), positioned);
            }
            for value in [
                json!(null),
                json!(-1),
                json!(1.25),
                json!("0"),
                json!(MAX_POSITION + 1),
            ] {
                item["position"] = value;
                assert!(!check(&item), "{name} accepted {item}");
            }
            item["position"] = json!(1);
            item["target_panel_title"] = json!("测试");
            assert!(!check(&item));
        }
    }

    #[test]
    fn icon_changes_reject_bad_names_ambiguous_selectors_and_unknown_fields() {
        let check = |tool, item| {
            command(
                tool,
                json!({"workspace_id":1,"items":[item],"preview":true}),
            )
        };
        let unpin = json!({"name":"A.lnk"});
        assert!(check(UNPIN_ITEMS, unpin.clone()).is_ok());
        assert!(check(MOVE_ITEMS, unpin).is_err());
        let item = json!({"name":"A","source_panel_title":"常用","target_panel_id":8});
        assert!(check(UNPIN_ITEMS, item.clone()).is_err());
        assert!(check(MOVE_ITEMS, item.clone()).is_ok());
        for (key, value) in [
            ("name", json!(null)),
            ("name", json!("\t")),
            ("name", json!("\u{0}")),
            ("name", json!("..")),
            ("name", json!("../a")),
            ("name", json!("a\\b")),
            ("name", json!("a:b")),
            ("name", json!("a*.txt")),
            ("path", json!("a")),
            ("item_id", json!(42)),
            ("item_id", json!("9".repeat(63))),
            ("item_id", json!("E".repeat(64))),
            ("item_id", json!("g".repeat(64))),
            ("source_panel_id", json!(2)),
            ("source_panel_title", json!(" ")),
            ("target_panel_title", json!("其他")),
            ("target_panel_id", json!(-1)),
        ] {
            let mut bad = item.clone();
            bad[key] = value;
            assert!(check(MOVE_ITEMS, bad).is_err(), "accepted {key}");
        }
        assert!(check(MOVE_ITEMS, json!({"target_panel_id":2})).is_err());
    }

    #[test]
    fn named_snapshot_delete_requires_an_exact_workspace_and_write_metadata() {
        let name = "delete_layout_snapshot";
        let args = json!({"name":" 研发 ","workspace_id":3,"expected_revision":14,"operation_id":"drop-1"});
        assert_eq!(command(name, args.clone()).unwrap()["arguments"], args);
        assert_eq!(tool(name).unwrap()["annotations"]["readOnlyHint"], false);
        for key in ["name", "workspace_id", "operation_id", "expected_revision"] {
            let mut missing = args.clone();
            missing.as_object_mut().unwrap().remove(key);
            assert!(command(name, missing).is_err());
        }
        for (key, value) in [
            ("workspace_id", json!(0)),
            ("workspace_id", json!(-1)),
            ("workspace_id", json!("3")),
            ("name", json!(null)),
            ("name", json!("  ")),
            ("all", json!(true)),
        ] {
            let mut bad = args.clone();
            bad[key] = value;
            assert!(command(name, bad).is_err());
        }
        let old = json!({"name":"研发","expected_revision":14,"operation_id":"old"});
        for tool in ["snapshot_layout", "restore_layout"] {
            assert!(command(tool, old.clone()).is_ok());
        }
    }

    #[test]
    fn preview_move_advertises_optional_conflict_policy_and_rejects_overwrite() {
        let schema = &tool("preview_move").unwrap()["inputSchema"];
        let conflict = &schema["properties"]["conflict"];
        assert_eq!(conflict["default"], "abort");
        assert_eq!(conflict["enum"], json!(["abort", "skip", "rename"]));
        let mut args = json!({"files":[{"root_id":1,"name":"note.txt"}],"destination_id":2});
        assert!(command("preview_move", args.clone()).is_ok());
        for value in ["abort", "skip", "rename"] {
            args["conflict"] = json!(value);
            assert!(command("preview_move", args.clone()).is_ok());
        }
        for value in [json!("overwrite"), json!(""), json!(null), json!(false)] {
            args["conflict"] = value;
            assert!(command("preview_move", args.clone()).is_err());
        }
    }
    #[test]
    fn no_arbitrary_uris_or_writes_without_metadata() {
        assert!(valid_resource("sirius://panels/1"));
        for uri in [
            "sirius://panels/../secret",
            "sirius://panels",
            "file:///C:/foo",
            "sirius://panels/1?path=c",
        ] {
            assert_eq!(valid_resource(uri), uri == "sirius://panels");
        }
        assert!(command("run_shell", json!({})).is_err());
        assert!(command("run_action", json!({"action_id":"foo"})).is_err());
        assert!(command("organize_desktop_items", json!({"preview":false})).is_err());
        assert!(command("organize_desktop_items", json!({"preview":true})).is_ok());
        assert!(
            command(
                "create_panel",
                json!({"title":"hi","expected_revision":0,"operation_id":"req-1"})
            )
            .is_ok()
        );
    }
}
