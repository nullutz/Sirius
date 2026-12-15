# 系統架構

[English](../../architecture/README.md) · [简体中文](../../zh-CN/architecture/README.md) · **繁體中文** · [日本語](../../ja/architecture/README.md) · [Français](../../fr/architecture/README.md) · [Deutsch](../../de/architecture/README.md) · [Español](../../es/architecture/README.md) · [العربية](../../ar/architecture/README.md)

[文件首頁](../README.md)

`sirius-app` 的 Win32 介面執行緒負責維護工作空間狀態。面板根據這份狀態和目前資料夾索引顯示內容。跨組拖曳圖示會改變儲存的分組歸屬和顯示順序。移動實際檔案、變更 Windows 桌面圖示的顯示狀態和儲存工作空間各有獨立的復原機制。

```mermaid
flowchart TB
    C["CLI 和 MCP 用戶端"] -->|具名管道| A["sirius-app"]
    I["資料夾索引"] -->|資料夾快照| A
    A -->|面板檢視| R["算繪器"]
    A -->|啟動輔助處理程序| H["sirius-shell"]
    A <-->|載入和儲存| S["設定儲存"]
```

## 處理程序與入口

| 可執行檔 | 職責 |
| --- | --- |
| [sirius-app.exe](../../../crates/sirius-app/src/main.rs) | 管理工作階段、面板視窗和訊息迴圈，處理通知區域指令、快速鍵、設定和外部控制要求。 |
| [sirius-shell.exe](../../../crates/sirius-shell/src/lib.rs) | 在主程式之外執行 Shell 影像擷取和快顯功能表處理程式。獨立啟動的輔助處理程序還可以監視主程式或復原 Windows 桌面圖示。 |
| [sirius-cli.exe](../../../crates/sirius-cli/src/main.rs) 和 [sirius-mcp.exe](../../../crates/sirius-mcp/src/main.rs) | 將 CLI 或 MCP 呼叫轉換為發給主程式的要求。兩者共用 [sirius-ipc](../../../crates/sirius-ipc/src/lib.rs) 的工具目錄和具名管道通訊協定。 |
| [sirius-setup.exe](../../../crates/sirius-setup/src/main.rs) | 為目前使用者安裝上述四個執行程式。[sirius-menu](../../../crates/sirius-menu/src/lib.rs) 管理桌面背景功能表和登入時啟動設定。[現代功能表](../../../packaging/modern/README.zh-TW.md)還需要 DLL 和 MSIX 套件。 |

[視窗程序](../../../crates/sirius-app/src/win.rs)將應用程式事件放入佇列，交給最外層訊息迴圈處理。這樣，即便對話方塊或 Shell 互動進入巢狀訊息迴圈，也不會重複借用可變的應用程式狀態。[背景執行緒](../../../crates/sirius-app/src/jobs.rs)透過通道傳回結果。專用寫入執行緒依次儲存設定，手動匯入和匯出獨立執行。

## 從目錄項目到分組

1. [sirius-index](../../../crates/sirius-index/src/lib.rs) 向 Windows 查詢個人和公共桌面的實際資料夾，包括重新導向後的位置。它監聽資料夾變化，分批讀取直接子項。最後一批資料到達前，主程式保留上次完整清單，並丟棄過期的監聽通知或工作空間掃描結果。
2. [`classify`](../../../crates/sirius-app/src/model.rs) 優先處理手動指定的歸屬。其餘桌面項目依序比對[使用者規則](../../../crates/sirius-index/src/rules.rs)和內建分類，不符合任何規則的項目進入收件匣。資料夾面板獨立顯示對應資料夾。[全域搜尋](../../../crates/sirius-app/src/search.rs)還會彙總各工作空間的面板標題、卡片文字和檔名，無需讀取檔案正文。
3. [排序邏輯](../../../crates/sirius-app/src/model/placement.rs)決定項目的顯示位置。`Workspace.pins` 儲存手動指定的分組歸屬，`Panel.top` 標記釘選至頂端的項目，`Panel.order` 記錄手動順序。自動歸類的圖示釘選至頂端後仍然遵循分類規則。
4. 在[應用程式內拖放](../../../crates/sirius-app/src/input/file_drag.rs)時，主程式按鬆手位置確定目標分組和插入點，[核對目標和項目](../../../crates/sirius-app/src/pins.rs)後再套用變更。交給其他應用程式的拖放由 Windows OLE 處理，可能改變磁碟上的檔案。

磁碟區序號和檔案 ID 可用於區分原檔案和原路徑上的同名替代品。只有在索引完整且身分比對唯一時，參照才會跟隨重新命名。多個硬式連結可能導致比對不唯一。檔案系統無法提供穩定 ID 時，Sirius 會核對儲存的路徑和中繼資料。

## 編輯如何提交

[`Session`](../../../crates/sirius-app/src/model.rs) 儲存目前工作空間文件、復原記錄和控制要求的回條。文件的最上層欄位對應目前工作空間，[其他工作空間](../../../crates/sirius-app/src/spaces.rs)儲存在 `spaces.others` 中。整份工作空間文件共用算繪偏好。

可復原的編輯先在目前工作空間文件的副本上執行。`Session::commit` 確認編輯所依據的版本仍然有效，同步共用面板的定義和手動分組歸屬，驗證通過後再發布結果。各工作空間分別儲存位置、可見性和規則。如果共用面板的分組歸屬與其他空間的私有分組衝突，整次編輯都會失敗。

主程式遞增修訂號，將儲存要求排入佇列，並重新整理受影響的檢視。復原會將所有工作空間復原到上一份工作空間文件的狀態，同時保留已分配的 ID 上界。勾選清單時，復原記錄中對應的待辦事項也會更新，以便復原版面配置時保留進度。經確認的檔案移動同樣會更新復原記錄中的參照。

## 顯示器、算繪與輸入

[sirius-platform](../../../crates/sirius-platform/src/sampling.rs) 將實體顯示目標與 Windows 工作區配對。[sirius-core](../../../crates/sirius-core/src/display.rs) 將複製顯示的目標歸為一組，依據顯示器識別資訊與鏡像顯示關係產生版面配置識別碼。重新排列同一組顯示器或變更更新率時，識別碼維持不變。

顯示環境變化時，主程式取消正在進行的拖曳。[`TopologyGuard`](../../../crates/sirius-core/src/guard.rs) 暫停寫入幾何資訊，直到連續兩次取樣結果一致。查詢失敗時，暫時工作區可將視窗移回可操作範圍，同時保留原版面配置。[版面配置投影](../../../crates/sirius-core/src/layout.rs)結合 DPI、工作區和邊緣錨點定位面板，並保留面板與離線顯示器的關聯。

每個顯示器組合最多保留五份先前的版面配置。[命名版面配置快照](../../../crates/sirius-app/src/control/dispatch.rs)屬於單一工作空間。復原時，僅對能對應至線上顯示器且未鎖定的面板套用位置、尺寸和可見性，面板內容和檔案歸屬保持不變。

每個面板都有獨立視窗。[sirius-render](../../../crates/sirius-render/src/backend.rs) 的 GPU 和軟體後端共用 Direct2D 繪製流程。選擇和捲動狀態由算繪器之外的程式碼維護，因此裝置重設後可以重建繪製資源並保留原檢視。[點選位置判斷](../../../crates/sirius-app/src/panel/submitted.rs)使用最後提交的畫面，防止捲動或索引更新尚未繪製時選取另一個檔案。

## 本機控制

主程式中的[控制要求處理邏輯](../../../crates/sirius-app/src/control.rs)會逐一檢查要求的權限。本機存取預設關閉。同一 Windows 登入工作階段中的其他程式也可能使用已開放的權限。[卡片按鈕](../../../crates/sirius-render/src/widget.rs)參照動作 ID，由主程式在本機已授權的動作清單中尋找。

[本機存取設定](../../../crates/sirius-app/src/control/access.rs)與工作空間快照及復原歷程分開儲存，包括 L0 開關、彼此獨立的 L1 至 L3 開關、資料夾授權和 L4 動作註冊。再次使用授權時，資料夾身分或執行檔指紋必須與原始記錄相符。存取權杖、事件繫結和確認結果僅在本次執行期間有效。每次移動檔案或啟動應用程式仍需在本機確認。

寫入工作空間的要求攜帶 `expected_revision` 和 `operation_id`。回條仍在時，相同要求可以取回原結果，同一 ID 用於不同要求會被拒絕。檔案可能在兩次工作空間編輯之間發生變化，因此[圖示操作](../../../crates/sirius-app/src/control/items.rs)還會核對索引版本。寫入要求在儲存執行緒確認後才傳回成功。用戶端逾時時，要求可能已經交給主程式處理，重試前應先核對修訂號和操作歷程。詳見 [CLI 與 MCP](../cli-mcp.md)。

## 儲存與復原

設定資料夾位於 `%LOCALAPPDATA%\SiriusWorkspace`。從復原桌面前到最後一次儲存結束，[sirius-storage](../../../crates/sirius-storage/src/lib.rs) 提供的獨佔鎖可防止其他實例同時寫入設定。

| 狀態 | 提交與復原方式 |
| --- | --- |
| 工作階段 · `workspaces/default.json` | 寫入執行緒先在 `history/` 中保留已驗證的前一版，將暫存檔寫入磁碟並回讀核對，再透過[在同一資料夾中重新命名](../../../crates/sirius-storage/src/atomic.rs)提交。啟動時可從已驗證的歷程版本復原，未提交的暫存檔會被忽略。異常中斷可能導致仍在記憶體中排隊的編輯遺失。 |
| 匯出的工作空間 | 完整快照包含全部工作空間，省略復原記錄和控制要求的回條。單獨匯出目前工作空間時，匯出檔不包含其他工作空間及共用關係。匯出檔案可能包含本機路徑。檢查碼可以發現資料損壞，無法證明檔案來源。 |
| Windows 桌面圖示的顯示狀態 · `recovery/` | [接管桌面](../../../crates/sirius-app/src/takeover.rs)前，主程式檢查可見面板是否覆蓋桌面項目，確認復原入口可用。只有[監控處理程序和兩份復原記錄](../../../crates/sirius-shell/src/desktop.rs)就緒後才會隱藏圖示。正常結束時復原原狀態，主程式異常結束時輔助處理程序也可獨立復原。 |
| 檔案移動 · `moves/` | [sirius-automation](../../../crates/sirius-automation/src/lib.rs) 要求使用者在本機確認，並重新核對已授權的資料夾和檔案。在同一磁碟區內移動時使用重新命名，跨磁碟區移動時先複製並驗證目標，再移除來源檔案。移動記錄檔由目前使用者的 Windows DPAPI 保護。 |

檔案移動與設定儲存分別提交。如果 Sirius 在兩次提交之間中斷，[參照修復](../../../crates/sirius-automation/src/repair.rs)會核對已完成的移動記錄、目前授權和檔案身分，只更新相符的參照，不重複執行移動。復原工作空間編輯無法將檔案移回原處。
