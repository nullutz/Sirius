# Sirius Workspace 2.7.0.25

[English](README.md) · **简体中文** · [繁體中文](README.zh-TW.md) · [日本語](README.ja.md) · [Français](README.fr.md) · [Deutsch](README.de.md) · [Español](README.es.md) · [العربية](README.ar.md)

[文档首页](docs/zh-CN/README.md) · [架构](docs/zh-CN/architecture/README.md) · [CLI 与 MCP](docs/zh-CN/cli-mcp.md)

Sirius Workspace 是一款 Windows 11 x64 桌面整理工具。把桌面图标分到面板里，为不同工作空间保存布局，再用快捷键切换。例如，可以让「项目资料」只出现在办公空间，让「常用工具」在所有空间共享。分组、排序和置顶都保留文件的原始位置。

> **桌面图标**　首次启动时，Sirius 默认尝试隐藏 Windows 桌面图标，由面板显示文件和文件夹。回收站等系统图标也会隐藏。按 **Ctrl + Alt + R** 可临时显示或隐藏 Windows 图标。要关闭启动时自动接管，请使用托盘菜单。

## 开始使用

从 [GitHub Releases](https://github.com/nullutz/Sirius/releases/latest) 下载安装程序或便携版 ZIP。Sirius 默认跟随 Windows 显示语言。若系统语言不在支持范围内，则使用英语。可在**设置 → 偏好与系统 → 语言**中切换八种语言。

1. 运行安装程序，或完整解压便携 ZIP 后打开 `sirius-app.exe`。请将 `sirius-shell.exe`、`sirius-cli.exe` 和 `sirius-mcp.exe` 留在同一目录。安装版和便携版共用当前用户的配置。
2. 在任一面板右上角点 **… → 新建分组**。单击标题改名，再把图标拖到插入线处松开。拖动标题栏可以移动整个面板。
3. 按 **Ctrl + Alt + W** 打开工作空间菜单。从模板新建一个空间，按 **Ctrl + Alt + →** 切换到下一个空间。

升级前请在 **设置 → 布局与备份 → 导出快照** 中保存完整配置，等到提示保存成功，再从托盘退出。配置保存在 `%LOCALAPPDATA%\SiriusWorkspace`。快照可能包含私人路径和卡片内容，请勿直接公开。

## 常用入口

| 想做什么 | 从这里开始 |
| --- | --- |
| 安装、升级或找回 Windows 图标 | [入门指南](docs/zh-CN/guide.md) |
| 按扩展名归类文件、调整顺序或固定图标 | [面板、图标与规则](docs/zh-CN/features/panels.md) |
| 在不同空间共享面板、管理待办或搜索文件 | [工作空间与搜索](docs/zh-CN/features/workspaces.md) |
| 调整外观、对齐面板或找回断开显示器上的面板 | [布局与外观](docs/zh-CN/features/layout.md) |
| 撤销更改、保存布局或还原完整配置 | [备份与恢复](docs/zh-CN/features/recovery.md) |
| 移动原文件或进入工作空间时提示打开项目 | [文件移动与工作流](docs/zh-CN/features/workflows.md) |

按 **Ctrl + Alt + F** 全局搜索，按 **Ctrl + Alt + 空格** 临时显隐面板。若主程序无响应，请从开始菜单运行 **恢复 Windows 桌面图标**，或在程序目录运行 `sirius-shell.exe --recover`。

## 从源码运行

需要 Windows 11 x64、Rust MSVC 工具链、Visual Studio C++ 桌面开发工具和 Windows SDK。在仓库根目录打开 PowerShell。

```powershell
cargo build --locked --release -p sirius-app -p sirius-shell -p sirius-cli -p sirius-mcp
```

启动 `target\release\sirius-app.exe` 会使用当前用户的配置。工具链版本见 [rust-toolchain.toml](rust-toolchain.toml)。上面的文档链接指向源码仓库。

## 许可证

Sirius Workspace 采用 [MIT 许可证](LICENSE)。
