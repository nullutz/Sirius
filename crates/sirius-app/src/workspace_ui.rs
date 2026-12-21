use super::*;
use sirius_i18n::{t as tr, tf};
use sirius_render::{ChecklistItem, Component};
use spaces::TEMPLATES;

impl App {
    pub fn workspace_edit(&mut self, f: impl FnOnce(&mut Workspace) -> Result<(), String>) {
        if self.guard.frozen() {
            return error(tr("显示器配置正在变化，稳定后请重试。"));
        }
        self.commit_rename();
        let mut next = self.state().clone();
        if let Err(e) = f(&mut next) {
            return error(&e);
        }
        let id = next.spaces.id;
        let switched = self.state().spaces.id != id;
        self.edit(|v| *v = next);
        if switched && self.state().spaces.id == id {
            self.hidden = false;
            self.sync();
        }
    }
    pub fn next_workspace(&mut self) {
        let all = self.state().spaces_list();
        if all.len() < 2 {
            return self.workspace_menu();
        }
        let i = all
            .iter()
            .position(|(id, _)| *id == self.state().spaces.id)
            .unwrap();
        self.workspace_edit(|s| s.switch(all[(i + 1) % all.len()].0));
    }
    pub fn workspace_menu(&mut self) {
        let menu = Menu::new();
        let all = self.state().spaces_list();
        let can_add = all.len() < spaces::MAX_SPACES;
        let remove = Menu::new();
        for (i, (id, name)) in all.iter().enumerate() {
            let current = *id == self.state().spaces.id;
            menu.item(100 + i, name, true, current);
            if !current {
                remove.add(200 + i, name)
            }
        }
        menu.line();
        let add = Menu::new();
        for (i, (_, name)) in TEMPLATES.iter().enumerate() {
            add.item(10 + i, tr(name), can_add, false)
        }
        menu.sub(tr("从模板新建"), add);
        menu.item(1, tr("复制当前工作空间…"), can_add, false);
        menu.add(2, tr("重命名当前工作空间…"));
        if all.len() > 1 {
            menu.sub(tr("移除工作空间"), remove);
        }
        menu.add(3, tr("导出当前工作空间…"));
        menu.item(4, tr("导入为新工作空间…"), can_add, false);
        menu.line();
        menu.add(5, tr("平铺可见面板…"));
        menu.add(24, tr("管理分类规则…"));
        menu.add(6, tr("新建任务卡片…"));
        menu.item(15, tr("新建音乐播放器"), !self.guard.frozen(), false);
        menu.item(16, tr("新建日程表"), !self.guard.frozen(), false);
        menu.item(
            9,
            tr("双击桌面空白处显隐面板"),
            !self.diagnostic,
            self.desktop_double_click_enabled(),
        );
        menu.add(7, tr("全局搜索…\tCtrl+Alt+F"));
        menu.add(8, tr("下一个工作空间\tCtrl+Alt+→"));
        match menu.show(self.owner) {
            i @ 100..=131 => self.workspace_edit(|s| s.switch(all[i - 100].0)),
            i @ 200..=231 => {
                let (id, name) = &all[i - 200];
                if confirm(&tf!("移除「{name}」及其布局和引用？原文件保留，可以撤销。"))
                {
                    self.workspace_edit(|s| s.remove_space(*id))
                }
            }
            i @ (1 | 10..=14) => {
                let (key, title) = if i == 1 {
                    ("default", self.state().spaces.name.as_str())
                } else {
                    let (key, title) = TEMPLATES[i - 10];
                    (key, tr(title))
                };
                let name = self.state().suggested_space_name(title, i == 1);
                if let Some(name) = prompt(tr("新工作空间名称"), &name) {
                    self.workspace_edit(|s| s.new_space(name, key, i == 1).map(|_| ()))
                }
            }
            2 => {
                if let Some(n) = prompt(tr("工作空间名称"), &self.state().spaces.name) {
                    if let Err(e) = self
                        .state()
                        .check_space_name(&n, Some(self.state().spaces.id))
                    {
                        return error(&e);
                    }
                    self.edit(|s| s.spaces.name = n.trim().to_owned())
                }
            }
            3 => {
                if let Some(dir) = pick(true) {
                    self.commit_rename();
                    if let Err(e) = self.writer.export(
                        self.revision,
                        Arc::new(self.state().without_peers()),
                        dir.join(format!("Workspace-{}.json", stamp())),
                    ) {
                        error(&e);
                    }
                }
            }
            4 => {
                if let Some(file) = pick(false)
                    && let Err(e) = self.writer.import(file, true)
                {
                    error(&e);
                }
            }
            5 => {
                if confirm(tr(
                    "按显示器平铺当前可见面板？锁定、隐藏和离线面板保留原位。可以一步撤销。",
                )) {
                    let ids = self
                        .panels
                        .iter()
                        .filter_map(|(&id, p)| p.shown.then_some(id))
                        .collect::<Vec<_>>();
                    let t = self.topo.clone();
                    self.workspace_edit(|s| s.tile(&t, &ids))
                }
            }
            6 => self.new_card(None),
            15 => self.create_media_player(None),
            16 => self.create_calendar_panel(None),
            24 => self.command(24),
            7 => self.global_search(),
            8 if all.len() > 1 => self.next_workspace(),
            9 if !self.diagnostic => self.toggle_desktop_double_click(),
            _ => {}
        }
    }
    pub fn toggle_share(&mut self, id: Id) {
        if self.state().spaces.shared.contains(&id) {
            if confirm(tr(
                "结束共享，仅在当前工作空间保留面板？其他工作空间会移除该引用和相关规则，可以撤销。",
            )) {
                self.edit(|s| s.remove_shared(id));
            }
        } else if confirm(tr(
            "将面板共享到所有工作空间？标题、外观和固定内容将同步，各空间仍分别保存位置、可见性和分类规则。",
        )) {
            self.edit(|s| {
                s.spaces.shared.insert(id);
            });
        }
    }
    pub fn new_card(&mut self, panel: Option<Id>) {
        let Some(text) = prompt(
            if panel.is_some() {
                tr("新增待办")
            } else {
                tr("新任务卡片的第一项待办")
            },
            "",
        ) else {
            return;
        };
        let item = ChecklistItem {
            id: format!("task-{}", stamp()),
            text,
            checked: false,
        };
        let topo = self.topo.clone();
        let occupied = self
            .panels
            .values()
            .filter(|p| p.shown)
            .map(|p| p.rect)
            .collect::<Vec<_>>();
        let at = cursor();
        self.workspace_edit(|s| {
            if let Some(id) = panel {
                let p = s
                    .panels
                    .iter_mut()
                    .find(|p| p.id == id)
                    .ok_or(tr("面板不存在"))?;
                let Kind::Widget(v) = &mut p.kind else {
                    return Err(tr("请选择任务卡片").into());
                };
                if let Some(Component::Checklist { items }) = v
                    .iter_mut()
                    .find(|c| matches!(c, Component::Checklist { .. }))
                {
                    items.push(item);
                } else {
                    v.push(Component::Checklist { items: vec![item] })
                }
                recalc(v);
            } else {
                let id = s
                    .new_group(
                        &topo,
                        false,
                        sirius_core::Rect {
                            x: at.x,
                            y: at.y,
                            w: 1,
                            h: 1,
                        },
                        &occupied,
                    )
                    .ok_or(tr("没有可用的面板位置"))?;
                let p = s.panels.iter_mut().find(|p| p.id == id).unwrap();
                p.title = tr("今日任务").into();
                p.kind = Kind::Widget(vec![
                    Component::ProgressBar { value: 0.0 },
                    Component::Checklist { items: vec![item] },
                ]);
            }
            Ok(())
        })
    }
    pub fn widget_click(&mut self, id: Id, component: usize, item: Option<usize>) {
        let Some(Panel {
            kind: Kind::Widget(v),
            ..
        }) = self.state().panel(id)
        else {
            return;
        };
        match (v.get(component), item) {
            (Some(Component::Checklist { items }), Some(i)) => {
                let Some(task) = items.get(i).cloned() else {
                    return;
                };
                self.session.toggle_task(id, &task);
                self.session
                    .history
                    .event(self.revision + 1, "desktop", "checklist");
                self.persist();
                self.sync();
                self.control
                    .checklist_changed(&self.session.live, self.revision, id, component);
            }
            (Some(Component::ActionButton { action_id, .. }), None) => {
                let action = action_id.clone();
                self.invoke_registered(&action)
            }
            _ => {}
        }
    }
}
/// An adjacent progress bar is the completion fraction for its own checklist.
/// Other progress metrics remain under the author's control.
pub(crate) fn recalc(components: &mut [Component]) {
    for i in 1..components.len() {
        let (left, right) = components.split_at_mut(i);
        if let Component::ProgressBar { value } = &mut left[i - 1]
            && let Component::Checklist { items } = &right[0]
            && !items.is_empty()
        {
            *value = items.iter().filter(|v| v.checked).count() as f64 / items.len() as f64;
        }
    }
}
