# Architektur

[English](../../architecture/README.md) · [简体中文](../../zh-CN/architecture/README.md) · [繁體中文](../../zh-TW/architecture/README.md) · [日本語](../../ja/architecture/README.md) · [Français](../../fr/architecture/README.md) · **Deutsch** · [Español](../../es/architecture/README.md) · [العربية](../../ar/architecture/README.md)

[Dokumentation](../README.md)

Der Win32-Oberflächenthread in `sirius-app` verwaltet den Zustand der Arbeitsbereiche. Jeder Bereich zeigt eine Ansicht dieses Zustands und des aktuellen Verzeichnisindexes. Wenn du ein Symbol zwischen Gruppen verschiebst, ändern sich seine gespeicherte Zuordnung und die Anzeigereihenfolge. Für das Verschieben der Datei selbst, die Sichtbarkeit der Desktopsymbole im Explorer und das Speichern des Arbeitsbereichs gibt es jeweils eigene Wiederherstellungsverfahren.

```mermaid
flowchart TB
    C["CLI- und MCP-Clients"] -->|Benannte Pipe| A["sirius-app"]
    I["Verzeichnisindex"] -->|Verzeichnisstände| A
    A -->|Bereichsansichten| R["Renderer"]
    A -->|Startet Hilfsprozesse| H["sirius-shell"]
    A <-->|Laden und Speichern| S["Profilspeicher"]
```

## Prozesse und Einstiegspunkte

| Programm | Aufgabe |
| --- | --- |
| [sirius-app.exe](../../../crates/sirius-app/src/main.rs) | Verwaltet die Sitzung, die Fenster der Bereiche und die Nachrichtenschleife. Verarbeitet Befehle aus dem Infobereich, Tastenkombinationen, Einstellungen und Steuerungsanfragen. |
| [sirius-shell.exe](../../../crates/sirius-shell/src/lib.rs) | Führt Shell-Erweiterungen für Bilder und Kontextmenüs außerhalb des Oberflächenprozesses aus. Eigene Instanzen überwachen die App oder stellen die Desktopsymbole des Explorers wieder her. |
| [sirius-cli.exe](../../../crates/sirius-cli/src/main.rs) und [sirius-mcp.exe](../../../crates/sirius-mcp/src/main.rs) | Übersetzen CLI- und MCP-Aufrufe in Anfragen an die laufende App. Beide nutzen den Werkzeugkatalog und das Protokoll für benannte Pipes aus [sirius-ipc](../../../crates/sirius-ipc/src/lib.rs). |
| [sirius-setup.exe](../../../crates/sirius-setup/src/main.rs) | Installiert die vier Programme für das aktuelle Benutzerkonto. [sirius-menu](../../../crates/sirius-menu/src/lib.rs) verwaltet die Befehle für den Desktophintergrund und den Start bei der Anmeldung. Das [moderne Menü](../../../packaging/modern/README.de.md) benötigt zusätzlich eine DLL und ein MSIX-Paket. |

Die [Fensterprozedur](../../../crates/sirius-app/src/win.rs) reiht Anwendungsereignisse zur Verarbeitung in der äußeren Nachrichtenschleife ein. So entstehen selbst bei verschachtelten Nachrichtenschleifen in Dialogen oder Shell-Aufrufen keine zwei gleichzeitigen veränderlichen Referenzen auf den Anwendungszustand. [Hintergrundthreads](../../../crates/sirius-app/src/jobs.rs) geben ihre Ergebnisse über einen Kanal zurück. Ein eigener Schreibthread speichert Profilversionen nacheinander. Manuelle Importe und Exporte laufen unabhängig davon.

## Vom Verzeichniseintrag zur Gruppe

1. [sirius-index](../../../crates/sirius-index/src/lib.rs) fragt bei Windows den persönlichen und den öffentlichen Desktopordner ab, einschließlich umgeleiteter Pfade. Es überwacht die Verzeichnisse und liest deren direkte Einträge blockweise ein. Bis zum letzten Block behält die App die vorherige vollständige Liste. Ergebnisse veralteter Verzeichnisüberwachungen oder Arbeitsbereichsscans verwirft sie.
2. [`classify`](../../../crates/sirius-app/src/model.rs) berücksichtigt zuerst manuelle Zuordnungen. Für die übrigen Desktopeinträge folgen [Benutzerregeln](../../../crates/sirius-index/src/rules.rs), integrierte Kategorien und zuletzt der Posteingang. Ein Ordnerbereich zeigt unabhängig davon sein Verzeichnis an. Die [globale Suche](../../../crates/sirius-app/src/search.rs) erfasst auch Bereichstitel, Kartentexte und Dateinamen über alle Arbeitsbereiche hinweg, ohne Dateiinhalte zu lesen.
3. Die [Sortierlogik](../../../crates/sirius-app/src/model/placement.rs) ordnet die ermittelten Zeilen. `Workspace.pins` speichert die manuelle Gruppenzuordnung. `Panel.top` markiert die oben angehefteten Einträge und `Panel.order` hält die manuelle Reihenfolge fest. Heftest du ein automatisch einsortiertes Symbol oben an, bleibt seine Regel wirksam.
4. Beim [Ablegen innerhalb der App](../../../crates/sirius-app/src/input/file_drag.rs) bestimmt die Position beim Loslassen die Zielgruppe und die Einfügestelle. Die App [prüft Ziel und Einträge](../../../crates/sirius-app/src/pins.rs), bevor sie die Änderung übernimmt. Übergibt Sirius den Ziehvorgang an eine andere Anwendung, läuft er über Windows OLE und kann Dateien auf dem Datenträger verändern.

Sind die Seriennummer des Volumes und die Datei-ID verfügbar, kann Sirius die referenzierte Datei von einem Ersatz unter demselben Pfad unterscheiden. Um einer Umbenennung zu folgen, braucht Sirius einen vollständigen Index und eine eindeutige Übereinstimmung. Mehrere Hardlinks können diese Zuordnung verhindern. Ohne stabile ID prüft Sirius den gespeicherten Pfad und die Metadaten.

## Wie Sirius Änderungen übernimmt

[`Session`](../../../crates/sirius-app/src/model.rs) enthält das aktuelle Arbeitsbereichsdokument, den Rückgängig-Verlauf und die Bestätigungen für Steuerungsanfragen. Der aktive Arbeitsbereich belegt die Felder auf der obersten Ebene des Dokuments. Die [anderen Arbeitsbereiche](../../../crates/sirius-app/src/spaces.rs) liegen in `spaces.others`. Die Darstellungseinstellungen gelten für das gesamte Dokument.

Für jede Änderung, die du rückgängig machen kannst, erstellt Sirius zunächst eine Kopie des aktuellen Dokuments. `Session::commit` prüft, ob die Ausgangsversion noch aktuell ist, überträgt Definitionen und Zuordnungen geteilter Bereiche und validiert das Ergebnis vor der Freigabe. Positionen, Sichtbarkeit und Regeln bleiben je Arbeitsbereich getrennt. Steht eine geteilte Zuordnung im Konflikt mit einer privaten Zuordnung in einem anderen Arbeitsbereich, schlägt die gesamte Änderung fehl.

Die App erhöht die Revisionsnummer, stellt einen Speicherauftrag in die Warteschlange und aktualisiert die betroffenen Ansichten. Beim Rückgängigmachen stellt sie die vorherige Dokumentversion für alle Arbeitsbereiche wieder her und behält bereits vergebene IDs bei. Wenn du Aufgaben abhakst, aktualisiert Sirius die passenden Einträge im Rückgängig-Verlauf. So bleibt der Fortschritt auch nach dem Zurücksetzen des Layouts erhalten. Nach einem überprüften Dateiverschiebevorgang aktualisiert Sirius die Verweise im gesamten Verlauf entsprechend.

## Bildschirme, Darstellung und Eingabe

[sirius-platform](../../../crates/sirius-platform/src/sampling.rs) ordnet den physischen Bildschirmen die nutzbaren Windows-Arbeitsflächen zu. [sirius-core](../../../crates/sirius-core/src/display.rs) fasst gespiegelte Bildschirme zusammen und bildet aus den Bildschirmidentitäten und den Spiegelungsbeziehungen einen Layoutschlüssel. Wenn du dieselben Bildschirme neu anordnest oder ihre Bildwiederholraten änderst, bleibt der Schlüssel erhalten.

Eine Änderung der Bildschirmkonfiguration bricht den aktuellen Ziehvorgang ab. [`TopologyGuard`](../../../crates/sirius-core/src/guard.rs) setzt das Speichern der Fenstergeometrie aus, bis zwei übereinstimmende Messungen vorliegen. Schlägt die Abfrage fehl, können vorläufige Arbeitsflächen Fenster wieder erreichbar machen, während das gespeicherte Layout erhalten bleibt. Die [Layoutprojektion](../../../crates/sirius-core/src/layout.rs) nutzt DPI, Arbeitsflächen und Randanker zur Positionierung der Bereiche. Die Zuordnung zu getrennten Bildschirmen bleibt bestehen.

Jedes Bildschirmprofil speichert bis zu fünf frühere Layouts. Eine [benannte Momentaufnahme des Layouts](../../../crates/sirius-app/src/control/dispatch.rs) gehört zu einem Arbeitsbereich. Beim Wiederherstellen übernimmt Sirius Position, Größe und Sichtbarkeit für passende, nicht gesperrte Bereiche auf angeschlossenen Bildschirmen. Inhalte und Dateizuordnungen bleiben erhalten.

Jeder Bereich hat ein eigenes Fenster. [sirius-render](../../../crates/sirius-render/src/backend.rs) verwendet für GPU- und Software-Rendering denselben Direct2D-Zeichenvorgang. Auswahl und Bildlaufposition liegen außerhalb des Renderers. Nach einem Geräte-Reset kann er deshalb die Grafikressourcen neu aufbauen, ohne die Ansicht zurückzusetzen. Die [Trefferprüfung](../../../crates/sirius-app/src/panel/submitted.rs) nutzt das zuletzt zur Anzeige übergebene Bild. So wählt ein Klick keine andere Datei aus, während eine Bildlauf- oder Indexänderung noch auf die Darstellung wartet.

## Lokale Steuerung

Die [Anfrageverarbeitung](../../../crates/sirius-app/src/control.rs) prüft die Berechtigungen bei jeder Anfrage. Der Zugriff ist anfangs deaktiviert. Andere Prozesse derselben Windows-Anmeldesitzung können die erteilten Berechtigungen nutzen. [Schaltflächen auf Karten](../../../crates/sirius-render/src/widget.rs) verweisen auf Aktions-IDs, die die App in der lokalen Liste genehmigter Aktionen nachschlägt.

Sirius speichert die [lokalen Zugriffseinstellungen](../../../crates/sirius-app/src/control/access.rs) getrennt von Momentaufnahmen und dem Verlauf der Rückgängig-Funktion. Dazu gehören L0, die unabhängigen Schalter L1 bis L3, Ordnerfreigaben und unter L4 registrierte Aktionen. Bei erneuter Verwendung prüft Sirius, ob die Ordneridentität oder der Fingerabdruck der ausführbaren Datei mit dem gespeicherten Wert übereinstimmt. Zugriffstoken, Ereigniszuweisungen und Bestätigungen gelten nur für die laufende Sitzung. Jede Dateiverschiebung und jeder Programmstart erfordern eine lokale Bestätigung.

Schreibanfragen für Arbeitsbereiche enthalten `expected_revision` und `operation_id`. Für eine identische Anfrage kann die App eine noch gespeicherte Bestätigung erneut zurückgeben. Verwendest du dieselbe ID für eine andere Anfrage, lehnt die App sie ab. [Symboloperationen](../../../crates/sirius-app/src/control/items.rs) prüfen zusätzlich die Indexgeneration, weil Dateien sich zwischen zwei Änderungen des Arbeitsbereichs ändern können. Die App meldet einen Schreibvorgang erst nach Bestätigung durch den Speicherthread als erfolgreich. Das Zeitlimit des Clients kann nach der Weiterleitung ablaufen. Prüfe vor einem erneuten Versuch die Revision und den Verlauf. Siehe [CLI und MCP](../cli-mcp.md).

## Speicherung und Wiederherstellung

Das Profil liegt unter `%LOCALAPPDATA%\SiriusWorkspace`. [sirius-storage](../../../crates/sirius-storage/src/lib.rs) hält von der Wiederherstellung des Desktops bis zum letzten Speichervorgang eine exklusive Sperre für das Profil.

| Zustand | Speicherung und Wiederherstellung |
| --- | --- |
| Sitzung · `workspaces/default.json` | Der Schreibthread bewahrt eine geprüfte Vorgängerversion in `history/` auf, schreibt eine temporäre Datei vollständig auf den Datenträger, prüft sie und [benennt sie im selben Verzeichnis um](../../../crates/sirius-storage/src/atomic.rs). Beim Start kann Sirius eine geprüfte Version aus dem Verlauf wiederherstellen. Noch nicht übernommene temporäre Dateien ignoriert es. Bei einer Unterbrechung können Änderungen in der Warteschlange im Arbeitsspeicher verloren gehen. |
| Exportierte Arbeitsbereiche | Eine vollständige Momentaufnahme enthält alle Arbeitsbereiche und lässt den Rückgängig-Verlauf sowie die Bestätigungen für Steuerungsanfragen aus. Beim Export eines einzelnen Arbeitsbereichs entfallen auch die anderen Arbeitsbereiche und die Freigabebeziehungen. Exporte können lokale Pfade enthalten. Eine Prüfsumme erkennt Beschädigungen, gibt aber keinen Aufschluss darüber, wer die Datei erstellt hat. |
| Sichtbarkeit der Explorer-Symbole · `recovery/` | Vor der [Übernahme des Desktops](../../../crates/sirius-app/src/takeover.rs) prüft die App, ob die Bereiche die Desktopeinträge abdecken und die Wiederherstellungsfunktionen bereitstehen. Vor dem Ausblenden der Symbole müssen ein [Überwachungsprozess und zwei Wiederherstellungseinträge](../../../crates/sirius-shell/src/desktop.rs) bereit sein. Beim normalen Beenden stellt die App den Ausgangszustand wieder her. Bei einem unerwarteten Ende kann das Hilfsprogramm ihn eigenständig wiederherstellen. |
| Verschobene Dateien · `moves/` | [sirius-automation](../../../crates/sirius-automation/src/lib.rs) verlangt eine lokale Bestätigung und überprüft erneut die freigegebenen Verzeichnisse und Dateien. Innerhalb eines Volumes benennt es die Datei um. Zwischen Volumes kopiert es die Datei und überprüft das Ziel, bevor es die Quelle entfernt. Das Verschiebeprotokoll nutzt die Windows-DPAPI für das aktuelle Benutzerkonto. |

Dateiverschiebung und Profilspeicherung werden getrennt abgeschlossen. Wird Sirius dazwischen beendet, prüft die [Reparatur von Verweisen](../../../crates/sirius-automation/src/repair.rs) die Protokolle abgeschlossener Verschiebungen, die aktuellen Freigaben und die Dateiidentitäten. Sie aktualisiert passende Verweise, ohne die Dateien erneut zu verschieben. Das Rückgängigmachen von Änderungen am Arbeitsbereich kann Dateien nicht zurückverschieben.
