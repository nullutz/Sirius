# Sirius Workspace 文档

[English](../README.md) · **简体中文** · [繁體中文](../zh-TW/README.md) · [日本語](../ja/README.md) · [Français](../fr/README.md) · [Deutsch](../de/README.md) · [Español](../es/README.md) · [العربية](../ar/README.md)

[项目首页](../../README.zh-CN.md)

第一次使用请从[安装和首次启动](guide.md)开始。Sirius 默认跟随 Windows 显示语言。若系统语言不在支持范围内，则使用英语。可在**设置 → 偏好与系统 → 语言**中切换八种语言。

**需要找回 Windows 桌面图标？** 按 **Ctrl + Alt + R**。如果程序无响应，请查看[手动恢复步骤](guide.md#恢复-windows-桌面图标)。

## 整理桌面

| 指南 | 可以做什么 |
| --- | --- |
| [面板、图标与规则](features/panels.md) | 选择分组或文件夹面板，按文件名分类，调整顺序，修复失效引用。 |
| [工作空间与搜索](features/workspaces.md) | 为不同场景创建布局，共享面板，添加待办，按名称查找文件。 |
| [布局与外观](features/layout.md) | 在多个显示器上排列面板，召回离线面板，调整外观和渲染方式。 |
| [备份与恢复](features/recovery.md) | 区分撤销、布局回退、命名布局快照、单个工作空间导出与完整快照。 |
| [文件移动与工作流](features/workflows.md) | 核对并移动磁盘上的文件，继续中断的移动，设置打开项目的触发条件。 |

## 接入工具与阅读源码

- [CLI 与 MCP](cli-mcp.md) 介绍如何连接客户端、选择权限和修改布局。
- [架构](architecture/README.md) 说明各个 Rust crate 和运行进程的职责，以及数据在程序中的流向。
- [Windows 桌面菜单](../../packaging/modern/README.zh-CN.md) 介绍可选的资源管理器扩展及其命令协议。
- [从源码运行](../../README.zh-CN.md#从源码运行) 列出了环境要求和运行所需的可执行文件。
