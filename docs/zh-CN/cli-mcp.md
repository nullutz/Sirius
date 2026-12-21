# CLI 与 MCP

[English](../cli-mcp.md) · **简体中文** · [繁體中文](../zh-TW/cli-mcp.md) · [日本語](../ja/cli-mcp.md) · [Français](../fr/cli-mcp.md) · [Deutsch](../de/cli-mcp.md) · [Español](../es/cli-mcp.md) · [العربية](../ar/cli-mcp.md)

[文档首页](README.md)

编写脚本时可使用 `sirius-cli.exe`，连接模型上下文协议（MCP）客户端时使用 `sirius-mcp.exe`。两者共用同一套工具。运行中的 Sirius 主程序负责检查授权、应用更改，并在移动文件或启动应用前请你确认。

## 开启本机接入

启动 `sirius-app.exe`，在设置中打开 **CLI / MCP** 开关并确认。也可以从托盘菜单打开「控制与自动化…」，开启 L0。

**同一 Windows 登录会话中的其他程序也可能使用你开放的权限。** 本机接入默认关闭。可在「控制与自动化」中分别开启 L1、L2 和 L3。开启其中一项不会自动授予其他权限。

Sirius 会在本机保存 L0 开关、L1 至 L3 各项设置、已授权目录和已注册的 L4 动作。单独撤销的授权在重启后也不会恢复。从仅保存 L0 的旧版升级时，只会沿用原有的 L0 设置。每次建立接入会话时，Sirius 都会生成新令牌。

| 权限 | 客户端可以执行的操作 |
| --- | --- |
| L0 | 读取显示器和面板布局、工作空间和快照名称、卡片内容、历史记录与已注册的动作 ID。读取图标名称需开启 L2。 |
| L1 | 创建和更新卡片。 |
| L2 | 查看图标名称、调整分组和顺序、编辑面板、管理工作空间和布局快照、批量提交及撤销布局修改。编辑卡片内容仍需 L1。 |
| L3 | 预览并请求在已授权目录间移动文件。预览可能透露文件名，每次移动前都需在本机确认。 |
| L4 | 按 ID 请求启动本机已注册的应用或项目启动器。每次启动前都需在本机确认。 |

请先等待正在处理的操作完成。关闭 L0 或选择「关闭接入并撤销所有授权」会清除所有已保存的权限、目录授权和动作注册，同时使当前令牌失效并移除工作流绑定。

## 使用 CLI

在 `sirius-app.exe` 所在目录打开 PowerShell。前两条命令可以离线运行，其余命令需要 L0。

```powershell
.\sirius-cli.exe tools
.\sirius-cli.exe schema move_desktop_items
.\sirius-cli.exe get_topology_and_layout
.\sirius-cli.exe list_workspaces
.\sirius-cli.exe read sirius://panels
'{"preview":true}' | .\sirius-cli.exe organize_desktop_items -
```

调用格式为 `sirius-cli.exe [call] <tool> [JSON | -]`。省略参数相当于传入空对象。使用 `-` 可以从标准输入读取一个 UTF-8 JSON 对象。退出码 `0` 表示成功，`1` 表示主程序拒绝请求，`2` 表示参数或通信错误。

用 `read` 可读取 `sirius://monitors`、`sirius://workspaces`、`sirius://panels` 或 `sirius://history`。要查看面板详情或卡片组件，请将 `sirius://panels/7` 中的数字换成当前面板的 `panel_id`。

## 连接 MCP 客户端

打开「控制与自动化… → 查看 MCP stdio 程序路径…」，复制绝对路径，将其填入客户端的服务器启动命令。以下面的 TOML 配置为例，请将示例路径换成实际路径。

```toml
[mcp_servers.sirius]
command = 'C:\Tools\Sirius Workspace\sirius-mcp.exe'
```

默认使用 stdio。`sirius-cli.exe --stdio` 提供同样的接口。客户端可以在主程序启动前列出工具。每次调用工具或读取资源时，CLI 和 stdio 服务都会查找同目录下运行的 Sirius。如果设置了 `SIRIUS_TOKEN`，客户端只使用指定令牌。要恢复自动查找，请从客户端环境中移除该变量并重启客户端。

### 可选的本机 HTTP 接入

从「控制与自动化… → 查看本次接入令牌（HTTP / 兼容模式）…」获取令牌。通过服务进程的 `SIRIUS_TOKEN` 环境变量传入令牌，运行 `.\sirius-mcp.exe --http 8765`。将客户端配置为向 `http://127.0.0.1:8765/mcp` 发送 POST 请求，并附带以下请求头。

```http
Origin: http://127.0.0.1:8765
Authorization: Bearer <session-token>
Content-Type: application/json
Accept: application/json, text/event-stream
```

使用 MCP `2026-07-28` 时，客户端还要发送与请求体一致的 `MCP-Protocol-Version` 和 `MCP-Method`，调用工具或读取资源时还要提供 `MCP-Name`。令牌更新后，用新令牌重启 HTTP 服务，并更新客户端凭据。请勿把令牌写进脚本或提交到代码仓库。

## 提交更改

1. 调用 `get_topology_and_layout`。成功时返回 `ok: true`、顶层的 `revision` 和 `data` 对象。`data` 中包含 `workspace_id`、`panels` 和 `snapshots`。在 MCP 工具调用结果中，可从 `structuredContent` 读取完整回复。
2. 核对目标，工具支持预览时先查看预览。将当前 `revision` 填入 `expected_revision`，并为每次写入生成唯一的 `operation_id`。
3. 如果修订号已过期，请重新读取布局并核对期间的修改。如果通信中断，重试前先查看 `sirius://history` 和实际结果。只有原样重试同一请求时才复用操作标识和参数。

下面的 L2 示例会在当前工作空间创建一个虚拟分组。运行前请先核对工作空间。

```powershell
$layout = .\sirius-cli.exe get_topology_and_layout | ConvertFrom-Json
if (-not $layout.ok) { throw "Cannot read the current layout" }
@{
    title = "Projects"
    expected_revision = $layout.revision
    operation_id = [guid]::NewGuid().ToString()
} | ConvertTo-Json -Compress | .\sirius-cli.exe create_panel -
```

| 任务 | 工具与参数 |
| --- | --- |
| 管理工作空间 | `create_workspace` 需要 `name`，可选用 `template`（`default`、`coding`、`research`、`design` 或 `clean`）或设置 `copy_current: true`。`switch_workspace` 按 `workspace_id` 切换。 |
| 编辑分组 | `create_panel` 需要 `title`，并可传入 `kind`（`virtual`、`media_player` 或 `calendar`，默认为 `virtual`）。`update_panel` 和 `delete_panel` 使用 `panel_id` 定位面板。删除面板会保留磁盘文件。 |
| 保存或恢复布局 | `snapshot_layout` 和 `restore_layout` 需要 `name`。每个工作空间最多可保存 16 份命名布局快照。`delete_layout_snapshot` 同时需要完整名称和 `workspace_id`。 |
| 更新卡片 | `upsert_widget_content` 需要 `title` 和 `components`。传入 `panel_id` 可替换现有卡片的内容。用 `schema upsert_widget_content` 查看组件类型和字段。 |
| 合并修改 | `batch` 的 `commands` 数组可包含 1 至 64 条命令，每项格式为 `{"tool":"create_panel","arguments":{"title":"Inbox 2"}}`。修订号和操作标识只填在最外层，每条子命令仍需相应授权。 |
| 撤销 | `undo_last_transaction` 撤销最近一次可撤销的布局更改。它无法移回文件或撤销应用启动。 |

一批修改会作为一笔事务提交。请单独调用图标查询、逐项整理、撤销、文件移动和应用启动工具。`batch` 不允许嵌套。没有实际变化的布局写入会被拒绝。

## 创建卡片

以下示例在当前工作空间创建一张阅读清单卡片。L0 允许客户端读取卡片文字，创建或更新卡片需开启 L1。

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

要替换卡片内容，传入创建时返回的 `panel_id`、完整组件列表、当前修订号和新的操作标识。每张卡片支持 1–64 个组件，合计最多 128 条待办，待办 ID 在卡片内必须唯一。其他组件包括 `Text`、`KeyValue`、`ProgressBar`（取值 0–1）、`Divider`、`Status` 和 `ActionButton`。按钮需要[本机已注册的动作 ID](features/workflows.md#在指定事件发生时打开项目)。

## 按名称整理图标

**整理只改变分组和显示顺序，磁盘文件留在原处。** 查询图标和预览逐项修改都需要 L2。这些工具只处理当前工作空间中的内置分组和虚拟分组，不包括文件夹面板、卡片以及特化功能面板（`MediaPlayerPanel`、`CalendarPanel`）。

```powershell
.\sirius-cli.exe list_desktop_items
'{"query":"Editor","kind":"shortcut"}' | .\sirius-cli.exe search_desktop_items -
```

搜索时使用名称，不带路径或通配符。默认的 `contains` 和可选的 `prefix`、`suffix` 均忽略大小写。将 `match` 设为 `exact` 可按大小写精确匹配全名，也可匹配去掉 `.lnk` 或 `.url` 后的快捷方式名称。用 `panel_id` 或唯一的 `panel_title` 限定分组，也可按 `kind`、`assigned`（手动归组）和 `pinned`（置顶）筛选。翻页时将 `data.next_offset` 作为下一次的 `offset`，直至返回 null。`limit` 默认为 50，最大为 200。

要预览将快捷方式移入分组的效果，请把下方对象传给 `move_desktop_items`。请根据实际查询结果替换工作空间编号、名称、图标标识和目标分组。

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

| 工具 | 效果 |
| --- | --- |
| `move_desktop_items` | 按 `target_panel_id` 或唯一的 `target_panel_title` 指定分组。省略 `position` 时追加到末尾。 |
| `reorder_desktop_items` | 在原分组内重排，每项必须提供 `position`。 |
| `pin_desktop_items` | 将图标置顶，保留分组归属。 |
| `unpin_desktop_items` | 取消置顶，保留分组归属。 |
| `reset_desktop_items` | 解除手动归组。桌面图标恢复自动分类，外部项目移除引用。 |

每次调用可处理 1 至 100 项。每项使用准确的 `name`，建议同时传入查询返回的 `item_id` 以区分重名图标。重新接入后请重新查询。位置从 0 开始。Sirius 先取出全部选中项，再按请求顺序逐个插入置顶区或普通区。要保持连续顺序，请指定连续递增的位置。

预览时注意共享分组，修改可能影响其他工作空间。提交时，在原请求中将 `preview` 改为 `false`，并加入 `expected_revision` 和新的 `operation_id`。任一项失效、重复或无法唯一匹配，整笔请求都会被拒绝。

按规则整理时，仅传入 `{"preview":true}` 调用 `organize_desktop_items`，可在 L0 查看汇总数量。指定 `groups` 或实际应用修改需要 L2。

## 移动文件或启动应用

**`confirm_move` 会更改磁盘上的文件位置。** 请先[在本机授权目录或注册启动器](features/workflows.md)。调用 `list_actions` 可查看动作 ID，已开启 L3 时还会返回已授权目录的 `root_ids`。

1. 调用 `preview_move`，每次提交 1 至 100 个普通文件。例如，将 `{"files":[{"root_id":1,"name":"notes.txt"}],"destination_id":2,"conflict":"abort"}` 中的编号和文件名换成实际值。重名时默认 `abort` 中止整批，`skip` 跳过重名文件，`rename` 自动追加编号。
2. 核对预览中的文件名。在五分钟内，将 `data.id` 作为 `preview_id`，连同修订号和操作标识一起传给 `confirm_move`。在 Sirius 中核对明细并确认。

要启动已注册的动作，请调用 `run_action`，传入 `action_id`、修订号和操作标识。每次启动都需本机确认。如果连接中断，请先确认应用是否已经启动再决定是否重试。
