# Sirius Workspace 2.6.1.22

[English](README.md) · [简体中文](README.zh-CN.md) · **繁體中文** · [日本語](README.ja.md) · [Français](README.fr.md) · [Deutsch](README.de.md) · [Español](README.es.md) · [العربية](README.ar.md)

[文件首頁](docs/zh-TW/README.md) · [系統架構](docs/zh-TW/architecture/README.md) · [CLI 與 MCP](docs/zh-TW/cli-mcp.md)

Sirius Workspace 是一款 Windows 11 x64 桌面整理工具。把桌面圖示分到面板裡，為不同工作空間儲存版面配置，再用快速鍵切換。例如，可以讓「專案資料」只出現在辦公空間，讓「常用工具」在所有空間共用。分組、排序和釘選至頂端都保留檔案的原始位置。

> **桌面圖示**　首次啟動時，Sirius 預設嘗試隱藏 Windows 桌面圖示，由面板顯示檔案和資料夾。資源回收筒等系統圖示也會隱藏。按 **Ctrl + Alt + R** 可暫時顯示或隱藏 Windows 圖示。若要關閉啟動時自動接管，請使用通知區域的功能表。

## 開始使用

從 [GitHub Releases](https://github.com/nullutz/Sirius/releases/latest) 下載安裝程式或免安裝版 ZIP。Sirius 預設使用 Windows 顯示語言。若不支援該語言，則使用英文。您可以在**設定 → 偏好與系統 → 語言**中切換八種語言。

1. 執行安裝程式，或完整解壓縮免安裝版 ZIP 後開啟 `sirius-app.exe`。請將 `sirius-shell.exe`、`sirius-cli.exe` 和 `sirius-mcp.exe` 留在同一資料夾。安裝版和免安裝版共用目前使用者的設定。
2. 在任一面板右上角選擇 **… → 新增分組**。按一下標題改名，再把圖示拖曳至插入線處鬆開。拖曳標題列可以移動整個面板。
3. 按 **Ctrl + Alt + W** 開啟工作空間功能表。從範本新增一個空間，按 **Ctrl + Alt + →** 切換到下一個空間。

升級前請在 **設定 → 版面配置與備份 → 匯出快照** 中儲存完整設定，等到提示儲存成功，再從通知區域結束。設定儲存在 `%LOCALAPPDATA%\SiriusWorkspace`。快照可能包含私人路徑和卡片內容，請勿直接公開。

## 功能指南

| 想做什麼 | 從這裡開始 |
| --- | --- |
| 安裝、升級或找回 Windows 圖示 | [入門指南](docs/zh-TW/guide.md) |
| 按副檔名歸類檔案、調整順序或釘選圖示 | [面板、圖示與規則](docs/zh-TW/features/panels.md) |
| 在不同空間共用面板、管理待辦或搜尋檔案 | [工作空間與搜尋](docs/zh-TW/features/workspaces.md) |
| 調整外觀、對齊面板或找回已中斷連線的螢幕上的面板 | [版面配置與外觀](docs/zh-TW/features/layout.md) |
| 復原變更、儲存版面配置或還原完整設定 | [備份與復原](docs/zh-TW/features/recovery.md) |
| 移動原檔案或進入工作空間時提示開啟專案 | [檔案移動與工作流程](docs/zh-TW/features/workflows.md) |

按 **Ctrl + Alt + F** 全域搜尋，按 **Ctrl + Alt + 空白鍵** 暫時顯示或隱藏面板。若主程式沒有回應，請從開始功能表執行 **復原 Windows 桌面圖示**，或在程式資料夾執行 `sirius-shell.exe --recover`。

## 從原始碼執行

需要 Windows 11 x64、Rust MSVC 工具鏈、Visual Studio C++ 桌面開發工具和 Windows SDK。在存放庫根目錄開啟 PowerShell。

```powershell
cargo build --locked --release -p sirius-app -p sirius-shell -p sirius-cli -p sirius-mcp
```

啟動 `target\release\sirius-app.exe` 會使用目前使用者的設定。工具鏈版本見 [rust-toolchain.toml](rust-toolchain.toml)。上面的說明文件連結指向原始碼存放庫。

## 授權條款

Sirius Workspace 採用 [MIT 授權條款](LICENSE)。
