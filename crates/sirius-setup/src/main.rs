#![windows_subsystem = "windows"]
//! Per-user setup. Source and destination are fixed, never interpreted as
//! commands. No elevation, no global file associations, no desktop shortcuts.
mod files;
mod payload;
mod system;

use payload::{APP, SHELL};
use std::{
    env, fs, io,
    path::Path,
    process::{Command, ExitCode},
};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, w};

const PAYLOAD: &[(&str, &[u8])] = include!(concat!(env!("OUT_DIR"), "/bundle.rs"));
const PRODUCT: &str = "Sirius Workspace";
const UNINSTALL: &str = "Uninstall.exe";
const VERSION: &str = include_str!("../../../VERSION").trim_ascii();

fn message(text: &str, style: MESSAGEBOX_STYLE) -> MESSAGEBOX_RESULT {
    unsafe {
        MessageBoxW(
            None,
            &HSTRING::from(text),
            w!("Sirius Workspace"),
            style
                | MB_SETFOREGROUND
                | if sirius_i18n::current() == sirius_i18n::Language::Ar {
                    MB_RTLREADING | MB_RIGHT
                } else {
                    MESSAGEBOX_STYLE(0)
                },
        )
    }
}

fn main() -> ExitCode {
    let mut silent = false;
    let mut uninstall = false;
    let mut verify = false;
    for arg in env::args_os().skip(1) {
        if arg.eq_ignore_ascii_case("/S") {
            silent = true;
        } else if arg.eq_ignore_ascii_case("/uninstall") {
            uninstall = true;
        } else if arg.eq_ignore_ascii_case("/verify") {
            verify = true;
        } else {
            return ExitCode::from(2);
        }
    }
    if verify {
        return if !uninstall && verify_bundle(PAYLOAD).is_ok() {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        };
    }
    sirius_i18n::init();
    match run(uninstall, silent) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            if !silent {
                message(&sirius_i18n::tf!("无法完成操作。\n\n{error}"), MB_ICONERROR);
            }
            ExitCode::FAILURE
        }
    }
}

// Packaging smoke test for the actual shipped bytes. This never consults the
// real installation directory, registry, Start menu or running application.
fn verify_bundle(payload: &[(&str, &[u8])]) -> io::Result<()> {
    files::validate_payload(payload)?;
    let root = tempfile::Builder::new()
        .prefix("Sirius-Package-")
        .tempdir()?;
    let source = env::current_exe()?;
    for _ in 0..2 {
        let old = files::inspect(root.path())?;
        let mut txn = files::Changes::begin(root.path())?;
        txn.install(old.as_ref(), payload, &source)?;
        txn.commit();
        for &(name, data) in payload {
            if fs::read(root.path().join(name))? != data {
                return Err(io::Error::other(sirius_i18n::tf!(
                    "已安装组件校验失败 {name}"
                )));
            }
        }
    }
    let old = files::inspect(root.path())?
        .ok_or_else(|| io::Error::other(sirius_i18n::t("缺少安装记录。")))?;
    let mut txn = files::Changes::begin(root.path())?;
    txn.uninstall(&old)?;
    txn.commit();
    drop(txn);
    if fs::read_dir(root.path())?.next().is_some() {
        return Err(io::Error::other(sirius_i18n::t("临时卸载未清理全部文件。")));
    }
    root.close()
}

fn run(uninstall: bool, silent: bool) -> io::Result<()> {
    let setup = env::current_exe()?;
    let location = system::Paths::current()?;
    let app = location.program.join(APP);
    let interrupted = system::interrupted(&location)?;
    let upgrade = interrupted || location.program.join(files::RECEIPT).try_exists()?;
    let installed_copy = setup
        .file_name()
        .is_some_and(|f| f.eq_ignore_ascii_case(UNINSTALL))
        && setup.parent() == Some(location.program.as_path());
    let uninstall = uninstall || installed_copy;
    if uninstall && !upgrade {
        return Err(io::Error::other(sirius_i18n::t(
            "未找到可安全卸载的当前用户安装记录。",
        )));
    }
    if !uninstall && PAYLOAD.is_empty() {
        return Err(io::Error::other(sirius_i18n::t(
            "此文件为开发构建，未包含安装内容。请使用发布包中的安装程序。",
        )));
    }
    if !uninstall {
        files::validate_payload(PAYLOAD)?;
    }

    if !installed_copy {
        cleanup_stale_uninstallers(Some(&setup));
    }

    if installed_copy {
        // The installed executable cannot delete its own mapped image. Run the
        // same bytes from a random temporary file and leave this process.
        return relaunch_uninstaller(&setup, silent);
    }

    if !silent {
        let prompt = if uninstall {
            sirius_i18n::t("卸载 Sirius Workspace 并移除开始菜单、桌面右键及自动启动入口？\n\n将保留所有用户文件、布局、设置和备份。").to_owned()
        } else {
            let action = if upgrade {
                sirius_i18n::t("更新或修复")
            } else {
                sirius_i18n::t("安装")
            };
            let options = if upgrade {
                sirius_i18n::t("保留现有集成选项。")
            } else {
                sirius_i18n::t("将创建开始菜单快捷方式并启用桌面右键菜单。")
            };
            sirius_i18n::tf!(
                "为当前用户{action} Sirius Workspace {VERSION}？\n\n{}\n\n包含主程序、恢复工具、CLI 和 MCP 服务程序。\n{options}\n保留现有布局和桌面文件。",
                location.program.display()
            )
        };
        let prompt = if interrupted {
            sirius_i18n::tf!(
                "检测到未完成的安装事务。将先尝试恢复上次操作前的文件和系统入口。\n\n{prompt}"
            )
        } else {
            prompt
        };
        if message(
            &prompt,
            MB_YESNO
                | MB_ICONQUESTION
                | if uninstall {
                    MB_DEFBUTTON2
                } else {
                    MB_DEFBUTTON1
                },
        ) != IDYES
        {
            return Ok(());
        }
    }
    {
        let _guard = system::Guard::acquire()?;
        system::deploy(&location, &setup, uninstall)?;
    }
    if !silent {
        if uninstall {
            message(
                sirius_i18n::t("已卸载 Sirius Workspace。用户文件、配置和备份已保留。"),
                MB_OK | MB_ICONINFORMATION,
            );
        } else if message(
            sirius_i18n::t("Sirius Workspace 已安装。现在打开应用？"),
            MB_YESNO | MB_ICONINFORMATION,
        ) == IDYES
        {
            Command::new(app).current_dir(&location.program).spawn()?;
        }
    }
    Ok(())
}

fn cleanup_stale_uninstallers(current: Option<&Path>) {
    let Ok(entries) = fs::read_dir(env::temp_dir()) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if current.is_some_and(|cur| cur == path) {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if name.starts_with("Sirius-Uninstall-") && name.ends_with(".exe") {
            let _ = fs::remove_file(&path);
        }
    }
}

fn relaunch_uninstaller(source: &Path, silent: bool) -> io::Result<()> {
    cleanup_stale_uninstallers(None);
    let file = tempfile::Builder::new()
        .prefix("Sirius-Uninstall-")
        .suffix(".exe")
        .tempfile()?;
    let path = file.into_temp_path();
    fs::copy(source, &path)?;
    // Windows refuses to delete a running mapped EXE, so keep the staged copy
    // explicitly and sweep stale copies on subsequent installer/uninstaller runs.
    let staged = path.keep().map_err(|e| e.error)?;
    let mut child = Command::new(&staged);
    child.arg("/uninstall").current_dir(env::temp_dir());
    if silent {
        child.arg("/S");
    }
    if let Err(err) = child.spawn() {
        let _ = fs::remove_file(&staged);
        return Err(err);
    }
    Ok(())
}
