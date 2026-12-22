use super::*;
use sirius_i18n::{t as tr, tf};
use sirius_index::{Category, Rule, RuleKind, Rules};
const COLORS: [u32; 7] = [
    0x5197ff, 0x35b6ae, 0x62bf74, 0xffad4a, 0xe67585, 0xaa90ec, 0x849bbb,
];
const SIZES: [u32; 4] = [24, 36, 48, 64];
const OPACITY: [u8; 4] = [170, 208, 238, 255];
const RADII: [u32; 4] = [0, 8, 14, 22];
const SORT: [Sort; 5] = [
    Sort::Name,
    Sort::Recent,
    Sort::Size,
    Sort::Type,
    Sort::Manual,
];
// Freeze the selected rows before opening the first popup. A filter or a
// missing pin must not silently turn a batch command into a single-item verb.
fn native_menu_selection(
    p: &Canvas,
    row: &Row,
) -> Result<sirius_shell::MenuSelection, &'static str> {
    if row.missing {
        return Err(tr("选区包含失效引用"));
    }
    // A keyboard search can focus a file without selecting anything. For
    // actual selections even a single path could refer to two displayed
    // rows (a missing pin and the replacement at its old name).
    if p.selected.is_empty() {
        return sirius_shell::MenuSelection::new(vec![row.entry.clone()]).map_err(tr);
    }
    if !p.selected.contains(&row.entry.path) {
        return Err(tr("焦点项未选中，请重新选择"));
    }
    if p.selected.len() > sirius_shell::MenuSelection::LIMIT {
        return Err(tr("最多支持 128 项"));
    }
    let entries = p.selected_entries();
    if entries.len() != p.selected.len() || !entries.iter().any(|e| Arc::ptr_eq(e, &row.entry)) {
        return Err(tr("选区含失效或不可见项目，请重新选择"));
    }
    sirius_shell::MenuSelection::new(entries).map_err(tr)
}

#[test]
#[ignore = "Hidden panel on a private non-input desktop, no popup or file operation"]
fn native_menu_preserves_the_full_visible_selection() {
    isolated::IsolatedDesktop::new()
        .run(|| {
            let root = tempfile::tempdir().unwrap();
            let rows: Vec<_> = ["first.txt", "second.txt", "third.txt"]
                .into_iter()
                .map(|name| {
                    let path = root.path().join(name);
                    std::fs::write(&path, name).unwrap();
                    Row {
                        entry: Arc::new(sirius_index::Entry::read(&path).unwrap()),
                        missing: false,
                        assigned: false,
                        pinned: false,
                        desktop: true,
                    }
                })
                .collect();
            let mut p = Canvas::hidden_test_panel(&Panel::default())?;
            p.replace(rows.clone(), "");
            assert_eq!(native_menu_selection(&p, &rows[0]).unwrap().count(), 1);
            p.select(0, false, false);
            assert_eq!(native_menu_selection(&p, &rows[0]).unwrap().count(), 1);
            p.select(1, false, true);
            assert!(native_menu_selection(&p, &rows[2]).is_err());
            let snapshot = native_menu_selection(&p, &rows[1]).unwrap();
            assert_eq!(snapshot.count(), 2);
            p.search = "first".into();
            p.filter();
            assert!(native_menu_selection(&p, &rows[0]).is_err());
            p.search.clear();
            p.filter();
            p.rows[1].missing = true;
            assert!(native_menu_selection(&p, &rows[0]).is_err());
            assert!(native_menu_selection(&p, &p.rows[1]).is_err());
            p.clear_selection();
            assert_eq!(snapshot.count(), 2);
            Ok(())
        })
        .unwrap();
}

#[test]
#[ignore = "Temporary files and a hidden panel on a private non-input desktop"]
fn native_menu_rejects_a_missing_pin_and_its_same_path_replacement() {
    isolated::IsolatedDesktop::new()
        .run(|| {
            let temp = tempfile::tempdir().unwrap();
            let root = temp.path().join("documents");
            std::fs::create_dir(&root).unwrap();
            let path = root.join("draft.txt");
            std::fs::write(&path, "old").unwrap();
            let mut workspace = Workspace::default();
            let id = workspace
                .panels
                .iter()
                .find(|p| p.kind == Kind::Builtin(Category::Documents))
                .unwrap()
                .id;
            workspace.pin(id, vec![sirius_index::Entry::read(&path).unwrap()]);
            std::fs::rename(&path, temp.path().join("original.txt")).unwrap();
            std::fs::write(&path, "new").unwrap();
            let replacement = Arc::new(sirius_index::Entry::read(&path).unwrap());
            let files = Catalog::from([(root.clone(), vec![replacement])]);
            // Partial scan does not auto-rebind replacements, exposing both rows.
            let (mut views, _) = classify(&workspace, &[root], &files, false);
            let mut p = Canvas::hidden_test_panel(workspace.panel(id).unwrap())?;
            p.replace(views.remove(&id).unwrap(), "");
            p.select_all();
            assert_eq!(p.len(), 2);
            assert!(p.rows[0].missing && !p.rows[1].missing);
            assert_eq!(p.selected.len(), 1);
            assert!(native_menu_selection(&p, &p.rows[1]).is_err());
            Ok(())
        })
        .unwrap();
}

fn submenu<const N: usize>(
    menu: &Menu,
    label: &str,
    id: usize,
    names: [&str; N],
    checked: impl Fn(usize) -> bool,
) {
    let items = Menu::new();
    for (i, name) in names.iter().enumerate() {
        items.item(id + i, name, true, checked(i));
    }
    menu.sub(label, items);
}
impl App {
    pub(crate) fn group_view(&self, id: Id) -> Vec<Row> {
        self.panels
            .get(&id)
            .map(|p| p.rows.clone())
            .unwrap_or_default()
    }

    pub fn create_group(&mut self, source: Option<Id>) {
        use sirius_core::Rect;
        let bounds = |p: &Canvas| Rect {
            h: if p.cfg.collapsed {
                sirius_render::header_height(p.dpi)
            } else {
                p.rect.h
            },
            ..p.rect
        };
        let anchor = source
            .and_then(|id| self.panels.get(&id))
            .map(bounds)
            .unwrap_or_else(|| {
                let at = cursor();
                Rect {
                    x: at.x,
                    y: at.y,
                    w: 1,
                    h: 1,
                }
            });
        let occupied = self
            .panels
            .values()
            .filter(|p| p.shown)
            .map(bounds)
            .collect::<Vec<_>>();
        let topo = self.topo.clone();
        let frozen = self.guard.frozen();
        let mut created = None;
        self.edit(|s| created = s.new_group(&topo, frozen, anchor, &occupied));
        let Some(id) = created else {
            return error(if frozen || !topo.valid() {
                tr("显示配置变化中，稳定后即可新建分组。")
            } else {
                tr("无法为新分组分配位置，请检查工作区空间和面板数量（最多 128 个）。")
            });
        };
        if self.hidden && self.state().panel(id).is_some() {
            self.hidden = false;
            self.sync();
        }
        if !self.diagnostic
            && let Some(p) = self.panels.get(&id)
        {
            unsafe {
                SetWindowPos(
                    p.h,
                    HWND_TOP,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
                );
            }
        }
    }
    fn recall_visible_panels(&mut self) {
        self.hidden = false;
        self.layer = desktop_return::Layer::Raised;
        self.sync_panels(true);
        for panel in self.panels.values() {
            panel.raise_on_recall();
        }
    }
    pub fn command(&mut self, id: usize) {
        if id == 0 {
            return;
        }
        if self.drag.is_some() {
            self.cancel_drag();
        }
        match id {
            1 if self.hidden || self.shell_hid_panels() => self.recall_visible_panels(),
            1 => {
                self.cancel_refresh_flash();
                self.hidden = true;
                self.sync();
            }
            2 => self.edit(|s| s.locked = !s.locked),
            3 => self.create_group(None),
            4 => {
                if let Some(path) = pick(true) {
                    let name = path
                        .file_name()
                        .unwrap_or(path.as_os_str())
                        .to_string_lossy()
                        .into_owned();
                    self.hidden = false;
                    self.edit(move |s| {
                        s.add(name, Kind::Folder(path));
                    });
                }
            }
            5 => {
                self.edit(|s| s.organize());
                self.refresh();
            }
            6 => {
                let previous = self.session.live.clone();
                if self.session.undo() {
                    self.sink.invalidate_pins();
                    self.changed(Some(&previous));
                    if self.state().layouts != previous.layouts {
                        self.environment();
                    }
                }
            }
            7 => self.show_settings(true),
            8 => {
                self.recall = true;
                self.recall_visible_panels();
            }
            9 => self.manual_restore(),
            10 => {
                if self.busy || self.control.in_flight() {
                    return error(tr("请等待后台任务完成。"));
                }
                if self.writer.snapshot_pending()
                    && !confirm(tr(
                        "快照仍在读写。现在退出可能导致快照未导出或导入未完成。仍要退出？",
                    ))
                {
                    return;
                }
                if !self.save_error
                    || confirm(tr(
                        "仍有未保存的更改。退出时将重试，若失败仅保留最近成功版本。继续退出？",
                    ))
                {
                    self.running = false;
                }
            }
            11 => self.edit(|s| s.render.hardware_acceleration = !s.render.hardware_acceleration),
            12 => {
                for p in self.panels.values_mut() {
                    p.renderer.retry();
                    p.refresh_backdrop();
                    if p.shown {
                        repaint(p.h);
                    }
                }
                self.sync();
            }
            13 => self.edit(|s| s.render.dark = !s.render.dark),
            14 => self.edit(|s| s.render.low_power = !s.render.low_power),
            15 | 16 if !self.busy => {
                self.busy = true;
                self.show_settings(false);
                let sink = self.sink.clone();
                std::thread::spawn(move || {
                    let result =
                        std::env::current_exe()
                            .map_err(|e| e.to_string())
                            .and_then(|exe| {
                                if id == 15 {
                                    sirius_menu::startup(&exe, !sirius_menu::starts())
                                } else {
                                    sirius_menu::configure(&exe, !sirius_menu::enabled())
                                }
                            });
                    sink.send(Reply::Integration(result));
                });
            }
            17 => self.toggle_takeover(),
            18 | 19 => {
                let dir = if id == 18 {
                    self.root.join("snapshots")
                } else if let Some(dir) = pick(true) {
                    dir
                } else {
                    return;
                };
                self.commit_rename();
                if let Err(e) = self.writer.export(
                    self.revision,
                    self.session.live.clone(),
                    dir.join(format!("Sirius-{}.json", stamp())),
                ) {
                    error(&e);
                }
            }
            20 => {
                if let Some(file) = pick(false)
                    && let Err(e) = self.writer.import(file, false)
                {
                    error(&e);
                }
            }
            21 => self.sink.launch(self.root.join("snapshots"), false),
            22 if self.state().locked => error(tr("请先解锁布局再回退。")),
            22 if !self.guard.frozen() => {
                let n = self.state().layouts.version_count(&self.topo);
                if n <= 1 {
                    return error(tr("当前屏幕组合还没有可回退的历史布局。"));
                }
                let m = Menu::new();
                for i in 1..n {
                    m.add(i, &tf!("回退 {i} 个布局版本（仅位置和可见性）"));
                }
                let depth = m.show(self.owner);
                if depth > 0 {
                    let t = self.topo.clone();
                    let mut next = self.state().clone();
                    if !next.restore_geometry(&t, depth) {
                        return error(tr("此版本没有可恢复的差异。已锁定的面板会保留当前位置。"));
                    }
                    self.edit(|s| *s = next);
                }
            }
            22 => error(tr("显示器变化中，已暂停布局写入。")),
            23 => self.bind(),
            24 => self.rules(),
            25 => self.refresh(),
            26 => self.close_settings(),
            27 => self.workspace_menu(),
            28 => self.global_search(),
            29 => self.control_menu(),
            30 => self.create_media_player(None),
            31 => self.create_calendar_panel(None),

            _ => {}
        }
    }
    pub(super) fn refresh(&mut self) {
        let generation = self.icons.invalidate();
        let _ = self.index.send(Request::Refresh);
        let ids: Vec<Id> = self
            .panels
            .iter()
            .filter_map(|(&id, p)| (p.shown && !p.failed && !p.is_widget()).then_some(id))
            .collect();
        if self.drag.is_some() || ids.is_empty() {
            for panel in self.panels.values_mut() {
                panel.icon_updates.clear();
                if panel.shown && !panel.failed {
                    repaint(panel.h);
                }
            }
            return;
        }
        self.dirty_icons = false;
        unsafe {
            KillTimer(self.owner, TIMER_PAINT);
        }
        self.refresh_flash = Some(RefreshFlash {
            started: Instant::now(),
            generation,
            min_elapsed: false,
        });
        for &id in &ids {
            if let Some(panel) = self.panels.get_mut(&id) {
                panel.icon_updates.clear();
                panel.refresh_blink = true;
            }
        }
        // Paint every visible panel synchronously in one pass so all icons
        // blink out together AND immediately enqueue into the parallel pool.
        for id in ids {
            self.render_panel(id, false);
        }
        timer(self.owner, TIMER_REFRESH_FLASH, REFRESH_FLASH_MIN_MS as u32);
    }
    pub fn visibility(&mut self, id: Id, show: bool) {
        if self.guard.frozen() {
            return error(tr("显示器变化中，已暂停写入。"));
        }
        let t = self.topo.clone();
        let (rect, _, parked) = self.state().placement(&t, id);
        if parked && !self.recall {
            return error(tr("请先召回离线面板。"));
        }
        if show {
            self.hidden = false;
        }
        self.edit(|s| {
            if s.layouts.resolve(&t, id).is_some() {
                s.layouts.set_visible(&t, id, show);
            } else {
                s.layouts.commit(&t, id, rect, show);
            }
        });
        self.sync();
    }
    fn bind(&mut self) {
        let candidates = match sirius_platform::candidates() {
            Ok(v) => v,
            Err(e) => return error(&e),
        };
        let m = Menu::new();
        let display_name = |name: &str| {
            if name.trim().is_empty() {
                tr("未知显示器").to_owned()
            } else {
                name.to_owned()
            }
        };
        for (i, p) in candidates.iter().enumerate() {
            m.add(
                i + 1,
                &format!(
                    "{}{} · {} × {} · ({}, {})",
                    display_name(&p.name),
                    if p.identity_conflict {
                        tr("（型号冲突）")
                    } else {
                        ""
                    },
                    p.bounds.w,
                    p.bounds.h,
                    p.bounds.x,
                    p.bounds.y
                ),
            );
        }
        let Some(current) = candidates.get(m.show(self.owner).wrapping_sub(1)) else {
            return;
        };
        if current.path.trim().is_empty() {
            return error(tr(
                "系统没有提供这台显示器的设备路径，暂时无法绑定。请在驱动就绪后重试。",
            ));
        }
        let choices = self.state().layouts.known_monitors();
        let m = Menu::new();
        m.add(1, tr("创建独立绑定"));
        m.add(2, tr("取消手动绑定"));
        for (i, (id, name)) in choices.iter().enumerate() {
            m.add(3 + i, &format!("{}  ·  {id}", display_name(name)));
        }
        let id = match m.show(self.owner) {
            0 => return,
            1 => format!("user-{}", stamp()),
            2 => String::new(),
            n => choices[n - 3].0.clone(),
        };
        if confirm(tr(
            "确认更改这台显示器的身份绑定？原布局将保留在历史配置中。",
        )) {
            let mut applied = false;
            self.edit(|s| {
                applied = s.layouts.bind(&current.path, &id);
            });
            if applied {
                self.environment();
            } else if id.is_empty() {
                error(tr("此显示器当前没有手动绑定。"));
            } else {
                error(tr("显示器绑定不可用，原布局已保留。"));
            }
        }
    }
    fn rules(&mut self) {
        if self.state().rules.is_empty() {
            return error(tr(
                "在目标分组的面板菜单中选择「添加分类规则」。手动固定始终优先。",
            ));
        }
        let m = Menu::new();
        for (i, r) in self.state().rules.iter().enumerate() {
            let sub = Menu::new();
            sub.item(i * 5 + 1, tr("上移"), i > 0, false);
            sub.item(
                i * 5 + 2,
                tr("下移"),
                i + 1 < self.state().rules.len(),
                false,
            );
            sub.add(i * 5 + 3, tr("删除规则"));
            sub.add(i * 5 + 4, tr("编辑匹配条件…"));
            sub.add(i * 5 + 5, tr("更改目标分组…"));
            let name = self.state().panel(r.panel).unwrap().display_title();
            let kind = match r.kind {
                RuleKind::Directory => tr("目录"),
                RuleKind::Regex => tr("正则"),
                RuleKind::Extension => tr("扩展名"),
                RuleKind::Prefix => tr("前缀"),
            };
            m.sub(&format!("{}   {kind} {} → {name}", i + 1, r.pattern), sub);
        }
        let Some(n) = m.show(self.owner).checked_sub(1) else {
            return;
        };
        let i = n / 5;
        let r = &self.state().rules[i];
        if n % 5 == 3 {
            let pattern = if r.kind == RuleKind::Directory {
                pick(true).map(|p| p.to_string_lossy().into_owned())
            } else {
                prompt(tr("编辑匹配条件"), &r.pattern)
            };
            if let Some(pattern) = pattern {
                let mut new = r.clone();
                new.pattern = pattern;
                if let Err(e) = Rules::compile(std::slice::from_ref(&new)) {
                    return error(&e);
                }
                self.edit(|s| s.rules[i] = new);
            }
            return;
        }
        if n % 5 == 4 {
            let m = Menu::new();
            for p in self
                .state()
                .panels
                .iter()
                .filter(|p| self.state().group(p.id))
            {
                m.item(p.id as usize, p.display_title(), true, r.panel == p.id);
            }
            let panel = m.show(self.owner) as Id;
            if self.state().group(panel) {
                self.edit(|s| s.rules[i].panel = panel)
            }
            return;
        }
        self.edit(|s| match n % 5 {
            0 => s.rules.swap(i, i - 1),
            1 => s.rules.swap(i, i + 1),
            _ => {
                s.rules.remove(i);
            }
        });
    }
    fn add_rule(&mut self, id: Id, n: usize) {
        let (kind, tip) = match n {
            0 => (RuleKind::Extension, tr("扩展名，用逗号分隔，如 pdf,docx")),
            1 => (RuleKind::Prefix, tr("文件名前缀")),
            2 => (RuleKind::Regex, tr("文件名正则表达式")),
            _ => (RuleKind::Directory, tr("来源目录")),
        };
        let value = if n == 3 {
            pick(true).map(|p| p.to_string_lossy().into_owned())
        } else {
            prompt(tip, "")
        };
        if let Some(pattern) = value {
            let r = Rule {
                kind,
                pattern,
                panel: id,
            };
            if let Err(e) = Rules::compile(std::slice::from_ref(&r)) {
                return error(&e);
            }
            self.edit(|s| s.rules.push(r));
        }
    }
    pub fn panel_menu(&mut self, id: Id) {
        let p = &self.panels[&id];
        let cfg = &p.cfg;
        let m = Menu::new();
        m.item(12, tr("新建分组"), !self.guard.frozen(), false);
        m.add(13, tr("新建任务卡片…"));
        m.item(16, tr("新建音乐播放器"), !self.guard.frozen(), false);
        m.item(17, tr("新建日程表"), !self.guard.frozen(), false);
        m.add(1, tr("重命名"));
        m.add(
            2,
            if cfg.collapsed {
                tr("展开")
            } else {
                tr("折叠")
            },
        );
        m.item(3, tr("锁定位置"), true, cfg.locked);
        if !matches!(cfg.kind, Kind::Builtin(_)) {
            m.item(
                14,
                tr("跨工作空间共享"),
                true,
                self.state().spaces.shared.contains(&id),
            );
        }
        if !cfg.is_custom() {
            m.add(
                4,
                if cfg.list {
                    tr("网格视图")
                } else {
                    tr("列表视图")
                },
            );
            let sorts = Menu::new();
            for (i, name) in [
                tr("名称"),
                tr("最近修改"),
                tr("文件大小"),
                tr("类型"),
                tr("手动顺序"),
            ]
            .iter()
            .enumerate()
            {
                if SORT[i] != Sort::Manual || self.state().group(id) {
                    sorts.item(20 + i, name, true, cfg.sort == SORT[i]);
                }
            }
            m.sub(tr("排序"), sorts);
        }
        let style = Menu::new();
        style.add(11, tr("自定义面板外观…"));
        style.line();
        submenu(
            &style,
            tr("主题色"),
            30,
            [
                tr("蓝"),
                tr("青"),
                tr("绿"),
                tr("橙"),
                tr("红"),
                tr("紫"),
                tr("灰"),
            ],
            |i| cfg.accent == COLORS[i],
        );
        if !cfg.is_applet() {
            submenu(
                &style,
                tr("图标尺寸"),
                40,
                ["24", "36", "48", "64"],
                |i| cfg.icon_size == SIZES[i],
            );
        }
        submenu(
            &style,
            tr("不透明度"),
            50,
            ["67%", "82%", "93%", "100%"],
            |i| cfg.opacity == OPACITY[i],
        );
        submenu(
            &style,
            tr("圆角"),
            60,
            [tr("直角"), tr("小"), tr("中"), tr("大")],
            |i| cfg.radius == RADII[i],
        );
        m.sub(tr("外观"), style);
        m.line();
        let media_sources = self.applets.media.snapshot.available_sources.clone();
        let cal_subs = self.applets.calendar.subscriptions.clone();
        if matches!(cfg.kind, Kind::Widget(_)) {
            m.add(15, tr("添加待办…"));
        } else if let Kind::MediaPlayer(mcfg) = &cfg.kind {
            m.item(80, tr("显示歌词"), true, mcfg.show_lyrics);
            m.add(81, tr("刷新歌词"));
            if !media_sources.is_empty() {
                let srcs = Menu::new();
                srcs.item(
                    100,
                    tr("自动优先音乐软件"),
                    true,
                    mcfg.preferred_source.is_none(),
                );
                srcs.line();
                for (i, (sid, name)) in media_sources.iter().enumerate() {
                    srcs.item(
                        101 + i,
                        name,
                        true,
                        mcfg.preferred_source.as_deref() == Some(sid.as_str()),
                    );
                }
                m.sub(tr("切换音源"), srcs);
            }
        } else if let Kind::Calendar(ccfg) = &cfg.kind {
            m.add(90, tr("添加日程…"));
            m.item(
                91,
                tr("立即同步日历"),
                cal_subs.iter().any(|s| s.enabled),
                false,
            );
            m.add(92, tr("添加日历订阅（Outlook / Google ICS）…"));
            if !cal_subs.is_empty() {
                let rem = Menu::new();
                for (i, sub) in cal_subs.iter().enumerate() {
                    rem.add(200 + i, &sub.name);
                }
                m.sub(tr("移除日历订阅"), rem);
            }
            m.add(93, tr("导入本地 .ics 日历…"));
            m.line();
            m.item(94, tr("周一开始"), true, ccfg.week_starts_monday);
            m.item(95, tr("显示农历与节气"), true, ccfg.show_lunar);
        } else if let Kind::Folder(path) = &cfg.kind {
            m.add(9, &tf!("打开 {}", path.display()));
            m.add(10, tr("更改映射目录…"));
        } else {
            m.add(5, tr("添加文件引用…"));
            submenu(
                &m,
                tr("添加分类规则"),
                70,
                [
                    tr("扩展名…"),
                    tr("文件名前缀…"),
                    tr("正则表达式…"),
                    tr("来源目录…"),
                ],
                |_| false,
            );
            m.add(6, tr("规则顺序与删除…"));
        }
        m.line();
        m.add(7, tr("隐藏面板"));
        m.item(
            8,
            tr("移除面板…"),
            cfg.kind != Kind::Builtin(Category::Inbox),
            false,
        );
        m.add(11, tr("设置…"));
        match m.show(p.h) {
            1 => self.begin_rename(id),
            2 => self.panel_edit(id, |p| p.collapsed = !p.collapsed),
            3 => self.panel_edit(id, |p| p.locked = !p.locked),
            4 => self.panel_edit(id, |p| p.list = !p.list),
            5 => {
                if let Some(path) = pick(false) {
                    self.read_paths(id, vec![path], None)
                }
            }
            6 => self.rules(),
            7 => self.visibility(id, false),
            8 => {
                if confirm(if self.state().spaces.shared.contains(&id) {
                    tr("从所有工作空间移除此共享面板、关联规则和固定引用？原文件不变，可以撤销。")
                } else {
                    tr("移除面板、关联规则和固定引用？原文件不变，可以撤销。")
                }) {
                    self.edit(|s| s.remove(id));
                }
            }
            9 => {
                if let Kind::Folder(path) = &cfg.kind {
                    self.sink.launch(path.clone(), false);
                }
            }
            10 => {
                if let Some(path) = pick(true) {
                    self.panel_edit(id, |p| p.kind = Kind::Folder(path))
                }
            }
            11 => self.panel_settings(id),
            12 => self.create_group(Some(id)),
            13 => self.new_card(None),
            14 => self.toggle_share(id),
            15 => self.new_card(Some(id)),
            16 => self.create_media_player(Some(id)),
            17 => self.create_calendar_panel(Some(id)),
            80 => self.panel_edit(id, |p| {
                if let Kind::MediaPlayer(c) = &mut p.kind {
                    c.show_lyrics = !c.show_lyrics;
                }
            }),
            81 => self
                .applets
                .media
                .send(crate::applets::media::MediaAction::RefreshLyrics),
            90 => self.calendar_click(id, sirius_render::CalendarHit::AddEvent),
            91 => self.calendar_click(id, sirius_render::CalendarHit::Sync),
            92 => self.calendar_add_subscription(),
            93 => self.calendar_import_ics(),
            94 => self.panel_edit(id, |p| {
                if let Kind::Calendar(c) = &mut p.kind {
                    c.week_starts_monday = !c.week_starts_monday;
                }
            }),
            95 => self.panel_edit(id, |p| {
                if let Kind::Calendar(c) = &mut p.kind {
                    c.show_lunar = !c.show_lunar;
                }
            }),
            100 => self.media_select_source(id, None),
            n if (101..200).contains(&n) && n - 101 < media_sources.len() => {
                self.media_select_source(id, Some(media_sources[n - 101].0.clone()));
            }
            n if n >= 200 && n - 200 < cal_subs.len() => {
                self.calendar_remove_subscription(&cal_subs[n - 200].id);
            }
            n @ 20..=23 => self.panel_edit(id, |p| p.sort = SORT[n - 20]),
            24 if self.state().group(id) => {
                let rows = self.group_view(id);
                self.panel_edit(id, |panel| {
                    if panel.order.is_empty() {
                        panel.remember_order(&rows);
                    } else {
                        panel.sort = Sort::Manual;
                    }
                });
            }
            n @ 30..=36 => self.panel_edit(id, |p| p.accent = COLORS[n - 30]),
            n @ 40..=43 => self.panel_edit(id, |p| p.icon_size = SIZES[n - 40]),
            n @ 50..=53 => self.panel_edit(id, |p| p.opacity = OPACITY[n - 50]),
            n @ 60..=63 => self.panel_edit(id, |p| p.radius = RADII[n - 60]),
            n @ 70..=73 => self.add_rule(id, n - 70),
            _ => {}
        }
    }
    pub fn file_menu(&mut self, id: Id, i: usize) {
        let p = &self.panels[&id];
        let Some(row) = p.row(i) else { return };
        let native = native_menu_selection(p, row);
        let m = Menu::new();
        let path = row.entry.path.clone();
        let selected: Vec<_> =
            if p.selected.is_empty() || !p.selected.contains(&path) || row.missing {
                vec![row.entry.clone()]
            } else {
                p.selected_entries()
            };
        if !row.missing {
            m.add(1, tr("打开"));
            m.add(2, tr("在文件资源管理器中显示"));
            let groups = Menu::new();
            for (i, cfg) in self.state().panels.iter().enumerate() {
                if self.state().group(cfg.id) {
                    groups.add(100 + i, cfg.display_title());
                }
            }
            if !selected.is_empty() {
                m.sub(&tf!("移动到分组（{} 项）", selected.len()), groups);
                if self.state().group(id) {
                    m.add(
                        7,
                        if row.pinned {
                            tr("取消置顶")
                        } else {
                            tr("固定到顶部")
                        },
                    );
                }
            }
        } else {
            m.add(4, tr("重新定位…"));
        }
        // A mixed selection may also contain automatic rows and references to
        // non-desktop files. Only reset entries covered by the menu label.
        let chosen = selected
            .iter()
            .map(Arc::as_ptr)
            .collect::<std::collections::HashSet<_>>();
        let (automatic, external): (Vec<_>, Vec<_>) = p
            .rows
            .iter()
            .filter(|r| r.assigned && chosen.contains(&Arc::as_ptr(&r.entry)))
            .partition(|r| r.desktop && !r.missing);
        if !automatic.is_empty() {
            m.add(3, &tf!("恢复自动分组（{} 项）", automatic.len()));
        }
        if !external.is_empty() {
            m.add(8, &tf!("移除引用（{} 项）", external.len()));
        }
        if !row.missing {
            m.line();
            m.item(
                6,
                tr("预览移动文件…"),
                !row.entry.is_dir && !self.control.in_flight(),
                false,
            );
        }
        match &native {
            Ok(items) if items.count() > 1 => {
                m.add(5, &tf!("Windows 原生菜单（{} 项）…", items.count()))
            }
            Ok(_) => m.add(5, tr("Windows 原生菜单…")),
            Err(reason) => m.item(5, &tf!("Windows 原生菜单（{reason}）"), false, false),
        }
        let at = cursor();
        match m.show(p.h) {
            1 => self.sink.launch_item(row.entry.clone(), false),
            2 => self.sink.launch_item(row.entry.clone(), true),
            n @ (3 | 8) => {
                let reset = if n == 3 { automatic } else { external };
                let entries = reset
                    .into_iter()
                    .map(|r| r.entry.clone())
                    .collect::<Vec<_>>();
                self.edit(|s| s.reset_items(id, &entries));
            }
            7 => {
                let enable = !row.pinned;
                self.panel_edit(id, |panel| {
                    for entry in &selected {
                        panel.set_top(entry, enable);
                    }
                });
            }
            4 => {
                if let Some(file) = pick(row.entry.is_dir) {
                    self.read_paths(id, vec![file], Some(path));
                }
            }
            5 => match native {
                Ok(items) => self.sink.menu_items(items, at.x, at.y),
                Err(reason) => error(reason),
            },
            6 => self.move_selected(id),
            n @ 100..=227 => {
                let target = pins::Target::capture(self, self.state().panels[n - 100].id, None);
                self.sink.pin_items(target, selected);
            }
            _ => {}
        }
    }
}
