//! Local permissions are independent of workspace exports, snapshots and undo.
//! Persist only explicit choices, never a live token, preview or pending approval.
use super::*;
use sirius_automation::{protect_local_preferences, unprotect_local_preferences};
use std::{
    fs,
    io::{self, Read, Write},
    os::windows::fs::{MetadataExt, OpenOptionsExt},
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT,
};

const MARKER: &str = "cli-mcp.enabled";
const OPT_IN: &[u8] = b"SiriusWorkspace local L0 v1\n";
const HEADER: &[u8] = b"SiriusWorkspace local access v2\n";
const MAX_BYTES: u64 = 8 * 1024 * 1024;

#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Access {
    enabled: bool,
    widgets: bool,
    layout: bool,
    file_moves: bool,
    next: Id,
    grants: BTreeMap<Id, Grant>,
    actions: BTreeMap<String, local::Action>,
}

impl Access {
    fn load(root: &Path) -> Option<Self> {
        let file = fs::File::options()
            .read(true)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(root.join(MARKER))
            .ok()?;
        let meta = file.metadata().ok()?;
        if !meta.is_file()
            || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
            || meta.len() > MAX_BYTES
        {
            return None;
        }
        let mut bytes = Vec::new();
        file.take(MAX_BYTES + 1).read_to_end(&mut bytes).ok()?;
        if bytes == OPT_IN {
            return Some(Self {
                enabled: true,
                ..Self::default()
            });
        }
        if bytes.len() as u64 > MAX_BYTES {
            return None;
        }
        let payload = unprotect_local_preferences(bytes.strip_prefix(HEADER)?.to_vec()).ok()?;
        let access: Self = serde_json::from_slice(&payload).ok()?;
        access.valid().then_some(access)
    }

    fn valid(&self) -> bool {
        (self.enabled || !(self.widgets || self.layout || self.file_moves))
            && self.grants.len() <= 64
            && self.actions.len() <= 64
            && self
                .grants
                .iter()
                .all(|(&id, g)| id > 0 && id <= self.next && g.path().is_absolute())
            && self
                .actions
                .iter()
                .all(|(id, action)| action.valid_record(id))
    }

    fn save(&self, root: &Path) -> io::Result<()> {
        if !self.valid() {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let bytes = protect_local_preferences(serde_json::to_vec(self)?)?;
        if (HEADER.len() + bytes.len()) as u64 > MAX_BYTES {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let mut file = tempfile::NamedTempFile::new_in(root)?;
        file.write_all(HEADER)?;
        file.write_all(&bytes)?;
        file.as_file().sync_all()?;
        file.persist(root.join(MARKER))?;
        Ok(())
    }
}

impl Control {
    fn remember(&self, root: &Path) -> io::Result<()> {
        Access {
            enabled: self.opted_in,
            widgets: self.widgets,
            layout: self.layout,
            file_moves: self.file_moves,
            next: self.next,
            grants: self.grants.clone(),
            actions: self.actions.clone(),
        }
        .save(root)
    }

    pub fn restore_access(
        &mut self,
        root: &Path,
        directory: &Path,
        sink: Sink,
    ) -> Result<(), String> {
        if let Some(access) = Access::load(root) {
            // Local action buttons and directory grants also work offline.
            self.next = access.next;
            self.grants = access.grants;
            self.actions = access.actions;
            self.opted_in = access.enabled;
            self.widgets = access.widgets;
            self.layout = access.layout;
            self.file_moves = access.file_moves;
            if access.enabled {
                self.start(sink, Some(directory))?;
            }
        }
        Ok(())
    }

    fn enable_access(&mut self, root: &Path, directory: &Path, sink: Sink) -> Result<(), String> {
        self.start(sink, Some(directory))?;
        let previous = std::mem::replace(&mut self.opted_in, true);
        if let Err(e) = self.remember(root) {
            self.opted_in = previous;
            self.disconnect();
            return Err(tf!("无法保存接入开关，已断开连接。\n{e}"));
        }
        Ok(())
    }

    #[cfg(test)]
    pub fn sdk_session(&mut self, dir: &tempfile::TempDir, sink: Sink) -> Result<String, String> {
        self.stop();
        self.enable_access(dir.path(), dir.path(), sink)?;
        Ok(self.diagnostic_grants())
    }

    fn revoke_access(&mut self, root: &Path) -> Result<(), String> {
        self.stop();
        match fs::remove_file(root.join(MARKER)) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(tf!(
                "本次接入已关闭，但未能清除开关。下次启动可能重新开启，请重试撤销。\n{e}"
            )),
        }
    }
}

impl App {
    pub(super) fn save_access(&mut self) {
        if !self.diagnostic
            && let Err(e) = self.control.remember(&self.root)
        {
            // A failed revocation must not silently re-enable old permissions.
            if let Err(clear) = self.control.revoke_access(&self.root) {
                error(&clear);
            } else {
                error(&tf!("无法保存本机授权，已撤销全部授权。\n{e}"));
            }
            if self.settings.is_some() {
                self.show_settings(false);
            }
        }
    }

    pub fn toggle_access(&mut self) {
        if self.diagnostic {
            return;
        }
        if self.control.in_flight() {
            return error(tr("当前操作尚未完成，请稍后重试。"));
        }
        if self.control.connected() {
            return self.revoke_access();
        }
        if !confirm(tr(
            "允许通过 CLI 和 MCP stdio 自动接入 Sirius？\n\n当前 Windows 登录会话中的其他程序也可读取工作空间名称、面板布局、命名快照名称、卡片内容和操作记录，并使用你另行开放的权限。\n\n本机会记住你选择的 L0–L4 权限、授权目录和已注册动作。关闭接入会断开连接并撤销所有授权。",
        )) {
            return;
        }
        if self.control.server.is_some() {
            self.control.disconnect();
        }
        let result = std::env::current_exe()
            .map_err(|e| e.to_string())
            .and_then(|exe| {
                let dir = exe.parent().ok_or(tr("无法定位程序目录"))?;
                self.control
                    .enable_access(&self.root, dir, self.sink.clone())
            });
        if let Err(e) = result {
            error(&tf!("未开启 CLI / MCP 本机接入。\n{e}"));
        }
        if self.settings.is_some() {
            self.show_settings(false);
        }
    }

    pub(super) fn revoke_access(&mut self) {
        if let Err(e) = self.control.revoke_access(&self.root) {
            error(&e);
        }
        if self.settings.is_some() {
            self.show_settings(false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_marker_restores_only_l0_and_revoke_forgets_it() {
        let profile = tempfile::tempdir().unwrap();
        let install = tempfile::tempdir().unwrap();
        let (root, dir) = (profile.path(), install.path());
        let (sink, _rx) = Sink::new(NONE);
        let mut control = Control::default();
        control.restore_access(root, dir, sink.clone()).unwrap();
        assert!(!control.connected());
        fs::write(root.join(MARKER), OPT_IN).unwrap();
        control.restore_access(root, dir, sink.clone()).unwrap();
        assert!(control.connected());
        let first = control.token.clone();
        control.widgets = true;
        control.layout = true;
        control.file_moves = true;
        control.stop();
        assert!(!control.connected());
        assert_eq!(fs::read(root.join(MARKER)).unwrap(), OPT_IN);
        let mut restarted = Control::default();
        restarted.restore_access(root, dir, sink.clone()).unwrap();
        assert!(restarted.connected() && first != restarted.token);
        assert!(restarted.authorize("list_workspaces").is_ok());
        for tool in [
            "upsert_widget_content",
            "create_panel",
            "preview_move",
            "run_action",
        ] {
            assert!(restarted.authorize(tool).is_err());
        }
        restarted.revoke_access(root).unwrap();
        assert!(!restarted.connected() && restarted.token.is_empty());
        restarted.restore_access(root, dir, sink).unwrap();
        assert!(!restarted.connected());
    }

    #[test]
    fn explicit_permissions_survive_restart_but_tokens_and_bindings_do_not() {
        let profile = tempfile::tempdir().unwrap();
        let install = tempfile::tempdir().unwrap();
        let (root, dir) = (profile.path(), install.path());
        let (sink, _rx) = Sink::new(NONE);
        let mut control = Control::default();
        control.enable_access(root, dir, sink.clone()).unwrap();
        let token = control.token.clone();
        let folder = root.join("project");
        fs::create_dir(&folder).unwrap();
        let grant = Grant::authorize(&folder).unwrap();
        let exe = dir.join("fixture.exe");
        fs::write(&exe, b"fixture").unwrap();
        let action = local::Action::register(exe.clone(), Some(folder.clone())).unwrap();
        let original = serde_json::to_value(&action).unwrap();
        control.actions.insert("launch".into(), action);
        control.bind_workflow((5, false), Some("launch".into()));
        control.next = 7;
        control.grants.insert(7, grant.clone());
        control.widgets = true;
        control.file_moves = true;
        control.remember(root).unwrap();
        control.stop();
        let saved = fs::read(root.join(MARKER)).unwrap();
        let sealed = saved.strip_prefix(HEADER).unwrap();
        assert!(!String::from_utf8_lossy(sealed).contains("fixture.exe"));
        let clear = unprotect_local_preferences(sealed.to_vec()).unwrap();
        assert!(!String::from_utf8_lossy(&clear).contains(&token));

        // A replacement at the same path is not a fresh authorization.
        fs::rename(&folder, root.join("original")).unwrap();
        fs::create_dir(&folder).unwrap();
        fs::write(&exe, b"replacement").unwrap();
        let mut restarted = Control::default();
        restarted.restore_access(root, dir, sink.clone()).unwrap();
        assert!(restarted.connected() && restarted.token != token);
        assert!(restarted.authorize("upsert_widget_content").is_ok());
        assert!(restarted.authorize("create_panel").is_err());
        assert!(restarted.authorize("preview_move").is_ok());
        assert!(restarted.authorize("run_action").is_ok());
        assert!(restarted.workflows.is_empty());
        assert_eq!(restarted.grants[&7], grant);
        assert!(restarted.grants[&7].pin().is_err());
        assert_eq!(
            serde_json::to_value(&restarted.actions["launch"]).unwrap(),
            original
        );

        restarted.widgets = false;
        restarted.layout = true;
        restarted.file_moves = false;
        restarted.grants.remove(&7);
        restarted.forget_action("launch");
        restarted.remember(root).unwrap();
        restarted.stop();
        let mut edited = Control::default();
        edited.restore_access(root, dir, sink.clone()).unwrap();
        assert!(edited.connected() && edited.layout && !edited.widgets && !edited.file_moves);
        assert!(edited.grants.is_empty() && edited.actions.is_empty());
        assert_eq!(edited.next, 7);
        edited.revoke_access(root).unwrap();
        assert!(!root.join(MARKER).exists());
        edited.restore_access(root, dir, sink).unwrap();
        assert!(!edited.connected() && !edited.layout);
    }

    #[test]
    fn offline_registrations_do_not_enable_access_and_tampering_grants_nothing() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let (sink, _rx) = Sink::new(NONE);
        let exe = dir.join("demo.exe");
        fs::write(&exe, b"demo").unwrap();
        let mut control = Control::default();
        control
            .actions
            .insert("demo".into(), local::Action::register(exe, None).unwrap());
        control.remember(dir).unwrap();
        control.stop();
        control.restore_access(dir, dir, sink.clone()).unwrap();
        assert!(!control.connected() && control.actions.contains_key("demo"));
        control.enable_access(dir, dir, sink.clone()).unwrap();
        control.stop();
        let mut bytes = fs::read(dir.join(MARKER)).unwrap();
        *bytes.last_mut().unwrap() ^= 1;
        fs::write(dir.join(MARKER), bytes).unwrap();
        control.restore_access(dir, dir, sink).unwrap();
        assert!(!control.connected() && control.actions.is_empty());
    }

    #[test]
    fn retry_after_listener_failure_preserves_the_saved_switches() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let (sink, _rx) = Sink::new(NONE);
        let mut first = Control::default();
        first.enable_access(dir, dir, sink.clone()).unwrap();
        first.layout = true;
        first.remember(dir).unwrap();

        // While the original listener owns discovery, a second instance
        // cannot publish. A later retry must keep the user's L2 selection.
        let mut retry = Control::default();
        assert!(retry.restore_access(dir, dir, sink.clone()).is_err());
        assert!(!retry.connected() && retry.token.is_empty());
        first.stop();
        retry.enable_access(dir, dir, sink).unwrap();
        let saved = Access::load(dir).unwrap();
        assert!(saved.enabled && saved.layout && !saved.widgets && !saved.file_moves);
        retry.revoke_access(dir).unwrap();
    }

    #[test]
    fn damaged_preferences_and_failed_saves_never_leave_access_open() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let (sink, _rx) = Sink::new(NONE);
        let mut control = Control::default();
        fs::write(dir.join(MARKER), b"corrupt").unwrap();
        control.restore_access(dir, dir, sink.clone()).unwrap();
        assert!(!control.connected());
        assert!(
            control
                .enable_access(&dir.join("missing"), dir, sink)
                .is_err()
        );
        assert!(!control.connected() && control.token.is_empty());
    }
}
