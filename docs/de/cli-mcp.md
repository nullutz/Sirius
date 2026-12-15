# CLI und MCP

[English](../cli-mcp.md) · [简体中文](../zh-CN/cli-mcp.md) · [繁體中文](../zh-TW/cli-mcp.md) · [日本語](../ja/cli-mcp.md) · [Français](../fr/cli-mcp.md) · **Deutsch** · [Español](../es/cli-mcp.md) · [العربية](../ar/cli-mcp.md)

[Dokumentation](README.md)

Mit `sirius-cli.exe` steuerst du Sirius aus Skripten. Über `sirius-mcp.exe` verbindest du einen Client für das Model Context Protocol (MCP). Beide verwenden dieselben Werkzeuge. Die laufende Sirius-App prüft Berechtigungen, übernimmt Änderungen und fragt nach, bevor sie Dateien verschiebt oder Anwendungen startet.

## Lokalen Zugriff aktivieren

Starte `sirius-app.exe`. Aktiviere **CLI / MCP** in den Einstellungen und bestätige die Rückfrage. Alternativ kannst du über das Symbol im Infobereich **Steuerung und Automatisierung** öffnen und L0 aktivieren.

**Auch andere Programme in deiner Windows-Anmeldesitzung können die erteilten Berechtigungen nutzen.** Der lokale Zugriff ist standardmäßig ausgeschaltet. Unter **Steuerung und Automatisierung** wählst du L1, L2 und L3 einzeln aus. Keine dieser Freigaben aktiviert weitere Berechtigungen.

Sirius speichert die Einstellung für L0, deine Auswahl für L1 bis L3, freigegebene Ordner und unter L4 registrierte Aktionen auf diesem PC. Einzeln entzogene Berechtigungen bleiben auch nach einem Neustart entzogen. Beim Update von einer Version, die nur L0 gespeichert hat, wird nur diese Einstellung übernommen. Jede Sitzung erhält ein neues Zugriffstoken.

| Stufe | Was der Client darf |
| --- | --- |
| L0 | Bildschirmanordnung, Bereichslayouts, Namen von Arbeitsbereichen und Momentaufnahmen, Karteninhalte, Verlauf und IDs registrierter Aktionen lesen. Für Symbolnamen ist L2 erforderlich. |
| L1 | Karten erstellen und aktualisieren. |
| L2 | Symbolnamen lesen, Gruppierung und Reihenfolge ändern, Bereiche bearbeiten, Arbeitsbereiche und Layout-Momentaufnahmen verwalten, mehrere Befehle zusammen ausführen und Layoutänderungen rückgängig machen. Zum Bearbeiten von Karteninhalten ist weiterhin L1 erforderlich. |
| L3 | Das Verschieben von Dateien zwischen freigegebenen Ordnern in der Vorschau prüfen und anfordern. Die Vorschau kann Dateinamen offenlegen. Vor jedem Verschieben ist eine lokale Bestätigung erforderlich. |
| L4 | Den Start einer lokal registrierten Anwendung oder eines Projektstarters per ID anfordern. Jeder Start muss vor Ort bestätigt werden. |

Warte, bis alle laufenden Vorgänge abgeschlossen sind. Wenn du L0 ausschaltest oder **Zugriff deaktivieren und alle Berechtigungen widerrufen** wählst, löscht Sirius alle gespeicherten Berechtigungen, Ordnerfreigaben und registrierten Aktionen. Das aktuelle Token wird ungültig und die Workflow-Zuordnungen werden entfernt.

## Die CLI verwenden

Öffne PowerShell im Ordner mit `sirius-app.exe`. Die ersten beiden Befehle funktionieren offline. Die übrigen benötigen L0.

```powershell
.\sirius-cli.exe tools
.\sirius-cli.exe schema move_desktop_items
.\sirius-cli.exe get_topology_and_layout
.\sirius-cli.exe list_workspaces
.\sirius-cli.exe read sirius://panels
'{"preview":true}' | .\sirius-cli.exe organize_desktop_items -
```

Die Aufrufsyntax lautet `sirius-cli.exe [call] <tool> [JSON | -]`. Ohne Argument erhält das Werkzeug ein leeres Objekt. Mit `-` liest die CLI ein UTF-8-kodiertes JSON-Objekt von der Standardeingabe. Der Rückgabecode `0` bedeutet Erfolg, `1` eine Ablehnung durch die App und `2` einen Argument- oder Kommunikationsfehler.

Mit `read` liest du `sirius://monitors`, `sirius://workspaces`, `sirius://panels` oder `sirius://history`. Für Details zu einem Bereich einschließlich der Kartenkomponenten ersetze die Zahl in `sirius://panels/7` durch eine aktuelle `panel_id`.

## Einen MCP-Client verbinden

Wähle **Steuerung und Automatisierung → Pfad zur MCP-stdio-Anwendung anzeigen**. Kopiere den absoluten Pfad und gib ihn im Client als Startbefehl für den Server an. Ersetze den Beispielpfad in dieser TOML-Konfiguration durch deinen eigenen.

```toml
[mcp_servers.sirius]
command = 'C:\Tools\Sirius Workspace\sirius-mcp.exe'
```

Standardmäßig läuft die Verbindung über stdio. `sirius-cli.exe --stdio` stellt dieselbe Schnittstelle bereit. Der Client kann die Werkzeuge schon vor dem Start der App auflisten. Bei jedem Werkzeugaufruf oder Lesezugriff suchen die CLI und der stdio-Server die laufende App aus demselben Installationsordner. Ist `SIRIUS_TOKEN` gesetzt, verwenden sie ausschließlich dieses Token. Entferne die Variable aus der Umgebung des Clients und starte ihn neu, um die automatische Suche wieder zu aktivieren.

### Optionaler HTTP-Zugriff über die Loopback-Adresse

Rufe unter **Steuerung und Automatisierung → Sitzungstoken anzeigen (HTTP / Kompatibilitätsmodus)** das Token ab. Übergib es dem Serverprozess als `SIRIUS_TOKEN` und starte `.\sirius-mcp.exe --http 8765`. Richte den Client so ein, dass er POST-Anfragen mit den folgenden Headern an `http://127.0.0.1:8765/mcp` sendet.

```http
Origin: http://127.0.0.1:8765
Authorization: Bearer <session-token>
Content-Type: application/json
Accept: application/json, text/event-stream
```

Für MCP `2026-07-28` muss der Client zusätzlich zum Inhalt der Anfrage passende Werte für `MCP-Protocol-Version` und `MCP-Method` senden. Bei Werkzeugaufrufen und Ressourcenzugriffen ist auch `MCP-Name` erforderlich. Ändert sich das Token, starte den HTTP-Server mit dem neuen Token neu und aktualisiere die Zugangsdaten im Client. Speichere das Token weder in Skripten noch in der Versionsverwaltung.

## Eine Änderung übermitteln

1. Rufe `get_topology_and_layout` auf. Eine erfolgreiche Antwort enthält `ok: true`, eine `revision` auf oberster Ebene und ein `data`-Objekt mit `workspace_id`, `panels` und `snapshots`. Bei MCP-Werkzeugaufrufen steht die Antwort in `structuredContent`.
2. Prüfe das Ziel und nutze die Vorschau, wenn verfügbar. Übergib die aktuelle `revision` als `expected_revision` und erzeuge für jeden Schreibvorgang eine eindeutige `operation_id`.
3. Ist die Revision veraltet, lies das Layout erneut und prüfe die zwischenzeitlichen Änderungen. Prüfe bei einer unterbrochenen Anfrage zuerst `sirius://history` und das tatsächliche Ergebnis. Verwende dieselbe ID nur, wenn du dieselbe Anfrage mit unveränderten Argumenten wiederholst.

Dieses L2-Beispiel erstellt eine virtuelle Gruppe im aktiven Arbeitsbereich. Prüfe vor der Ausführung, welcher Arbeitsbereich ausgewählt ist.

```powershell
$layout = .\sirius-cli.exe get_topology_and_layout | ConvertFrom-Json
if (-not $layout.ok) { throw "Cannot read the current layout" }
@{
    title = "Projects"
    expected_revision = $layout.revision
    operation_id = [guid]::NewGuid().ToString()
} | ConvertTo-Json -Compress | .\sirius-cli.exe create_panel -
```

| Aufgabe | Werkzeuge und Argumente |
| --- | --- |
| Arbeitsbereiche verwalten | `create_workspace` erwartet `name` und optional `template` (`default`, `coding`, `research`, `design` oder `clean`) oder `copy_current: true`. Rufe `switch_workspace` mit `workspace_id` auf. |
| Gruppen bearbeiten | `create_panel` erwartet `title`. Für `update_panel` und `delete_panel` verwendest du `panel_id`. Beim Löschen eines Bereichs bleiben die Dateien erhalten. |
| Layout sichern oder wiederherstellen | `snapshot_layout` und `restore_layout` erwarten `name`. Pro Arbeitsbereich kannst du bis zu 16 benannte Layouts speichern. Für `delete_layout_snapshot` brauchst du den genauen Namen und die `workspace_id`. |
| Karte aktualisieren | `upsert_widget_content` erwartet `title` und `components`. Mit `panel_id` ersetzt du den Inhalt einer vorhandenen Karte. `schema upsert_widget_content` zeigt Komponententypen und Felder. |
| Änderungen bündeln | `batch` akzeptiert in `commands` 1–64 Einträge der Form `{"tool":"create_panel","arguments":{"title":"Inbox 2"}}`. Gib die Schreibmetadaten nur auf der obersten Ebene an. Jeder Befehl erfordert die entsprechende Berechtigung. |
| Rückgängig machen | `undo_last_transaction` macht die letzte geeignete Layoutänderung rückgängig. Verschobene Dateien und gestartete Anwendungen bleiben davon unberührt. |

Ein Stapel übernimmt alle Änderungen zusammen. Führe Symbolabfragen, Änderungen einzelner Symbole, das Rückgängigmachen, Dateiverschiebungen und Programmstarts jeweils separat aus. `batch` lässt sich nicht verschachteln. Sirius lehnt Schreibvorgänge ohne Layoutänderung ab.

## Eine Karte erstellen

Dieses Beispiel legt im aktiven Arbeitsbereich eine Leseliste an. Mit L0 können Clients den Inhalt lesen. Zum Erstellen oder Aktualisieren der Karte benötigst du L1.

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

Zum Ersetzen übergibst du die zurückgegebene `panel_id`, die vollständige Komponentenliste, die aktuelle Revision und eine neue Vorgangs-ID. Eine Karte enthält 1–64 Komponenten und insgesamt bis zu 128 Aufgaben mit eindeutigen IDs. Weitere Komponententypen sind `Text`, `KeyValue`, `ProgressBar` (0–1), `Divider`, `Status` und `ActionButton`. Schaltflächen benötigen die [ID einer lokal registrierten Aktion](features/workflows.md#ein-projekt-bei-einem-ereignis-öffnen).

## Symbole nach Namen ordnen

**Diese Werkzeuge ändern Gruppierung und Anzeigereihenfolge. Die Dateien bleiben an ihrem Speicherort.** Bereits für die Symbolsuche und die Vorschau einzelner Änderungen benötigst du L2. Die Werkzeuge erfassen integrierte und virtuelle Gruppen im aktiven Arbeitsbereich. Ordnerbereiche und Karten sind ausgenommen.

```powershell
.\sirius-cli.exe list_desktop_items
'{"query":"Editor","kind":"shortcut"}' | .\sirius-cli.exe search_desktop_items -
```

Suche nach Namen ohne Pfade oder Platzhalter. `contains` (Standard), `prefix` und `suffix` ignorieren die Groß- und Kleinschreibung. Mit `match` gleich `exact` muss die Schreibweise des vollständigen Namens oder des Verknüpfungsnamens ohne `.lnk` oder `.url` übereinstimmen. Filtere nach `panel_id` oder eindeutigem `panel_title`, `kind`, `assigned` (manuell zugeordnet) und `pinned` (oben angeheftet). Verwende `data.next_offset` als nächsten `offset`, bis der Wert null ist. Für `limit` gilt standardmäßig 50, höchstens 200.

Übergib für eine Vorschau das folgende Objekt an `move_desktop_items`. Ersetze die Arbeitsbereichs-ID, den Namen der Verknüpfung, die Element-ID und die Zielgruppe durch Werte aus deiner Abfrage.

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

| Werkzeug | Wirkung |
| --- | --- |
| `move_desktop_items` | Über `target_panel_id` oder einen eindeutigen `target_panel_title` zuordnen. Ohne `position` wird das Element angehängt. |
| `reorder_desktop_items` | Innerhalb der Gruppe umordnen. Jedes Element benötigt `position`. |
| `pin_desktop_items` | Oben anheften und die Gruppenzuordnung beibehalten. |
| `unpin_desktop_items` | Anheftung lösen und die Gruppenzuordnung beibehalten. |
| `reset_desktop_items` | Manuelle Zuordnung aufheben. Desktopsymbole werden wieder automatisch gruppiert. Bei externen Elementen entfällt der Verweis. |

Jeder Aufruf verarbeitet 1–100 Elemente. Gib den genauen `name` und bei gleichen Namen auch die zurückgegebene `item_id` an. Frage die IDs nach einem erneuten Verbindungsaufbau wieder ab. Positionen beginnen bei null. Sirius nimmt die Auswahl zunächst heraus und fügt die Elemente in der angeforderten Reihenfolge im angehefteten oder normalen Teil der Gruppe ein. Verwende aufeinanderfolgende Positionen für zusammengehörige Elemente.

Achte in der Vorschau auf geteilte Gruppen. Änderungen können weitere Arbeitsbereiche betreffen. Zum Anwenden setzt du in der ursprünglichen Anfrage `preview` auf `false` und ergänzt `expected_revision` sowie eine neue `operation_id`. Fehlt ein Element, kommt es doppelt vor oder ist die Zuordnung mehrdeutig, lehnt Sirius die gesamte Anfrage ab.

Bei regelbasierter Gruppierung liefert `organize_desktop_items` mit dem einzigen Argument `{"preview":true}` bereits mit L0 eine Zusammenfassung der Anzahl betroffener Elemente. Die Angabe von `groups` oder das Anwenden der Änderungen erfordert L2.

## Dateien verschieben oder Anwendungen starten

**`confirm_move` ändert den Speicherort von Dateien auf dem Datenträger.** [Gib zuerst lokal die Ordner frei oder registriere einen Programmstarter](features/workflows.md). Mit `list_actions` erhältst du die Aktions-IDs und bei aktiviertem L3 die freigegebenen `root_ids`.

1. Rufe `preview_move` für 1–100 reguläre Dateien auf. Ersetze etwa in `{"files":[{"root_id":1,"name":"notes.txt"}],"destination_id":2,"conflict":"abort"}` die IDs und den Dateinamen. Bei Namenskonflikten bricht `abort` den Vorgang standardmäßig ab. `skip` überspringt die Dateien und `rename` ergänzt eine Nummer.
2. Prüfe die vorgeschlagenen Namen. Übergib innerhalb von fünf Minuten `data.id` als `preview_id` zusammen mit den Schreibmetadaten an `confirm_move`. Prüfe die Details in Sirius und bestätige vor Ort.

Um eine registrierte Aktion zu starten, rufe `run_action` mit `action_id` und den Schreibmetadaten auf. Jede Anfrage erfordert eine lokale Bestätigung. Bricht die Verbindung ab, prüfe vor dem erneuten Versuch, ob die Anwendung bereits gestartet ist.
