# File moves and workflows

**English** · [简体中文](../zh-CN/features/workflows.md) · [繁體中文](../zh-TW/features/workflows.md) · [日本語](../ja/features/workflows.md) · [Français](../fr/features/workflows.md) · [Deutsch](../de/features/workflows.md) · [Español](../es/features/workflows.md) · [العربية](../ar/features/workflows.md)

[Documentation](../README.md)

Open **Control and automation** from the tray or Settings. You can authorize folders and register actions for local use even with CLI and MCP access off. Sirius remembers these choices across restarts. Event bindings last only for the current session.

Turning off L0 or revoking all permissions clears folder grants and action registrations. You can also revoke them individually.

## Move files on disk

**Moving an icon to a group leaves the file in place. Confirming a file move changes its path on disk.** Layout undo and workspace snapshots cannot move files back.

1. Choose **File operation folders → Authorize folder**. Grant access to the source and destination folders on local drives. Grant each source folder if the selection spans several.
2. Select 1–100 ordinary files in a panel. Right-click and choose **Preview file move**. Sirius must be able to verify each file. Folders, links, offline placeholders and network paths are excluded.
3. Pick an authorized destination. Choose whether to abort the batch on a name conflict, skip conflicting files or number the new names.
4. Review the paths and names in **Confirm file move**. Cancel to leave files untouched. After confirming, check the counts of moved and skipped files.

A folder grant applies to the original folder. If you replace the folder at the same path, review the replacement before authorizing it.

Sirius updates verified references after a move. If [CLI or MCP](../cli-mcp.md#move-files-or-launch-applications) has L3 permission, clients can request previews that reveal file names. Every actual move still needs confirmation on this computer.

## Recover an interrupted move

A batch may stop after some files have moved. Check both folders before starting a new operation.

- **Files are still pending.** Check that all affected folders are still authorized. Choose **Resume interrupted moves**, select the transaction and review it before continuing.
- **The move finished but a reference points to the old path.** Check that the original, intermediate and final folders are authorized. Choose **Repair pinned references to moved files**. Sirius checks completed move records and file identities, then updates matching references in the profile and undo history. This operation leaves the files in place.

If an old path has been reused or a match is ambiguous, Sirius leaves the reference unchanged. Use **Locate file** on the broken item after checking its location.

## Open a project on an event

For example, have Sirius offer to open your editor when you enter a Development workspace.

1. Switch to the target workspace. In **Control and automation → L4 Authorized actions**, choose **Register project launcher**. Give the action an ID such as `open_editor`, choose a local `.exe` and select the project folder. Sirius passes that folder as an argument. Use **Register app** for an application without a project.
2. Review the executable and folder before granting access. Under **When entering this workspace**, select the action. To trigger an action when you finish a checklist, choose **When a checklist is complete**.
3. On the next matching event, Sirius waits for the change to save and asks before launching. Leaving the workspace, unchecking a completed task or revoking the action can cancel a pending prompt.

Select **No action** under an event to clear its binding. Re-register an application if its executable changes. Clients with access can request a registered action by ID. Only the local user can approve a launch.

## Reuse workflow settings

In **Workflow templates**, choose **Save current workflow as template**. The file `Sirius-Workflow-<name>.json` contains the event bindings and action IDs. Application paths, project folders and grants stay on the local machine.

Switch to the destination workspace and choose **Copy from another workspace** or **Apply template file**. Register any missing actions locally. If an ID is unavailable, choose an approved replacement or leave that event unbound. Confirming replaces the two bindings for this workspace and cancels its pending prompts. Applying a template launches nothing.

After a restart, reapply the template or bind the events again. **Clear current workflow** removes both bindings while keeping registered actions and saved templates.
