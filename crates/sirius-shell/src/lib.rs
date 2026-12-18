//! Windows Shell integration. Host untrusted menu and image handlers in sirius-shell.exe.
mod desktop;
mod dragdrop;
mod icons;
mod menu;
mod selection;

pub use desktop::{
    IconShortcut, Takeover, TakeoverRequest, auto_enabled, cancel_takeover, desktop_icon_shortcut,
    recover, recover_manually, recovery_pending, set_auto,
};
pub use dragdrop::{DropRegistration, drag, drag_when, register_drop, register_drop_at};
pub use icons::{Icon, IconUpdates, Icons};
pub use menu::{MenuSelection, context_menu};
pub use selection::verify_selection;

use std::{
    ffi::OsString,
    io,
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
    process::Command,
};
use windows::{
    Win32::{
        System::{
            Com::CoTaskMemFree,
            Ole::{OleInitialize, OleUninitialize},
        },
        UI::{Shell::*, WindowsAndMessaging::*},
    },
    core::{HSTRING, PCWSTR, Result as WinResult},
};

fn helper() -> io::Result<Command> {
    Ok(Command::new(
        std::env::current_exe()?.with_file_name("sirius-shell.exe"),
    ))
}

fn wide(path: &Path) -> WinResult<Vec<u16>> {
    // The Shell parser is stricter than CreateFileW about mixed directory separators.
    let mut units: Vec<_> = path
        .as_os_str()
        .encode_wide()
        .map(|unit| {
            if unit == b'/' as u16 {
                b'\\' as u16
            } else {
                unit
            }
        })
        .collect();
    if !path.is_absolute() || units.contains(&0) {
        return Err(windows::Win32::Foundation::E_INVALIDARG.into());
    }
    units.push(0);
    Ok(units)
}

struct Pidl(*mut Common::ITEMIDLIST);
impl Pidl {
    fn parse(path: &Path) -> WinResult<Self> {
        let file = wide(path)?;
        let mut result = std::ptr::null_mut();
        unsafe {
            SHParseDisplayName(PCWSTR(file.as_ptr()), None, &mut result, 0, None)?;
        }
        Ok(Self(result))
    }
}
impl Drop for Pidl {
    fn drop(&mut self) {
        unsafe {
            CoTaskMemFree(Some(self.0.cast()));
        }
    }
}

/// Starts the Shell's default verb on a filesystem item. No command string interpolation.
pub fn open(path: &Path) -> io::Result<()> {
    let file = wide(path).map_err(io::Error::other)?;
    let mut params = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        // A short-lived launch worker has no message loop to finish DDE.
        fMask: SEE_MASK_NOASYNC,
        lpFile: PCWSTR(file.as_ptr()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    unsafe { ShellExecuteExW(&mut params).map_err(io::Error::other) }
}

/// A single absolute PIDL, with cidl = 0, selects the item in its parent folder.
pub fn reveal(path: &Path) -> io::Result<()> {
    let item = Pidl::parse(path).map_err(io::Error::other)?;
    unsafe { SHOpenFolderAndSelectItems(item.0, None, 0).map_err(io::Error::other) }
}

fn run(args: &[OsString]) -> Result<(), String> {
    match args.first().and_then(|s| s.to_str()) {
        Some("--icons") => icons::serve().map_err(|e| e.to_string()),
        Some("--menu" | "--basic") if args.len() == 4 => {
            let number = |i: usize| {
                args[i]
                    .to_string_lossy()
                    .parse()
                    .map_err(|_| sirius_i18n::t("坐标无效"))
            };
            menu::show(
                Path::new(&args[1]),
                number(2)?,
                number(3)?,
                args[0] == "--basic",
            )
            .map_err(|e| e.to_string())
        }
        Some("--menu-batch" | "--basic-batch") if args.len() == 4 => {
            let number = |i: usize| {
                args[i]
                    .to_string_lossy()
                    .parse()
                    .map_err(|_| sirius_i18n::t("坐标无效"))
            };
            menu::show_batch(
                args[1]
                    .to_string_lossy()
                    .parse()
                    .map_err(|_| sirius_i18n::t("选区数量无效"))?,
                number(2)?,
                number(3)?,
                args[0] == "--basic-batch",
            )
            .map_err(|e| e.to_string())
        }
        Some("--watch") if args.len() == 4 => desktop::watch(
            Path::new(&args[1]),
            args[2]
                .to_string_lossy()
                .parse()
                .map_err(|_| sirius_i18n::t("进程号无效"))?,
            &args[3].to_string_lossy(),
        ),
        Some("--resume-recovery") if args.len() == 1 => desktop::resume_recovery(),
        Some("--recover") | None => {
            let root =
                std::env::var_os("LOCALAPPDATA").ok_or(sirius_i18n::t("缺少 LOCALAPPDATA"))?;
            let recovered =
                recover_manually(&PathBuf::from(root).join("SiriusWorkspace").join("recovery"));
            let msg = match &recovered {
                Ok(()) => sirius_i18n::t("已恢复接管前的 Windows 桌面状态，或当前无需恢复。\n下次启动将使用共存模式，可在设置中重新开启自动接管。").to_owned(),
                Err(e) => sirius_i18n::tf!("操作未完全完成，请检查后重试。\n{e}"),
            };
            let text: Vec<_> = msg.encode_utf16().chain([0]).collect();
            unsafe {
                MessageBoxW(
                    None,
                    PCWSTR(text.as_ptr()),
                    &HSTRING::from(sirius_i18n::t("Sirius Workspace · 桌面恢复")),
                    MB_OK,
                );
            }
            recovered
        }
        _ => Err(sirius_i18n::t("未知参数").into()),
    }
}

#[doc(hidden)]
pub fn run_helper() -> Result<(), String> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    unsafe {
        let _ = windows::Win32::UI::HiDpi::SetProcessDpiAwarenessContext(
            windows::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        );
        OleInitialize(None).map_err(|e| e.to_string())?;
    }
    let result = run(&args);
    unsafe {
        OleUninitialize();
    }
    result
}
