# Sicherungen und Wiederherstellung

[Englisch](../../features/recovery.md) · [Chinesisch (vereinfacht)](../../zh-CN/features/recovery.md) · [Chinesisch (traditionell)](../../zh-TW/features/recovery.md) · [Japanisch](../../ja/features/recovery.md) · [Französisch](../../fr/features/recovery.md) · **Deutsch** · [Spanisch](../../es/features/recovery.md) · [Arabisch](../../ar/features/recovery.md)

[Dokumentation](../README.md)

Wähle die kleinste Änderung, die dein Problem löst. Möchtest du nur die Windows-Desktopsymbole zurückholen, [stelle die Sichtbarkeit der Symbole wieder her](../guide.md#windows-desktopsymbole-wiederherstellen). Hast du einen Monitor getrennt, [hole zuerst seine Bereiche zurück](layout.md#einen-bereich-nach-einem-bildschirmwechsel-finden), bevor du das Layout ersetzt.

| Ziel | Funktion | Umfang |
| --- | --- | --- |
| Letzte Bearbeitung rückgängig machen | **Strg + Z** oder **Letzte Änderung rückgängig machen** | Die letzte Änderung, die sich rückgängig machen lässt, auch in einem anderen Arbeitsbereich |
| Mehrere Änderungen an der Anordnung zurücknehmen | **Layout und Sicherungen → Früheres Layout wiederherstellen** | Position, Größe und Sichtbarkeit für diese Bildschirmkonfiguration, bis zu fünf frühere Layouts |
| Ein Layout zur späteren Verwendung speichern | **Steuerung und Automatisierung → Benannte Layouts für diesen Arbeitsbereich** | Bis zu 16 benannte Layouts pro Arbeitsbereich |
| Einen Arbeitsbereich kopieren | **Arbeitsbereiche → Aktuellen Arbeitsbereich exportieren** | Eine Datei, die sich als neuer Arbeitsbereich hinzufügen lässt |
| Vor einem Update sichern | **Layout und Sicherungen → Momentaufnahme exportieren** | Alle Arbeitsbereiche, Bereiche, Regeln, Monitorzuordnungen, Layouts und Einstellungen der Arbeitsbereiche |

**Keine dieser Funktionen sichert Desktopdateien oder macht Dateiverschiebungen rückgängig.** Sichere deine Dateien separat. Wurde ein Vorgang abgebrochen, lies den Abschnitt über [unterbrochene Dateiverschiebungen](workflows.md#eine-unterbrochene-verschiebung-fortsetzen).

## Ein Layout wiederherstellen

Mit **Strg + Z** in einem Bereich machst du die letzten Änderungen rückgängig. Sirius speichert normalerweise bis zu 16 Bearbeitungen. Bei großen Profilen können es weniger sein, besonders nach einem Neustart. Um eine frühere Anordnung wiederherzustellen und die Inhalte der Bereiche beizubehalten, entsperre das Layout und wähle **Einstellungen → Layout und Sicherungen → Früheres Layout wiederherstellen**.

Für ein Layout, das du öfter verwenden möchtest, öffne **Steuerung und Automatisierung** über das Symbol im Infobereich. Wähle unter **Benannte Layouts für diesen Arbeitsbereich** die Option **Aktuelles Layout speichern** und gib einen Namen wie `Presenting` ein. Der externe Zugriff kann deaktiviert bleiben.

Mit **Layout wiederherstellen** stellst du Position, Größe und Sichtbarkeit der dafür infrage kommenden Bereiche auf den aktuellen Bildschirmen wieder her. Gesperrte Bereiche und Bereiche auf getrennten Bildschirmen bleiben unverändert. **Momentaufnahme löschen** entfernt nur das ausgewählte benannte Layout. Du kannst das Löschen rückgängig machen.

## Einen Arbeitsbereich übertragen

1. Drücke im ursprünglichen Arbeitsbereich **Strg + Alt + W** und wähle **Aktuellen Arbeitsbereich exportieren**. Wähle einen Ordner für `Workspace-<timestamp>.json`.
2. Wähle am Ziel im selben Menü **Als neuen Arbeitsbereich importieren**. Wähle die Datei aus und vergib einen eindeutigen Namen. Vorhandene Arbeitsbereiche bleiben erhalten.
3. Prüfe die zugeordneten Ordner und externen Verweise. Der Export enthält Pfade und lässt die Verknüpfungen zu gemeinsam genutzten Bereichen in anderen Arbeitsbereichen weg. Haben sich Pfade geändert, [stelle die Verweise wieder her](panels.md#ein-element-suchen-oder-einen-verweis-reparieren).

## Eine vollständige Momentaufnahme exportieren

1. Öffne **Einstellungen → Layout und Sicherungen**.
2. Wähle **Momentaufnahme speichern** für den lokalen Ordner `snapshots` oder **Momentaufnahme exportieren**, um den Speicherort für `Sirius-<timestamp>.json` selbst festzulegen.
3. Warte vor dem Beenden auf die Meldung **Momentaufnahme gespeichert**. Es kann immer nur ein Vorgang mit Momentaufnahmen gleichzeitig laufen. Die Datei enthält den Stand zu Beginn des Exports.

Zur Wiederherstellung wählst du **Momentaufnahme importieren** und prüfst die Angaben im Bestätigungsdialog. **Ein vollständiger Import ersetzt alle aktuellen Arbeitsbereiche.** Importiere nur vertrauenswürdige Dateien, da Sirius die darin genannten Verzeichnisse liest. Die Layoutänderung lässt sich rückgängig machen. Die Ereigniszuweisungen für die laufende Sitzung werden gelöscht und müssen neu eingerichtet werden. Die Einstellung zur automatischen Desktopübernahme bleibt unverändert.

Momentaufnahmen enthalten weder den Verlauf für die Rückgängig-Funktion noch Client-Anmeldedaten oder Berechtigungen für die Automatisierung. Dateien aus dem Sitzungsverlauf und Workflow-Vorlagen lassen sich nicht als Momentaufnahmen von Arbeitsbereichen importieren.

## Wenn das Speichern oder Starten fehlschlägt

Dein Profil liegt unter `%LOCALAPPDATA%\SiriusWorkspace`.

| Speicherort | Inhalt |
| --- | --- |
| `workspaces\default.json` | Aktuelle Sitzung |
| `history\` | Frühere gespeicherte Sitzungen für die automatische Wiederherstellung |
| `snapshots\` | Lokal gespeicherte vollständige Momentaufnahmen |
| `recovery\` | Wiederherstellungsprotokolle und Kopien beschädigter Daten |
| `moves\` | Protokolle der Dateiverschiebungen |
| `logs\` | Diagnoseprotokolle |

Schlägt das Speichern fehl, prüfe den freien Speicherplatz und exportiere eine Momentaufnahme an einen anderen Ort, solange Sirius noch geöffnet ist. Beim Start prüft Sirius die gespeicherte Sitzung und den Verlauf. Lässt sich keine Sitzung laden, wähle bei der entsprechenden Aufforderung eine vertrauenswürdige exportierte Momentaufnahme. Halte Profildateien, Momentaufnahmen und Protokolle privat. Sie können Pfade, Namen von Bereichen oder Karteninhalte enthalten.
