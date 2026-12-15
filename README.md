# Sirius Workspace 2.6.1.22

**English** · [简体中文](README.zh-CN.md) · [繁體中文](README.zh-TW.md) · [日本語](README.ja.md) · [Français](README.fr.md) · [Deutsch](README.de.md) · [Español](README.es.md) · [العربية](README.ar.md)

[Documentation](docs/README.md) · [Architecture](docs/architecture/README.md) · [CLI and MCP](docs/cli-mcp.md)

Sirius Workspace organizes your Windows 11 x64 desktop into panels. Give each workspace its own layout and switch between them with a shortcut. For example, keep project files in a work layout and share a tools panel across every workspace. Grouping, sorting and pinning icons leave the files in place.

> **Desktop icons** · On first launch, Sirius tries to hide native desktop icons and show your files and folders in panels. Windows also hides system icons such as the Recycle Bin. Press **Ctrl + Alt + R** to show or hide Windows icons for this session. To turn off automatic takeover at startup, use the tray menu.

## Get started

Download the installer or portable ZIP from [GitHub Releases](https://github.com/nullutz/Sirius/releases/latest). Sirius follows the Windows display language and uses English if it is unsupported. Choose any of the eight languages in **Settings → Preferences and system → Language**.

1. Run the installer or extract the entire portable ZIP and open `sirius-app.exe`. Keep `sirius-shell.exe`, `sirius-cli.exe` and `sirius-mcp.exe` beside it. Both editions use the same profile for your Windows account.
2. In any panel, choose **… → New group**. Click the title to rename it. Drag icons to the insertion line, or drag the title bar to move the panel.
3. Press **Ctrl + Alt + W** to open Workspaces. Create a workspace from a template and press **Ctrl + Alt + Right Arrow** to cycle through workspaces.

Before upgrading, export a full snapshot from **Settings → Layout and backups → Export snapshot**. Wait for the save confirmation, then quit from the system tray. Your profile lives in `%LOCALAPPDATA%\SiriusWorkspace`. Snapshots can contain private paths and card text. Keep them out of public reports.

## Find a feature

| Task | Guide |
| --- | --- |
| Install, upgrade or bring back Windows icons | [Getting started](docs/guide.md) |
| Group by extension, reorder items or pin an icon | [Panels, icons and rules](docs/features/panels.md) |
| Share a panel, track tasks or search across workspaces | [Workspaces and search](docs/features/workspaces.md) |
| Align panels, adjust colors or recover panels from another display | [Layout and appearance](docs/features/layout.md) |
| Undo an edit, save a layout or restore a profile | [Backups and recovery](docs/features/recovery.md) |
| Move files on disk or prompt to open a project when switching workspaces | [File moves and workflows](docs/features/workflows.md) |

Press **Ctrl + Alt + F** to search or **Ctrl + Alt + Space** to toggle panels. If the app stops responding, use **Restore Windows desktop icons** in the Start menu or run `sirius-shell.exe --recover` from the program directory.

## Run from source

Use Windows 11 x64, the Rust MSVC toolchain, Visual Studio C++ desktop tools and the Windows SDK. In PowerShell at the repository root, build the four executables together.

```powershell
cargo build --locked --release -p sirius-app -p sirius-shell -p sirius-cli -p sirius-mcp
```

Starting `target\release\sirius-app.exe` uses your Windows account's profile. See [rust-toolchain.toml](rust-toolchain.toml) for the pinned toolchain. Relative documentation links refer to the source repository.

## License

Sirius Workspace is available under the [MIT License](LICENSE).
