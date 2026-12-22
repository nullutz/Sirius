# Panels, icons and rules

**English** · [简体中文](../zh-CN/features/panels.md) · [繁體中文](../zh-TW/features/panels.md) · [日本語](../ja/features/panels.md) · [Français](../fr/features/panels.md) · [Deutsch](../de/features/panels.md) · [Español](../es/features/panels.md) · [العربية](../ar/features/panels.md)

[Documentation](../README.md)

Use a group to collect items from different folders. Use a folder panel to follow one directory as its contents change. Both display references to your files.

## Choose a panel

| I want to… | How |
| --- | --- |
| Collect icons in one place | Choose **… → New group**. Drag desktop icons into it or choose **Add file reference** to add a reference from another folder. |
| Watch a folder | Right-click the tray icon and select **Add folder panel**. The panel shows the folder's immediate children. Use **… → Change mapped folder** to point it elsewhere. |
| Track a checklist | Create a [task card](workspaces.md#track-tasks). Only built-in and custom groups accept icons dropped for grouping. |
| Control desktop music | Right-click the tray icon or choose **… → New Music Player**. Syncs active Windows media sessions with priority and fallback support for **QQ Music**. |
| View a perpetual calendar & schedule | Right-click the tray icon or choose **… → New Calendar**. Combines a perpetual calendar, local events, and Outlook / Google Calendar ICS subscriptions. |

Click a panel title or press **F2** to rename it. Press **Enter** or **Tab** to save, or **Esc** to cancel. Renaming a folder panel changes only its title. Use **Hide panel** to keep a panel out of sight. **Remove panel** also deletes its rules and references. Removing a shared panel affects every workspace.

## Select and arrange icons

Use **… → List view** or **Grid view** to change how a panel displays files. Drag a selection box or use **Ctrl** and **Shift** to select multiple items. Click an empty area of a panel or the desktop to clear the selection. Use the arrow keys to navigate and **Enter** or a double-click to open an item.

- **Assign a group.** Drag icons into a built-in or custom group, or right-click and choose **Move to group**. Manual assignments take priority over rules.
- **Set the order.** Drop at the insertion line. In a grid, aim at the left or right half of an icon. In a list, aim at the top or bottom half of a row. Dropping on empty space appends the selection. Press **Esc** or right-click to cancel a drag.
- **Sort.** A drop switches the destination group to **Manual order**. In **… → Sort**, choose name, last modified, file size or type. Switching back to manual order restores the saved sequence. Folder panels offer automatic sorts only.
- **Keep an item first.** Right-click and choose **Pin to top**. Pinned items sort together above the rest. Choose **Unpin from top** to return an item to the regular sort order in the same group.

Reordering an automatically classified item within its group keeps it eligible for automatic classification. To release a manual assignment, right-click the desktop item and choose **Restore automatic grouping**.

## Route new files with rules

For example, create a **Reports** group and choose **… → Add classification rule → Extension**. Enter `pdf,docx`. New matching desktop files now appear in Reports unless an earlier rule or manual assignment takes priority.

| Rule | Example | Match |
| --- | --- | --- |
| Extension | `pdf,docx` | Comma-separated extensions, ignoring case |
| Prefix | `Report-` | Start of the file name, ignoring case |
| Regular expression | `^Report-[0-9]{4}\.pdf$` | File name, case-sensitive by default |
| Source folder | Select a Desktop folder | The item's immediate parent directory |

Sirius checks manual assignments first, then takes the first matching rule, then tries built-in categories and finally the Inbox. These rules apply to desktop entries. A folder panel always follows its mapped directory.

Press **Ctrl + Alt + W** and choose **Manage classification rules** to reorder rules, change a condition or destination, or delete a rule. **Organize desktop** in the tray restores missing built-in categories and rescans while keeping manual assignments.

## Find or repair an item

- Type in a panel or press **Ctrl + F** to filter by part of the file name. **Ctrl + A** selects all matching items. Press **Esc** to clear the filter or **F5** to rescan.
- File labels hide the last extension. For example, `Editor 6.4.lnk` appears as `Editor 6.4`. Folder names and dotfiles such as `.gitignore` keep their names. Searches still match the full name.
- Right-click a missing reference and choose **Locate file** to find the original. Choose **Remove reference** to discard an external or broken reference without deleting the file.

## Actions that affect files

Right-click an item and choose **Windows context menu** for native file commands. For multiple items, select 2–128 verifiable entries in the same folder and check the item count in the menu. Windows commands and drops into other applications can move, run or delete files. Sirius layout undo cannot reverse those actions. To move files within Sirius, use the separate [file move preview](workflows.md#move-files-on-disk).

## Specialized panels: Music Player and Calendar

The Music Player and Perpetual Calendar are standalone specialized panels. They follow the dark/light theme, per-panel accent color, opacity, corner radius, frosted backdrop, and low-power settings in **Settings**, and support moving, resizing, collapsing, locking, and layout undo just like standard panels.

### Music Player

- **Frosted album backdrop & rotating vinyl**: Reads the active player's album cover to render a heavily frosted atmospheric backdrop across the panel (respecting dark/light themes and opacity), paired with a spinning vinyl record and animated tonearm on the left. Rotation stops automatically when paused, collapsed, hidden, or in low-power mode for near-zero idle overhead.
- **Multi-player compatibility & QQ Music priority**: Integrates with Windows System Media Transport Controls (SMTC) across media apps while prioritizing **QQ Music** (with window-title and media-key fallback when SMTC is unavailable). Use the source pill on the bottom dock to switch active media sources.
- **Responsive multi-line lyrics & progress sync**: Displays centered title, artist, and dynamically scaling multi-line gradient-faded synced lyrics on the right that expand automatically as you resize the panel. The bottom dock provides Previous, Play/Pause, Next, a `词` lyrics toggle, and a progress bar that supports clicking and live mouse dragging whenever the active player exposes SMTC seek (`IsPlaybackPositionEnabled`); players that expose read-only SMTC timelines render a live read-only progress bar with a brief notice on click. Focused panels also support **Space** and **Left/Right** shortcuts.

### Perpetual Calendar

- **Perpetual calendar with fast navigation**: Supports 1900–2100 Gregorian dates, Chinese lunar dates, 24 solar terms, and festivals. Click the month/year heading to switch cleanly to **Month** and **Year** pickers, or click **Today** to jump back immediately.
- **Category visuals & density cues**: Events carry color-coded categories (Work, Meeting, Personal, Important, Anniversary, Synced). Each day cell shows category color dots, a subtle busyness tint, and a count micro-badge when 3 or more events fall on that day.
- **Size-adaptive layouts**:
  - **Compact panels**: Display only the month grid and visual markers; clicking any day expands its day schedule view with a **← Month** button (or **Esc**) to return.
  - **Tall / Wide panels**: Automatically split vertically or side-by-side to display the month grid alongside the selected day's schedule list. Double-click a day cell in split mode to create an event quickly.
- **Local events & external calendar sync**: Create, edit, complete, delete, and repeat local events (daily, weekly, monthly, yearly). From the **…** menu, subscribe to private Outlook, Google Calendar, or other `.ics` / `webcal://` feeds (stored encrypted with Windows DPAPI and synced every 15 minutes via conditional HTTP requests) or import local `.ics` files, and toggle week start day and lunar labels.
