# 系统架构

[English](../../architecture/README.md) · **简体中文** · [繁體中文](../../zh-TW/architecture/README.md) · [日本語](../../ja/architecture/README.md) · [Français](../../fr/architecture/README.md) · [Deutsch](../../de/architecture/README.md) · [Español](../../es/architecture/README.md) · [العربية](../../ar/architecture/README.md)

[文档首页](../README.md)

`sirius-app` 的 Win32 界面线程负责维护工作空间状态。面板根据这份状态和当前目录索引显示内容。跨组拖动图标会改变保存的分组归属和显示顺序。移动实际文件、更改 Windows 桌面图标显隐和保存工作空间各有独立的恢复机制。

```mermaid
flowchart TB
    C["CLI 和 MCP 客户端"] -->|命名管道| A["sirius-app"]
    I["目录索引"] -->|目录快照| A
    A -->|面板视图| R["渲染器"]
    A -->|启动辅助进程| H["sirius-shell"]
    A <-->|加载和保存| S["配置存储"]
```

## 进程与入口

| 可执行文件 | 职责 |
| --- | --- |
| [sirius-app.exe](../../../crates/sirius-app/src/main.rs) | 管理会话、面板窗口和消息循环，处理托盘命令、快捷键、设置和外部控制请求。 |
| [sirius-shell.exe](../../../crates/sirius-shell/src/lib.rs) | 在主程序之外运行 Shell 图像提取和右键菜单处理程序。独立启动的辅助进程还可以监视主程序或恢复 Windows 桌面图标。 |
| [sirius-cli.exe](../../../crates/sirius-cli/src/main.rs) 和 [sirius-mcp.exe](../../../crates/sirius-mcp/src/main.rs) | 将 CLI 或 MCP 调用转换为发给主程序的请求。两者共用 [sirius-ipc](../../../crates/sirius-ipc/src/lib.rs) 的工具目录和命名管道协议。 |
| [sirius-setup.exe](../../../crates/sirius-setup/src/main.rs) | 为当前用户安装上述四个运行程序。[sirius-menu](../../../crates/sirius-menu/src/lib.rs) 管理桌面背景菜单和登录时启动设置。[现代菜单](../../../packaging/modern/README.zh-CN.md)还需要 DLL 和 MSIX 包。 |

[窗口过程](../../../crates/sirius-app/src/win.rs)将应用事件放入队列，交给最外层消息循环处理。这样，即便对话框或 Shell 交互进入嵌套消息循环，也不会重复借用可变的应用状态。[后台线程](../../../crates/sirius-app/src/jobs.rs)通过通道返回结果。专用写线程依次保存配置，手动导入和导出独立执行。

## 从目录项到分组

1. [sirius-index](../../../crates/sirius-index/src/lib.rs) 向 Windows 查询个人和公共桌面的实际目录，包括重定向后的位置。它监听目录变化，分批读取直接子项。最后一批数据到达前，主程序保留上次完整列表，并丢弃过期的监听通知或工作空间扫描结果。
2. [`classify`](../../../crates/sirius-app/src/model.rs) 优先处理手动指定的归属。其余桌面项依次匹配[用户规则](../../../crates/sirius-index/src/rules.rs)和内置分类，未匹配的项目进入收件箱。文件夹面板独立显示对应目录。[全局搜索](../../../crates/sirius-app/src/search.rs)还会汇总各工作空间的面板标题、卡片文字和文件名，无需读取文件正文。
3. [排序逻辑](../../../crates/sirius-app/src/model/placement.rs)决定项目的显示位置。`Workspace.pins` 保存手动指定的分组归属，`Panel.top` 标记置顶项，`Panel.order` 记录手动顺序。自动归类的图标置顶后仍然遵循分类规则。
4. 在[应用内拖放](../../../crates/sirius-app/src/input/file_drag.rs)时，主程序按松手位置确定目标分组和插入点，[核对目标和项目](../../../crates/sirius-app/src/pins.rs)后再应用编辑。交给其他应用的拖放由 Windows OLE 处理，可能改变磁盘上的文件。

卷序列号和文件 ID 可用于区分原文件和原路径上的同名替代品。只有在索引完整且身份匹配唯一时，引用才会跟随重命名。多个硬链接可能导致匹配不唯一。文件系统无法提供稳定 ID 时，Sirius 会核对保存的路径和元数据。

## 编辑如何提交

[`Session`](../../../crates/sirius-app/src/model.rs) 保存当前工作空间文档、撤销记录和控制请求回执。文档顶层字段对应当前工作空间，[其他工作空间](../../../crates/sirius-app/src/spaces.rs)保存在 `spaces.others` 中。整份文档共用渲染偏好。

可撤销的编辑先在当前文档的副本上执行。`Session::commit` 确认编辑所依据的版本仍然有效，同步共享面板的定义和手动分组归属，校验通过后再发布结果。各工作空间分别保存位置、可见性和规则。如果共享面板的分组归属与其他空间的私有分组冲突，整次编辑都会失败。

主程序递增修订号，将保存请求排入队列，并刷新受影响的视图。撤销会将所有工作空间恢复到上一份文档的状态，同时保留已分配的 ID 上界。勾选清单时，撤销记录中对应的任务也会更新，以便撤销布局时保留进度。经核实的文件移动同样会更新撤销记录中的引用。

## 显示器、渲染与输入

[sirius-platform](../../../crates/sirius-platform/src/sampling.rs) 将物理显示目标与 Windows 工作区配对。[sirius-core](../../../crates/sirius-core/src/display.rs) 将复制显示的目标归为一组，根据显示器身份和复制关系确定布局档案。仅调整同一组显示器的排列或刷新率会沿用原档案。

显示环境变化时，主程序取消正在进行的拖动。[`TopologyGuard`](../../../crates/sirius-core/src/guard.rs) 暂停写入几何信息，直到连续两次采样结果一致。查询失败时，临时工作区可将窗口移回可操作范围，同时保留原布局。[布局投影](../../../crates/sirius-core/src/layout.rs)结合 DPI、工作区和边缘锚点定位面板，并保留面板与离线显示器的关联。

每个显示器组合的布局档案最多保留五份历史布局。[命名布局快照](../../../crates/sirius-app/src/control/dispatch.rs)属于单个工作空间。恢复时，仅对能匹配到在线显示器且未锁定的面板应用位置、尺寸和可见性，面板内容和文件归属保持不变。

每个面板都有独立窗口。[sirius-render](../../../crates/sirius-render/src/backend.rs) 的 GPU 和软件后端共用 Direct2D 绘制流程。选择和滚动状态由渲染器之外的代码维护，因此设备重置后可以重建绘制资源并保留原视图。[命中检测](../../../crates/sirius-app/src/panel/submitted.rs)使用最后提交的画面，防止滚动或索引更新尚未绘制时选中另一个文件。

## 特化功能面板底座

[音乐播放器与日程表](../../../crates/sirius-app/src/applets.rs)使用独立的 `Kind::MediaPlayer` 与 `Kind::Calendar` 面板类型，遵循与普通分组一致的布局投影、主题外观与撤销体系，但将高频运行态与敏感凭据完全隔离在工作空间文档之外：

- **运行态隔离**：`workspaces/default.json` 仅保存轻量面板配置（如是否显示歌词、首选音源、周起始日与农历开关）。黑胶旋转角度、SMTC 播放快照、封面像素、同步歌词以及日程列表均由独立服务维护，不进入工作空间 JSON 或撤销栈。
- **原生网络与凭据层**：[sirius-net](../../../crates/sirius-net/src/lib.rs) 封装 Windows 原生 WinHTTP（支持系统代理、压缩与条件请求 `ETag` / `If-Modified-Since`）和按用途加盐的 Windows DPAPI 加密存储，避免引入重型第三方 TLS 或浏览器运行时。
- **零空闲唤醒**：音乐播放器在无可见展开面板、暂停或低功耗状态下不注册高帧率定时器；日程表仅在存在已启用订阅时挂载 15 分钟低频同步定时器。

## 本机控制

主程序中的[控制请求处理逻辑](../../../crates/sirius-app/src/control.rs)会逐次检查请求权限。本机接入默认关闭。同一 Windows 登录会话中的其他程序也可能使用已开放的权限。[卡片按钮](../../../crates/sirius-render/src/widget.rs)引用动作 ID，由主程序在本机已授权的动作列表中查找。

[本机接入设置](../../../crates/sirius-app/src/control/access.rs)与工作空间快照和撤销历史分开保存，包括 L0 开关、相互独立的 L1 至 L3 开关、目录授权和 L4 动作注册。再次使用授权时，目录身份或可执行文件指纹必须与原记录匹配。接入令牌、事件绑定和确认结果仅在本次运行期间有效。每次移动文件或启动应用仍需本机确认。

写入工作空间的请求携带 `expected_revision` 和 `operation_id`。回执仍在时，相同请求可以取回原结果，同一 ID 用于不同请求会被拒绝。文件可能在两次工作空间编辑之间发生变化，因此[图标操作](../../../crates/sirius-app/src/control/items.rs)还会核对索引版本。写入请求在存储线程确认后才返回成功。客户端超时时，请求可能已经交给主程序处理，重试前应先核对修订号和操作历史。详见 [CLI 与 MCP](../cli-mcp.md)。

## 存储与恢复

配置目录位于 `%LOCALAPPDATA%\SiriusWorkspace`。从恢复桌面前到最后一次保存结束，[sirius-storage](../../../crates/sirius-storage/src/lib.rs) 提供的独占锁可防止其他实例同时写入配置。

| 状态 | 提交与恢复方式 |
| --- | --- |
| 会话 · `workspaces/default.json` | 写线程先在 `history/` 中保留已验证的前一版，将临时文件刷盘并回读核对，再通过[同目录重命名](../../../crates/sirius-storage/src/atomic.rs)提交。启动时可从已验证的历史版本恢复，未提交的临时文件会被忽略。异常中断可能导致仍在内存中排队的编辑丢失。 |
| 导出的工作空间 | 完整快照包含全部工作空间，省略撤销记录和控制请求回执。单独导出当前工作空间时，导出文件不包含其他工作空间及共享关系。导出文件可能包含本地路径。校验值可以发现数据损坏，无法证明文件来源。 |
| Windows 桌面图标显隐 · `recovery/` | [接管桌面](../../../crates/sirius-app/src/takeover.rs)前，主程序检查可见面板是否覆盖桌面项，确认恢复入口可用。只有[守护进程和两份恢复记录](../../../crates/sirius-shell/src/desktop.rs)就绪后才会隐藏图标。正常退出时恢复原状态，主程序异常退出时辅助进程也可独立恢复。 |
| 文件移动 · `moves/` | [sirius-automation](../../../crates/sirius-automation/src/lib.rs) 要求用户在本机确认，并重新核对已授权的目录和文件。同卷移动使用重命名，跨卷移动先复制并验证目标，再移除源文件。移动日志由当前用户的 Windows DPAPI 保护。 |
| 特化面板数据 · `applets/`、`credentials/`、`cache/lyrics/` | 本地日程原子写入 `applets/calendar.json`，远端订阅缓存保存在 `applets/calendar-cache.json`，同步歌词缓存于 `cache/lyrics/`。私有日历订阅链接由 [sirius-net](../../../crates/sirius-net/src/secret.rs) 通过独立盐值的 Windows DPAPI 加密保存于 `credentials/calendar-subs.bin`，不随工作空间快照导出。 |

文件移动与配置保存分别提交。如果 Sirius 在两次提交之间中断，[引用修复](../../../crates/sirius-automation/src/repair.rs)会核对已完成的移动记录、当前授权和文件身份，只更新匹配的引用，不重复执行移动。撤销工作空间编辑无法将文件移回原处。
