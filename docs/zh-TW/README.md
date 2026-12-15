# Sirius Workspace 說明文件

[English](../README.md) · [简体中文](../zh-CN/README.md) · **繁體中文** · [日本語](../ja/README.md) · [Français](../fr/README.md) · [Deutsch](../de/README.md) · [Español](../es/README.md) · [العربية](../ar/README.md)

[專案首頁](../../README.zh-TW.md)

第一次使用請從[安裝和首次啟動](guide.md)開始。Sirius 預設使用 Windows 顯示語言。若不支援該語言，則使用英文。您可以在**設定 → 偏好與系統 → 語言**中切換八種語言。

**需要找回 Windows 桌面圖示？** 按 **Ctrl + Alt + R**。如果程式沒有回應，請檢視[手動復原步驟](guide.md#復原-windows-桌面圖示)。

## 整理桌面

| 指南 | 可以做什麼 |
| --- | --- |
| [面板、圖示與規則](features/panels.md) | 選擇分組或資料夾面板，按檔名分類，調整順序，修復失效參照。 |
| [工作空間與搜尋](features/workspaces.md) | 為不同場景建立版面配置，共用面板，新增待辦，按名稱尋找檔案。 |
| [版面配置與外觀](features/layout.md) | 在多個顯示器上排列面板，召回離線面板，調整外觀和算繪方式。 |
| [備份與復原](features/recovery.md) | 區分復原、版面配置還原、命名版面配置快照、單一工作空間匯出與完整快照。 |
| [檔案移動與工作流程](features/workflows.md) | 核對並移動磁碟上的檔案，繼續中斷的移動，設定開啟專案的觸發條件。 |

## 整合工具與閱讀原始碼

- [CLI 與 MCP](cli-mcp.md) 介紹如何連線用戶端、選擇權限和修改版面配置。
- [架構](architecture/README.md) 說明各個 Rust crate 和執行中處理程序的職責，以及資料在程式中的流向。
- [Windows 桌面功能表](../../packaging/modern/README.zh-TW.md) 介紹可選的檔案總管擴充功能及其指令通訊協定。
- [從原始碼執行](../../README.zh-TW.md#從原始碼執行) 列出了環境要求和執行所需的可執行檔。
