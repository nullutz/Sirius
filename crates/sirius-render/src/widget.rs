//! A closed vocabulary of data-only components. Actions are opaque identifiers
//! resolved and authorized by the host, never command lines or links.
use serde::{Deserialize, Serialize};
use sirius_i18n::{t, tf};
use std::collections::HashSet;

mod flow;
pub(crate) use flow::{Flow, Tone};
#[cfg(test)]
pub(crate) mod tests;

/// Component index and, for a checklist, the index within that component.
pub type WidgetTarget = (usize, Option<usize>);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChecklistItem {
    pub id: String,
    pub text: String,
    pub checked: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", deny_unknown_fields)]
pub enum Component {
    Header {
        text: String,
    },
    Text {
        text: String,
    },
    KeyValue {
        key: String,
        value: String,
    },
    ProgressBar {
        value: f64,
    },
    Checklist {
        items: Vec<ChecklistItem>,
    },
    ActionButton {
        label: String,
        action_id: String,
    },
    Divider {},
    Status {
        text: String,
        #[serde(default = "info")]
        level: String,
    },
}

fn info() -> String {
    "info".into()
}

/// Validate untrusted declarations before accepting a transaction. The host
/// must additionally check each action_id against its authorized registry.
pub fn validate_components(components: &[Component]) -> Result<(), String> {
    if !(1..=64).contains(&components.len()) {
        return Err(t("每张卡片需要 1–64 个组件").into());
    }
    let identifier = |id: &str| {
        (1..=64).contains(&id.len())
            && id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
    };
    let mut total = 0;
    let mut text = |s: &str, limit: usize| -> Result<(), String> {
        if s.trim().is_empty()
            || s.chars().count() > limit
            || s.chars()
                .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
        {
            return Err(tf!("卡片文本不能为空或包含控制字符，最多 {limit} 个字符"));
        }
        total += s.len();
        if total > 65_536 {
            return Err(t("单张卡片文本总量超过 64 KiB").into());
        }
        Ok(())
    };
    let mut ids = HashSet::new();
    for component in components {
        match component {
            Component::Header { text: s } => text(s, 128)?,
            Component::Text { text: s } => text(s, 4096)?,
            Component::KeyValue { key, value } => {
                text(key, 128)?;
                text(value, 512)?;
            }
            Component::ProgressBar { value } => {
                if !(0.0..=1.0).contains(value) {
                    return Err(t("进度值必须为 0 到 1 之间的有限数").into());
                }
            }
            Component::Checklist { items } => {
                if items.is_empty() || items.len() > 128 - ids.len() {
                    return Err(t("清单不能为空，每张卡片最多 128 项待办").into());
                }
                for item in items {
                    if !identifier(&item.id) || !ids.insert(item.id.as_str()) {
                        return Err(t("待办 ID 不合法或在卡片内重复").into());
                    }
                    text(&item.text, 512)?;
                }
            }
            Component::ActionButton { label, action_id } => {
                if !identifier(action_id) {
                    return Err(
                        t("动作 ID 仅允许 1–64 个 ASCII 字母、数字、下划线、点和连字符").into(),
                    );
                }
                text(label, 128)?;
            }
            Component::Status { text: s, level } => {
                if !matches!(level.as_str(), "info" | "success" | "warning" | "error") {
                    return Err(t("状态级别必须为 info、success、warning 或 error").into());
                }
                text(s, 256)?;
            }
            Component::Divider {} => {}
        }
    }
    Ok(())
}
