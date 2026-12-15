//! Trusted local interaction. There is deliberately no request that can
//! create a grant, register an executable, approve a preview or edit a workflow.
use super::*;
use sirius_automation::{Conflict, MoveRequest};
use std::{
    fs,
    os::windows::fs::MetadataExt,
    path::{Component, Path},
};

fn valid_action_id(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

mod snapshots;
mod templates;

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Action {
    path: PathBuf,
    parent: Grant,
    fingerprint: String,
    project: Option<Grant>,
}
impl Action {
    // Check the record without reopening or re-authorizing a possibly
    // replaced tool. run() pins the original directories and checks its hash.
    pub(super) fn valid_record(&self, id: &str) -> bool {
        valid_action_id(id)
            && self.path.is_absolute()
            && self.path.parent() == Some(self.parent.path())
            && self
                .path
                .extension()
                .is_some_and(|s| s.eq_ignore_ascii_case("exe"))
            && self.fingerprint.len() == 64
            && self.fingerprint.bytes().all(|c| c.is_ascii_hexdigit())
            && self.project.as_ref().is_none_or(|g| g.path().is_absolute())
    }
    pub(super) fn register(path: PathBuf, folder: Option<PathBuf>) -> Result<Self, String> {
        let parent = Grant::authorize(path.parent().ok_or(tr("请选择本机应用"))?)?;
        let (fingerprint, _) = Self::locked_executable(&path)?;
        let project = folder.as_deref().map(Grant::authorize).transpose()?;
        Ok(Self {
            path,
            parent,
            fingerprint,
            project,
        })
    }
    fn locked_executable(path: &Path) -> Result<(String, fs::File), String> {
        use std::os::windows::fs::OpenOptionsExt;
        let meta = fs::symlink_metadata(path).map_err(|_| tr("无法读取工具"))?;
        if !meta.is_file()
            || meta.file_attributes() & 0x400 != 0
            || !path
                .extension()
                .is_some_and(|s| s.eq_ignore_ascii_case("exe"))
        {
            return Err(tr("请选择本地应用的 .exe 文件，不能使用链接或脚本").into());
        }
        // Deny writes and replacement while the image is verified and launched.
        let mut input = fs::File::options()
            .read(true)
            .share_mode(1)
            .open(path)
            .map_err(|_| tr("无法锁定所选程序"))?;
        let mut hasher = Sha256::new();
        use std::io::Read;
        let mut buf = [0u8; 65536];
        loop {
            let n = input.read(&mut buf).map_err(|_| tr("程序校验失败"))?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
        }
        Ok((hex(&hasher.finalize()), input))
    }
    fn run(&self, deadline: Option<Instant>) -> Result<(), String> {
        let _parent = self.parent.pin()?;
        let _project = self.project.as_ref().map(Grant::pin).transpose()?;
        let (fingerprint, _lock) = Self::locked_executable(&self.path)?;
        if fingerprint != self.fingerprint {
            return Err(tr("工具内容已更改，请重新授权").into());
        }
        let mut cmd = std::process::Command::new(&self.path);
        if let Some(project) = &self.project {
            cmd.arg(project.path());
        }
        cmd.env_remove("SIRIUS_TOKEN");
        check_deadline(deadline)?;
        let mut child = cmd.spawn().map_err(|_| tr("工具启动失败"))?;
        std::thread::spawn(move || {
            let _ = child.wait();
        });
        Ok(())
    }
    fn label(&self) -> String {
        let mut text = self.path.display().to_string();
        if let Some(p) = &self.project {
            text.push_str(&tf!("\n项目目录　{}", p.path().display()));
        }
        text
    }
}

fn move_conflict(args: &Value) -> Result<Conflict, String> {
    match args.get("conflict") {
        None => Ok(Conflict::Abort),
        Some(value) => match value.as_str() {
            Some("abort") => Ok(Conflict::Abort),
            Some("skip") => Ok(Conflict::Skip),
            Some("rename") => Ok(Conflict::Rename),
            _ => Err(tr("conflict 仅支持 abort、skip 或 rename").into()),
        },
    }
}

impl Control {
    pub fn in_flight(&self) -> bool {
        self.moving || self.pending.is_some()
    }
    fn targets(&self) -> Vec<Grant> {
        self.grants.values().cloned().collect()
    }
    fn requests(&self, a: &Value) -> Result<Vec<MoveRequest>, String> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct File {
            root_id: Id,
            name: String,
        }
        let files: Vec<File> = read(&a["files"])?;
        let root = |id: &Id| {
            self.grants
                .get(id)
                .map(Grant::path)
                .ok_or(tr("未知或未授权的目录编号"))
        };
        let dst = root(&read(&a["destination_id"])?)?;
        if !(1..=100).contains(&files.len()) {
            return Err(tr("每次移动需 1 至 100 个文件").into());
        }
        files
            .into_iter()
            .map(|f| {
                let name = &f.name;
                if name.contains(['\\', '/', ':'])
                    || !matches!(
                        Path::new(name).components().next(),
                        Some(Component::Normal(_))
                    )
                {
                    return Err(tr("必须使用单个文件名").into());
                }
                Ok(MoveRequest {
                    source: root(&f.root_id)?.join(name),
                    target: dst.join(name),
                })
            })
            .collect()
    }
}
struct ReceiptTarget {
    key: String,
    hash: String,
    reply: Sender<Value>,
    deadline: Instant,
}
fn check_deadline(deadline: Option<Instant>) -> Result<(), String> {
    if deadline.is_some_and(|end| Instant::now() >= end) {
        return Err(tr("确认已超时，未执行。请重新发起请求。").into());
    }
    Ok(())
}
impl App {
    pub(super) fn worker<T: Send + 'static>(
        &self,
        job: impl FnOnce() -> Result<T, String> + Send + 'static,
        done: impl FnOnce(&mut Self, Result<T, String>) + Send + 'static,
    ) {
        let sink = self.sink.clone();
        std::thread::spawn(move || {
            let result = job();
            sink.send(Reply::Finished(Box::new(move |app| done(app, result))));
        });
    }
    pub fn control_menu(&mut self) {
        let c = &self.control;
        let connected = c.connected();
        let m = Menu::new();
        m.item(
            1,
            tr("L0　允许 CLI / MCP 本机接入（记住 L0–L4 选择）"),
            !self.diagnostic,
            connected,
        );
        m.add(15, tr("查看 MCP stdio 程序路径…"));
        m.item(
            2,
            tr("查看本次接入令牌（HTTP / 兼容模式）…"),
            connected,
            false,
        );
        m.item(3, tr("L1　允许创建和更新卡片"), connected, c.widgets);
        m.item(
            4,
            tr("L2　允许读取图标名称、整理分组和修改布局及工作空间"),
            connected,
            c.layout,
        );
        let snapshots = snapshots::SnapshotMenu::attach(self, &m);
        m.line();
        m.item(
            5,
            tr("L3　允许请求移动文件，每次确认"),
            connected,
            c.file_moves,
        );
        let roots = Menu::new();
        roots.add(6, tr("授权目录…"));
        let grants = c.grants.keys().copied().collect::<Vec<_>>();
        for (i, id) in grants.iter().enumerate() {
            roots.add(
                i + 100,
                &tf!("撤销 #{id}　{}", c.grants[id].path().display()),
            );
        }
        m.sub(tr("文件操作目录"), roots);
        m.add(7, tr("恢复中断的移动…"));
        m.add(11, tr("修复已移动的固定引用…"));
        let actions = Menu::new();
        actions.add(8, tr("注册应用…"));
        actions.add(9, tr("注册项目启动器…"));
        let ids = c.actions.keys().cloned().collect::<Vec<_>>();
        for (i, id) in ids.iter().enumerate() {
            actions.add(200 + i, &tf!("撤销授权　{id}"));
        }
        m.sub(tr("L4　已授权动作"), actions);
        for (n, title) in [tr("进入当前工作空间时"), tr("完成整张清单时")]
            .iter()
            .enumerate()
        {
            let sub = Menu::new();
            let trigger = c.workflows.get(&(self.state().spaces.id, n == 1));
            let base = 300 + 100 * n;
            sub.item(base, tr("无操作"), true, trigger.is_none());
            for (i, id) in ids.iter().enumerate() {
                sub.item(base + 1 + i, &tf!("启动　{id}…"), true, trigger == Some(id));
            }
            m.sub(title, sub);
        }
        let templates = Menu::new();
        let space = self.state().spaces.id;
        let bound = c.has_workflow(space);
        templates.item(12, tr("保存当前工作流为模板…"), bound, false);
        templates.add(13, tr("从模板文件套用…"));
        let peers = self
            .state()
            .spaces_list()
            .into_iter()
            .filter(|(id, _)| *id != space && c.has_workflow(*id))
            .collect::<Vec<_>>();
        if !peers.is_empty() {
            let copy = Menu::new();
            for (i, (_, name)) in peers.iter().enumerate() {
                copy.add(500 + i, name);
            }
            templates.sub(tr("从其他工作空间复制"), copy);
        }
        templates.line();
        templates.item(14, tr("清除当前工作流…"), bound, false);
        m.sub(tr("工作流模板"), templates);
        m.line();
        m.add(10, tr("关闭接入并撤销所有授权"));
        let n = m.show(self.owner);
        if n == 0 {
            return;
        }
        if self.control.in_flight() {
            return error(tr("当前操作尚未完成，请稍后重试。"));
        }
        match n {
            1 => self.toggle_access(),
            15 => {
                let Ok(exe) = std::env::current_exe() else {
                    return error(tr("无法定位程序目录"));
                };
                win::details(
                    tr("MCP stdio · 复制程序路径，参数可留空"),
                    &exe.with_file_name("sirius-mcp.exe").display().to_string(),
                    false,
                );
            }
            2 => {
                win::details(tr("SIRIUS_TOKEN · 关闭连接后失效"), &c.token, false);
            }
            3 => {
                self.control.widgets = !c.widgets;
                self.save_access();
            }
            4 => {
                self.control.layout = !c.layout;
                self.control.invalidate_items();
                self.save_access();
            }
            5 => {
                self.control.file_moves = !c.file_moves;
                self.control.previews.clear();
                self.save_access();
            }
            6 => {
                if let Some(dir) = pick(true) {
                    if c.grants.len() >= 64 {
                        return error(tr("最多授权 64 个目录"));
                    }
                    if !confirm(&tf!(
                        "允许在下列目录内预览文件移动并记住此授权？已开启 L3 的客户端可查询文件名，每次实际移动仍需本地确认。\n\n{}",
                        dir.display()
                    )) {
                        return;
                    }
                    let generation = c.generation;
                    self.worker(
                        move || Grant::authorize(&dir),
                        move |app, r| {
                            if app.control.generation == generation {
                                match r {
                                    Ok(grant) => {
                                        if app.control.grants.len() >= 64 {
                                            return error(tr("最多授权 64 个目录"));
                                        }
                                        let Some(next) = app.control.next.checked_add(1) else {
                                            return error(tr("最多授权 64 个目录"));
                                        };
                                        app.control.next = next;
                                        app.control.grants.insert(app.control.next, grant);
                                        app.save_access();
                                    }
                                    Err(e) => error(&e),
                                }
                            }
                        },
                    )
                }
            }
            7 => {
                let log = self.root.join("moves");
                self.worker(
                    move || sirius_automation::pending(&log),
                    |app, r| {
                        let plans = match r {
                            Ok(v) => v,
                            Err(e) => return error(&e),
                        };
                        if plans.is_empty() {
                            return error(tr("没有待恢复的移动。"));
                        }
                        let m = Menu::new();
                        for (i, p) in plans.iter().enumerate() {
                            m.add(i + 1, p.id())
                        }
                        let choice = m.show(app.owner);
                        if choice > 0
                            && let Some(p) = plans.into_iter().nth(choice - 1)
                        {
                            app.run_move(p, None);
                        }
                    },
                )
            }
            8 | 9 => self.register_action(n == 9),
            10 => self.revoke_access(),
            11 => self.repair_moved_pins(),
            12 => self.save_workflow_template(),
            13 => self.load_workflow_template(),
            14 if confirm(tr(
                "清除当前工作空间的两项事件绑定与待处理提示？已注册动作和模板文件会保留。",
            )) =>
            {
                self.control.bind_workflow((space, false), None);
                self.control.bind_workflow((space, true), None);
            }
            500..=531 => {
                if let Some((from, _)) = peers.get(n - 500) {
                    self.copy_workflow(*from);
                }
            }
            snapshots::FIRST..=snapshots::LAST => snapshots.review(self, n),
            100..=163 => {
                self.control.grants.remove(&grants[n - 100]);
                self.control.previews.clear();
                self.save_access();
            }
            200..=263 => {
                let id = &ids[n - 200];
                self.control.forget_action(id);
                self.save_access();
            }
            300..=364 | 400..=464 => {
                let key = (self.state().spaces.id, n >= 400);
                let action = (!n.is_multiple_of(100)).then(|| ids[n % 100 - 1].clone());
                self.control.bind_workflow(key, action);
            }
            _ => {}
        }
    }
    // The file journal and the workspace have separate durable commits.
    // Recover the gap between them without replaying any file operation.
    fn repair_moved_pins(&mut self) {
        if self.control.grants.is_empty() {
            return error(tr("请先授权原目录及目标目录。"));
        }
        if self.diagnostic
            || self.control.in_flight()
            || !confirm(tr(
                "检查已完成的移动记录并修复当前配置和撤销历史中的固定引用？仅核对本机授权的目录、文件路径和身份。不会再次移动或修改文件。",
            ))
        {
            return;
        }
        let grants = self.control.targets();
        let log = self.root.join("moves");
        self.control.moving = true;
        self.worker(
            move || sirius_automation::completed_relocations(&log, &grants),
            |app, result| {
                app.control.moving = false;
                let changes = match result {
                    Ok(changes) => changes,
                    Err(e) => return error(&e),
                };
                let n=app.session.relocate(&changes);
                if n > 0 {
                    app.session.history.event(app.revision + 1,"desktop","repair_moved_pins");
                    app.persist();
                    app.scan();
                }
                win::details(tr("修复固定引用"), &tf!("已更新 {n} 处引用（含共享副本和撤销记录）。无法核实身份、目录未授权或目标已固定的项目会保留原样。"),false);
            },
        );
    }
    fn register_action(&mut self, project: bool) {
        let Some(id) = prompt(
            tr("动作 ID，仅字母、数字、点、下划线或连字符"),
            "open_project",
        ) else {
            return;
        };
        if !valid_action_id(&id)
            || self.control.actions.contains_key(&id)
            || self.control.actions.len() >= 64
        {
            return error(tr("动作已存在、名称不合法或已达数量上限。"));
        }
        let Some(path) = pick(false) else { return };
        let dir = if project {
            let Some(p) = pick(true) else { return };
            Some(p)
        } else {
            None
        };
        let gen_id = self.control.generation;
        self.worker(
            move || Action::register(path, dir),
            move |app, result| {
                if gen_id != app.control.generation || app.control.actions.contains_key(&id) {
                    return;
                }
                if app.control.actions.len() >= 64 {
                    return error(tr("最多授权 64 个动作。"));
                }
                let action = match result {
                    Ok(v) => v,
                    Err(e) => return error(&e),
                };
                let text = tf!("在本机记住动作「{id}」？已连接的客户端和卡片可以请求启动，执行前会再次确认。\n\n{}",
                    action.label()
                );
                if confirm(&text) {
                    app.control.actions.insert(id, action);
                    app.save_access();
                }
            },
        );
    }
    pub fn invoke_registered(&mut self, id: &str) {
        self.offer_registered(id, "");
    }
    pub(super) fn offer_registered(&mut self, id: &str, reason: &str) {
        if let Err(e) = self.run_action(id, None, reason) {
            error(&e);
        }
    }
    fn run_action(
        &mut self,
        id: &str,
        target: Option<ReceiptTarget>,
        reason: &str,
    ) -> Result<(), String> {
        let action = self
            .control
            .actions
            .get(id)
            .ok_or(tr("该动作尚未在本机授权"))?
            .clone();
        if self.diagnostic || self.control.in_flight() {
            return Err(tr("当前无法执行此动作").into());
        }
        if !confirm(&tf!(
            "{reason}允许启动已注册动作「{id}」？\n\n{}",
            action.label()
        )) {
            return if target.is_some() {
                Err(tr("未执行该动作").into())
            } else {
                Ok(())
            };
        }
        let deadline = target.as_ref().map(|t| t.deadline);
        check_deadline(deadline)?;
        self.control.moving = true;
        self.worker(
            move || action.run(deadline),
            move |app, res| {
                app.complete_effect("run_action", target, res.map(|_| json!({"launched":true})))
            },
        );
        Ok(())
    }
    pub(super) fn preview_move(&mut self, a: &Value, reply: Sender<Value>) -> Result<(), String> {
        if self.control.moving {
            return Err(tr("已有文件任务").into());
        }
        let conflict = move_conflict(a)?;
        let requests = self.control.requests(a)?;
        let grants = self.control.targets();
        let generation = self.control.generation;
        self.control.moving = true;
        self.worker(
            move || sirius_automation::preview(&grants, &requests, conflict),
            move |app, result| {
                app.control.moving = false;
                let c = &mut app.control;
                c.previews
                    .retain(|_, (created, _)| created.elapsed() < Duration::from_secs(300));
                let response = match result {
                    Ok(p) if c.file_moves && c.generation == generation && c.previews.len() < 8 => {
                        let result = success(app.revision, p.redacted());
                        c.previews.insert(p.id().into(), (Instant::now(), p));
                        result
                    }
                    _ => fail(tr("无法生成预览，请检查授权、文件、目标冲突和待确认数量")),
                };
                let _ = reply.send(response);
            },
        );
        Ok(())
    }
    pub(super) fn external_effect(
        &mut self,
        cmd: &Command,
        key: String,
        hash: String,
        call: Call,
    ) -> Result<Option<Value>, String> {
        let mut target = ReceiptTarget {
            key,
            hash,
            reply: call.channel,
            deadline: call.start + Duration::from_secs(110),
        };
        if cmd.tool == "run_action" {
            self.run_action(
                cmd.arguments["action_id"].as_str().ok_or(tr("无效动作"))?,
                Some(target),
                tr("本地客户端请求启动应用。"),
            )?;
        } else {
            let (created, p) = self
                .control
                .previews
                .remove(cmd.arguments["preview_id"].as_str().ok_or(tr("缺少预览"))?)
                .ok_or(tr("请重新预览"))?;
            if created.elapsed() >= Duration::from_secs(300) {
                return Err(tr("预览已过期").into());
            }
            target.deadline = target.deadline.min(created + Duration::from_secs(300));
            self.run_move(p, Some(target));
        }
        Ok(None)
    }
    pub fn move_selected(&mut self, id: Id) {
        if self.diagnostic || self.control.in_flight() {
            return;
        }
        let Some(panel) = self.panels.get(&id) else {
            return;
        };
        let files = panel.selected_entries();
        if !(1..=100).contains(&files.len())
            || files.len() != panel.selected.len()
            || files.iter().any(|f| f.is_dir || f.id.is_none())
        {
            return error(tr(
                "请仅选择 1 至 100 个可验证身份的普通文件。请检查筛选条件和失效引用。",
            ));
        }
        let destinations = self.control.targets();
        if destinations.is_empty() {
            return error(tr(
                "请先在「控制与自动化 → 文件操作目录」授权来源和目标目录。仅使用本机菜单时，无需开启外部接入。",
            ));
        }
        let menu = Menu::new();
        for (i, d) in destinations.iter().enumerate() {
            menu.add(i + 1, &tf!("移到 {}", d.path().display()));
        }
        let Some(index) = menu.show(panel.h).checked_sub(1) else {
            return;
        };
        let policy = Menu::new();
        policy.add(1, tr("重名时中止整批"));
        policy.add(2, tr("跳过重名文件"));
        policy.add(3, tr("为重名文件自动编号"));
        let conflict = match policy.show(panel.h) {
            1 => Conflict::Abort,
            2 => Conflict::Skip,
            3 => Conflict::Rename,
            _ => return,
        };
        let requests = files
            .iter()
            .map(|f| MoveRequest {
                source: f.path.clone(),
                target: destinations[index].path().join(&f.name),
            })
            .collect::<Vec<_>>();
        self.control.moving = true;
        self.worker(
            move || {
                let verify = || files.iter().all(|file| file.verify().is_ok());
                if !verify() {
                    return Err(tr("选中的文件已被替换或移除").into());
                }
                let preview = sirius_automation::preview(&destinations, &requests, conflict)?;
                if !verify() {
                    return Err(tr("预览期间源文件已更改").into());
                }
                Ok(preview)
            },
            |app, result| {
                app.control.moving = false;
                match result {
                    Ok(p) => app.run_move(p, None),
                    Err(reason) => error(&reason),
                }
            },
        )
    }
    fn run_move(&mut self, p: Preview, target: Option<ReceiptTarget>) {
        if self.control.in_flight()
            || self.diagnostic
            || !win::details(tr("确认文件移动"), &p.summary(), true)
        {
            if let Some(t) = target {
                let _ = t.reply.send(fail(tr("未确认，未移动文件")));
            }
            return;
        }
        let deadline = target.as_ref().map(|t| t.deadline);
        let approved_id = p.id().to_owned();
        let log = self.root.join("moves");
        let grants = self.control.targets();
        self.control.moving = true;
        self.worker(
            move || {
                check_deadline(deadline)?;
                sirius_automation::execute(&log, &grants, p, |presented| {
                    presented.id() == approved_id
                })
            },
            move |app, r| {
                if let Ok(report) = &r {
                    app.session.relocate(&report.relocations);
                }
                // Even an interrupted batch may already have moved some files.
                // Invalidate old scans and watch the pins' new parent folders.
                app.scan();
                let _ = app.index.send(Request::Refresh);
                app.complete_effect("confirm_move", target, r.map(|report| json!(report)))
            },
        );
    }
    fn complete_effect(
        &mut self,
        tool: &str,
        target: Option<ReceiptTarget>,
        res: Result<Value, String>,
    ) {
        self.control.moving = false;
        match res {
            Err(e) => {
                if let Some(t) = target {
                    let _ = t.reply.send(fail(tr("操作未完成，请在本机查看详情")));
                }
                error(&e)
            }
            Ok(data) => {
                if let Some(t) = target {
                    let rev = self.revision + 1;
                    let response = success(rev, data);
                    self.session
                        .history
                        .record(tool, t.key, t.hash, response.clone());
                    self.control.pending = Some((rev, t.reply, response));
                    self.persist();
                } else if tool == "confirm_move" {
                    self.session
                        .history
                        .event(self.revision + 1, "desktop", tool);
                    self.persist();
                    win::details(
                        tr("文件移动完成"),
                        &tf!(
                            "已移动 {} 项，跳过 {} 项。\n事务 {}",
                            data["moved"],
                            data["skipped"],
                            data["id"].as_str().unwrap_or_default()
                        ),
                        false,
                    );
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "Compiles a small temporary tool and verifies a fixed, user-selected project argument"]
    fn registered_action_launches_only_its_pinned_project_and_refuses_binary_swap() {
        use std::os::windows::process::CommandExt;
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let src = root.join("fixture.rs");
        let exe = root.join("fixture.exe");
        let project = root.join("测试 项目");
        fs::create_dir(&project).unwrap();
        fs::write(
            &src,
            r#"
#![windows_subsystem="windows"]
fn main(){
    let args=std::env::args_os().collect::<Vec<_>>();
    assert_eq!(args.len(),2);
    assert!(std::env::var_os("SIRIUS_TOKEN").is_none());
    let p=std::path::Path::new(&args[1]);
    assert_eq!(p.file_name().unwrap(),"测试 项目");
    std::fs::File::create_new(p.join("seen")).unwrap();
}"#,
        )
        .unwrap();
        assert!(
            std::process::Command::new("rustc")
                .creation_flags(0x08000000)
                .arg(&src)
                .arg("-o")
                .arg(&exe)
                .status()
                .unwrap()
                .success()
        );
        let action = Action::register(exe.clone(), Some(project.clone())).unwrap();
        assert!(action.run(Some(Instant::now())).is_err());
        assert!(!project.join("seen").exists());
        action.run(None).unwrap();
        let start = Instant::now();
        while !project.join("seen").is_file() && start.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(25))
        }
        assert!(project.join("seen").exists());
        let changed = root.join("replaced.exe");
        fs::write(&changed, b"untrusted").unwrap();
        let mut swapped = action;
        swapped.path = changed;
        assert!(swapped.run(None).unwrap_err().contains("已更改"));
    }
    #[test]
    fn launch_guard_holds_directory_chain_and_rejects_replaced_parent() {
        let d = tempfile::tempdir().unwrap();
        let parent = d.path().join("tools");
        let moved = d.path().join("old");
        let leaf = parent.join("project");
        fs::create_dir_all(&leaf).unwrap();
        let grant = Grant::authorize(&leaf).unwrap();
        let guard = grant.pin().unwrap();
        assert!(fs::rename(&parent, &moved).is_err());
        drop(guard);
        fs::rename(&parent, &moved).unwrap();
        fs::create_dir_all(&leaf).unwrap();
        assert!(grant.pin().is_err());
    }
    #[test]
    fn file_conflicts_require_an_explicit_supported_policy() {
        assert_eq!(move_conflict(&json!({})), Ok(Conflict::Abort));
        for (input, expected) in [
            ("abort", Conflict::Abort),
            ("skip", Conflict::Skip),
            ("rename", Conflict::Rename),
        ] {
            assert_eq!(move_conflict(&json!({"conflict":input})), Ok(expected));
        }
        for input in [json!("overwrite"), json!(""), json!(null), json!(false)] {
            assert!(move_conflict(&json!({"conflict":input})).is_err());
        }
    }
}
