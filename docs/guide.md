# Getting started

**English** · [简体中文](zh-CN/guide.md) · [繁體中文](zh-TW/guide.md) · [日本語](ja/guide.md) · [Français](fr/guide.md) · [Deutsch](de/guide.md) · [Español](es/guide.md) · [العربية](ar/guide.md)

[Documentation](README.md)

Sirius runs on Windows 11 x64. The **…** button opens a panel's menu.

Sirius follows the Windows display language and uses English if it is unsupported. Choose any of the eight languages in **Settings → Preferences and system → Language**.

## Choose how to run Sirius

| Edition | First steps |
| --- | --- |
| Installer | Run the setup executable. It installs for the current user in `%LOCALAPPDATA%\Programs\Sirius Workspace`, adds Start menu shortcuts for Sirius and desktop recovery, and enables the desktop context menu on a fresh install. |
| Portable | Extract the entire ZIP into a permanent folder. Run `sirius-app.exe` there. Keep the Shell helper, CLI and MCP executables together with the app. |
| Source | Follow [Run from source](../README.md#run-from-source) to build the four programs. |

All three use the same data under `%LOCALAPPDATA%\SiriusWorkspace`. Switching editions keeps your settings. Quit the running copy before starting another.

## First launch

Sirius scans the personal and public Desktop folders, including redirected locations. By default it tries to take over the desktop. It waits for the scan, visible panels, system tray, recovery shortcut and recovery helper before hiding Windows icons. Panels show files and folders. Windows also hides shell icons such as the Recycle Bin during takeover.

1. Right-click the Sirius tray icon to open **Settings**. In **Preferences and system**, check the takeover status. Turn off **Auto takeover** to keep Windows icons alongside the panels. **Take over now…** starts takeover for this session.
2. Choose **… → New group**. Click its title, enter a name and press **Enter**. Drag an icon into the new group. The file stays in its original folder.
3. Click the tray icon to hide or show the panels. Right-click it to open settings, switch workspaces or quit.

If both sets of icons remain visible, check the status in **Preferences and system**. Restore any hidden panels containing desktop items and press **F5** in a panel to rescan. If another app owns the recovery shortcut, Sirius leaves Windows icons as they were.

## Global shortcuts

| Shortcut | What it does |
| --- | --- |
| **Ctrl + Alt + Space** | Temporarily hide or show all Sirius panels. |
| **Ctrl + Alt + W** | Open the workspace menu. |
| **Ctrl + Alt + Right Arrow** | Switch to the next workspace. |
| **Ctrl + Alt + F** | Search across workspaces. |
| **Ctrl + Alt + R** | Show or hide Windows desktop icons without changing panel visibility or startup settings. |

Use the tray menu if a shortcut is unavailable. In **Settings → Preferences and system**, enable **Start at sign-in** to launch Sirius automatically. Use **Desktop context menu** to add or remove the desktop commands. In classic mode, right-click the desktop background and choose **Show more options**.

## Restore Windows desktop icons

If Sirius has hidden your icons, press **Ctrl + Alt + R** to show them. Press it again to hide them once all desktop items are available in visible panels and the recovery tools are ready.

To turn off automatic takeover, choose **Restore Windows icons and disable automatic takeover** from the tray menu. This restores the previous visibility, so icons that were already hidden stay hidden. Quitting normally restores the previous visibility and keeps your startup preference.

If the main window or tray stops responding, use **Restore Windows desktop icons** in the Start menu or run this command in PowerShell from the program folder.

```powershell
.\sirius-shell.exe --recover
```

If Explorer is restarting, wait for the desktop to load and try again. If the original recovery record is unreadable, right-click the Windows desktop and set **View → Show desktop icons** manually.

## Update or remove Sirius

- **Update.** [Export a full snapshot](features/recovery.md#export-a-full-snapshot) first. Wait for confirmation, quit Sirius from the tray and close connected clients. Run the new installer or extract the new portable package into a separate folder. Older builds may reject a profile saved by a newer version. Keep the pre-upgrade snapshot.
- **Interrupted setup.** Wait for the installer to exit. Keep the backup files and `.sirius-setup-pending` in place. Rerun the same installer to let it recover the previous installation. If it reports externally changed files, keep the backups.
- **Installed copy.** Quit Sirius and uninstall through **Settings → Apps → Installed apps** in Windows. Desktop files, preferences, layouts and backups remain.
- **Portable copy.** Turn off the desktop menu and sign-in startup before quitting. Restore Windows icons before removing the program folder.

Next, [organize icons with rules](features/panels.md) or [set up a second workspace](features/workspaces.md).
