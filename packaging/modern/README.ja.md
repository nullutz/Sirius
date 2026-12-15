# Windows 11 デスクトップの右クリックメニュー

[English](README.md) · [简体中文](README.zh-CN.md) · [繁體中文](README.zh-TW.md) · **日本語** · [Français](README.fr.md) · [Deutsch](README.de.md) · [Español](README.es.md) · [العربية](README.ar.md)

[ドキュメント](../../docs/ja/README.md)

Windows デスクトップの空白部分を右クリックすると、**Sirius Workspace** のサブメニューを開けます。従来のメニューは **その他のオプションを確認** の中にあります。**設定 → 環境設定とシステム → デスクトップの右クリックメニュー** で有効と無効を切り替えます。登録対象は `DesktopBackground` のみです。ファイル、フォルダー、フォルダー内の空白部分、ドライブのメニューは変わりません。

## コンポーネントと登録

新しい形式のメニューには Windows 11 x64 ビルド 26100 以降が必要です。[インストーラー](../../crates/sirius-setup/build.rs)には、次のオプションのコンポーネントを両方含めるか、両方とも省きます。配置先は `sirius-app.exe` と同じディレクトリです。

| コンポーネント | 役割 |
| --- | --- |
| [`SiriusMenu.dll`](menu.cpp) | Windows の COM サロゲートプロセス内で `IExplorerCommand` のサブメニューを実装します。 |
| [`SiriusIdentity.msix`](AppxManifest.xml) | パッケージ ID、COM クラス、デスクトップ用コマンドを宣言します。Windows は登録先の外部ディレクトリから実行ファイルと DLL を読み込みます。 |

[パッケージマニフェスト](AppxManifest.xml)と[アプリケーションマニフェスト](../../crates/sirius-app/app.manifest)で、パッケージ名（`SiriusWorkspace.Desktop`）、アプリケーション ID（`SiriusWorkspace`）、発行元（`CN=Sirius Workspace`）を一致させる必要があります。

[セットアップ](../../crates/sirius-setup/src/system.rs)は新規インストール時にメニューを有効にし、更新時には無効の設定を引き継ぎます。別の場所にある Sirius が所有する登録情報は変更しません。上記のコンポーネントがない場合、[`sirius-menu`](../../crates/sirius-menu/src/lib.rs) は現在のユーザー向けに従来のメニューを登録します。新しい形式の登録に失敗した場合は、不完全な登録の削除を確認してから従来のメニューに切り替えます。

## コマンド ID

新しい形式のサブメニューを開くと、Sirius を起動せずに `HKCU\Software\SiriusWorkspace\MenuState` が読み取られます。ビット 0、1、2 は、それぞれパネルの一時非表示、レイアウトのロック、取り消し可能な履歴の有無を示します。項目を選ぶと、同じディレクトリにある `sirius-app.exe` が `--command N` 付きで呼び出されます。[デスクトップのコマンド ID](../../crates/sirius-menu/src/action.rs) は表示順を変更しても変わりません。

| ID | 操作 |
| --- | --- |
| 1 | すべてのパネルの表示と非表示を切り替える |
| 2 | レイアウトをロックまたはロック解除する |
| 3 | 新しいグループを作成する |
| 4 | フォルダーパネルを追加する |
| 5 | デスクトップを整理する |
| 6 | 直前の変更を元に戻す。新しい形式のメニューでは、履歴が空の場合に無効になる |
| 8 | ワークスペースの切り替えメニューを開く |
| 7 | 設定を開く |

ID 1 と 2 の場合、新しい形式のメニューは `--observed 0` または `--observed 1` も渡します。メニューを開いてから別の操作で対象の状態がすでに変わっていれば、Sirius はそのコマンドを実行しません。従来のメニューは ID だけを渡し、その時点の状態を切り替えます。
