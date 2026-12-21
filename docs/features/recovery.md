# Backups and recovery

**English** · [简体中文](../zh-CN/features/recovery.md) · [繁體中文](../zh-TW/features/recovery.md) · [日本語](../ja/features/recovery.md) · [Français](../fr/features/recovery.md) · [Deutsch](../de/features/recovery.md) · [Español](../es/features/recovery.md) · [العربية](../ar/features/recovery.md)

[Documentation](../README.md)

Choose the smallest change that solves the problem. If you only need Windows desktop icons back, [restore icon visibility](../guide.md#restore-windows-desktop-icons). If a monitor is disconnected, [recall its panels](layout.md#find-a-panel-after-a-display-change) before replacing a layout.

| Goal | Use | Scope |
| --- | --- | --- |
| Reverse the last edit | **Ctrl + Z** or **Undo last change** | The most recent undoable change, even in another workspace |
| Undo several placement changes | **Layout and backups → Revert layout** | Geometry and visibility for this display setup, up to five previous layouts |
| Keep a layout you can return to | **Control and automation → Named layouts for this workspace** | Up to 16 named layouts per workspace |
| Copy one workspace | **Workspaces → Export current workspace** | A file that can be added as a new workspace |
| Back up before upgrading | **Layout and backups → Export snapshot** | All workspaces, panels, rules, monitor bindings, layouts and workspace preferences |

**None of these operations backs up desktop files or reverses file moves.** Keep a separate backup of your files. See [interrupted moves](workflows.md#recover-an-interrupted-move) if a file operation stopped partway through.

## Restore a layout

To undo recent changes, use **Ctrl + Z** in a panel. Sirius normally keeps up to 16 edits. Large profiles can retain fewer, especially after a restart. For an earlier arrangement without changing panel contents, unlock the layout and choose **Settings → Layout and backups → Revert layout**.

For a layout you want to reuse, open **Control and automation** from the tray. Under **Named layouts for this workspace**, choose **Save current layout** and give it a name such as `Presenting`. External access can stay off.

Use **Restore layout** to restore positions, sizes and visibility for eligible panels on the current displays. Locked and offline panels stay in place. **Delete snapshot** removes only the selected named layout. You can undo the deletion.

## Transfer one workspace

1. In the source workspace, press **Ctrl + Alt + W** and choose **Export current workspace**. Choose a folder for `Workspace-<timestamp>.json`.
2. On the destination, choose **Import as new workspace** from the same menu. Select the file and choose a unique name. Existing workspaces remain.
3. Check mapped folders and external references. The export includes paths and omits sharing links to the other workspaces. If paths have changed, [reconnect missing items](panels.md#find-or-repair-an-item).

## Export a full snapshot

1. Open **Settings → Layout and backups**.
2. Choose **Save snapshot** to use the local `snapshots` folder, or **Export snapshot** to choose a destination for `Sirius-<timestamp>.json`.
3. Wait for **Snapshot saved** before quitting. Only one snapshot operation runs at a time. The file captures the state at the start of the export.

To restore, choose **Import snapshot** and review the confirmation. **A full import replaces the current workspace collection.** Import only trusted files because Sirius reads the referenced directories. Undo can reverse the layout change. Session workflow bindings are cleared and must be set up again. A full import leaves the automatic desktop takeover preference alone.

Snapshots exclude undo history, client credentials, automation permissions, and DPAPI-protected private calendar subscription URLs. Session history files and workflow templates cannot be imported as workspace snapshots.

## If saving or startup fails

Your profile lives under `%LOCALAPPDATA%\SiriusWorkspace`.

| Location | Contents |
| --- | --- |
| `workspaces\default.json` | Current session |
| `history\` | Earlier saved sessions used for automatic recovery |
| `snapshots\` | Locally saved full snapshots |
| `recovery\` | Recovery records and copies of damaged data |
| `moves\` | Records of file moves |
| `applets\` | Local calendar events and cached remote ICS feeds |
| `credentials\` | Windows DPAPI-protected private calendar subscription URLs |
| `cache\lyrics\` | Cached synced lyrics for the Music Player panel |
| `logs\` | Diagnostic logs |

If saving fails, check free disk space and export a snapshot to another location while Sirius is still open. At startup Sirius checks the saved session and history. If none can be loaded, choose a trusted exported snapshot when prompted. Keep profile files, snapshots and logs private. They may reveal paths, panel names or card contents.
