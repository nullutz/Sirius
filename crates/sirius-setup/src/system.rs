use crate::{
    APP, PAYLOAD, PRODUCT, SHELL, UNINSTALL,
    files::{self, Changes, Receipt},
};
use std::{
    ffi::OsString,
    fs, io,
    os::windows::ffi::OsStringExt,
    path::{Path, PathBuf},
    ptr::null_mut,
};
use windows::{
    Win32::{
        Foundation::*,
        System::{Com::*, Threading::*},
        UI::Shell::*,
    },
    core::{GUID, HSTRING, Interface, w},
};
use windows_registry::CURRENT_USER as HKCU;

#[cfg(test)]
mod isolated;
mod recovery;
mod registry;

const ARP: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\SiriusWorkspace";
#[cfg(test)]
const LINKS: [(&str, &str, &str); 2] = [
    ("Sirius Workspace.lnk", APP, ""),
    ("恢复 Windows 桌面图标.lnk", SHELL, "--recover"),
];

pub struct Paths {
    pub program: PathBuf,
    links: PathBuf,
    recovery: PathBuf,
}

impl Paths {
    pub fn current() -> io::Result<Self> {
        let local = known(&FOLDERID_LocalAppData)?;
        Ok(Self {
            program: local.join("Programs").join(PRODUCT),
            links: known(&FOLDERID_Programs)?.join(PRODUCT),
            recovery: local.join("SiriusWorkspace").join("recovery"),
        })
    }
}
fn known(id: &GUID) -> io::Result<PathBuf> {
    unsafe {
        let p = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).map_err(io::Error::other)?;
        let value = OsString::from_wide(p.as_wide());
        CoTaskMemFree(Some(p.as_ptr().cast()));
        let path = PathBuf::from(value);
        if !path.is_absolute() {
            return Err(io::Error::other(sirius_i18n::t("无法确定用户目录。")));
        }
        Ok(path)
    }
}

pub struct Guard(HANDLE);
impl Guard {
    pub fn acquire() -> io::Result<Self> {
        unsafe {
            SetLastError(ERROR_SUCCESS);
            let mutex = CreateMutexW(None, false, w!(r"Local\SiriusWorkspace.Main.v1"))
                .map_err(io::Error::other)?;
            if GetLastError() == ERROR_ALREADY_EXISTS {
                let _ = CloseHandle(mutex);
                return Err(io::Error::other(sirius_i18n::t(
                    "请先从系统托盘退出 Sirius Workspace，并等待其他安装任务完成。",
                )));
            }
            if let Err(e) = CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok() {
                let _ = CloseHandle(mutex);
                return Err(io::Error::other(e));
            }
            Ok(Self(mutex))
        }
    }
}
impl Drop for Guard {
    fn drop(&mut self) {
        unsafe {
            CoUninitialize();
            let _ = CloseHandle(self.0);
        }
    }
}

fn write_link(
    path: &Path,
    target: &Path,
    arguments: &str,
    icon: &Path,
) -> windows::core::Result<()> {
    unsafe {
        let shell: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        shell.SetPath(&HSTRING::from(target))?;
        shell.SetArguments(&HSTRING::from(arguments))?;
        if let Some(parent) = target.parent() {
            shell.SetWorkingDirectory(&HSTRING::from(parent))?;
        }
        shell.SetIconLocation(&HSTRING::from(icon), 0)?;
        let persist: IPersistFile = shell.cast()?;
        persist.Save(&HSTRING::from(path), true)
    }
}
fn link_target(path: &Path) -> windows::core::Result<(PathBuf, OsString)> {
    unsafe {
        let shell: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        let persist: IPersistFile = shell.cast()?;
        persist.Load(&HSTRING::from(path), STGM_READ)?;
        let mut buf = [0u16; 32768];
        shell.GetPath(&mut buf, null_mut(), SLGP_RAWPATH.0 as u32)?;
        let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        let target = PathBuf::from(OsString::from_wide(&buf[..n]));
        buf.fill(0);
        shell.GetArguments(&mut buf)?;
        let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        Ok((target, OsString::from_wide(&buf[..n])))
    }
}

// Include every previous locale so upgrades, recovery and uninstall can still
// find a shortcut even if the user has since switched display languages.
fn shortcut_names() -> Vec<&'static str> {
    let mut names = vec!["Sirius Workspace.lnk"];
    for lang in sirius_i18n::Language::ALL {
        let name = sirius_i18n::translate(lang, "恢复 Windows 桌面图标.lnk");
        if !names.contains(&name) {
            names.push(name);
        }
    }
    names
}

fn shortcuts(paths: &Paths, txn: &mut Changes, install: bool) -> io::Result<()> {
    for (i, name) in shortcut_names().into_iter().enumerate() {
        let (file, args) = if i == 0 {
            (APP, "")
        } else {
            (SHELL, "--recover")
        };
        let install = install && (i == 0 || name == sirius_i18n::t("恢复 Windows 桌面图标.lnk"));
        let link = paths.links.join(name);
        let target = paths.program.join(file);
        let present = files::regular(&link)?;
        if !present && !install {
            continue;
        }
        if present && !link_target(&link).is_ok_and(|(path, argv)| path == target && argv == args) {
            if !install {
                continue;
            }
            return Err(io::Error::other(sirius_i18n::tf!(
                "开始菜单中已有同名快捷方式，请先备份或改名：{}",
                link.display()
            )));
        }
        if install {
            write_link(&txn.staged(name), &target, args, &paths.program.join(APP))
                .map_err(io::Error::other)?;
        }
        txn.replace(name, install)?;
    }
    Ok(())
}

fn register(root: &Path, record: Option<&Receipt>) -> io::Result<()> {
    if let Some(r) = record {
        let key = HKCU.create(ARP).map_err(io::Error::other)?;
        let uninstall = format!("\"{}\" /uninstall", root.join(UNINSTALL).display());
        (|| -> windows_registry::Result<()> {
            key.set_string("InstallLocation", root.to_string_lossy())?;
            key.set_string("DisplayName", PRODUCT)?;
            key.set_string("DisplayVersion", &r.version)?;
            key.set_string("Publisher", PRODUCT)?;
            key.set_string("DisplayIcon", format!("\"{}\",0", root.join(APP).display()))?;
            key.set_string("UninstallString", &uninstall)?;
            key.set_string("QuietUninstallString", format!("{uninstall} /S"))?;
            key.set_u32("EstimatedSize", r.size_kb)?;
            key.set_u32("NoModify", 1)?;
            key.set_u32("NoRepair", 1)
        })()
        .map_err(io::Error::other)?;
    } else {
        registry::unregister()?;
    }
    Ok(())
}

fn protect_recovery(recovery: &Path, uninstall: bool) -> io::Result<()> {
    // Never alter the desktop-coexistence preference. While recovery is
    // pending, keep the installed recovery helper and its Start menu link.
    if uninstall
        && ["desktop-icons.json", "desktop-icons.backup.json"]
            .iter()
            .any(|name| {
                !fs::symlink_metadata(recovery.join(name))
                    .is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
            })
    {
        return Err(io::Error::other(sirius_i18n::t(
            "桌面图标仍待恢复。请在安装目录运行 sirius-shell.exe --recover，再卸载。",
        )));
    }
    Ok(())
}

fn change_menu(uninstall: bool, upgrade: bool, enabled: bool, can_manage: bool) -> bool {
    can_manage && (enabled || (!uninstall && !upgrade))
}

pub fn deploy(paths: &Paths, setup: &Path, uninstall: bool) -> io::Result<()> {
    deploy_bundle(paths, setup, uninstall, PAYLOAD, || Ok(()))
}

pub fn interrupted(paths: &Paths) -> io::Result<bool> {
    recovery::pending(paths)
}

fn deploy_bundle(
    paths: &Paths,
    setup: &Path,
    uninstall: bool,
    payload: &[(&str, &[u8])],
    after_registration: impl FnOnce() -> io::Result<()>,
) -> io::Result<()> {
    let root = &paths.program;
    let app = root.join(APP);
    recovery::recover(paths)?;
    let previous = files::inspect(root)?;
    if uninstall && previous.is_none() {
        return Err(io::Error::other(sirius_i18n::t(
            "安装记录已变化，请重新启动安装程序。",
        )));
    }
    protect_recovery(&paths.recovery, uninstall)?;
    let menu = sirius_menu::enabled();
    let change_menu = change_menu(
        uninstall,
        previous.is_some(),
        menu,
        sirius_menu::can_manage(&app).map_err(io::Error::other)?,
    );
    // A normal installation or upgrade never opts a user into autostart
    // or redirects a Run value registered by another copy.
    let change_start = uninstall && sirius_menu::owns_startup(&app);
    let registry = registry::Snapshot::capture(root, change_menu, change_start)?;
    let mut files = Changes::prepare(root)?;
    let mut links = Changes::prepare(&paths.links)?;
    let current = match (&previous, uninstall) {
        (Some(old), true) => {
            files.uninstall(old)?;
            None
        }
        _ => Some(files.install(previous.as_ref(), payload, setup)?),
    };
    shortcuts(paths, &mut links, !uninstall)?;
    let pending = recovery::begin(paths, &files, &links, registry)?;
    files.arm();
    links.arm();
    let result = (|| {
        files.apply()?;
        links.apply()?;
        pending.before_registration(paths)?;
        register(root, current.as_ref())?;
        if change_menu {
            registry::configure(&app, !uninstall)?;
        }
        if change_start {
            sirius_menu::startup(&app, !uninstall).map_err(io::Error::other)?;
        }
        after_registration()?;
        pending.finish(paths)
    })();
    if let Err(e) = result {
        drop(links);
        drop(files);
        if !recovery::pending(paths)? {
            return Err(io::Error::other(sirius_i18n::tf!(
                "{e}。安装事务记录意外丢失，请保留安装及开始菜单目录中的暂存备份。"
            )));
        }
        recovery::recover(paths).map_err(|rollback| {
            io::Error::other(sirius_i18n::tf!(
                "{e}。回滚未完成，已保留备份。请关闭占用文件的应用并重试安装。\n{rollback}"
            ))
        })?;
        return Err(e);
    }
    files.commit();
    links.commit();
    drop(links);
    drop(files);
    if uninstall {
        // Deliberately non-recursive. Keep unknown files and user additions.
        let _ = fs::remove_dir(&paths.links);
        let _ = fs::remove_dir(root);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preserve_opt_out_and_foreign_menu_across_upgrade() {
        assert!(change_menu(false, false, false, true));
        assert!(change_menu(false, true, true, true));
        assert!(!change_menu(false, true, false, true));
        assert!(!change_menu(true, true, false, true));
        assert!(change_menu(true, true, true, true));
        for (uninstall, upgrade) in [(false, false), (false, true), (true, true)] {
            assert!(!change_menu(uninstall, upgrade, true, false));
        }
    }
    #[test]
    fn recovery_marker_blocks_only_removal_and_keeps_opt_out() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let marker = dir.path().join("desktop-coexistence");
        fs::write(&marker, b"coexist\n")?;
        protect_recovery(dir.path(), true)?;
        for file in ["desktop-icons.backup.json", "desktop-icons.json"] {
            fs::write(dir.path().join(file), b"pending")?;
            protect_recovery(dir.path(), false)?;
            assert_eq!(fs::read(&marker)?, b"coexist\n");
            assert!(protect_recovery(dir.path(), true).is_err());
        }
        Ok(())
    }
    #[test]
    fn start_links_round_trip_in_temporary_directory() -> io::Result<()> {
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED)
                .ok()
                .map_err(io::Error::other)?;
        }
        let temp = tempfile::tempdir()?;
        let paths = Paths {
            program: temp.path().join("Sirius 程序"),
            links: temp.path().join("模拟开始菜单"),
            recovery: temp.path().join("recovery"),
        };
        fs::create_dir_all(&paths.program)?;
        fs::write(paths.program.join(APP), b"mock")?;
        fs::write(paths.program.join(SHELL), b"mock helper")?;
        let mut links = Changes::begin(&paths.links)?;
        shortcuts(&paths, &mut links, true)?;
        links.commit();
        drop(links);
        for (name, target, args) in LINKS {
            assert_eq!(
                link_target(&paths.links.join(name)).map_err(io::Error::other)?,
                (paths.program.join(target), args.into())
            );
        }
        // Upgrading in a different language replaces only our own recovery
        // shortcut. Uninstall in the original language still finds it.
        for lang in sirius_i18n::Language::ALL {
            sirius_i18n::with_language(lang, || -> io::Result<()> {
                let mut links = Changes::begin(&paths.links)?;
                shortcuts(&paths, &mut links, true)?;
                links.commit();
                drop(links);
                assert_eq!(fs::read_dir(&paths.links)?.count(), 2);
                let name = sirius_i18n::t("恢复 Windows 桌面图标.lnk");
                assert_eq!(
                    link_target(&paths.links.join(name)).map_err(io::Error::other)?,
                    (paths.program.join(SHELL), "--recover".into())
                );
                Ok(())
            })?;
        }
        let mut links = Changes::begin(&paths.links)?;
        shortcuts(&paths, &mut links, false)?;
        links.commit();
        drop(links);
        assert_eq!(fs::read_dir(&paths.links)?.count(), 0);
        unsafe {
            CoUninitialize();
        }
        Ok(())
    }
}
