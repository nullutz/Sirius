# Windows 11 桌面右键菜单

[English](README.md) · **简体中文** · [繁體中文](README.zh-TW.md) · [日本語](README.ja.md) · [Français](README.fr.md) · [Deutsch](README.de.md) · [Español](README.es.md) · [العربية](README.ar.md)

[文档首页](../../docs/zh-CN/README.md)

右键单击 Windows 桌面空白处即可打开 **Sirius Workspace** 子菜单。经典菜单入口位于「显示更多选项」中。可在「设置 → 偏好与系统 → 桌面右键菜单」中启用或关闭此功能。Sirius 只注册 `DesktopBackground`，不改变文件、文件夹、目录空白处或磁盘的右键菜单。

## 组件与注册

现代菜单需要 Windows 11 x64，系统内部版本号至少为 26100。[安装程序](../../crates/sirius-setup/build.rs)可同时包含下列两个可选组件，也可同时省略。安装后，两个组件与 `sirius-app.exe` 位于同一目录。

| 组件 | 职责 |
| --- | --- |
| [`SiriusMenu.dll`](menu.cpp) | 在 Windows COM 代理进程中实现 `IExplorerCommand` 子菜单。 |
| [`SiriusIdentity.msix`](AppxManifest.xml) | 声明包身份、COM 类和桌面菜单命令。Windows 从注册的外部目录加载应用程序和 DLL。 |

[身份包清单](AppxManifest.xml)与[主程序清单](../../crates/sirius-app/app.manifest)中的包名（`SiriusWorkspace.Desktop`）、应用 ID（`SiriusWorkspace`）和发布者（`CN=Sirius Workspace`）必须一致。

[安装程序](../../crates/sirius-setup/src/system.rs)在首次安装时启用菜单，升级时保留用户已关闭菜单的选择，并跳过其他副本拥有的注册项。未提供这对组件时，[`sirius-menu`](../../crates/sirius-menu/src/lib.rs) 为当前用户注册经典菜单。若 Windows 无法完成现代菜单注册，Sirius 先确认已清除本次注册，再回退到经典菜单。

## 命令 ID

展开现代子菜单时，DLL 读取 `HKCU\Software\SiriusWorkspace\MenuState`，无需启动 Sirius。位 0、1、2 分别表示面板临时隐藏、布局锁定和有可撤销的操作。选中命令后，DLL 通过 `--command N` 调用同目录的 `sirius-app.exe`。[桌面命令 ID](../../crates/sirius-menu/src/action.rs) 与显示顺序相互独立。

| ID | 操作 |
| --- | --- |
| 1 | 显示或隐藏全部面板 |
| 2 | 锁定或解锁布局 |
| 3 | 新建分组 |
| 4 | 添加文件夹面板 |
| 5 | 一键整理桌面 |
| 6 | 撤销上次操作，现代菜单在无记录时禁用此项 |
| 8 | 打开工作空间切换菜单 |
| 7 | 打开设置 |

对于命令 1 和 2，现代菜单还会传入 `--observed 0` 或 `--observed 1`。如果菜单展开后其他操作已经改变了对应状态，Sirius 就会跳过这次命令。经典菜单仅传入命令 ID，直接切换当前状态。
