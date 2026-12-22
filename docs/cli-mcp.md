# CLI and MCP

**English** · [简体中文](zh-CN/cli-mcp.md) · [繁體中文](zh-TW/cli-mcp.md) · [日本語](ja/cli-mcp.md) · [Français](fr/cli-mcp.md) · [Deutsch](de/cli-mcp.md) · [Español](es/cli-mcp.md) · [العربية](ar/cli-mcp.md)

[Documentation](README.md)

Use `sirius-cli.exe` for scripts or `sirius-mcp.exe` to connect a Model Context Protocol client. Both use the same tools. The running Sirius app checks permissions, applies changes and prompts you before moving files or launching applications.

## Enable local access

Start `sirius-app.exe`. In Settings, turn on **CLI / MCP** and confirm. You can also open **Control and automation** from the tray and enable L0.

**Other programs in your Windows sign-in session may use the permissions you grant.** Local access is off by default. Under **Control and automation**, choose L1, L2 and L3 separately. Enabling one grants no other permissions.

Sirius saves the L0 switch, your choices for L1–L3, authorized folders and registered L4 actions on this computer. It remembers individual revocations too. If you upgrade from a version that saved only L0, only that setting carries over. Each session gets a new access token.

| Access | What a client can do |
| --- | --- |
| L0 | Read monitor and panel layouts, workspace and snapshot names, widget content, history and registered action IDs. Icon names require L2. |
| L1 | Create and update widgets. |
| L2 | Read icon names, change grouping and order, edit panels, manage workspaces and layout snapshots, submit batches and undo layout changes. Editing widget content still requires L1. |
| L3 | Preview and request physical file moves between authorized directories. Previews can reveal file names. Each move needs local confirmation. |
| L4 | Request a locally registered application or project launcher by ID. Each launch needs local confirmation. |

Wait for any operation in progress to finish. Turning off L0 or choosing **Disconnect and revoke all permissions** clears all saved permissions, folder grants and action registrations. It also invalidates the current token and removes workflow bindings.

## Use the CLI

Open PowerShell in the directory containing `sirius-app.exe`. The first two commands work offline. The rest use L0.

```powershell
.\sirius-cli.exe tools
.\sirius-cli.exe schema move_desktop_items
.\sirius-cli.exe get_topology_and_layout
.\sirius-cli.exe list_workspaces
.\sirius-cli.exe read sirius://panels
'{"preview":true}' | .\sirius-cli.exe organize_desktop_items -
```

Use `sirius-cli.exe [call] <tool> [JSON | -]`. Omit the argument for an empty object or pass `-` to read one UTF-8 JSON object from stdin. Exit codes are `0` for success, `1` for an app rejection and `2` for an argument or communication error.

Use `read` with `sirius://monitors`, `sirius://workspaces`, `sirius://panels` or `sirius://history`. For panel details, including a widget's components, replace the number in `sirius://panels/7` with a current `panel_id`.

## Connect an MCP client

Choose **Control and automation → Show MCP stdio executable path** and copy the absolute path. Set it as your client's server command. For example, replace the path in this TOML configuration with your own.

```toml
[mcp_servers.sirius]
command = 'C:\Tools\Sirius Workspace\sirius-mcp.exe'
```

The default transport is stdio. `sirius-cli.exe --stdio` provides the same interface. The client can list tools before the app starts. For each tool call or resource read, the CLI and stdio server look for the running app from the same installation directory. If `SIRIUS_TOKEN` is set, they use that token exclusively. To restore discovery, remove it from the client's environment and restart the client.

### Optional loopback HTTP

Get the session token from **Control and automation → Show session token (HTTP / compatibility mode)**. Provide it to the server process as `SIRIUS_TOKEN` and run `.\sirius-mcp.exe --http 8765`. Configure the client to POST to `http://127.0.0.1:8765/mcp` with these headers.

```http
Origin: http://127.0.0.1:8765
Authorization: Bearer <session-token>
Content-Type: application/json
Accept: application/json, text/event-stream
```

For MCP `2026-07-28`, the client must also send `MCP-Protocol-Version` and `MCP-Method` matching the request body, plus `MCP-Name` for tool calls and resource reads. When the token changes, restart the HTTP server with the new token and update the client credentials. Keep the token out of scripts and source control.

## Submit a change

1. Call `get_topology_and_layout`. A successful reply has `ok: true`, a top-level `revision` and a `data` object containing `workspace_id`, `panels` and `snapshots`. MCP tool calls return this object in `structuredContent`.
2. Review the target and preview the change where supported. Use the current `revision` as `expected_revision` and generate a unique `operation_id` for each write.
3. If the revision is stale, read the layout again and review any intervening edits. After an interrupted request, check `sirius://history` and the actual result before retrying. Reuse the same ID and arguments only for an identical retry.

This L2 example creates a virtual group in the active workspace. Check the workspace before running it.

```powershell
$layout = .\sirius-cli.exe get_topology_and_layout | ConvertFrom-Json
if (-not $layout.ok) { throw "Cannot read the current layout" }
@{
    title = "Projects"
    expected_revision = $layout.revision
    operation_id = [guid]::NewGuid().ToString()
} | ConvertTo-Json -Compress | .\sirius-cli.exe create_panel -
```

| Task | Tools and arguments |
| --- | --- |
| Manage workspaces | `create_workspace` takes `name` and an optional `template` (`default`, `coding`, `research`, `design` or `clean`) or `copy_current: true`. Use `switch_workspace` with `workspace_id`. |
| Edit groups | `create_panel` takes `title` and an optional `kind` (`virtual`, `media_player`, or `calendar`; defaults to `virtual`). Use `panel_id` with `update_panel` or `delete_panel`. Deleting a panel leaves files on disk. |
| Save or restore a layout | `snapshot_layout` and `restore_layout` take `name`. Each workspace holds up to 16 named layouts. `delete_layout_snapshot` requires both the exact name and `workspace_id`. |
| Update a widget | `upsert_widget_content` takes `title` and `components`. Include `panel_id` to replace an existing widget's content. Use `schema upsert_widget_content` for component types and fields. |
| Combine edits | `batch` accepts 1–64 entries in `commands`, each shaped like `{"tool":"create_panel","arguments":{"title":"Inbox 2"}}`. Supply write metadata only at the top level. Each command needs its own permission. |
| Undo | `undo_last_transaction` reverses the latest eligible layout change. It cannot reverse a file move or an app launch. |

A batch commits all edits together. Keep icon lookups and per-icon edits, nested batches, undo, file moves and launches outside `batch`. Sirius rejects layout writes that would leave the layout unchanged.

## Create a widget

This example creates a reading list in the active workspace. L0 lets clients read its text. Enable L1 to create or update the widget.

```powershell
$layout = .\sirius-cli.exe get_topology_and_layout | ConvertFrom-Json
if (-not $layout.ok) { throw "Cannot read the current layout" }
@{
    title = "Reading list"
    components = @(
        @{ type = "Header"; text = "This week" }
        @{ type = "Checklist"; items = @(
            @{ id = "notes"; text = "Review notes"; checked = $false }
        ) }
    )
    expected_revision = $layout.revision
    operation_id = [guid]::NewGuid().ToString()
} | ConvertTo-Json -Depth 8 -Compress | .\sirius-cli.exe upsert_widget_content -
```

To replace the widget, include its returned `panel_id`, the complete component list, a current revision and a new operation ID. A widget accepts 1–64 components and up to 128 checklist items with unique IDs. Other component types include `Text`, `KeyValue`, `ProgressBar` (0–1), `Divider`, `Status` and `ActionButton`. Buttons require a [locally registered action ID](features/workflows.md#open-a-project-on-an-event).

## Organize icons by name

**These tools change grouping and display order. The files stay in place.** L2 is required even for icon searches and per-icon previews. They cover built-in and virtual groups in the active workspace. Folder panels, widgets, and specialized panels (`MediaPlayerPanel`, `CalendarPanel`) are excluded.

```powershell
.\sirius-cli.exe list_desktop_items
'{"query":"Editor","kind":"shortcut"}' | .\sirius-cli.exe search_desktop_items -
```

Search accepts a name without paths or wildcards. `contains` (the default), `prefix` and `suffix` ignore case. Set `match` to `exact` for a case-sensitive full name or a shortcut alias without `.lnk` or `.url`. Filter by `panel_id` or unique `panel_title`, `kind`, `assigned` (manual group) and `pinned` (at the top). Use `data.next_offset` as the next `offset` until it is null. The default `limit` is 50 and the maximum is 200.

To preview a shortcut move, pass the following object to `move_desktop_items`. Replace the workspace ID, name, item ID and target with values from your own results.

```json
{
  "workspace_id": 3,
  "preview": true,
  "items": [
    {
      "name": "Editor.lnk",
      "item_id": "8b2c5f0a1d6e9347b4a9c308ef27d6150fb2a51ec073964f125acd79683eb402",
      "target_panel_title": "Projects",
      "position": 0
    }
  ]
}
```

| Tool | Effect |
| --- | --- |
| `move_desktop_items` | Assign to `target_panel_id` or a unique `target_panel_title`. Omit `position` to append. |
| `reorder_desktop_items` | Reorder in the current group. Each item requires `position`. |
| `pin_desktop_items` | Put an item at the top while retaining its group assignment. |
| `unpin_desktop_items` | Remove top placement while retaining its group assignment. |
| `reset_desktop_items` | Clear a manual assignment. Desktop items return to automatic grouping. External items lose their reference. |

Each call takes 1–100 items. Supply the exact `name` and include the returned `item_id` to distinguish duplicate names. Query again after reconnecting. Positions start at zero. Sirius removes the selection first, then inserts items in request order within the pinned or regular section. Use consecutive positions to keep a sequence together.

Check the preview for shared groups, which can affect other workspaces. To commit, set `preview` to `false` in the original request and add `expected_revision` and a fresh `operation_id`. A missing, duplicate or ambiguous item rejects the whole request.

For rule-based grouping, `organize_desktop_items` with only `{"preview":true}` returns aggregate counts at L0. Adding `groups` or applying changes requires L2.

## Move files or launch applications

**`confirm_move` changes file locations on disk.** First [authorize directories or register a launcher locally](features/workflows.md). Use `list_actions` to get the action IDs and, with L3 enabled, the authorized `root_ids`.

1. Call `preview_move` with 1–100 ordinary files. For example, replace the IDs and name in `{"files":[{"root_id":1,"name":"notes.txt"}],"destination_id":2,"conflict":"abort"}`. Conflicts default to `abort`. Choose `skip` or `rename` to skip duplicates or add a number.
2. Review the proposed names. Within five minutes, pass `data.id` as `preview_id` to `confirm_move` with the write metadata. Check the details in Sirius and confirm locally.

To launch a registered action, call `run_action` with `action_id` and the write metadata. Each request prompts for local approval. If the connection drops, check whether the application started before retrying.
