# Layout and appearance

**English** · [简体中文](../zh-CN/features/layout.md) · [繁體中文](../zh-TW/features/layout.md) · [日本語](../ja/features/layout.md) · [Français](../fr/features/layout.md) · [Deutsch](../de/features/layout.md) · [Español](../es/features/layout.md) · [العربية](../ar/features/layout.md)

[Documentation](../README.md)

Each workspace remembers a layout for each combination of displays. Arrange the panels once with an external monitor connected and again with just the laptop display. Sirius can recall the matching layout when you reconnect.

## Arrange panels

| Goal | Action |
| --- | --- |
| Move and align | Drag the title bar. Guides appear near the edges of other visible panels on the same display. Release to snap, move away to ignore the guide or press **Esc** to cancel. |
| Resize or collapse | Drag the bottom-right corner. Click the blank area of the title bar (or double-click the title) to collapse the panel or expand it again. |
| Keep a panel in place | Choose **… → Lock position**. Use **Lock layout** in the tray to lock the entire layout. |
| Clear overlaps | Press **Ctrl + Alt + W** and choose **Tile visible panels**. Tiling arranges panels per display and skips locked, hidden and offline panels. Undo the whole arrangement with **Ctrl + Z**. |
| Hide one panel | Choose **… → Hide panel**. Bring it back under **Panel visibility** in the tray. |

**Ctrl + Alt + Space** temporarily toggles all panels. For a mouse shortcut, open **Workspaces** and enable **Double-click empty desktop space to toggle panels**. This option lasts for the current session. If Sirius cannot tell whether a spot is empty, it ignores the double-click.

## Find a panel after a display change

Sirius pauses layout writes while displays or scaling change. Wait for the configuration to settle before editing.

1. Check **Panel visibility** in the tray. If all panels disappeared after **Win + D**, use the tray icon to bring them back.
2. If a monitor is unplugged, choose **Recall offline panels**. This brings panels into reach temporarily. Drag a recalled panel to save a new position on an available screen.
3. If two monitors of the same model are hard to distinguish, [save a snapshot](recovery.md#export-a-full-snapshot). Open **Settings → Layout and backups → Bind monitor**, identify the display by its coordinates and choose **Create separate binding**. You can remove a manual binding from the same menu.

## Customize a panel

Choose **… → Settings → Panel appearance**. The current panel is preselected. You can also pick another panel, including one that is hidden. For quick presets, use **… → Appearance**.

- Pick a hue on the strip, then adjust saturation and brightness on the color field. Alternatively, enter six hexadecimal digits such as `4285F4` and press **Enter**. Use the arrow keys for fine adjustments and **Page Up** or **Page Down** to change hue.
- Adjust opacity (25–100%), icon size (16–96) or corner radius (0–64). Sizes scale with the display. Drag to preview, release to save or press **Esc** to cancel.
- **Restore default appearance** resets these four settings for the selected panel. **Apply to all** copies them to all panels in the current workspace after confirmation. Shared panels carry the change to other workspaces. You can undo the operation in one step.

## Adjust rendering

Open **Settings → Preferences and system** to turn on **Dark panels** or enable GPU rendering with **Hardware acceleration**. If a panel falls back to software rendering, use **Retry rendering** after the device recovers.

**Frosted glass** is off by default. It needs hardware acceleration, opacity below 100% to see the background, and Windows support for transparency. Software rendering suspends the effect. **Low power** makes panels opaque and pauses the effect without overwriting saved opacity values.
