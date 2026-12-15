//! Portable recipes contain event slots and opaque action identifiers only.
//! Neither file import nor copying from a peer is a source of authorization.
use super::*;
use sirius_storage::Validate;

#[derive(Serialize, Deserialize, Debug, PartialEq, Eq)]
enum Format {
    #[serde(rename = "sirius.workflow.v1")]
    Workflow,
}

#[derive(Serialize, Deserialize, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Template {
    format: Format,
    on_enter: Option<String>,
    on_checklist_complete: Option<String>,
}

impl Validate for Template {
    fn valid(&self) -> bool {
        (self.on_enter.is_some() || self.on_checklist_complete.is_some())
            && self
                .on_enter
                .iter()
                .chain(&self.on_checklist_complete)
                .all(|id| valid_action_id(id))
    }
}

type Target = (u64, Option<u32>, Id);

impl Control {
    pub(super) fn has_workflow(&self, space: Id) -> bool {
        [false, true]
            .iter()
            .any(|&event| self.workflows.contains_key(&(space, event)))
    }
    fn capture_template(&self, space: Id) -> Template {
        Template {
            format: Format::Workflow,
            on_enter: self.workflows.get(&(space, false)).cloned(),
            on_checklist_complete: self.workflows.get(&(space, true)).cloned(),
        }
    }
    fn workflow_target(&self, w: &Workspace) -> Target {
        (self.generation, w.spaces.document, w.spaces.id)
    }
    fn apply_template(
        &mut self,
        w: &Workspace,
        target: Target,
        template: Template,
        approve: impl FnOnce(&str) -> bool,
    ) -> Result<(), String> {
        if self.workflow_target(w) != target || self.in_flight() {
            return Err(tr("工作空间或授权状态已改变，请重新选择模板。").into());
        }
        if !template.valid() {
            return Err(tr("模板无效或没有绑定任何动作。").into());
        }
        let space = w.spaces.id;
        let mut review = tf!(
            "当前工作空间　{}\n\n套用后将替换以下两项事件绑定，取消该空间尚未处理的提示。只在本次运行有效。\n",
            w.spaces.name
        );
        for (checklist, event, next) in [
            (false, tr("进入工作空间"), &template.on_enter),
            (true, tr("完成整张清单"), &template.on_checklist_complete),
        ] {
            let prior = self
                .workflows
                .get(&(space, checklist))
                .map_or(tr("无操作"), String::as_str);
            review.push_str(&format!("\n{event}　{prior} → "));
            if let Some(id) = next {
                let action = self
                    .actions
                    .get(id)
                    .ok_or_else(|| tf!("请先注册动作「{id}」。"))?;
                review.push_str(&format!("{id}\n{}\n", action.label()));
            } else {
                review.push_str(tr("无操作"));
                review.push('\n');
            }
        }
        review.push_str(tr("\n套用模板不会启动程序。以后每次启动仍需在本机确认。"));
        if approve(&review) {
            self.bind_workflow((space, false), template.on_enter);
            self.bind_workflow((space, true), template.on_checklist_complete);
        }
        Ok(())
    }
}

impl App {
    pub(super) fn save_workflow_template(&mut self) {
        let recipe = self.control.capture_template(self.state().spaces.id);
        if !recipe.valid() || self.diagnostic {
            return;
        }
        let Some(name) = prompt(tr("模板文件名（只保存事件和动作 ID）"), tr("工作流"))
        else {
            return;
        };
        if name.chars().count() > 64
            || !name
                .chars()
                .all(|ch| ch.is_alphanumeric() || matches!(ch, ' ' | '_' | '-'))
        {
            return error(tr(
                "名称限 64 个字符，请使用文字、数字、空格、下划线或连字符。",
            ));
        }
        let Some(dir) = pick(true) else { return };
        let dest = dir.join(format!("Sirius-Workflow-{name}.json"));
        self.worker(
            move || {
                sirius_storage::export(&dest, 1, &recipe)
                    .map_err(|e| tf!("无法保存模板，未覆盖已有文件。\n{e}"))?;
                Ok(dest)
            },
            |app, result| match result {
                Ok(path) => {
                    if confirm(&tf!(
                        "工作流模板已保存。\n{}\n\n在文件资源管理器中定位？",
                        path.display()
                    )) {
                        app.sink.launch(path, true);
                    }
                }
                Err(reason) => error(&reason),
            },
        );
    }
    pub(super) fn load_workflow_template(&mut self) {
        if self.diagnostic {
            return;
        }
        let Some(file) = pick(false) else { return };
        let target = self.control.workflow_target(self.state());
        self.control.moving = true;
        self.worker(
            move || {
                sirius_storage::import::<Template>(&file).map_err(|_| {
                    tr("无法读取工作流模板，请检查文件类型、版本和校验码。").to_string()
                })
            },
            move |app, result| {
                app.control.moving = false;
                if !app.running {
                    return;
                }
                match result {
                    Ok(recipe) => app.review_workflow(target, recipe),
                    Err(reason) => error(&reason),
                }
            },
        );
    }
    pub(super) fn copy_workflow(&mut self, from: Id) {
        let target = self.control.workflow_target(self.state());
        self.review_workflow(target, self.control.capture_template(from));
    }
    fn review_workflow(&mut self, target: Target, mut recipe: Template) {
        if self.diagnostic {
            return;
        }
        if target != self.control.workflow_target(self.state()) {
            return error(tr("工作空间或授权状态已改变，请重新选择模板。"));
        }
        // When a name is not registered here, only offer live, locally
        // authorized alternatives. Dismissing either menu cancels both slots.
        let ids = self.control.actions.keys().cloned().collect::<Vec<_>>();
        for (event, slot) in [
            (tr("进入工作空间"), &mut recipe.on_enter),
            (tr("完成整张清单"), &mut recipe.on_checklist_complete),
        ] {
            let Some(id) = slot else { continue };
            if ids.contains(id) {
                continue;
            }
            if ids.is_empty() {
                return error(tr("请先在「L4　已授权动作」注册本次会话要使用的动作。"));
            }
            let menu = Menu::new();
            menu.item(
                0,
                &tf!("{event}　「{id}」未授权，请选择替代动作"),
                false,
                false,
            );
            menu.line();
            for (i, name) in ids.iter().enumerate() {
                menu.add(1 + i, name);
            }
            menu.line();
            menu.add(100, tr("不绑定此事件"));
            menu.add(101, tr("取消套用"));
            match menu.show(self.owner) {
                100 => *slot = None,
                n @ 1..=64 => *slot = Some(ids[n - 1].clone()),
                _ => return,
            }
        }
        if let Err(e) = self
            .control
            .apply_template(&self.session.live, target, recipe, |text| {
                win::review(tr("核对工作流与本机动作"), text, Some(tr("套用模板")))
            })
        {
            error(&e);
        }
    }
}

#[cfg(test)]
mod tests;
