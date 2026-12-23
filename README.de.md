# Sirius Workspace 2.7.1.26

[English](README.md) · [简体中文](README.zh-CN.md) · [繁體中文](README.zh-TW.md) · [日本語](README.ja.md) · [Français](README.fr.md) · **Deutsch** · [Español](README.es.md) · [العربية](README.ar.md)

[Dokumentation](docs/de/README.md) · [Architektur](docs/de/architecture/README.md) · [CLI und MCP](docs/de/cli-mcp.md)

Mit Sirius Workspace ordnest du die Symbole auf deinem Windows-11-Desktop (x64) in Bereichen an. Jeder Arbeitsbereich hat sein eigenes Layout. So kannst du Projektdateien nur bei der Arbeit anzeigen und eine Gruppe mit häufig genutzten Werkzeugen in allen Arbeitsbereichen teilen. Beim Gruppieren, Sortieren und Anheften bleiben die Dateien an ihrem Speicherort.

> **Desktopsymbole** · Beim ersten Start versucht Sirius, die Windows-Desktopsymbole auszublenden und Dateien und Ordner in eigenen Bereichen anzuzeigen. Dabei blendet Windows auch Systemsymbole wie den Papierkorb aus. Mit **Strg + Alt + R** blendest du die Windows-Symbole für diese Sitzung ein oder aus. Die automatische Übernahme beim Start kannst du im Menü des Sirius-Symbols im Infobereich deaktivieren.

## Erste Schritte

Lade das Installationsprogramm oder die portable ZIP-Datei von [GitHub Releases](https://github.com/nullutz/Sirius/releases/latest) herunter. Sirius übernimmt die Windows-Anzeigesprache und verwendet sonst Englisch. Unter **Einstellungen → Präferenzen und System → Sprache** stehen acht Sprachen zur Auswahl.

1. Führe das Installationsprogramm aus oder entpacke die vollständige ZIP-Datei und öffne `sirius-app.exe`. Lass `sirius-shell.exe`, `sirius-cli.exe` und `sirius-mcp.exe` im selben Ordner. Beide Varianten verwenden dasselbe Profil deines Windows-Kontos.
2. Wähle in einem Bereich **… → Neue Gruppe**. Klicke zum Umbenennen auf den Titel. Ziehe Symbole an die Einfügemarke oder verschiebe den ganzen Bereich über die Titelleiste.
3. Öffne mit **Strg + Alt + W** das Menü **Arbeitsbereiche**. Erstelle einen Arbeitsbereich aus einer Vorlage und wechsle mit **Strg + Alt + Pfeil rechts** zum nächsten.

Exportiere vor dem Aktualisieren unter **Einstellungen → Layout und Sicherungen → Momentaufnahme exportieren** eine vollständige Momentaufnahme. Warte auf die Bestätigung und beende Sirius über den Infobereich. Das Profil liegt unter `%LOCALAPPDATA%\SiriusWorkspace`. Momentaufnahmen können private Pfade und Karteninhalte enthalten. Veröffentliche sie daher nicht in Fehlerberichten.

## Funktionen im Überblick

| Vorhaben | Anleitung |
| --- | --- |
| Sirius installieren, aktualisieren oder Windows-Symbole wiederherstellen | [Erste Schritte](docs/de/guide.md) |
| Nach Dateiendung gruppieren, Symbole sortieren oder anheften | [Bereiche, Symbole und Regeln](docs/de/features/panels.md) |
| Bereiche teilen, Aufgaben verwalten oder über mehrere Arbeitsbereiche hinweg suchen | [Arbeitsbereiche und Suche](docs/de/features/workspaces.md) |
| Bereiche ausrichten, Farben anpassen oder Bereiche von einem anderen Bildschirm zurückholen | [Layout und Darstellung](docs/de/features/layout.md) |
| Änderungen rückgängig machen, ein Layout speichern oder ein Profil wiederherstellen | [Sicherungen und Wiederherstellung](docs/de/features/recovery.md) |
| Dateien auf dem Datenträger verschieben oder beim Wechsel des Arbeitsbereichs ein Projekt öffnen | [Dateiverschiebungen und Workflows](docs/de/features/workflows.md) |

Mit **Strg + Alt + F** öffnest du die Suche, mit **Strg + Alt + Leertaste** blendest du die Bereiche ein oder aus. Reagiert Sirius nicht mehr, wähle **Windows-Desktopsymbole wiederherstellen** im Startmenü oder führe im Programmordner `sirius-shell.exe --recover` aus.

## Aus dem Quellcode starten

Du benötigst Windows 11 x64, die MSVC-Toolchain für Rust, die C++-Desktoptools von Visual Studio und das Windows SDK. Öffne PowerShell im Stammverzeichnis des Repositorys und erstelle alle vier Programme zusammen.

```powershell
cargo build --locked --release -p sirius-app -p sirius-shell -p sirius-cli -p sirius-mcp
```

Beim Start verwendet `target\release\sirius-app.exe` das Profil deines Windows-Kontos. Die Toolchain-Version ist in [rust-toolchain.toml](rust-toolchain.toml) festgelegt. Relative Links zur Dokumentation beziehen sich auf das Quellcode-Repository.

## Lizenz

Sirius Workspace steht unter der [MIT-Lizenz](LICENSE).
