//! Local snapshot management does not require enabling external access.
//! A menu slot is meaningful only in the revision that supplied its label.
use super::*;
use crate::spaces::MAX_LAYOUT_SNAPSHOTS;

pub(super) const FIRST: usize = 600;
const RESTORE: usize = FIRST + 1;
const DELETE: usize = RESTORE + MAX_LAYOUT_SNAPSHOTS;
pub(super) const LAST: usize = DELETE + MAX_LAYOUT_SNAPSHOTS - 1;

#[derive(Debug, PartialEq)]
enum Action<'a> {
    Save(String),
    Restore(&'a str),
    Delete(&'a str),
}

pub(super) struct SnapshotMenu {
    base: Arc<Workspace>,
    revision: u64,
    topology: Topology,
}

impl SnapshotMenu {
    pub(super) fn attach(app: &App, menu: &Menu) -> Self {
        let base = app.session.live.clone();
        let saved = &base.spaces.snapshots;
        let label = tf!(
            "当前工作空间的命名布局快照（{}/{MAX_LAYOUT_SNAPSHOTS}）",
            saved.len()
        );
        let choices = Menu::new();
        let full = saved.len() >= MAX_LAYOUT_SNAPSHOTS;
        choices.item(
            FIRST,
            if full {
                tr("保存当前布局（快照已满）")
            } else {
                tr("保存当前布局…")
            },
            !full,
            false,
        );
        if !saved.is_empty() {
            choices.line();
            let list = |start| {
                let sub = Menu::new();
                for (i, name) in saved.keys().enumerate() {
                    sub.add(start + i, &format!("#{:02}  {name:?}…", i + 1));
                }
                sub
            };
            if base.locked {
                choices.item(RESTORE, tr("恢复布局（请先解锁）"), false, false);
            } else {
                choices.sub(tr("恢复布局"), list(RESTORE));
            }
            choices.sub(tr("删除快照"), list(DELETE));
        }
        menu.sub(&label, choices);
        Self {
            base,
            revision: app.revision,
            topology: app.topo.clone(),
        }
    }

    fn action(&self, command: usize) -> Option<Action<'_>> {
        let saved = &self.base.spaces.snapshots;
        let name = |offset| saved.keys().nth(offset).map(String::as_str);
        match command {
            FIRST if saved.len() < MAX_LAYOUT_SNAPSHOTS => (1..=MAX_LAYOUT_SNAPSHOTS)
                .map(|n| tf!("布局 {n}"))
                .find(|n| !saved.contains_key(n))
                .map(Action::Save),
            RESTORE..DELETE => name(command - RESTORE).map(Action::Restore),
            DELETE..=LAST => name(command - DELETE).map(Action::Delete),
            _ => None,
        }
    }

    fn commit(
        &self,
        session: &mut Session,
        revision: u64,
        topo: &Topology,
        action: Action<'_>,
    ) -> Result<(), String> {
        if revision != self.revision || !Arc::ptr_eq(&self.base, &session.live) {
            return Err(tr("工作空间或布局已变化，请重新选择快照。").into());
        }
        if !topo.valid() || *topo != self.topology {
            return Err(tr("显示器配置已变化，请重新选择快照。").into());
        }
        let mut next = (*self.base).clone();
        let tool = match action {
            Action::Save(name) => {
                if !crate::spaces::valid_name(&name) {
                    return Err(tr("名称不能为空、含控制字符或超过 128 个 UTF-8 字节。").into());
                }
                dispatch::save_layout_snapshot(&mut next, name)?;
                "snapshot_layout"
            }
            Action::Restore(name) => {
                dispatch::restore_layout_snapshot(&mut next, topo, name)?;
                next.finish_layout(&self.base, topo);
                "restore_layout"
            }
            Action::Delete(name) => {
                dispatch::delete_layout_snapshot(&mut next, self.base.spaces.id, name)?;
                "delete_layout_snapshot"
            }
        };
        if !session.commit(&self.base, next)? {
            return Err(tr("可恢复的面板布局与当前布局一致，无需更改。").into());
        }
        session.history.event(revision + 1, "desktop", tool);
        Ok(())
    }

    pub(super) fn review(self, app: &mut App, command: usize) {
        let Some(mut action) = self.action(command) else {
            return;
        };
        let space = &self.base.spaces;
        let review = |title, label, name: &str, index, description| {
            let body = tf!(
                "工作空间 #{}　{:?}\n命名布局快照 #{:02}　{name:?}\n\n{description}可从托盘撤销。",
                space.id,
                space.name,
                index
            );
            win::review(title, &body, Some(label))
        };
        match &mut action {
            Action::Save(initial) => {
                let Some(name) = prompt(tr("保存当前布局 · 快照名称"), initial) else {
                    return;
                };
                *initial = name;
            }
            Action::Restore(name) => {
                if !review(
                    tr("恢复命名布局快照"),
                    tr("恢复布局"),
                    name,
                    command - RESTORE + 1,
                    tr(
                        "仅恢复当前屏幕组合下符合条件的面板位置、尺寸和可见性。保留锁定面板、离线面板和面板内容。",
                    ),
                ) {
                    return;
                }
            }
            Action::Delete(name) => {
                if !review(
                    tr("删除命名布局快照"),
                    tr("删除快照"),
                    name,
                    command - DELETE + 1,
                    tr("仅移除这份快照。当前布局、其他工作空间和磁盘上的备份文件均会保留。"),
                ) {
                    return;
                }
            }
        }
        if app.guard.frozen()
            || win::pending_display_change(app.owner, |h| app.panels.values().any(|p| p.h == h))
        {
            return error(tr("显示器配置正在变化，请在稳定后重新选择快照。"));
        }
        if !app.running || app.save_error || app.control.in_flight() || app.drag.is_some() {
            return error(tr("当前无法安全保存更改，请稍后重试。"));
        }
        match self.commit(&mut app.session, app.revision, &app.topo, action) {
            Ok(()) => app.changed(Some(&self.base)),
            Err(e) => error(&e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::control::tests::topology;
    use sirius_core::Rect;
    use sirius_storage::Validate;

    fn menu(session: &Session, revision: u64) -> SnapshotMenu {
        SnapshotMenu {
            base: session.live.clone(),
            revision,
            topology: topology(),
        }
    }

    #[test]
    fn named_snapshot_menu_refuses_reused_ids_and_late_confirmation() {
        let mut w = Workspace::default();
        for name in ["A", "A & B", "Z"] {
            w.spaces.snapshots.insert(name.into(), w.layouts.clone());
        }
        let mut s = Session::from_snapshot(w);
        let menu = menu(&s, 5);
        let choice = DELETE + 1;
        assert_eq!(menu.action(choice), Some(Action::Delete("A & B")));
        assert_eq!(menu.action(RESTORE + 1), Some(Action::Restore("A & B")));
        for id in [FIRST - 1, DELETE - 1, LAST, LAST + 1] {
            assert!(menu.action(id).is_none());
        }
        let mut changed = topology();
        changed.monitors[0].dpi = 144;
        for id in [FIRST, RESTORE, choice] {
            let action = || menu.action(id).unwrap();
            assert!(menu.commit(&mut s, 6, &topology(), action()).is_err());
            assert!(menu.commit(&mut s, 5, &changed, action()).is_err());
        }
        let mut replaced = Session::from_snapshot((*s.live).clone());
        let delete = || menu.action(choice).unwrap();
        assert!(
            menu.commit(&mut replaced, 5, &topology(), delete())
                .is_err()
        );
        assert!(!replaced.can_undo());
        assert!(s.history.events.is_empty() && !s.can_undo());

        menu.commit(&mut s, 5, &topology(), delete()).unwrap();
        assert!(!s.live.spaces.snapshots.contains_key("A & B"));
        assert_eq!(s.live.spaces.snapshots.len(), 2);
        s.history.local(6);
        assert_eq!(s.history.events.len(), 1);
        assert_eq!(s.history.events[0].tool, "delete_layout_snapshot");
        assert_eq!(s.history.events[0].source, "desktop");
        assert!(s.undo());
        assert_eq!(menu.base, s.live);
        assert!(menu.commit(&mut s, 7, &topology(), delete()).is_err());
    }

    #[test]
    fn named_snapshot_local_save_rejects_bad_names_duplicates_and_a_full_list() {
        let mut s = Session::default();
        let original = s.live.clone();
        let t = topology();
        for name in ["", "  ", "a\nb", &"测".repeat(43)] {
            assert!(
                menu(&s, 0)
                    .commit(&mut s, 0, &t, Action::Save(name.into()))
                    .is_err()
            );
        }
        assert!(!s.can_undo());
        menu(&s, 0)
            .commit(&mut s, 0, &t, Action::Save("布局 1".into()))
            .unwrap();
        assert!(
            menu(&s, 1)
                .commit(&mut s, 1, &t, Action::Save("布局 1".into()))
                .is_err()
        );
        assert!(s.undo());
        assert_eq!(s.live, original);
        for i in 1..=MAX_LAYOUT_SNAPSHOTS {
            let rev = (i + 1) as u64;
            let m = menu(&s, rev);
            let choice = m.action(FIRST).unwrap();
            assert_eq!(choice, Action::Save(format!("布局 {i}")));
            m.commit(&mut s, rev, &t, choice).unwrap();
            assert_eq!(s.history.events.last().unwrap().tool, "snapshot_layout");
        }
        let full = menu(&s, MAX_LAYOUT_SNAPSHOTS as u64 + 2);
        assert!(full.action(FIRST).is_none());
        assert!(full.action(LAST).is_some());
        assert!(matches!(full.action(DELETE - 1), Some(Action::Restore(_))));
        assert_eq!(s.live.layouts, original.layouts);
        assert!(s.valid());
    }

    #[test]
    fn named_snapshot_local_restore_respects_locks_and_offline_ownership_after_reload() {
        let t = topology();
        let mut dual = t.clone();
        let mut left = t.primary().clone();
        left.id = "left".into();
        left.primary = false;
        left.bounds.x = -1920;
        left.work.x = -1920;
        dual.monitors.push(left);
        let mut w = Workspace::default();
        let home = Rect {
            x: 15,
            y: 40,
            w: 420,
            h: 260,
        };
        for id in 1..=3 {
            w.layouts.commit(&dual, id, home, true);
        }
        let mut s = Session::from_snapshot(w);
        let start = SnapshotMenu {
            topology: dual.clone(),
            ..menu(&s, 0)
        };
        start
            .commit(&mut s, 0, &dual, Action::Save("办公".into()))
            .unwrap();
        let prior = s.live.clone();
        let mut next = (*prior).clone();
        next.panels[0].title = "保留新标题".into();
        next.panels[1].locked = true;
        let moved = Rect { x: 130, ..home };
        next.layouts.commit(&dual, 1, moved, false);
        next.layouts.commit(&dual, 2, moved, false);
        next.layouts
            .commit(&dual, 3, Rect { x: -780, ..home }, true);
        assert!(s.commit(&prior, next).unwrap());
        let mut s: Session = serde_json::from_slice(&serde_json::to_vec(&s).unwrap()).unwrap();
        let before = s.live.clone();
        assert!(before.placement(&t, 3).2);
        let restore = menu(&s, 2);
        restore
            .commit(&mut s, 2, &t, restore.action(RESTORE).unwrap())
            .unwrap();
        assert_eq!(s.history.events.last().unwrap().tool, "restore_layout");
        assert_eq!(s.live.placement(&t, 1), (home, true, false));
        assert_eq!(s.live.panels[0].title, "保留新标题");
        for id in [2, 3] {
            assert_eq!(s.live.placement(&t, id), before.placement(&t, id));
        }
        assert_eq!(s.live.placement(&dual, 1), before.placement(&dual, 1));
        assert_eq!(s.live.layouts.version_count(&t), 2);
        assert!(s.valid());
        assert!(
            menu(&s, 3)
                .commit(&mut s, 3, &t, Action::Restore("办公"))
                .is_err()
        );
        assert!(s.undo());
        assert_eq!(s.live, before);
        let mut locked = (*before).clone();
        locked.locked = true;
        let mut locked = Session::from_snapshot(locked);
        assert!(
            menu(&locked, 0)
                .commit(&mut locked, 0, &t, Action::Restore("办公"))
                .is_err()
        );
        assert!(!locked.can_undo());
    }
}
