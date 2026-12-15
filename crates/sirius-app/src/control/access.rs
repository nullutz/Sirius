//! Only the local L0 opt-in survives a restart. It is deliberately separate
//! from the workspace document, snapshots, imports and the undo history.
use super::*;
use std::{
    fs,
    io::{self, Write},
    os::windows::fs::MetadataExt,
};

const MARKER: &str = "cli-mcp.enabled";
const OPT_IN: &[u8] = b"SiriusWorkspace local L0 v1\n";

fn remember(root: &Path) -> io::Result<()> {
    let mut file = tempfile::NamedTempFile::new_in(root)?;
    file.write_all(OPT_IN)?;
    file.as_file().sync_all()?;
    file.persist(root.join(MARKER))?;
    Ok(())
}

fn enabled(root: &Path) -> bool {
    let path = root.join(MARKER);
    fs::symlink_metadata(&path).is_ok_and(|m| {
        m.is_file() && m.file_attributes() & 0x400 == 0 && m.len() == OPT_IN.len() as u64
    }) && fs::read(path).is_ok_and(|bytes| bytes == OPT_IN)
}

impl Control {
    pub fn restore_access(
        &mut self,
        root: &Path,
        directory: &Path,
        sink: Sink,
    ) -> Result<(), String> {
        if enabled(root) {
            self.start(sink, Some(directory))?;
        }
        Ok(())
    }

    fn enable_access(&mut self, root: &Path, directory: &Path, sink: Sink) -> Result<(), String> {
        self.start(sink, Some(directory))?;
        if let Err(e) = remember(root) {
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
            "允许通过 CLI 和 MCP stdio 自动接入 Sirius？\n\n当前 Windows 登录会话中的其他程序也可读取工作空间名称、面板布局、命名快照名称、卡片内容和操作记录，并使用你另行开放的权限。\n\n本机会记住开关，重启只恢复 L0 读取权限。关闭开关将断开连接并撤销本次所有授权。",
        )) {
            return;
        }
        if self.control.server.is_some() {
            self.control.stop();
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
    fn restart_restores_only_l0_and_revoke_forgets_it() {
        let profile = tempfile::tempdir().unwrap();
        let install = tempfile::tempdir().unwrap();
        let (root, dir) = (profile.path(), install.path());
        let (sink, _rx) = Sink::new(NONE);
        let mut control = Control::default();
        control.restore_access(root, dir, sink.clone()).unwrap();
        assert!(!control.connected());
        control.enable_access(root, dir, sink.clone()).unwrap();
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
