# Windows 11 desktop context menu

**English** · [Simplified Chinese](README.zh-CN.md) · [Traditional Chinese](README.zh-TW.md) · [Japanese](README.ja.md) · [French](README.fr.md) · [German](README.de.md) · [Spanish](README.es.md) · [Arabic](README.ar.md)

[Documentation](../../docs/README.md)

Right-click an empty part of the Windows desktop to open **Sirius Workspace**. The classic menu appears under **Show more options**. To enable or disable the menu, open **Settings → Preferences and system → Desktop context menu**. The integration registers only `DesktopBackground`, leaving file, folder, directory background and drive menus unchanged.

## Components and registration

The modern menu requires Windows 11 x64 build 26100 or later. The [installer](../../crates/sirius-setup/build.rs) accepts both optional components together or omits both. They sit beside `sirius-app.exe`.

| Component | Role |
| --- | --- |
| [`SiriusMenu.dll`](menu.cpp) | Implements the `IExplorerCommand` submenu in a Windows COM surrogate. |
| [`SiriusIdentity.msix`](AppxManifest.xml) | Declares the package identity, COM class and desktop verb. Windows resolves the executable and DLL from the registered external location. |

The [package manifest](AppxManifest.xml) and [application manifest](../../crates/sirius-app/app.manifest) must agree on the package name (`SiriusWorkspace.Desktop`), application ID (`SiriusWorkspace`) and publisher (`CN=Sirius Workspace`).

[Setup](../../crates/sirius-setup/src/system.rs) enables the menu on a fresh install, preserves a disabled setting on upgrade and leaves registrations owned by another copy alone. [`sirius-menu`](../../crates/sirius-menu/src/lib.rs) uses the classic per-user menu when the pair is absent. If Windows rejects modern registration, Sirius falls back only after verifying that the failed registration has been removed.

## Command IDs

Opening the modern submenu reads `HKCU\Software\SiriusWorkspace\MenuState` without starting Sirius. Bits 0, 1 and 2 indicate temporarily hidden panels, a locked layout and available undo history. Selecting an action invokes the adjacent `sirius-app.exe` with `--command N`. The [desktop command IDs](../../crates/sirius-menu/src/action.rs) remain stable across menu reordering.

| ID | Action |
| --- | --- |
| 1 | Show or hide all panels |
| 2 | Lock or unlock the layout |
| 3 | Create a group |
| 4 | Add a folder panel |
| 5 | Organize the desktop |
| 6 | Undo the last change, disabled in the modern menu when history is empty |
| 8 | Open the workspace switcher |
| 7 | Open settings |

For IDs 1 and 2 the modern menu also passes `--observed 0` or `--observed 1`. If another action has already changed the corresponding state since the menu opened, Sirius skips the command. The classic menu sends only the ID and toggles the current state.
