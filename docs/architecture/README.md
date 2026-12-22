# Architecture

**English** · [简体中文](../zh-CN/architecture/README.md) · [繁體中文](../zh-TW/architecture/README.md) · [日本語](../ja/architecture/README.md) · [Français](../fr/architecture/README.md) · [Deutsch](../de/architecture/README.md) · [Español](../es/architecture/README.md) · [العربية](../ar/architecture/README.md)

[Documentation](../README.md)

The Win32 UI thread in `sirius-app` owns the workspace state. A panel shows a view of that state and the current directory index. Dragging an icon between groups changes its saved assignment and display order. Moving the underlying file, changing Explorer’s icon visibility and saving the workspace each have separate recovery paths.

```mermaid
flowchart TB
    C["CLI and MCP clients"] -->|Named pipe| A["sirius-app"]
    I["Directory index"] -->|Directory snapshots| A
    A -->|Panel views| R["Renderer"]
    A -->|Starts helpers| H["sirius-shell"]
    A <-->|Load and save| S["Profile storage"]
```

## Processes and entry points

| Executable | Responsibility |
| --- | --- |
| [sirius-app.exe](../../crates/sirius-app/src/main.rs) | Owns the session, panel windows and message loop. Handles tray commands, hotkeys, settings and control requests. |
| [sirius-shell.exe](../../crates/sirius-shell/src/lib.rs) | Hosts Shell image and context menu handlers outside the UI process. Separate invocations watch the app or restore Explorer’s desktop icons. |
| [sirius-cli.exe](../../crates/sirius-cli/src/main.rs) and [sirius-mcp.exe](../../crates/sirius-mcp/src/main.rs) | Translate CLI or MCP calls into requests to the running app. Both use the tool catalog and named pipe protocol in [sirius-ipc](../../crates/sirius-ipc/src/lib.rs). |
| [sirius-setup.exe](../../crates/sirius-setup/src/main.rs) | Installs the four runtime executables for the current user. [sirius-menu](../../crates/sirius-menu/src/lib.rs) manages desktop background commands and startup registration. The [modern menu](../../packaging/modern/README.md) also uses a DLL and an MSIX package. |

The [window procedure](../../crates/sirius-app/src/win.rs) queues application events for the outer message loop. This keeps nested message loops in dialogs and Shell interactions from borrowing mutable application state twice. [Background workers](../../crates/sirius-app/src/jobs.rs) send results back through a channel. A dedicated writer serializes profile saves while manual imports and exports run independently.

## From a directory entry to a group

1. [sirius-index](../../crates/sirius-index/src/lib.rs) asks Windows for the personal and public Desktop folders, including redirected locations. It watches directories and reads their immediate children in batches. The app keeps the previous complete listing until the last batch arrives and discards results from obsolete watchers or workspace scans.
2. [`classify`](../../crates/sirius-app/src/model.rs) resolves manual assignments first. Unassigned desktop entries go through [user rules](../../crates/sirius-index/src/rules.rs), built-in categories and finally the Inbox. A folder panel shows its directory independently. [Global search](../../crates/sirius-app/src/search.rs) also collects panel titles, widget text and file names across workspaces without reading file contents.
3. [Placement](../../crates/sirius-app/src/model/placement.rs) orders the resulting rows. `Workspace.pins` stores manual group assignments. `Panel.top` marks items to show first and `Panel.order` records manual order. Pinning an automatically classified item to the top leaves its rule in effect.
4. On an [internal drop](../../crates/sirius-app/src/input/file_drag.rs), the app uses the release position to select a group and insertion point. It [checks the target and entries](../../crates/sirius-app/src/pins.rs) before applying the edit. A drag handed to another application goes through Windows OLE and can affect files on disk.

When available, the volume serial number and file ID distinguish a saved reference from a replacement at the same path. Following a rename requires a complete index and an unambiguous match. Multiple hard links can prevent that match. Without a stable ID, Sirius checks the saved path and metadata.

## How an edit commits

[`Session`](../../crates/sirius-app/src/model.rs) holds the live workspace document, undo history and control receipts. The active workspace occupies the document’s top-level fields. [Other workspaces](../../crates/sirius-app/src/spaces.rs) live in `spaces.others`. Rendering preferences apply across the document.

An undoable edit starts with a copy of the live document. `Session::commit` checks that its starting version is still current, propagates shared panel definitions and assignments, then validates the result before publishing. Positions, visibility and rules remain local to each workspace. If a shared assignment conflicts with a private assignment in another workspace, the entire edit fails.

The app increments the revision, queues a save and refreshes affected views. Undo restores the previous document across workspaces and preserves allocated IDs. Completing a checklist updates matching tasks in undo history so a later layout undo preserves progress. A verified file move similarly updates references throughout the undo history.

## Displays, rendering and input

[sirius-platform](../../crates/sirius-platform/src/sampling.rs) pairs physical display targets with Windows work areas. [sirius-core](../../crates/sirius-core/src/display.rs) groups mirrored targets and builds a layout key from display identities and mirroring relationships. Rearranging the same displays or changing their refresh rates keeps the same key.

A display change cancels the current drag. [`TopologyGuard`](../../crates/sirius-core/src/guard.rs) pauses geometry writes until two consistent samples arrive. During a failed query, temporary work areas can bring windows back into reach while the saved layout stays intact. [Layout projection](../../crates/sirius-core/src/layout.rs) uses DPI, work areas and edge anchors to position panels and preserves their association with disconnected displays.

Each display profile keeps up to five previous layouts. A [named layout snapshot](../../crates/sirius-app/src/control/dispatch.rs) belongs to one workspace. Restoring it applies placement and visibility to eligible, unlocked panels on connected displays. It leaves the panel contents and file assignments intact.

Each panel has its own window. [sirius-render](../../crates/sirius-render/src/backend.rs) shares a Direct2D paint pass between the GPU and software backends. Selection and scroll state live outside the renderer, so a device reset can rebuild drawing resources without resetting the view. [Hit testing](../../crates/sirius-app/src/panel/submitted.rs) uses the last submitted frame to avoid selecting a different file while a scroll or index update awaits drawing.

## Specialized panel foundation

The [Music Player and Perpetual Calendar](../../crates/sirius-app/src/applets.rs) use dedicated `Kind::MediaPlayer` and `Kind::Calendar` panel types. They share layout projection, theme settings, and undoable layout persistence with standard panels while keeping ephemeral runtime state and sensitive URLs outside the workspace document:

- **Runtime isolation**: `workspaces/default.json` stores only lightweight configuration (lyrics toggle, preferred media source, week start, lunar display). Vinyl rotation state, SMTC snapshots, decoded album art, synced lyrics, and event schedules live in dedicated applet services rather than the workspace JSON or undo stack.
- **Native networking & credential layer**: [sirius-net](../../crates/sirius-net/src/lib.rs) wraps Windows WinHTTP (system proxy, gzip/deflate, conditional `ETag` / `If-Modified-Since`) and domain-salted Windows DPAPI sealing, keeping binary size and idle overhead minimal without external TLS or browser runtimes.
- **Zero idle wakeups**: The media animation timer runs only while playback is active on a visible, expanded Music Player panel outside low-power mode; calendar sync arms a 15-minute timer only when enabled subscriptions exist.

## Local control

The [control handler](../../crates/sirius-app/src/control.rs) checks permissions on each request. Access is off by default. Other processes in the same Windows sign-in session may use the permissions you grant. [Widget buttons](../../crates/sirius-render/src/widget.rs) reference action IDs that the app resolves against the local registry of approved actions.

[Local access settings](../../crates/sirius-app/src/control/access.rs) are stored separately from workspace snapshots and undo history. They include L0, the independent L1–L3 switches, folder grants and L4 action registrations. Reusing a grant requires the same folder identity or the original executable fingerprint, as applicable. Access tokens, event bindings and confirmations expire with the session. Every move and launch requires local approval.

Workspace writes carry `expected_revision` and `operation_id`. The app can replay a retained receipt for an identical request and rejects reuse of the ID for a different request. [Icon operations](../../crates/sirius-app/src/control/items.rs) also check the index generation because files can change between workspace edits. A successful write response waits for the storage thread. A client timeout can occur after dispatch, so check the revision and history before retrying. See [CLI and MCP](../cli-mcp.md).

## Persistence and recovery

The profile lives under `%LOCALAPPDATA%\SiriusWorkspace`. [sirius-storage](../../crates/sirius-storage/src/lib.rs) holds an exclusive profile lease across desktop recovery and the final save.

| State | Commit and recovery |
| --- | --- |
| Session · `workspaces/default.json` | The writer preserves a verified predecessor in `history/`, flushes and checks a temporary file, then [renames it in the same directory](../../crates/sirius-storage/src/atomic.rs). Startup can recover from verified history. It ignores uncommitted temporary files. An interruption can lose edits still queued in memory. |
| Workspace exports | A full snapshot contains all workspaces and omits undo history and control receipts. A single-workspace export also removes other workspaces and sharing relationships. Exports may contain local paths. A checksum detects corruption but cannot establish who created a file. |
| Explorer icon visibility · `recovery/` | Before [desktop takeover](../../crates/sirius-app/src/takeover.rs), the app checks desktop coverage and recovery controls. A [watchdog and two recovery records](../../crates/sirius-shell/src/desktop.rs) must be ready before icons are hidden. Normal exit restores the prior state. The helper can restore it independently if the app exits unexpectedly. |
| File moves · `moves/` | [sirius-automation](../../crates/sirius-automation/src/lib.rs) requires local confirmation and rechecks the approved directories and files. On the same volume it renames the file. Across volumes it copies and verifies the destination before removing the source. The move journal uses Windows DPAPI for the current user. |
| Specialized panel data · `applets/`, `credentials/`, `cache/lyrics/` | Local calendar events commit atomically to `applets/calendar.json`, remote subscription caches live in `applets/calendar-cache.json`, and synced lyrics cache under `cache/lyrics/`. Private calendar subscription URLs are sealed with Windows DPAPI under a dedicated entropy in `credentials/calendar-subs.bin` via [sirius-net](../../crates/sirius-net/src/secret.rs) and are never exported in workspace snapshots. |

A file move and the profile save commit separately. If Sirius stops between those steps, [reference repair](../../crates/sirius-automation/src/repair.rs) checks completed move records, current grants and file identities. It updates matching references without repeating the move. Workspace undo cannot move files back.
