# Erste Schritte

[English](../guide.md) · [简体中文](../zh-CN/guide.md) · [繁體中文](../zh-TW/guide.md) · [日本語](../ja/guide.md) · [Français](../fr/guide.md) · **Deutsch** · [Español](../es/guide.md) · [العربية](../ar/guide.md)

[Dokumentation](README.md)

Sirius läuft unter Windows 11 x64. Mit **…** öffnest du das Menü eines Bereichs.

Sirius übernimmt die Windows-Anzeigesprache und verwendet sonst Englisch. Unter **Einstellungen → Präferenzen und System → Sprache** stehen acht Sprachen zur Auswahl.

## Eine Variante auswählen

| Variante | Vorgehen |
| --- | --- |
| Installation | Führe das Installationsprogramm aus. Es installiert Sirius für dein Windows-Konto unter `%LOCALAPPDATA%\Programs\Sirius Workspace` und erstellt im Startmenü Verknüpfungen für die App und die Wiederherstellung der Desktopsymbole. Bei einer Neuinstallation aktiviert es das Desktop-Kontextmenü. |
| Portabel | Entpacke das gesamte ZIP-Archiv in einen festen Ordner und starte dort `sirius-app.exe`. Lass das Shell-Hilfsprogramm und die ausführbaren Dateien für CLI und MCP im selben Ordner wie die App. |
| Quellcode | Unter [Aus dem Quellcode starten](../../README.de.md#aus-dem-quellcode-starten) erfährst du, wie du die vier Programme erstellst. |

Alle Varianten verwenden dasselbe Profil unter `%LOCALAPPDATA%\SiriusWorkspace`. Beim Wechsel bleiben deine Einstellungen erhalten. Beende die laufende Instanz, bevor du eine andere startest.

## Erster Start

Sirius durchsucht den persönlichen und den öffentlichen Desktop-Ordner, auch wenn Windows diese umgeleitet hat. Standardmäßig übernimmt Sirius die Anzeige der Desktopsymbole. Bevor es die Windows-Symbole ausblendet, wartet es, bis die Suche abgeschlossen ist, die benötigten Bereiche sichtbar sind und das Symbol im Infobereich, der Tastaturkurzbefehl sowie das Hilfsprogramm zur Wiederherstellung verfügbar sind. Die Bereiche zeigen Dateien und Ordner an. Windows blendet dabei auch Systemsymbole wie den Papierkorb aus.

1. Klicke im Infobereich mit der rechten Maustaste auf das Sirius-Symbol und öffne **Einstellungen → Präferenzen und System**. Prüfe dort den Status. Deaktiviere **Automatische Übernahme**, um die Windows-Symbole neben den Bereichen zu behalten. Mit **Jetzt übernehmen…** gilt die Übernahme nur für diese Sitzung.
2. Wähle **… → Neue Gruppe**. Klicke auf den Titel, gib einen Namen ein und bestätige mit **Eingabe**. Ziehe ein Symbol in die Gruppe. Die Datei bleibt im ursprünglichen Ordner.
3. Klicke auf das Symbol im Infobereich, um die Bereiche ein- oder auszublenden. Mit der rechten Maustaste öffnest du das Menü für Einstellungen, Arbeitsbereichswechsel und Beenden.

Siehst du die Symbole doppelt, prüfe den Status unter **Präferenzen und System**. Blende ausgeblendete Bereiche mit Desktop-Elementen wieder ein. Drücke in einem Bereich **F5**, um die Ordner neu einzulesen. Belegt ein anderes Programm den Kurzbefehl zur Wiederherstellung, behält Windows die bisherige Sichtbarkeit der Symbole bei.

## Globale Tastenkombinationen

| Tastenkombination | Funktion |
| --- | --- |
| **Strg + Alt + Leertaste** | Alle Bereiche vorübergehend aus- oder einblenden. |
| **Strg + Alt + W** | Das Menü für Arbeitsbereiche öffnen. |
| **Strg + Alt + Pfeil rechts** | Zum nächsten Arbeitsbereich wechseln. |
| **Strg + Alt + F** | Alle Arbeitsbereiche durchsuchen. |
| **Strg + Alt + R** | Windows-Desktopsymbole ein- oder ausblenden. Die Sichtbarkeit der Bereiche und die Starteinstellungen bleiben unverändert. |

Ist eine Tastenkombination belegt, nutze das Menü im Infobereich. Unter **Einstellungen → Präferenzen und System** kannst du **Bei der Anmeldung starten** aktivieren. Über **Desktop-Kontextmenü** schaltest du die Desktopbefehle ein oder aus. Im klassischen Modus findest du sie per Rechtsklick auf eine freie Stelle des Desktops unter **Weitere Optionen anzeigen**.

## Windows-Desktopsymbole wiederherstellen

Hat Sirius die Windows-Symbole ausgeblendet, drücke **Strg + Alt + R**, um sie einzublenden. Drücke die Tastenkombination erneut, um sie wieder auszublenden. Dafür müssen alle Desktopelemente in sichtbaren Bereichen zugänglich und die Wiederherstellungswerkzeuge verfügbar sein.

Wähle im Infobereich **Windows-Symbole wiederherstellen und automatische Übernahme deaktivieren**, um den vorherigen Zustand wiederherzustellen. Zuvor ausgeblendete Symbole bleiben ausgeblendet. Beim normalen Beenden stellt Sirius den vorherigen Zustand wieder her und behält deine Starteinstellung bei.

Falls das Hauptfenster oder das Symbol im Infobereich nicht mehr reagiert, wähle im Startmenü **Windows-Desktopsymbole wiederherstellen**. Alternativ führe in PowerShell im Programmordner folgenden Befehl aus.

```powershell
.\sirius-shell.exe --recover
```

Wenn Explorer gerade neu startet, warte, bis der Desktop wieder sichtbar ist, und versuche es erneut. Kann Sirius den ursprünglichen Zustand nicht auslesen, klicke mit der rechten Maustaste auf den Desktop und wähle **Ansicht → Desktopsymbole anzeigen**.

## Aktualisieren oder entfernen

- **Aktualisieren.** [Exportiere eine vollständige Momentaufnahme](features/recovery.md#eine-vollständige-momentaufnahme-exportieren). Warte auf die Bestätigung, beende Sirius über den Infobereich und schließe verbundene Clients. Führe das neue Installationsprogramm aus oder entpacke das neue ZIP-Archiv in einen eigenen Ordner. Ältere Versionen können ein neueres Profil unter Umständen nicht lesen. Bewahre die vorherige Momentaufnahme auf.
- **Unterbrochene Installation.** Warte, bis das Installationsprogramm beendet ist. Lass Sicherungsdateien und `.sirius-setup-pending` an ihrem Ort. Starte dasselbe Installationsprogramm erneut, damit es den vorherigen Zustand wiederherstellen kann. Bewahre die Sicherungen auf, falls es extern geänderte Dateien meldet.
- **Installierte Version.** Beende Sirius und deinstalliere es in Windows unter **Einstellungen → Apps → Installierte Apps**. Desktopdateien, Einstellungen, Layouts und Sicherungen bleiben erhalten.
- **Portable Version.** Deaktiviere vor dem Beenden das Desktopmenü und den Start bei der Anmeldung. Stelle die Windows-Symbole wieder her, bevor du den Programmordner entfernst.

Als Nächstes kannst du [Symbole mit Regeln ordnen](features/panels.md) oder [einen zweiten Arbeitsbereich einrichten](features/workspaces.md).
