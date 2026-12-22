# Sirius Workspace 2.7.0.25

[English](README.md) · [简体中文](README.zh-CN.md) · [繁體中文](README.zh-TW.md) · **日本語** · [Français](README.fr.md) · [Deutsch](README.de.md) · [Español](README.es.md) · [العربية](README.ar.md)

[ドキュメント](docs/ja/README.md) · [アーキテクチャ](docs/ja/architecture/README.md) · [CLI と MCP](docs/ja/cli-mcp.md)

Sirius Workspace は、Windows 11 x64 のデスクトップをパネルで整理するアプリです。ワークスペースごとにレイアウトを保存し、ショートカットキーで切り替えられます。たとえば、仕事用のレイアウトにプロジェクトのファイルをまとめ、よく使うツールのパネルだけをすべてのワークスペースで共有できます。アイコンのグループ分け、並べ替え、先頭への固定を行っても、ファイルの保存場所は変わりません。

> **デスクトップアイコンについて**　初回起動時、Sirius は Windows のデスクトップアイコンを非表示にし、ファイルやフォルダーをパネルに表示しようとします。このとき、ごみ箱などのシステムアイコンも非表示になります。**Ctrl + Alt + R** で Windows アイコンの表示と非表示を一時的に切り替えられます。起動時の自動管理を無効にするには、トレイメニューを使います。

## はじめに

[GitHub Releases](https://github.com/nullutz/Sirius/releases/latest) からインストーラーまたはポータブル版の ZIP をダウンロードします。Sirius は Windows の表示言語を使用し、未対応の場合は英語で表示します。**設定 → 環境設定とシステム → 言語** で 8 言語から選べます。

1. インストーラーを実行するか、ポータブル版の ZIP をすべて展開して `sirius-app.exe` を起動します。`sirius-shell.exe`、`sirius-cli.exe`、`sirius-mcp.exe` は同じフォルダーに置いてください。どちらの版も同じ Windows アカウントのプロファイルを使います。
2. 任意のパネルで **… → 新しいグループ** を選択します。タイトルをクリックして名前を変更します。アイコンを挿入位置の線までドラッグすると並べ替えができ、タイトルバーをドラッグするとパネルが移動します。
3. **Ctrl + Alt + W** を押して **ワークスペース** を開きます。テンプレートからワークスペースを作成し、**Ctrl + Alt + 右矢印** で順に切り替えてみましょう。

アップグレード前に **設定 → レイアウトとバックアップ → スナップショットのエクスポート** で完全なスナップショットを書き出してください。保存完了を確認したら、システムトレイからアプリを終了します。プロファイルの保存先は `%LOCALAPPDATA%\SiriusWorkspace` です。スナップショットには個人のファイルパスやカードの本文が含まれるため、公開の不具合報告には添付しないでください。

## 機能別ガイド

| 目的 | ガイド |
| --- | --- |
| インストール、更新、Windows アイコンの復元 | [スタートガイド](docs/ja/guide.md) |
| 拡張子による分類、並べ替え、アイコンの固定 | [パネル、アイコン、分類ルール](docs/ja/features/panels.md) |
| パネルの共有、タスク管理、ワークスペースの横断検索 | [ワークスペースと検索](docs/ja/features/workspaces.md) |
| パネルの整列、色の調整、別の画面にあるパネルの呼び戻し | [レイアウトと外観](docs/ja/features/layout.md) |
| 編集の取り消し、レイアウトの保存、プロファイルの復元 | [バックアップと復元](docs/ja/features/recovery.md) |
| ファイルの移動、ワークスペース切り替え時のプロジェクト起動確認 | [ファイルの移動とワークフロー](docs/ja/features/workflows.md) |

**Ctrl + Alt + F** で検索し、**Ctrl + Alt + スペース** でパネルの表示と非表示を切り替えます。アプリが応答しない場合は、スタートメニューの **Windows デスクトップアイコンの復元** を選ぶか、プログラムのフォルダーで `sirius-shell.exe --recover` を実行してください。

## ソースから実行する

Windows 11 x64 に、Rust の MSVC ツールチェーン、Visual Studio の C++ デスクトップ開発ツール、Windows SDK を用意します。リポジトリのルートで PowerShell を開き、4 つの実行ファイルをまとめてビルドします。

```powershell
cargo build --locked --release -p sirius-app -p sirius-shell -p sirius-cli -p sirius-mcp
```

`target\release\sirius-app.exe` を起動すると、現在の Windows アカウントのプロファイルが使われます。ツールチェーンの指定バージョンは [rust-toolchain.toml](rust-toolchain.toml) を参照してください。ドキュメントへの相対リンクはソースリポジトリ内のファイルを指します。

## ライセンス

Sirius Workspace は [MIT ライセンス](LICENSE) で公開されています。
