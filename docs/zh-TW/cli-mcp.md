# CLI 與 MCP

[English](../cli-mcp.md) · [简体中文](../zh-CN/cli-mcp.md) · **繁體中文** · [日本語](../ja/cli-mcp.md) · [Français](../fr/cli-mcp.md) · [Deutsch](../de/cli-mcp.md) · [Español](../es/cli-mcp.md) · [العربية](../ar/cli-mcp.md)

[文件首頁](README.md)

編寫指令碼時可使用 `sirius-cli.exe`，若要讓模型內容通訊協定（MCP）用戶端連線，請使用 `sirius-mcp.exe`。兩者共用同一套工具。執行中的 Sirius 主程式負責檢查授權、套用變更，並在移動檔案或啟動應用程式前請你確認。

## 啟用本機存取

啟動 `sirius-app.exe`，在設定中開啟 **CLI / MCP** 開關並確認。也可以從通知區域功能表開啟「控制與自動化…」，啟用 L0。

**同一 Windows 登入工作階段中的其他程式也可能使用你開放的權限。** 本機存取預設關閉。可在「控制與自動化」中分別啟用 L1、L2 和 L3。啟用其中一項不會自動授予其他權限。

Sirius 會在本機儲存 L0 開關、L1 至 L3 各項設定、已授權的資料夾和已註冊的 L4 動作。個別撤銷的授權在重新啟動後也不會恢復。若從僅儲存 L0 的舊版升級，只會沿用原有的 L0 設定。每次建立新的存取工作階段時，Sirius 都會產生新的權杖。

| 權限 | 用戶端可以執行的操作 |
| --- | --- |
| L0 | 讀取顯示器和面板版面配置、工作空間和快照名稱、卡片內容、歷程記錄與已註冊的動作 ID。讀取圖示名稱需啟用 L2。 |
| L1 | 建立和更新卡片。 |
| L2 | 檢視圖示名稱、調整分組和順序、編輯面板、管理工作空間和版面配置快照、批次提交及復原版面配置修改。編輯卡片內容仍需 L1。 |
| L3 | 預覽並要求在已授權資料夾間移動檔案。預覽可能透露檔名，每次移動前都需在本機確認。 |
| L4 | 按 ID 要求啟動本機已註冊的應用程式或專案啟動器。每次啟動前都需在本機確認。 |

請先等待進行中的操作完成。關閉 L0 或選擇「關閉存取並撤銷所有授權」會清除所有已儲存的權限、資料夾授權及動作註冊，同時使目前的權杖失效並移除工作流程繫結。

## 使用 CLI

在 `sirius-app.exe` 所在資料夾開啟 PowerShell。前兩個指令可以離線執行，其餘指令需要 L0。

```powershell
.\sirius-cli.exe tools
.\sirius-cli.exe schema move_desktop_items
.\sirius-cli.exe get_topology_and_layout
.\sirius-cli.exe list_workspaces
.\sirius-cli.exe read sirius://panels
'{"preview":true}' | .\sirius-cli.exe organize_desktop_items -
```

呼叫格式為 `sirius-cli.exe [call] <tool> [JSON | -]`。省略參數相當於傳入空物件。使用 `-` 可以從標準輸入讀取一個 UTF-8 JSON 物件。結束代碼 `0` 表示成功，`1` 表示主程式拒絕要求，`2` 表示參數或通訊錯誤。

用 `read` 可讀取 `sirius://monitors`、`sirius://workspaces`、`sirius://panels` 或 `sirius://history`。要檢視面板詳細資料或卡片元件，請將 `sirius://panels/7` 中的數字換成目前面板的 `panel_id`。

## 連線 MCP 用戶端

開啟「控制與自動化… → 查看 MCP stdio 程式路徑…」，複製絕對路徑，將其填入用戶端的伺服器啟動指令。以下列 TOML 設定為例，請將範例路徑換成實際路徑。

```toml
[mcp_servers.sirius]
command = 'C:\Tools\Sirius Workspace\sirius-mcp.exe'
```

預設使用 stdio。`sirius-cli.exe --stdio` 提供同樣的介面。用戶端可以在主程式啟動前列出工具。每次呼叫工具或讀取資源時，CLI 和 stdio 服務都會尋找同資料夾下執行的 Sirius。如果設定了 `SIRIUS_TOKEN`，用戶端只使用指定權杖。若要恢復自動搜尋，請從用戶端環境中移除該變數並重新啟動用戶端。

### 選用本機 HTTP 連線

從「控制與自動化… → 查看本次存取權杖（HTTP / 相容模式）…」取得權杖。透過服務處理程序的 `SIRIUS_TOKEN` 環境變數傳入權杖，執行 `.\sirius-mcp.exe --http 8765`。將用戶端設定為向 `http://127.0.0.1:8765/mcp` 傳送 POST 要求，並附帶以下要求標頭。

```http
Origin: http://127.0.0.1:8765
Authorization: Bearer <session-token>
Content-Type: application/json
Accept: application/json, text/event-stream
```

使用 MCP `2026-07-28` 時，用戶端還要傳送與要求本文一致的 `MCP-Protocol-Version` 和 `MCP-Method`，呼叫工具或讀取資源時還要提供 `MCP-Name`。權杖更新後，用新權杖重新啟動 HTTP 服務，並更新用戶端認證資訊。請勿把權杖寫進指令碼或提交到程式碼存放庫。

## 提交變更

1. 呼叫 `get_topology_and_layout`。成功時傳回 `ok: true`、頂層的 `revision` 和 `data` 物件。`data` 中包含 `workspace_id`、`panels` 和 `snapshots`。在 MCP 工具呼叫結果中，可從 `structuredContent` 讀取完整回覆。
2. 核對目標，工具支援預覽時先檢視預覽。將目前 `revision` 填入 `expected_revision`，並為每次寫入產生唯一的 `operation_id`。
3. 如果修訂版號已過期，請重新讀取版面配置並核對期間的修改。如果通訊中斷，重試前先檢視 `sirius://history` 和實際結果。只有原樣重試同一要求時才沿用操作識別碼和參數。

下面的 L2 範例會在目前工作空間建立一個虛擬分組。執行前請先核對工作空間。

```powershell
$layout = .\sirius-cli.exe get_topology_and_layout | ConvertFrom-Json
if (-not $layout.ok) { throw "Cannot read the current layout" }
@{
    title = "Projects"
    expected_revision = $layout.revision
    operation_id = [guid]::NewGuid().ToString()
} | ConvertTo-Json -Compress | .\sirius-cli.exe create_panel -
```

| 工作 | 工具與參數 |
| --- | --- |
| 管理工作空間 | `create_workspace` 需要 `name`，可選用 `template`（`default`、`coding`、`research`、`design` 或 `clean`）或設定 `copy_current: true`。`switch_workspace` 按 `workspace_id` 切換。 |
| 編輯分組 | `create_panel` 需要 `title`。`update_panel` 和 `delete_panel` 使用 `panel_id` 定位面板。刪除面板會保留磁碟檔案。 |
| 儲存或復原版面配置 | `snapshot_layout` 和 `restore_layout` 需要 `name`。每個工作空間最多可儲存 16 份命名版面配置快照。`delete_layout_snapshot` 同時需要完整名稱和 `workspace_id`。 |
| 更新卡片 | `upsert_widget_content` 需要 `title` 和 `components`。傳入 `panel_id` 可替換現有卡片的內容。用 `schema upsert_widget_content` 檢視元件類型和欄位。 |
| 合併修改 | `batch` 的 `commands` 陣列可包含 1 至 64 條指令，每項格式為 `{"tool":"create_panel","arguments":{"title":"Inbox 2"}}`。修訂版號和操作識別碼只需填在最外層，每個子指令仍需相應授權。 |
| 復原 | `undo_last_transaction` 復原最近一次可復原的版面配置變更。它無法移回檔案或復原應用程式啟動。 |

同一批變更會以一筆交易提交。請單獨呼叫圖示查詢、逐項整理、復原、檔案移動和應用程式啟動工具。`batch` 內不能再包含另一個 `batch`。沒有實際變化的版面配置寫入會被拒絕。

## 建立卡片

以下範例在目前工作空間建立一張閱讀清單卡片。L0 允許用戶端讀取卡片文字，建立或更新卡片需啟用 L1。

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

要替換卡片內容，傳入建立時傳回的 `panel_id`、完整元件清單、目前修訂版號和新的操作識別碼。每張卡片支援 1–64 個元件，合計最多 128 個待辦事項，待辦 ID 在卡片內必須唯一。其他元件包括 `Text`、`KeyValue`、`ProgressBar`（取值 0–1）、`Divider`、`Status` 和 `ActionButton`。按鈕需要[本機已註冊的動作 ID](features/workflows.md#在指定事件發生時開啟專案)。

## 依名稱整理圖示

**整理只改變分組和顯示順序，磁碟檔案留在原處。** 查詢圖示和預覽逐項修改都需要 L2。這些工具只處理目前工作空間中的內建分組和虛擬分組，不包括資料夾面板和卡片。

```powershell
.\sirius-cli.exe list_desktop_items
'{"query":"Editor","kind":"shortcut"}' | .\sirius-cli.exe search_desktop_items -
```

搜尋時使用名稱，不帶路徑或萬用字元。預設的 `contains` 和可選的 `prefix`、`suffix` 均忽略大小寫。將 `match` 設為 `exact` 可按大小寫精確比對完整名稱，也可比對去掉 `.lnk` 或 `.url` 後的捷徑名稱。用 `panel_id` 或唯一的 `panel_title` 限定分組，也可按 `kind`、`assigned`（手動歸組）和 `pinned`（釘選至頂端）篩選。翻頁時將 `data.next_offset` 作為下一次的 `offset`，直至傳回 null。`limit` 預設為 50，最大為 200。

要預覽將捷徑移入分組的效果，請把下方物件傳給 `move_desktop_items`。請根據實際查詢結果替換工作空間編號、名稱、圖示識別碼和目標分組。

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
| `move_desktop_items` | 按 `target_panel_id` 或唯一的 `target_panel_title` 指定分組。省略 `position` 時加到最後。 |
| `reorder_desktop_items` | 在原分組內重排，每項必須提供 `position`。 |
| `pin_desktop_items` | 將圖示釘選至頂端，保留分組歸屬。 |
| `unpin_desktop_items` | 取消釘選，保留分組歸屬。 |
| `reset_desktop_items` | 解除手動歸組。桌面圖示復原自動分類，外部項目移除參照。 |

每次呼叫可處理 1 至 100 項。每項使用準確的 `name`，建議同時傳入查詢傳回的 `item_id` 以區分同名圖示。重新連線後請重新查詢。位置從 0 開始。Sirius 先取出全部選取項，再按要求順序逐一插入釘選區或一般區。要保持連續順序，請指定連續遞增的位置。

預覽時注意共用分組，修改可能影響其他工作空間。提交時，在原要求中將 `preview` 改為 `false`，並加入 `expected_revision` 和新的 `operation_id`。任一項失效、重複或無法唯一辨識，整筆要求都會被拒絕。

按規則整理時，僅傳入 `{"preview":true}` 呼叫 `organize_desktop_items`，可在 L0 檢視彙總數量。指定 `groups` 或實際套用變更需要 L2。

## 移動檔案或啟動應用程式

**`confirm_move` 會變更磁碟上的檔案位置。** 請先[在本機授權資料夾或註冊啟動器](features/workflows.md)。呼叫 `list_actions` 可檢視動作 ID，已啟用 L3 時還會傳回已授權資料夾的 `root_ids`。

1. 呼叫 `preview_move`，每次提交 1 至 100 個一般檔案。例如，將 `{"files":[{"root_id":1,"name":"notes.txt"}],"destination_id":2,"conflict":"abort"}` 中的編號和檔名換成實際值。同名時預設 `abort` 中止整批，`skip` 跳過同名檔案，`rename` 自動追加編號。
2. 核對預覽中的檔名。在五分鐘內，將 `data.id` 作為 `preview_id`，連同修訂版號和操作識別碼一起傳給 `confirm_move`。在 Sirius 中核對明細並確認。

要啟動已註冊的動作，請呼叫 `run_action`，傳入 `action_id`、修訂版號和操作識別碼。每次啟動都需本機確認。如果連線中斷，請先確認應用程式是否已經啟動再決定是否重試。
