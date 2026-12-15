# File moves and workflows

**English** · [Simplified Chinese](../zh-CN/features/workflows.md) · [Traditional Chinese](../zh-TW/features/workflows.md) · [Japanese](../ja/features/workflows.md) · [French](../fr/features/workflows.md) · [German](../de/features/workflows.md) · [Spanish](../es/features/workflows.md) · [Arabic](../ar/features/workflows.md)

[Documentation](../README.md)

Open **Control and automation** from the tray or Settings. You can use the local commands on this page with CLI and MCP access switched off. Directory grants, registered actions and event bindings last for the current Sirius session.

## Move files on disk

**Moving an icon to a group leaves the file in place. Confirming a file move changes its path on disk.** Layout undo and workspace snapshots cannot move files back.

1. Choose **File operation folders → Authorize folder**. Grant access to the source and destination folders on local drives. Grant each source folder if the selection spans several.
2. Select 1–100 ordinary files in a panel. Right-click and choose **Preview file move**. Sirius must be able to verify each file. Folders, links, offline placeholders and network paths are excluded.
3. Pick an authorized destination. Choose whether to abort the batch on a name conflict, skip conflicting files or number the new names.
4. Review the paths and names in **Confirm file move**. Cancel to leave files untouched. After confirming, check the counts of moved and skipped files.

Sirius updates verified references after a move. If [CLI or MCP](../cli-mcp.md#move-files-or-launch-applications) has L3 permission, clients can request previews that reveal file names. Every actual move still needs confirmation on this computer.

## Recover an interrupted move

A batch may stop after some files have moved. Check both folders before starting a new operation.

- **Files are still pending.** Authorize the relevant folders again. Choose **Resume interrupted move**, select the transaction and review it before continuing.
- **The move finished but a reference points to the old path.** Authorize the original, intermediate and final folders. Choose **Repair references to moved files**. Sirius checks completed move records and file identities, then updates matching references in the profile and undo history. This operation leaves the files in place.

If an old path has been reused or a match is ambiguous, Sirius leaves the reference unchanged. Use **Locate file** on the broken item after checking its location.

## Open a project on an event

For example, have Sirius offer to open your editor when you enter a Development workspace.

1. Switch to the target workspace. In **Control and automation → L4 Authorized actions**, choose **Register project launcher**. Give the action an ID such as `open_editor`, choose a local `.exe` and select the project folder. Sirius passes that folder as an argument. Use **Register application** for an application without a project.
2. Review the executable and folder before granting access. Under **On entering this workspace**, select the action. To trigger an action when you finish a checklist, choose **On checklist completion**.
3. On the next matching event, Sirius waits for the change to save and asks before launching. Leaving the workspace, unchecking a completed task or revoking the action can cancel a pending prompt.

Select **No action** under an event to clear its binding. Re-register an application if its executable changes. Clients with access can request a registered action by ID. Only the local user can approve a launch.

## Reuse workflow settings

In **Workflow templates**, choose **Save current workflow as template**. The file `Sirius-Workflow-<name>.json` contains the event bindings and action IDs. Application paths, project folders and grants stay on the local machine.

Switch to the destination workspace and choose **Copy from another workspace** or **Apply template from file**. Register the required actions locally. If an ID is unavailable, choose an approved replacement or leave that event unbound. Confirming replaces the two bindings for this workspace and cancels its pending prompts. Applying a template launches nothing.

After a restart, register the actions again and reapply the template. **Clear current workflow** removes both bindings while keeping registered actions and saved templates.
