# Workspaces and search

**English** · [Simplified Chinese](../zh-CN/features/workspaces.md) · [Traditional Chinese](../zh-TW/features/workspaces.md) · [Japanese](../ja/features/workspaces.md) · [French](../fr/features/workspaces.md) · [German](../de/features/workspaces.md) · [Spanish](../es/features/workspaces.md) · [Arabic](../ar/features/workspaces.md)

[Documentation](../README.md)

A workspace stores panels, rules, icon assignments and a layout for each display setup. Switching workspaces changes the view of your desktop. The files stay where they are.

## Create a workspace

Press **Ctrl + Alt + W** to open **Workspaces**. Choose **New from template**, select a template and enter a unique name. Sirius opens the new workspace immediately. Use **Ctrl + Alt + Right Arrow** to cycle or choose a workspace by name in the menu.

| Template | Starting point |
| --- | --- |
| Daily | Built-in categories and the Inbox |
| Development | Adds groups for source files such as `.rs` and project settings such as `.toml` |
| Research | Adds groups for literature, datasets and manuscripts, including `.pdf`, `.csv` and `.tex` |
| Design | Separates source files such as `.psd` from exports such as `.png` |
| Minimal | Starts with the Inbox plus any shared panels |

Use **Duplicate current workspace** to start from your existing groups, rules and layout. Each profile holds up to 32 workspaces. To remove one, switch to another workspace first and choose **Remove workspace**. The files on disk are unaffected. For a separate copy you can take to another machine, [export one workspace](recovery.md#transfer-one-workspace).

## Share a panel

For a tools panel that follows you across workspaces, create a custom group, add your shortcuts and choose **… → Share across workspaces**. You can also share folder panels and cards.

| Shared across workspaces | Separate for each workspace |
| --- | --- |
| Title, appearance, card content and manually assigned items | Panel position, visibility and classification rules |

A shared group can show different automatically classified files in each workspace. If a manual assignment conflicts with a private group in another workspace, resolve that assignment before sharing.

Turn off sharing to keep the panel in the current workspace and remove its copies and related rules elsewhere. Choose **Remove panel** to delete the shared panel everywhere. Both changes can be undone.

## Track tasks

1. Press **Ctrl + Alt + W**, choose **New task card** and enter the first task.
2. In the card, use **… → Add task** to add another task.
3. Check items to update progress. Use **Tab** or the arrow keys to navigate, then **Space** or **Enter** to activate a control.

Checking an item leaves layout undo history intact. Undoing creation of the card removes the card itself. For a prompt when the last item is checked, [bind a local action](workflows.md#open-a-project-on-an-event). Clients with L1 can also [create widgets](../cli-mcp.md#create-a-widget) with text, progress, checklists and action buttons.

## Search across workspaces

Press **Ctrl + Alt + F**. Search covers panel titles, card text, tasks, saved references and the immediate contents of Desktop and mapped folders. It matches names and displayed text without opening documents.

Enter several words to require all of them in the result. For example, `report pdf` can find `Report-2026.pdf` even when its extension is hidden. The list displays up to 500 matches. Add another term to narrow it.

Select a result and press **Enter**. A panel, task or saved reference takes you to its panel and workspace. A scanned file opens its location in Explorer. For a single panel, use [local filtering](panels.md#find-or-repair-an-item).
