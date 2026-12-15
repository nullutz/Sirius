# Dateiverschiebungen und Workflows

[English](../../features/workflows.md) · [简体中文](../../zh-CN/features/workflows.md) · [繁體中文](../../zh-TW/features/workflows.md) · [日本語](../../ja/features/workflows.md) · [Français](../../fr/features/workflows.md) · **Deutsch** · [Español](../../es/features/workflows.md) · [العربية](../../ar/features/workflows.md)

[Dokumentation](../README.md)

Öffne **Steuerung und Automatisierung** über das Symbol im Infobereich oder die Einstellungen. Auch bei deaktiviertem CLI- und MCP-Zugriff kannst du Ordner für lokale Vorgänge freigeben und Aktionen registrieren. Sirius behält diese Einstellungen nach einem Neustart bei. Ereigniszuweisungen gelten nur für die laufende Sitzung.

Wenn du L0 ausschaltest oder alle Berechtigungen widerrufst, löscht Sirius die Ordnerfreigaben und registrierten Aktionen. Du kannst sie auch einzeln widerrufen.

## Dateien auf dem Datenträger verschieben

**Wenn du ein Symbol in eine Gruppe verschiebst, bleibt die Datei an ihrem Speicherort. Bestätigst du eine Dateiverschiebung, ändert sich der Pfad auf dem Datenträger.** Weder das Zurücksetzen des Layouts noch Momentaufnahmen von Arbeitsbereichen verschieben Dateien zurück.

1. Wähle **Ordner für Dateiaktionen → Ordner freigeben**. Erlaube den Zugriff auf Quell- und Zielordner auf lokalen Laufwerken. Stammt die Auswahl aus mehreren Ordnern, gib jeden Quellordner einzeln frei.
2. Wähle in einem Bereich 1–100 reguläre Dateien aus. Öffne per Rechtsklick **Vorschau für Dateiverschiebungen**. Sirius muss die Identität jeder Datei überprüfen können. Ordner, Links, Offlineplatzhalter und Netzwerkpfade sind ausgeschlossen.
3. Wähle einen freigegebenen Zielordner. Lege fest, ob bei einem Namenskonflikt der gesamte Vorgang abgebrochen wird, die betroffenen Dateien übersprungen werden oder die neuen Namen eine Nummer erhalten.
4. Prüfe unter **Dateiverschiebung bestätigen** die Pfade und Namen. Beim Abbrechen bleiben die Dateien unverändert. Kontrolliere nach der Bestätigung die Anzahl der verschobenen und übersprungenen Dateien.

Eine Freigabe gilt für den ursprünglichen Ordner. Wenn du ihn unter demselben Pfad ersetzt, prüfe den neuen Ordner vor der Freigabe.

Sirius aktualisiert die überprüften Verweise nach der Verschiebung. Haben [CLI oder MCP](../cli-mcp.md#dateien-verschieben-oder-anwendungen-starten) die Berechtigung L3, können Clients Vorschauen anfordern, die Dateinamen enthalten. Jede tatsächliche Verschiebung musst du weiterhin auf diesem Computer bestätigen.

## Eine unterbrochene Verschiebung fortsetzen

Ein Vorgang kann anhalten, nachdem bereits einige Dateien verschoben wurden. Prüfe beide Ordner, bevor du einen neuen Vorgang startest.

- **Einige Dateien stehen noch aus.** Prüfe, ob die betroffenen Ordner noch freigegeben sind. Wähle **Unterbrochene Verschiebungen fortsetzen**, wähle den Vorgang aus und prüfe ihn vor dem Fortsetzen.
- **Die Verschiebung ist abgeschlossen, aber ein Verweis zeigt auf den alten Pfad.** Prüfe, ob der ursprüngliche Ordner, alle Zwischenordner und der Zielordner freigegeben sind. Wähle **Angeheftete Verweise auf verschobene Dateien reparieren**. Sirius prüft die Protokolle abgeschlossener Verschiebungen und die Dateiidentitäten. Anschließend aktualisiert es passende Verweise im Profil und im Verlauf der Rückgängig-Funktion. Die Dateien bleiben an ihrem Speicherort.

Wurde der alte Pfad erneut verwendet oder ist die Zuordnung mehrdeutig, lässt Sirius den Verweis unverändert. Prüfe den Speicherort und nutze dann **Datei suchen** für den ungültigen Verweis.

## Ein Projekt bei einem Ereignis öffnen

Sirius kann dir zum Beispiel beim Wechsel in einen Arbeitsbereich für die Entwicklung anbieten, deinen Editor zu öffnen.

1. Wechsle zum gewünschten Arbeitsbereich. Wähle unter **Steuerung und Automatisierung → L4 Zugelassene Aktionen** die Option **Projektstarter registrieren**. Vergib eine ID wie `open_editor`, wähle eine lokale `.exe` und den Projektordner aus. Sirius übergibt den Ordner als Argument. Für eine Anwendung ohne Projekt wählst du **App registrieren**.
2. Prüfe die ausführbare Datei und den Ordner, bevor du den Zugriff erlaubst. Wähle unter **Beim Öffnen dieses Arbeitsbereichs** die Aktion aus. Soll die Aktion beim Abhaken des letzten Eintrags ausgelöst werden, wähle **Beim Abschließen einer Checkliste**.
3. Beim nächsten passenden Ereignis wartet Sirius, bis die Änderung gespeichert ist, und fragt dich vor dem Start um Bestätigung. Wenn du den Arbeitsbereich verlässt, ein Häkchen wieder entfernst oder die Berechtigung für die Aktion widerrufst, kann eine ausstehende Anfrage entfallen.

Um die Zuweisung aufzuheben, wähle beim Ereignis **Keine Aktion**. Registriere eine Anwendung erneut, wenn sich ihre ausführbare Datei ändert. Berechtigte Clients können registrierte Aktionen per ID anfordern. Nur der lokale Benutzer kann den Start bestätigen.

## Workflow-Einstellungen wiederverwenden

Wähle unter **Ablaufvorlagen** die Option **Aktuellen Ablauf als Vorlage speichern**. Die Datei `Sirius-Workflow-<name>.json` enthält die Ereigniszuweisungen und Aktions-IDs. Anwendungspfade, Projektordner und Berechtigungen bleiben auf dem lokalen Computer.

Wechsle in den Zielarbeitsbereich und wähle **Aus anderem Arbeitsbereich kopieren** oder **Vorlagendatei anwenden**. Registriere fehlende Aktionen lokal. Ist eine ID nicht verfügbar, wähle eine andere freigegebene Aktion oder lass das Ereignis ohne Zuweisung. Mit der Bestätigung ersetzt du beide Zuweisungen dieses Arbeitsbereichs und brichst seine ausstehenden Anfragen ab. Das Anwenden einer Vorlage startet keine Anwendung.

Wende nach einem Neustart die Vorlage erneut an oder weise die Aktionen den Ereignissen wieder zu. **Aktuellen Ablauf löschen** entfernt beide Zuweisungen. Registrierte Aktionen und gespeicherte Vorlagen bleiben erhalten.
