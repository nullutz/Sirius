//! Only DesktopBackground is registered. No file/folder verbs are modified.
mod action;
mod identity;
pub use action::Action;
use sirius_i18n::t;
use std::{os::windows::process::CommandExt, path::Path, process::Command};
use windows_registry::CURRENT_USER as HKCU;
use windows_sys::Win32::UI::Shell::{SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify};
const CLASSIC: &str = r"Software\Classes\DesktopBackground\shell\SiriusWorkspace";
const APP: &str = r"Software\SiriusWorkspace";
const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const NAME: &str = "SiriusWorkspace";
/// Installation may contain files from two different builds until this record is removed.
pub const SETUP_PENDING: &str = ".sirius-setup-pending";
// IDs are stable across updates, even if the display order changes.
pub const IDS: [usize; 8] = [1, 2, 3, 4, 5, 6, 8, 7];
pub const COMMANDS: [&str; 8] = [
    "显示 / 隐藏全部面板",
    "锁定 / 解锁布局",
    "新建分组",
    "添加文件夹面板…",
    "一键整理桌面",
    "撤销上次操作",
    "切换工作空间…",
    "设置…",
];
pub fn labels(hidden: bool, locked: bool) -> [&'static str; 8] {
    let mut labels = COMMANDS;
    labels[0] = if hidden {
        "显示全部面板"
    } else {
        "隐藏全部面板"
    };
    labels[1] = if locked {
        "解锁布局"
    } else {
        "锁定布局"
    };
    labels.map(t)
}
fn command(exe: &Path, n: usize) -> String {
    format!("\"{}\" --command {n}", exe.display())
}
fn classic(exe: &Path) -> windows_registry::Result<()> {
    let root = HKCU.create(CLASSIC)?;
    root.set_string("MUIVerb", "Sirius Workspace")?;
    root.set_string("Icon", format!("\"{}\",0", exe.display()))?;
    root.set_string("SubCommands", "")?;
    for (i, label) in COMMANDS.iter().enumerate() {
        let sub = root.create(format!(r"shell\{:02}", i + 1))?;
        sub.set_string("MUIVerb", t(label))?;
        sub.create("command")?
            .set_string("", command(exe, IDS[i]))?;
    }
    Ok(())
}

/// Relabel only a complete, existing classic menu owned by this executable.
/// Validate all verbs before writing. Never create keys or re-register a package.
pub fn refresh_language(exe: &Path) {
    if refresh_language_quiet(exe) {
        notify_explorer();
    }
}

pub fn refresh_language_quiet(exe: &Path) -> bool {
    let Ok(root) = HKCU.open(CLASSIC) else {
        return false;
    };
    if !root
        .get_string("Icon")
        .is_ok_and(|icon| icon.eq_ignore_ascii_case(&format!("\"{}\",0", exe.display())))
        || root.get_string("MUIVerb").as_deref().ok() != Some("Sirius Workspace")
        || root.get_string("SubCommands").as_deref().ok() != Some("")
    {
        return false;
    }
    let Ok(shell) = root.open("shell") else {
        return false;
    };
    if !shell.keys().is_ok_and(|keys| keys.count() == IDS.len()) {
        return false;
    }
    let mut changes = Vec::new();
    for (i, id) in IDS.into_iter().enumerate() {
        let Ok(sub) = shell.options().read().write().open(format!("{:02}", i + 1)) else {
            return false;
        };
        if !sub
            .open("command")
            .and_then(|cmd| cmd.get_string(""))
            .is_ok_and(|value| value.eq_ignore_ascii_case(&command(exe, id)))
        {
            return false;
        }
        let Ok(label) = sub.get_string("MUIVerb") else {
            return false;
        };
        let localized = t(COMMANDS[i]);
        if label != localized {
            changes.push((sub, localized));
        }
    }
    let mut updated = false;
    for (sub, label) in changes {
        updated |= sub.set_string("MUIVerb", label).is_ok();
    }
    updated
}
pub fn enabled() -> bool {
    HKCU.open(CLASSIC).is_ok() || modern()
}
pub fn modern() -> bool {
    HKCU.open(APP).and_then(|k| k.get_u32("Modern")).ok() == Some(1)
}
pub fn starts() -> bool {
    HKCU.open(RUN).and_then(|k| k.get_string(NAME)).is_ok()
}

const OTHER_COPY: &str = "该入口属于其他位置的 Sirius 副本，请在原程序中关闭后重试。";

pub fn owns_startup(exe: &Path) -> bool {
    HKCU.open(RUN)
        .and_then(|k| k.get_string(NAME))
        .is_ok_and(|s| s.eq_ignore_ascii_case(&format!("\"{}\"", exe.display())))
}

/// Never claim an unknown classic command or a sparse package registered
/// against another portable/installed copy, even during a silent upgrade.
pub fn can_manage(exe: &Path) -> Result<bool, String> {
    if let Ok(key) = HKCU.open(CLASSIC)
        && !key
            .get_string("Icon")
            .is_ok_and(|s| s.eq_ignore_ascii_case(&format!("\"{}\",0", exe.display())))
    {
        return Ok(false);
    }
    if modern() {
        if HKCU
            .open(APP)
            .and_then(|k| k.get_string("MenuOwner"))
            .is_ok_and(|value| !value.eq_ignore_ascii_case(&exe.to_string_lossy()))
        {
            return Ok(false);
        }
        if let Some(pkg) = identity::registered()? {
            return Ok(pkg
                .exe
                .to_string_lossy()
                .eq_ignore_ascii_case(&exe.to_string_lossy()));
        }
    }
    Ok(true)
}

pub fn startup(exe: &Path, enabled: bool) -> Result<(), String> {
    if let Ok(key) = HKCU.open(RUN)
        && key.get_value(NAME).is_ok()
        && !owns_startup(exe)
    {
        return Err(t(OTHER_COPY).into());
    }
    let k = HKCU.create(RUN).map_err(|e| e.to_string())?;
    if enabled {
        k.set_string(NAME, format!("\"{}\"", exe.display()))
    } else if starts() {
        k.remove_value(NAME)
    } else {
        Ok(())
    }
    .map_err(|e| e.to_string())
}
pub fn publish(hidden: bool, locked: bool, undo: bool) {
    if modern()
        && let Ok(key) = HKCU.create(APP)
        && let Ok(owner) = key.get_string("MenuOwner")
        && std::env::current_exe()
            .is_ok_and(|exe| owner.eq_ignore_ascii_case(&exe.to_string_lossy()))
    {
        let _ = key.set_u32(
            "MenuState",
            hidden as u32 | ((locked as u32) << 1) | ((undo as u32) << 2),
        );
    }
}
fn package(exe: &Path, enable: bool) -> Result<(), String> {
    let dir = exe.parent().ok_or(t("无效安装目录"))?;
    let existing = identity::registered()?;
    if existing.as_ref().is_some_and(|p| {
        !p.exe
            .to_string_lossy()
            .eq_ignore_ascii_case(&exe.to_string_lossy())
    }) {
        return Err(t(OTHER_COPY).into());
    }
    if !enable && existing.is_none() {
        return Ok(());
    }
    let script = if enable {
        r#"$ErrorActionPreference='Stop'; $p=Join-Path $env:SIRIUS_LOCATION SiriusIdentity.msix; Add-AppxPackage -Path $p -ExternalLocation $env:SIRIUS_LOCATION"#
    } else {
        r#"$ErrorActionPreference='Stop'; Remove-AppxPackage -Package $env:SIRIUS_PACKAGE"#
    };
    let ps = std::env::var_os("SystemRoot").ok_or(t("缺少系统目录"))?;
    let result =
        Command::new(Path::new(&ps).join(r"System32\WindowsPowerShell\v1.0\powershell.exe"))
            .creation_flags(0x08000000)
            .args(["-NoProfile", "-NonInteractive", "-Command", script])
            .env("SIRIUS_LOCATION", dir)
            .env(
                "SIRIUS_PACKAGE",
                existing.map(|p| p.full_name).unwrap_or_default(),
            )
            .status()
            .map_err(|e| e.to_string())?;
    let installed = identity::registered()?;
    if result.success()
        && (if enable {
            installed.is_some_and(|p| {
                p.exe
                    .to_string_lossy()
                    .eq_ignore_ascii_case(&exe.to_string_lossy())
            })
        } else {
            installed.is_none()
        })
    {
        Ok(())
    } else {
        Err(t("Windows 无法完成菜单身份包操作").into())
    }
}
pub fn configure(exe: &Path, enable: bool) -> Result<(), String> {
    configure_inner(exe, enable, true)?;
    notify_explorer();
    Ok(())
}
fn notify_explorer() {
    unsafe {
        SHChangeNotify(
            SHCNE_ASSOCCHANGED as i32,
            SHCNF_IDLIST,
            std::ptr::null(),
            std::ptr::null(),
        );
    }
}

/// Apply the same registration changes without broadcasting a system-wide
/// Explorer refresh. Used by the process-isolated registry integration test.
pub fn configure_quiet(exe: &Path, enable: bool) -> Result<(), String> {
    // Remapping HKCU for tests does not isolate the OS package catalogue.
    // A classic-only fixture must never reconcile a user's installation.
    configure_inner(exe, enable, false)
}

fn configure_inner(exe: &Path, enable: bool, reconcile: bool) -> Result<(), String> {
    if !can_manage(exe)? {
        return Err(t(OTHER_COPY).into());
    }
    let signed_components = enable
        && exe.with_file_name("SiriusIdentity.msix").is_file()
        && exe.with_file_name("SiriusMenu.dll").is_file();
    let recorded = modern();
    // A crash can leave the package deployed before Modern was written,
    // including when the next build no longer ships a modern menu. Removal
    // checks the actual owner and is a no-op if there is no package.
    if recorded || signed_components || reconcile {
        package(exe, false)?;
    }
    if recorded {
        clear_menu_state().map_err(|e| e.to_string())?;
    }
    if HKCU.open(CLASSIC).is_ok() {
        HKCU.remove_tree(CLASSIC).map_err(|e| e.to_string())?;
    }
    if enable {
        let installed = signed_components && deploy_or_rollback(|enable| package(exe, enable))?;
        if installed {
            if let Err(err) = HKCU.create(APP).and_then(|k| {
                k.set_string("MenuOwner", exe.to_string_lossy())?;
                k.set_u32("Modern", 1)
            }) {
                package(exe, false)?;
                clear_menu_state().map_err(|e| e.to_string())?;
                return Err(err.to_string());
            }
        } else if let Err(err) = classic(exe) {
            let _ = HKCU.remove_tree(CLASSIC);
            return Err(err.to_string());
        }
    }
    Ok(())
}

fn deploy_or_rollback(mut deploy: impl FnMut(bool) -> Result<(), String>) -> Result<bool, String> {
    // PowerShell can fail *after* AppX committed the registration. Remove
    // and verify absence before adding classic verbs. Any other owner or
    // ambiguous catalogue state must leave both registrations untouched.
    if deploy(true).is_ok() {
        return Ok(true);
    }
    deploy(false)?;
    Ok(false)
}

// This is a shared application key. Never recursively remove it or reset
// unrelated preferences when changing desktop context menu integration.
fn clear_menu_state() -> windows_registry::Result<()> {
    let key = HKCU.options().read().write().open(APP)?;
    for value in ["MenuState", "MenuOwner", "Modern"] {
        if key.get_value(value).is_ok() {
            key.remove_value(value)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn partial_deployment_allows_classic_only_after_verified_rollback() {
        let mut calls = Vec::new();
        let installed = deploy_or_rollback(|enable| {
            calls.push(enable);
            if enable {
                Err("failed after registration".into())
            } else {
                Ok(())
            }
        })
        .unwrap();
        assert!(!installed);
        assert_eq!(calls, [true, false]);
        let result =
            deploy_or_rollback(|enable| Err(if enable { "failed" } else { OTHER_COPY }.into()));
        assert_eq!(result, Err(OTHER_COPY.into()));
        assert!(
            deploy_or_rollback(|enable| {
                assert!(enable);
                Ok(())
            })
            .unwrap()
        );
    }
    #[test]
    fn stable_order_and_quoted_commands() {
        assert_eq!(labels(true, false)[0], t("显示全部面板"));
        assert_eq!(labels(false, true)[1], t("解锁布局"));
        for i in IDS {
            assert_eq!(
                command(Path::new(r"C:\Program Files\Sirius\app.exe"), i),
                format!(r#""C:\Program Files\Sirius\app.exe" --command {i}"#)
            );
        }
    }
}
