# CLI と MCP

[English](../cli-mcp.md) · [简体中文](../zh-CN/cli-mcp.md) · [繁體中文](../zh-TW/cli-mcp.md) · **日本語** · [Français](../fr/cli-mcp.md) · [Deutsch](../de/cli-mcp.md) · [Español](../es/cli-mcp.md) · [العربية](../ar/cli-mcp.md)

[ドキュメント](README.md)

スクリプトからは `sirius-cli.exe` を使い、Model Context Protocol クライアントの接続には `sirius-mcp.exe` を使います。利用できるツールは共通です。実行中の Sirius アプリが権限を確認し、変更を適用します。ファイルの移動やアプリの起動前には、ユーザーに確認を求めます。

## ローカルアクセスを有効にする

`sirius-app.exe` を起動します。設定で **CLI / MCP** をオンにして確認します。トレイから **制御と自動化** を開き、L0 を有効にする方法もあります。

**同じ Windows サインインセッションで動くほかのプログラムも、許可した権限を使える場合があります。** ローカルアクセスは既定で無効です。 **制御と自動化** で L1、L2、L3 を個別に選びます。どれかを有効にしても、ほかの権限は付与されません。

Sirius は L0 の設定、L1～L3 の個別の設定、許可済みのフォルダー、L4 に登録したアクションをこの PC に保存します。個別に取り消した権限は再起動しても復活しません。L0 だけを保存していた旧バージョンから更新する場合は、L0 の設定だけを引き継ぎます。セッションごとに新しいアクセストークンが発行されます。

| 権限 | クライアントに許可される操作 |
| --- | --- |
| L0 | モニターとパネルの配置、ワークスペース名、スナップショット名、ウィジェットの内容、履歴、登録済みのアクション ID の読み取り。アイコン名には L2 が必要です。 |
| L1 | ウィジェットの作成と更新。 |
| L2 | アイコン名の読み取り、グループと並び順の変更、パネルの編集、ワークスペースとレイアウトのスナップショットの管理、一括処理の送信、レイアウト変更の取り消し。ウィジェットの内容を編集するには別途 L1 が必要です。 |
| L3 | 許可済みのディレクトリ間でのファイル移動のプレビューと実行要求。プレビューにはファイル名が含まれる場合があります。移動のたびにローカルでの確認が必要です。 |
| L4 | ローカルで登録したアプリまたはプロジェクトランチャーの ID による起動要求。起動のたびにローカルでの確認が必要です。 |

処理中の操作が完了するまで待ってから、L0 をオフにするか、**アクセスを無効にしてすべての許可を取り消す** を選びます。保存済みの権限、フォルダーの許可、登録済みのアクションがすべて削除されます。現在のトークンも無効になり、ワークフローの割り当ても解除されます。

## CLI を使う

`sirius-app.exe` があるディレクトリで PowerShell を開きます。最初の 2 つのコマンドはアプリに接続せずに使えます。それ以降には L0 が必要です。

```powershell
.\sirius-cli.exe tools
.\sirius-cli.exe schema move_desktop_items
.\sirius-cli.exe get_topology_and_layout
.\sirius-cli.exe list_workspaces
.\sirius-cli.exe read sirius://panels
'{"preview":true}' | .\sirius-cli.exe organize_desktop_items -
```

書式は `sirius-cli.exe [call] <tool> [JSON | -]` です。引数を省くと空のオブジェクトが渡されます。`-` を指定すると標準入力から UTF-8 の JSON オブジェクトを 1 件読み取ります。終了コードは成功時が `0`、アプリによる拒否が `1`、引数または通信のエラーが `2` です。

`read` には `sirius://monitors`、`sirius://workspaces`、`sirius://panels`、`sirius://history` を指定できます。ウィジェットの構成要素を含むパネルの詳細を取得するには、`sirius://panels/7` の数字を現在の `panel_id` に置き換えます。

## MCP クライアントを接続する

**制御と自動化 → MCP stdio の実行ファイルのパスを表示** を選び、絶対パスをコピーします。クライアントのサーバー起動コマンドにこのパスを指定します。以下の TOML 設定例では、パスを実際のものに置き換えてください。

```toml
[mcp_servers.sirius]
command = 'C:\Tools\Sirius Workspace\sirius-mcp.exe'
```

既定の通信方式は stdio です。`sirius-cli.exe --stdio` でも同じインターフェイスを利用できます。クライアントはアプリの起動前でもツール一覧を取得できます。CLI と stdio サーバーはツールの呼び出しやリソースの読み取りのたびに、同じインストール先にある実行中のアプリを探します。`SIRIUS_TOKEN` が設定されている場合、そのトークンだけを使います。自動検出に戻すには、クライアントの環境変数から削除してクライアントを再起動します。

### ループバック HTTP を使う場合

**制御と自動化 → セッショントークンを表示（HTTP / 互換モード）** でトークンを取得します。サーバープロセスの `SIRIUS_TOKEN` に設定して `.\sirius-mcp.exe --http 8765` を実行します。クライアントが `http://127.0.0.1:8765/mcp` 宛てに以下のヘッダー付きで POST するよう設定します。

```http
Origin: http://127.0.0.1:8765
Authorization: Bearer <session-token>
Content-Type: application/json
Accept: application/json, text/event-stream
```

MCP `2026-07-28` では、リクエスト本文と一致する `MCP-Protocol-Version` と `MCP-Method` も送信する必要があります。ツール呼び出しとリソースの読み取りには `MCP-Name` も必要です。トークンが変わったら、新しいトークンで HTTP サーバーを再起動し、クライアントの認証情報を更新します。トークンはスクリプトに記述したり、バージョン管理に含めたりしないでください。

## 変更を送信する

1. `get_topology_and_layout` を呼び出します。成功した応答には `ok: true`、最上位の `revision`、および `workspace_id`、`panels`、`snapshots` を含む `data` オブジェクトがあります。MCP のツール呼び出しでは、この応答が `structuredContent` に入ります。
2. 操作対象を確認し、対応している場合は変更内容をプレビューします。現在の `revision` を `expected_revision` に指定し、書き込みごとに一意の `operation_id` を生成します。
3. リビジョンが古い場合はレイアウトを読み直し、その間に行われた編集を確認します。要求が中断した場合は、`sirius://history` と実際の結果を確認してから再試行します。同じ ID と引数を再利用できるのは、同一の要求を再試行するときだけです。

次の例では L2 権限を使って、使用中のワークスペースに仮想グループを作成します。実行前にワークスペースを確認してください。

```powershell
$layout = .\sirius-cli.exe get_topology_and_layout | ConvertFrom-Json
if (-not $layout.ok) { throw "Cannot read the current layout" }
@{
    title = "Projects"
    expected_revision = $layout.revision
    operation_id = [guid]::NewGuid().ToString()
} | ConvertTo-Json -Compress | .\sirius-cli.exe create_panel -
```

| 目的 | ツールと引数 |
| --- | --- |
| ワークスペースの管理 | `create_workspace` に `name` を渡し、必要に応じて `template`（`default`、`coding`、`research`、`design`、`clean`）または `copy_current: true` を指定します。切り替えには `switch_workspace` と `workspace_id` を使います。 |
| グループの編集 | `create_panel` に `title` を渡します。`update_panel` と `delete_panel` には `panel_id` を指定します。パネルを削除してもファイルはディスクに残ります。 |
| レイアウトの保存と復元 | `snapshot_layout` と `restore_layout` に `name` を渡します。名前付きレイアウトはワークスペースごとに最大 16 件です。`delete_layout_snapshot` には正確な名前と `workspace_id` の両方が必要です。 |
| ウィジェットの更新 | `upsert_widget_content` に `title` と `components` を渡します。既存のウィジェットの内容を置き換えるには `panel_id` も指定します。構成要素の型とフィールドは `schema upsert_widget_content` で確認できます。 |
| 複数の編集をまとめる | `batch` の `commands` に `{"tool":"create_panel","arguments":{"title":"Inbox 2"}}` の形式で 1～64 件を渡します。書き込みのメタデータは最上位にだけ指定します。各コマンドに対応する権限が必要です。 |
| 元に戻す | `undo_last_transaction` で直近の取り消し可能なレイアウト変更を取り消します。ファイルの移動やアプリの起動は取り消せません。 |

一括処理ではすべての編集をまとめて確定します。アイコンの検索や個別編集、入れ子の一括処理、取り消し、ファイル移動、アプリ起動は `batch` の外で実行してください。レイアウトが変わらない書き込みは拒否されます。

## ウィジェットを作成する

次の例は使用中のワークスペースに読書リストを作成します。クライアントは L0 でテキストを読み取れます。作成または更新するには L1 を有効にします。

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

内容を置き換えるには、返された `panel_id`、構成要素の完全な一覧、最新のリビジョン、新しい操作 ID を指定します。ウィジェットには 1～64 個の構成要素と、一意の ID を持つチェック項目を最大 128 件含められます。ほかにも `Text`、`KeyValue`、`ProgressBar`（0～1）、`Divider`、`Status`、`ActionButton` が使えます。ボタンには[ローカルで登録したアクション ID](features/workflows.md#イベントに合わせてプロジェクトを開く) が必要です。

## アイコンを名前で整理する

**これらのツールは所属グループと表示順を変更します。ファイルは元の場所に残ります。** アイコンの検索や個別のプレビューにも L2 が必要です。対象は使用中のワークスペースの組み込みグループと仮想グループです。フォルダーパネルとウィジェットは除外されます。

```powershell
.\sirius-cli.exe list_desktop_items
'{"query":"Editor","kind":"shortcut"}' | .\sirius-cli.exe search_desktop_items -
```

検索にはパスやワイルドカードを含まない名前を指定します。`contains`（既定）、`prefix`、`suffix` は大文字と小文字を区別しません。`match` を `exact` にすると、大文字と小文字を区別して完全な名前、または `.lnk` や `.url` を除いたショートカットの別名で検索します。`panel_id` または一意の `panel_title`、`kind`、`assigned`（手動のグループ割り当て）、`pinned`（先頭への固定）で絞り込めます。`data.next_offset` が null になるまで、その値を次の `offset` に使います。`limit` は既定で 50、最大 200 です。

ショートカットの移動をプレビューするには、次のオブジェクトを `move_desktop_items` に渡します。ワークスペース ID、名前、項目 ID、移動先は実際の取得結果に置き換えてください。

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

| ツール | 動作 |
| --- | --- |
| `move_desktop_items` | `target_panel_id` または一意の `target_panel_title` で指定したグループに割り当てます。`position` を省くと末尾に追加します。 |
| `reorder_desktop_items` | 現在のグループ内で並べ替えます。項目ごとに `position` が必要です。 |
| `pin_desktop_items` | 所属グループを維持して先頭に固定します。 |
| `unpin_desktop_items` | 所属グループを維持して先頭への固定を解除します。 |
| `reset_desktop_items` | 手動の割り当てを解除します。デスクトップの項目は自動分類に戻り、外部の項目は参照が削除されます。 |

1 回の呼び出しで 1～100 件の項目を処理できます。正確な `name` を指定し、同名の項目を区別するために取得済みの `item_id` も含めます。再接続したら再度問い合わせてください。位置は 0 から始まります。Sirius は選択した項目をいったん取り除き、要求に記載された順番で固定領域または通常領域に挿入します。連続して並べるには、連番の位置を指定します。

共有グループの変更は他のワークスペースに影響することがあるため、プレビューを確認してください。確定するには元の要求の `preview` を `false` に変更し、`expected_revision` と新しい `operation_id` を追加します。項目が存在しない、重複している、または一意に特定できない場合、要求全体が拒否されます。

ルールによる分類では、`organize_desktop_items` に `{"preview":true}` だけを渡すと L0 で集計件数を取得できます。`groups` の指定や変更の適用には L2 が必要です。

## ファイルを移動する、アプリを起動する

**`confirm_move` を実行すると、ディスク上のファイルの場所が変わります。** 先に[ディレクトリを許可するかランチャーをローカルに登録](features/workflows.md)してください。`list_actions` でアクション ID を取得します。L3 を有効にしている場合は、許可済みの `root_ids` も取得できます。

1. 通常のファイル 1～100 件を指定して `preview_move` を呼び出します。たとえば `{"files":[{"root_id":1,"name":"notes.txt"}],"destination_id":2,"conflict":"abort"}` の ID と名前を置き換えます。名前の競合時の既定値は `abort` です。重複をスキップするには `skip`、番号を付けるには `rename` を選びます。
2. 移動後の名前を確認します。5 分以内に `data.id` を `preview_id` として、書き込みメタデータとともに `confirm_move` に渡します。Sirius 上で詳細を確認し、ローカルで承認します。

登録済みのアクションを起動するには、`action_id` と書き込みメタデータを指定して `run_action` を呼び出します。要求ごとにローカルで承認が必要です。接続が切れた場合は、再試行の前にアプリが起動済みかどうか確認してください。
