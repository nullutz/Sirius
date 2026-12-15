//! Workflow rules exist only for this local session. A storage reply confirms
//! one revision, but a new edit can already have invalidated the trigger.
use super::*;
use sirius_render::{ChecklistItem, Component};

#[derive(PartialEq)]
struct Checklist {
    panel: Id,
    component: usize,
    items: Vec<ChecklistItem>,
}
fn items(w: &Workspace, panel: Id, component: usize) -> Option<&[ChecklistItem]> {
    let Kind::Widget(parts) = &w.panel(panel)?.kind else {
        return None;
    };
    let Component::Checklist { items } = parts.get(component)? else {
        return None;
    };
    Some(items)
}
pub(super) struct Pending {
    space: Id,
    checklist: Option<Checklist>,
    action: String,
    revision: u64,
    saved: bool,
}
impl Pending {
    fn applicable(&self, w: &Workspace) -> bool {
        self.space == w.spaces.id
            && self.checklist.as_ref().is_none_or(|list| {
                items(w, list.panel, list.component) == Some(list.items.as_slice())
            })
    }
    fn key(&self) -> (Id, bool) {
        (self.space, self.checklist.is_some())
    }
}

impl Control {
    pub(crate) fn clear_workflows(&mut self) {
        self.workflows.clear();
        self.workflow_queue.clear();
    }
    pub(super) fn forget_action(&mut self, id: &str) {
        self.actions.remove(id);
        self.workflows.retain(|_, v| v != id);
        self.workflow_queue.retain(|v| v.action != id);
    }
    pub(super) fn bind_workflow(&mut self, key: (Id, bool), action: Option<String>) {
        self.workflow_queue.retain(|v| v.key() != key);
        if let Some(id) = action {
            self.workflows.insert(key, id);
        } else {
            self.workflows.remove(&key);
        }
    }
    fn enqueue(&mut self, w: &Workspace, revision: u64, checklist: Option<Checklist>) {
        let key = (w.spaces.id, checklist.is_some());
        if let Some(action) = self.workflows.get(&key) {
            self.workflow_queue.push(Pending {
                space: key.0,
                checklist,
                action: action.clone(),
                revision,
                saved: false,
            });
        }
    }
    pub(crate) fn workspace_changed(&mut self, w: &Workspace, switched: bool, rev: u64) {
        if switched {
            self.workflow_queue.clear();
            self.enqueue(w, rev, None);
        } else {
            self.workflow_queue.retain(|p| p.applicable(w));
        }
    }
    pub(crate) fn checklist_changed(
        &mut self,
        w: &Workspace,
        revision: u64,
        panel: Id,
        component: usize,
    ) {
        self.workflow_queue.retain(|p| {
            p.checklist
                .as_ref()
                .is_none_or(|list| list.panel != panel || list.component != component)
        });
        if self.workflows.contains_key(&(w.spaces.id, true))
            && let Some(items) = items(w, panel, component)
            && !items.is_empty()
            && items.iter().all(|i| i.checked)
        {
            self.enqueue(
                w,
                revision,
                Some(Checklist {
                    panel,
                    component,
                    items: items.to_vec(),
                }),
            );
        }
    }
    pub(crate) fn workflow_receipt(&mut self, revision: u64, ok: bool) {
        self.workflow_queue.retain_mut(|pending| {
            if pending.revision != revision {
                return true;
            }
            pending.saved = ok;
            ok
        });
    }
    fn ready_workflow(&mut self, w: &Workspace) -> Option<Pending> {
        if self.in_flight() {
            return None;
        }
        while let Some(index) = self.workflow_queue.iter().position(|p| p.saved) {
            let event = self.workflow_queue.remove(index);
            if event.applicable(w) && self.workflows.get(&event.key()) == Some(&event.action) {
                return Some(event);
            }
        }
        None
    }
}
impl App {
    pub(crate) fn offer_workflows(&mut self) {
        if self.control.workflow_queue.is_empty()
            || !self.running
            || self.diagnostic
            || self.save_error
            || self.drag.is_some()
            || self.guard.frozen()
            || self.panels.values().any(|p| p.editor.is_some())
            || self
                .settings
                .as_ref()
                .is_some_and(settings::Settings::previewing)
        {
            return;
        }
        while let Some(event) = self.control.ready_workflow(&self.session.live) {
            let reason = if event.checklist.is_some() {
                tr("已完成整张清单。")
            } else {
                tr("已进入工作空间。")
            };
            self.offer_registered(&event.action, reason);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn card(w: &mut Workspace) -> Id {
        w.add(
            "任务".into(),
            Kind::Widget(vec![Component::Checklist {
                items: vec![ChecklistItem {
                    id: "a".into(),
                    text: "保存结果".into(),
                    checked: true,
                }],
            }]),
        )
    }
    #[test]
    fn unchecking_and_replacing_a_complete_list_cancel_delayed_prompts() {
        let mut c = Control::default();
        let mut w = Workspace::default();
        let id = card(&mut w);
        c.bind_workflow((1, true), Some("open".into()));
        c.checklist_changed(&w, 2, id, 0);
        let task = items(&w, id, 0).unwrap()[0].clone();
        w.set_task(id, &task);
        c.checklist_changed(&w, 3, id, 0);
        c.workflow_receipt(2, true);
        assert!(c.ready_workflow(&w).is_none());
        w.set_task(id, &items(&w, id, 0).unwrap()[0].clone());
        c.checklist_changed(&w, 4, id, 0);
        c.workflow_receipt(4, true);
        let Kind::Widget(v) = &mut w.panels.last_mut().unwrap().kind else {
            panic!()
        };
        let Component::Checklist { items } = &mut v[0] else {
            panic!()
        };
        items[0].text = "替换任务".into();
        assert!(c.ready_workflow(&w).is_none());
    }
    #[test]
    fn queued_work_only_survives_its_own_save_and_original_authorization() {
        let mut c = Control::default();
        let mut w = Workspace::default();
        let a = card(&mut w);
        let b = card(&mut w);
        c.bind_workflow((1, true), Some("open".into()));
        c.checklist_changed(&w, 3, a, 0);
        c.checklist_changed(&w, 4, b, 0);
        c.workflow_receipt(3, false);
        assert!(c.ready_workflow(&w).is_none());
        c.moving = true;
        c.workflow_receipt(4, true);
        assert!(c.ready_workflow(&w).is_none());
        c.moving = false;
        assert_eq!(c.ready_workflow(&w).unwrap().checklist.unwrap().panel, b);
        assert!(c.ready_workflow(&w).is_none());
        c.checklist_changed(&w, 5, b, 0);
        c.forget_action("open");
        c.bind_workflow((1, true), Some("open".into()));
        c.workflow_receipt(5, true);
        assert!(c.ready_workflow(&w).is_none());
    }
    #[test]
    fn switching_back_or_replacing_the_profile_never_resumes_old_work() {
        let mut c = Control::default();
        let mut w = Workspace::default();
        c.bind_workflow((1, false), Some("open".into()));
        c.workspace_changed(&w, true, 2);
        w.new_space("空白".into(), "clean", false).unwrap();
        c.workspace_changed(&w, true, 3);
        w.switch(1).unwrap();
        c.workspace_changed(&w, true, 4);
        c.workflow_receipt(2, true);
        assert!(c.ready_workflow(&w).is_none());
        c.workflow_receipt(4, true);
        assert_eq!(c.ready_workflow(&w).unwrap().action, "open");
        c.workspace_changed(&w, true, 5);
        c.clear_workflows();
        c.workflow_receipt(5, true);
        assert!(c.ready_workflow(&w).is_none() && c.workflows.is_empty());
    }
}
