# Windows 11 桌面快顯功能表

[English](README.md) · [简体中文](README.zh-CN.md) · **繁體中文** · [日本語](README.ja.md) · [Français](README.fr.md) · [Deutsch](README.de.md) · [Español](README.es.md) · [العربية](README.ar.md)

[文件首頁](../../docs/zh-TW/README.md)

在 Windows 桌面空白處按一下滑鼠右鍵即可開啟 **Sirius Workspace** 子功能表。傳統功能表入口位於「顯示更多選項」中。可在「設定 → 偏好與系統 → 桌面快顯功能表」中啟用或關閉此功能。Sirius 只註冊 `DesktopBackground`，不改變檔案、資料夾、資料夾空白處或磁碟的快顯功能表。

## 元件與註冊

現代功能表需要 Windows 11 x64，系統內部版本號碼至少為 26100。[安裝程式](../../crates/sirius-setup/build.rs)可同時包含下列兩個選用元件，也可同時省略。安裝後，兩個元件與 `sirius-app.exe` 位於同一資料夾。

| 元件 | 職責 |
| --- | --- |
| [`SiriusMenu.dll`](menu.cpp) | 在 Windows COM 代理處理程序中實作 `IExplorerCommand` 子功能表。 |
| [`SiriusIdentity.msix`](AppxManifest.xml) | 宣告套件識別資訊、COM 類別和桌面功能表指令。Windows 從註冊的外部資料夾載入應用程式和 DLL。 |

[識別套件資訊清單](AppxManifest.xml)與[主程式資訊清單](../../crates/sirius-app/app.manifest)中的套件名稱（`SiriusWorkspace.Desktop`）、應用程式 ID（`SiriusWorkspace`）和發佈者（`CN=Sirius Workspace`）必須一致。

[安裝程式](../../crates/sirius-setup/src/system.rs)在首次安裝時啟用功能表，升級時保留使用者已關閉功能表的選擇，並跳過其他副本擁有的註冊項目。未提供這對元件時，[`sirius-menu`](../../crates/sirius-menu/src/lib.rs) 為目前使用者註冊傳統功能表。若 Windows 無法完成現代功能表註冊，Sirius 先確認已清除本次註冊，再還原到傳統功能表。

## 指令 ID

展開現代子功能表時，DLL 讀取 `HKCU\Software\SiriusWorkspace\MenuState`，無需啟動 Sirius。位元 0、1、2 分別表示面板暫時隱藏、版面配置鎖定和有可復原的操作。選取指令後，DLL 透過 `--command N` 呼叫同一資料夾中的 `sirius-app.exe`。[桌面指令 ID](../../crates/sirius-menu/src/action.rs) 與顯示順序相互獨立。

| ID | 操作 |
| --- | --- |
| 1 | 顯示或隱藏全部面板 |
| 2 | 鎖定或解鎖版面配置 |
| 3 | 新增分組 |
| 4 | 新增資料夾面板 |
| 5 | 一鍵整理桌面 |
| 6 | 復原上次操作，現代功能表在無記錄時停用此項 |
| 8 | 開啟工作空間切換功能表 |
| 7 | 開啟設定 |

對於指令 1 和 2，現代功能表還會傳入 `--observed 0` 或 `--observed 1`。如果功能表展開後其他操作已經改變了對應狀態，Sirius 就會跳過這次指令。傳統功能表僅傳入指令 ID，直接切換目前狀態。
