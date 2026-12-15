//! Save only fields managed by this installer. All restored registry paths and
//! command strings are derived from fixed names and the current install path.
use super::*;
use serde::{Deserialize, Serialize};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RegDeleteKeyW};
use windows_registry::{Key, Value};

pub(super) const CLASSIC: &str = r"Software\Classes\DesktopBackground\shell\SiriusWorkspace";
const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const PREFS: &str = r"Software\SiriusWorkspace";
const ARP_FIELDS: [&str; 10] = [
    "DisplayName",
    "DisplayVersion",
    "Publisher",
    "DisplayIcon",
    "UninstallString",
    "QuietUninstallString",
    "EstimatedSize",
    "NoModify",
    "NoRepair",
    "InstallLocation",
];

fn optional<T>(value: windows_registry::Result<T>) -> io::Result<Option<T>> {
    match value {
        Ok(value) => Ok(Some(value)),
        Err(e) if matches!(e.code().0 as u32, 0x80070002 | 0x80070003) => Ok(None),
        Err(e) => Err(io::Error::other(e)),
    }
}

fn conflict() -> io::Error {
    io::Error::other(sirius_i18n::t(
        "系统入口属于其他安装位置或已被修改。请检查 Windows 的已安装应用和桌面菜单。",
    ))
}

#[derive(Serialize, Deserialize, PartialEq)]
struct Field(u32, Vec<u8>);

fn field(value: Value) -> io::Result<Field> {
    if value.len() > 65536 {
        return Err(conflict());
    }
    Ok(Field(value.ty().into(), value.to_vec()))
}

fn arp(root: &Path) -> io::Result<Vec<Option<Field>>> {
    let Some(key) = optional(HKCU.open(ARP))? else {
        return Ok(Vec::new());
    };
    let mut fields = Vec::new();
    for name in ARP_FIELDS {
        fields.push(optional(key.get_value(name))?.map(field).transpose()?);
    }
    if fields.iter().any(Option::is_some)
        && !key
            .get_string("InstallLocation")
            .is_ok_and(|s| Path::new(&s) == root)
    {
        return Err(conflict());
    }
    let uninstall = format!("\"{}\" /uninstall", root.join(UNINSTALL).display());
    for (field, command) in [
        ("DisplayIcon", format!("\"{}\",0", root.join(APP).display())),
        ("QuietUninstallString", format!("{uninstall} /S")),
        ("UninstallString", uninstall),
    ] {
        if optional(key.get_value(field))?.is_some()
            && !key
                .get_string(field)
                .is_ok_and(|value| value.eq_ignore_ascii_case(&command))
        {
            return Err(conflict());
        }
    }
    Ok(fields)
}

fn write_arp(values: &[Option<Field>]) -> io::Result<()> {
    if values.is_empty() && optional(HKCU.open(ARP))?.is_none() {
        return Ok(());
    }
    let key = HKCU.create(ARP).map_err(io::Error::other)?;
    // Establish ownership first when restoring, release it last on removal.
    for offset in 0..ARP_FIELDS.len() {
        let i = if values.is_empty() {
            offset
        } else {
            ARP_FIELDS.len() - 1 - offset
        };
        let name = ARP_FIELDS[i];
        if let Some(Some(Field(ty, bytes))) = values.get(i) {
            key.set_bytes(name, (*ty).into(), bytes)
                .map_err(io::Error::other)?;
        } else if optional(key.get_value(name))?.is_some() {
            key.remove_value(name).map_err(io::Error::other)?;
        }
    }
    if values.is_empty()
        && key.keys().map_err(io::Error::other)?.next().is_none()
        && key.values().map_err(io::Error::other)?.next().is_none()
    {
        drop(key);
        unsafe { RegDeleteKeyW(HKEY_CURRENT_USER, &HSTRING::from(ARP)).ok() }
            .map_err(io::Error::other)?;
    }
    Ok(())
}

pub(super) fn unregister() -> io::Result<()> {
    write_arp(&[])
}

pub(super) fn configure(app: &Path, enable: bool) -> io::Result<()> {
    #[cfg(test)]
    {
        // Never dispatch PowerShell/AppX or refresh the user's Explorer in tests.
        assert!(!sirius_menu::modern());
        assert!(!app.with_file_name("SiriusIdentity.msix").exists());
        sirius_menu::configure_quiet(app, enable).map_err(io::Error::other)
    }
    #[cfg(not(test))]
    sirius_menu::configure(app, enable).map_err(io::Error::other)
}

fn check_key(key: &Key, names: &[&str], children: usize) -> io::Result<()> {
    if key
        .values()
        .map_err(io::Error::other)?
        .any(|(name, _)| !names.contains(&name.as_str()))
        || key.keys().map_err(io::Error::other)?.count() != children
    {
        return Err(conflict());
    }
    Ok(())
}

// RC4 had seven commands. The eighth command in later builds was inserted
// before Settings, so regenerating from today's IDS would change RC4 behavior.
fn ids(n: usize) -> io::Result<&'static [usize]> {
    match n {
        7 => Ok(&[1, 2, 3, 4, 5, 6, 7]),
        n if n == sirius_menu::IDS.len() => Ok(&sirius_menu::IDS),
        _ => Err(conflict()),
    }
}

#[derive(Serialize, Deserialize, PartialEq)]
struct Classic {
    title: String,
    labels: Vec<String>,
}
impl Classic {
    // A process can exit between any two registry calls. An incomplete menu
    // is eligible for rollback only when every extant value belongs to the
    // captured old or to the expected new menu, including executable paths.
    fn check_fragment(app: &Path, old: Option<&Self>) -> io::Result<()> {
        let Some(root) = optional(HKCU.open(CLASSIC))? else {
            return Ok(());
        };
        let values = |key: &Key, allowed: &[(&str, &str)]| -> io::Result<()> {
            for (name, value) in key.values().map_err(io::Error::other)? {
                if !allowed
                    .iter()
                    .any(|(n, v)| name == *n && value == Value::from(*v))
                {
                    return Err(conflict());
                }
            }
            Ok(())
        };
        let child = |key: &Key, name: &str| -> io::Result<Option<Key>> {
            if key.keys().map_err(io::Error::other)?.any(|s| s != name) {
                return Err(conflict());
            }
            optional(key.open(name))
        };
        values(
            &root,
            &[
                ("MUIVerb", PRODUCT),
                ("MUIVerb", old.map_or(PRODUCT, |x| &x.title)),
                ("Icon", &format!("\"{}\",0", app.display())),
                ("SubCommands", ""),
            ],
        )?;
        let Some(shell) = child(&root, "shell")? else {
            return Ok(());
        };
        values(&shell, &[])?;
        for name in shell.keys().map_err(io::Error::other)? {
            let i = (0..sirius_menu::IDS.len())
                .find(|j| format!("{:02}", j + 1) == name)
                .ok_or_else(conflict)?;
            let sub = shell.open(name).map_err(io::Error::other)?;
            let label = sirius_menu::COMMANDS[i];
            let prior = old
                .and_then(|old| old.labels.get(i))
                .map_or(label, String::as_str);
            let mut labels = sirius_i18n::Language::ALL
                .map(|lang| ("MUIVerb", sirius_i18n::translate(lang, label)))
                .to_vec();
            labels.push(("MUIVerb", prior));
            values(&sub, &labels)?;
            if let Some(cmd) = child(&sub, "command")? {
                check_key(&cmd, &[""], 0)?;
                let new_id = sirius_menu::IDS[i];
                let old_id = old
                    .map(|x| ids(x.labels.len()))
                    .transpose()?
                    .and_then(|v| v.get(i))
                    .copied()
                    .unwrap_or(new_id);
                values(
                    &cmd,
                    &[
                        ("", &format!("\"{}\" --command {new_id}", app.display())),
                        ("", &format!("\"{}\" --command {old_id}", app.display())),
                    ],
                )?;
            }
        }
        Ok(())
    }

    fn read(app: &Path) -> io::Result<Option<Self>> {
        let Some(key) = optional(HKCU.open(CLASSIC))? else {
            return Ok(None);
        };
        check_key(&key, &["MUIVerb", "Icon", "SubCommands"], 1)?;
        if !key
            .get_string("Icon")
            .is_ok_and(|s| s.eq_ignore_ascii_case(&format!("\"{}\",0", app.display())))
            || !key.get_string("SubCommands").is_ok_and(|s| s.is_empty())
        {
            return Err(conflict());
        }
        let shell = key.open("shell").map_err(io::Error::other)?;
        let count = shell.keys().map_err(io::Error::other)?.count();
        check_key(&shell, &[], count)?;
        let mut labels = Vec::new();
        for (index, id) in ids(count)?.iter().enumerate() {
            let sub = shell
                .open(format!("{:02}", index + 1))
                .map_err(io::Error::other)?;
            check_key(&sub, &["MUIVerb"], 1)?;
            let cmd = sub.open("command").map_err(io::Error::other)?;
            check_key(&cmd, &[""], 0)?;
            if !cmd.get_string("").is_ok_and(|s| {
                s.eq_ignore_ascii_case(&format!("\"{}\" --command {id}", app.display()))
            }) {
                return Err(conflict());
            }
            labels.push(sub.get_string("MUIVerb").map_err(io::Error::other)?);
        }
        Ok(Some(Self {
            title: key.get_string("MUIVerb").map_err(io::Error::other)?,
            labels,
        }))
    }

    fn restore(&self, app: &Path) -> io::Result<()> {
        let commands = ids(self.labels.len())?;
        let key = HKCU.create(CLASSIC).map_err(io::Error::other)?;
        key.set_string("Icon", format!("\"{}\",0", app.display()))
            .map_err(io::Error::other)?;
        key.set_string("MUIVerb", &self.title)
            .map_err(io::Error::other)?;
        key.set_string("SubCommands", "")
            .map_err(io::Error::other)?;
        for (index, (label, id)) in self.labels.iter().zip(commands).enumerate() {
            let sub = key
                .create(format!(r"shell\{:02}", index + 1))
                .map_err(io::Error::other)?;
            sub.set_string("MUIVerb", label).map_err(io::Error::other)?;
            sub.create("command")
                .and_then(|cmd| cmd.set_string("", format!("\"{}\" --command {id}", app.display())))
                .map_err(io::Error::other)?;
        }
        Ok(())
    }
}

#[derive(Serialize, Deserialize, PartialEq)]
pub(super) struct Snapshot {
    arp: Vec<Option<Field>>,
    change_menu: bool,
    classic: Option<Classic>,
    modern: bool,
    menu_state: Option<u32>,
    startup: bool,
}
impl Snapshot {
    pub(super) fn capture(root: &Path, change_menu: bool, startup: bool) -> io::Result<Self> {
        let app = root.join(APP);
        let modern = change_menu && sirius_menu::modern();
        if change_menu && !sirius_menu::can_manage(&app).map_err(io::Error::other)?
            || startup && !sirius_menu::owns_startup(&app)
        {
            return Err(conflict());
        }
        let classic = if change_menu {
            Classic::read(&app)?
        } else {
            None
        };
        Ok(Self {
            arp: arp(root)?,
            change_menu,
            classic,
            modern,
            menu_state: modern
                .then(|| HKCU.open(PREFS).and_then(|k| k.get_u32("MenuState")).ok())
                .flatten(),
            startup,
        })
    }

    pub(super) fn recheck(&self, root: &Path) -> io::Result<()> {
        if Self::capture(root, self.change_menu, self.startup)? != *self {
            return Err(conflict());
        }
        Ok(())
    }

    pub(super) fn restore(&self, root: &Path) -> io::Result<()> {
        let app = root.join(APP);
        if arp(root)? != self.arp {
            write_arp(&self.arp)?;
        }
        if self.startup && !sirius_menu::owns_startup(&app) {
            if optional(HKCU.open(RUN))?.is_some_and(|k| k.get_value("SiriusWorkspace").is_ok()) {
                return Err(conflict());
            }
            sirius_menu::startup(&app, true).map_err(io::Error::other)?;
        }
        if !self.change_menu {
            return Ok(());
        }
        if Classic::read(&app).is_err() {
            Classic::check_fragment(&app, self.classic.as_ref())?;
            HKCU.remove_tree(CLASSIC).map_err(io::Error::other)?;
        }
        if !sirius_menu::can_manage(&app).map_err(io::Error::other)? {
            return Err(conflict());
        }
        if sirius_menu::modern() != self.modern {
            configure(&app, self.modern)?;
            if sirius_menu::modern() != self.modern {
                return Err(conflict());
            }
        }
        if let Some(state) = self.menu_state {
            HKCU.create(PREFS)
                .and_then(|k| k.set_u32("MenuState", state))
                .map_err(io::Error::other)?;
        }
        if Classic::read(&app)? != self.classic {
            if optional(HKCU.open(CLASSIC))?.is_some() {
                Classic::check_fragment(&app, self.classic.as_ref())?;
                HKCU.remove_tree(CLASSIC).map_err(io::Error::other)?;
            }
            if let Some(old) = &self.classic {
                old.restore(&app)?;
            }
        }
        Ok(())
    }
}
