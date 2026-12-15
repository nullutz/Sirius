use super::*;
use crate::{Hit, View, layout::px};
use std::rc::Rc;

pub(crate) fn sample_card() -> Vec<Component> {
    serde_json::from_str(
        r#"[
        {"type":"Header","text":"本周里程碑"},
        {"type":"Text","text":"同步 **桌面布局**，验证 `v2` 预览。"},
        {"type":"KeyValue","key":"目标版本","value":"2.0.0"},
        {"type":"ProgressBar","value":0.65},
        {"type":"Checklist","items":[
            {"id":"task-01","text":"完成多屏布局测试","checked":true},
            {"id":"task-02","text":"验证 Explorer 重启恢复","checked":false}
        ]},
        {"type":"Divider"},
        {"type":"Status","text":"测试环境就绪","level":"success"},
        {"type":"ActionButton","label":"打开项目","action_id":"open_sirius_project"}
    ]"#,
    )
    .unwrap()
}

#[test]
fn card_schema_is_closed_and_round_trips() {
    let card = sample_card();
    validate_components(&card).unwrap();
    let bytes = serde_json::to_vec(&card).unwrap();
    assert_eq!(
        card,
        serde_json::from_slice::<Vec<Component>>(&bytes).unwrap()
    );
    let status: Component = serde_json::from_str(r#"{"type":"Status","text":"就绪"}"#).unwrap();
    assert!(matches!(status,Component::Status{level,..} if level=="info"));
    for invalid in [
        r#"{"type":"Html","text":"test"}"#,
        r#"{"type":"Text","text":"test","onload":"run"}"#,
        r#"{"type":"Divider","command":"cmd"}"#,
        r#"{"type":"Checklist","items":[{"id":"1","text":"x","checked":true,"action_id":"y"}]}"#,
        r#"{"type":"ActionButton","label":"go","action_id":"app","args":[]}"#,
        r#"{"type":"ActionButton","label":"go","command":"app"}"#,
        r#"{"type":"Text","type":"Header","text":"x"}"#,
    ] {
        assert!(
            serde_json::from_str::<Component>(invalid).is_err(),
            "{invalid}"
        );
    }
}

#[test]
fn card_validation_bounds_work_before_shaping() {
    assert!(validate_components(&[]).is_err());
    assert!(validate_components(&vec![Component::Divider {}; 65]).is_err());
    for value in [-0.01, 1.01, f64::NAN, f64::INFINITY] {
        assert!(validate_components(&[Component::ProgressBar { value }]).is_err());
    }
    for id in [
        "",
        "app.exe /c",
        "C:\\app.exe",
        "https://example.test",
        "file\nrun",
    ] {
        assert!(
            validate_components(&[Component::ActionButton {
                label: "Go".into(),
                action_id: id.into()
            }])
            .is_err()
        );
    }
    let task = Component::Checklist {
        items: vec![ChecklistItem {
            id: "a".into(),
            text: "一".into(),
            checked: false,
        }],
    };
    assert!(validate_components(&[task.clone(), task]).is_err());
    assert!(validate_components(&[Component::Checklist { items: vec![] }]).is_err());
    let text = |s: &str| Component::Text { text: s.to_owned() };
    for s in ["   ", "a\0b", &"a".repeat(4097)] {
        assert!(validate_components(&[text(s)]).is_err());
    }
    assert!(validate_components(&vec![text(&"字".repeat(4096)); 6]).is_err());
    assert!(
        validate_components(&[Component::Status {
            level: "other".into(),
            text: "ok".into()
        }])
        .is_err()
    );
}

#[test]
fn card_hit_scroll_and_keyboard_share_wrapped_metrics() {
    let mut data = sample_card();
    data[1] = Component::Text {
        text: "- **项目进度** 和可访问性检查，确认中文内容会按面板宽度自动换行 🌟\n".repeat(4),
    };
    for dpi in [96, 120, 144, 192] {
        let mut view = View {
            dpi,
            width: px(dpi, 224),
            height: px(dpi, 154),
            widget: Some(&data),
            searching: true,
            search: "ignored",
            total_items: 15,
            ..Default::default()
        };
        let baseline = view.layout();
        let targets: Vec<_> = baseline.widget_controls().map(|(t, _)| t).collect();
        assert_eq!(targets, [(4, Some(0)), (4, Some(1)), (7, None)]);
        assert!(baseline.visible().is_empty() && baseline.max_scroll > 0);
        assert_ne!(
            baseline.hit(view.width - px(dpi, 50), px(dpi, 20)),
            Hit::Search
        );
        assert_eq!(
            baseline.hit(view.width - px(dpi, 15), px(dpi, 20)),
            Hit::Menu
        );
        for target in targets {
            view.scroll = view.layout().reveal_widget(target);
            let current = view.layout();
            assert!(Rc::ptr_eq(
                baseline.widget.as_ref().unwrap(),
                current.widget.as_ref().unwrap()
            ));
            let [_, top, _, bottom] = current.viewport();
            let (_, [l, t, r, b]) = current
                .widget_controls()
                .find(|(key, _)| *key == target)
                .unwrap();
            assert!(t >= top && b <= bottom);
            assert_eq!(current.hit((l + r) / 2, (t + b) / 2), Hit::Widget(target));
            assert_eq!(current.hit(l, t), Hit::Widget(target));
            assert_eq!(current.hit(r, t), Hit::Body);
            assert_eq!(current.hit(view.width - px(dpi, 5), top + 1), Hit::Scroll);
            assert_eq!(current.hit(view.width - 2, view.height - 2), Hit::Resize);
        }
        view.width = px(dpi, 520);
        assert!(view.layout().max_scroll < baseline.max_scroll);
        view.collapsed = true;
        assert!(view.layout().widget_controls().next().is_none());
        assert_eq!(view.layout().max_scroll, 0);
    }
}
