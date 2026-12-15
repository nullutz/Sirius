# Bereiche, Symbole und Regeln

[Englisch](../../features/panels.md) · [Chinesisch (vereinfacht)](../../zh-CN/features/panels.md) · [Chinesisch (traditionell)](../../zh-TW/features/panels.md) · [Japanisch](../../ja/features/panels.md) · [Französisch](../../fr/features/panels.md) · **Deutsch** · [Spanisch](../../es/features/panels.md) · [Arabisch](../../ar/features/panels.md)

[Dokumentation](../README.md)

In einer Gruppe kannst du Elemente aus verschiedenen Ordnern zusammenfassen. Ein Ordnerbereich zeigt den aktuellen Inhalt eines bestimmten Ordners an. Beide arbeiten mit Verweisen auf deine Dateien.

## Einen Bereich auswählen

| Ziel | Vorgehen |
| --- | --- |
| Symbole an einem Ort sammeln | Wähle **… → Neue Gruppe**. Ziehe Desktopsymbole hinein oder füge über **Dateiverweis hinzufügen** eine Datei aus einem anderen Ordner hinzu. |
| Einen Ordner im Blick behalten | Klicke mit der rechten Maustaste auf das Symbol im Infobereich und wähle **Ordnerbereich hinzufügen**. Der Bereich zeigt die direkt im Ordner enthaltenen Elemente. Mit **… → Zugeordneten Ordner ändern** wählst du einen anderen Ordner. |
| Eine Checkliste führen | Erstelle eine [Aufgabenkarte](workspaces.md#aufgaben-verfolgen). Nur integrierte und selbst erstellte Gruppen nehmen Symbole zum Gruppieren per Drag-and-drop an. |

Klicke auf den Titel eines Bereichs oder drücke **F2**, um ihn umzubenennen. Speichere mit **Eingabe** oder **Tab** oder brich mit **Esc** ab. Beim Umbenennen eines Ordnerbereichs ändert sich nur der Titel. Mit **Bereich ausblenden** bleibt der Bereich erhalten. **Bereich entfernen** löscht auch seine Regeln und Verweise. Das Entfernen eines gemeinsam genutzten Bereichs betrifft alle Arbeitsbereiche.

## Symbole auswählen und anordnen

Mit **… → Listenansicht** oder **Rasteransicht** wechselst du die Darstellung. Ziehe einen Auswahlrahmen auf oder wähle mit **Strg** und **Umschalt** mehrere Elemente aus. Ein Klick auf eine freie Fläche im Bereich oder auf dem Desktop hebt die Auswahl auf. Navigiere mit den Pfeiltasten und öffne ein Element mit **Eingabe** oder einem Doppelklick.

- **Gruppe zuweisen.** Ziehe die Symbole in eine integrierte oder selbst erstellte Gruppe oder wähle per Rechtsklick **In Gruppe verschieben**. Manuelle Zuweisungen haben Vorrang vor Regeln.
- **Reihenfolge festlegen.** Lass die Auswahl an der Einfügelinie los. Ziele im Raster auf die linke oder rechte Hälfte eines Symbols, in der Liste auf die obere oder untere Hälfte einer Zeile. Auf einer freien Fläche wird die Auswahl am Ende eingefügt. Mit **Esc** oder einem Rechtsklick brichst du das Ziehen ab.
- **Sortieren.** Beim Ablegen wechselt die Zielgruppe zu **Manuelle Reihenfolge**. Unter **… → Sortieren** kannst du Name, Änderungsdatum, Dateigröße oder Typ wählen. Beim Wechsel zurück zur manuellen Reihenfolge stellt Sirius die gespeicherte Anordnung wieder her. Ordnerbereiche bieten nur automatische Sortierung.
- **Ein Element oben halten.** Wähle per Rechtsklick **Oben anheften**. Angeheftete Elemente stehen gemeinsam über den übrigen. Mit **Von oben lösen** kehrt ein Element zur normalen Sortierung innerhalb seiner Gruppe zurück.

Verschiebst du ein automatisch einsortiertes Element innerhalb seiner Gruppe, gilt die automatische Zuordnung weiterhin. Um eine manuelle Zuweisung aufzuheben, klicke mit der rechten Maustaste auf das Desktopelement und wähle **Automatische Gruppierung wiederherstellen**.

## Neue Dateien mit Regeln einsortieren

Erstelle zum Beispiel eine Gruppe **Reports** und wähle **… → Zuordnungsregel hinzufügen → Dateierweiterung**. Gib `pdf,docx` ein. Neue passende Dateien auf dem Desktop erscheinen nun in Reports, sofern keine frühere Regel oder manuelle Zuweisung Vorrang hat.

| Regel | Beispiel | Kriterium |
| --- | --- | --- |
| Dateierweiterung | `pdf,docx` | Durch Kommas getrennte Erweiterungen, unabhängig von Groß- und Kleinschreibung |
| Präfix | `Report-` | Anfang des Dateinamens, unabhängig von Groß- und Kleinschreibung |
| Regulärer Ausdruck | `^Report-[0-9]{4}\.pdf$` | Dateiname, standardmäßig unter Beachtung der Groß- und Kleinschreibung |
| Quellordner | Einen Desktopordner auswählen | Direkt übergeordneter Ordner des Elements |

Sirius prüft zuerst manuelle Zuweisungen, dann die erste passende Regel, danach die integrierten Kategorien und zuletzt den Eingang. Diese Regeln gelten für Desktopelemente. Ein Ordnerbereich zeigt immer den Inhalt seines zugeordneten Ordners.

Drücke **Strg + Alt + W** und wähle **Zuordnungsregeln verwalten**, um Regeln neu anzuordnen, eine Bedingung oder ein Ziel zu ändern oder eine Regel zu löschen. **Desktop organisieren** im Menü des Infobereichs stellt fehlende integrierte Kategorien wieder her und liest den Desktop erneut ein. Manuelle Zuweisungen bleiben erhalten.

## Ein Element suchen oder einen Verweis reparieren

- Tippe in einem Bereich oder drücke **Strg + F**, um nach einem Teil des Dateinamens zu filtern. **Strg + A** wählt alle Treffer aus. Mit **Esc** entfernst du den Filter, mit **F5** liest du die Einträge erneut ein.
- Bei Dateinamen wird die letzte Erweiterung ausgeblendet. So erscheint `Editor 6.4.lnk` als `Editor 6.4`. Ordnernamen und Namen wie `.gitignore` bleiben unverändert. Die Suche berücksichtigt den vollständigen Namen.
- Klicke mit der rechten Maustaste auf einen ungültigen Verweis und wähle **Datei suchen**, um das Original zu finden. Mit **Verweis entfernen** löschst du einen externen oder ungültigen Verweis. Die Datei bleibt erhalten.

## Aktionen, die Dateien verändern können

Per Rechtsklick auf ein Element und **Windows-Kontextmenü** erreichst du die Dateibefehle von Windows. Wähle für eine Mehrfachaktion 2–128 überprüfbare Einträge aus demselben Ordner und kontrolliere die Anzahl im Menü. Windows-Befehle und das Ablegen in anderen Anwendungen können Dateien verschieben, ausführen oder löschen. Diese Aktionen lassen sich über die Layoutfunktion von Sirius nicht rückgängig machen. Um Dateien mit Sirius zu verschieben, nutze die separate [Vorschau für Dateiverschiebungen](workflows.md#dateien-auf-dem-datenträger-verschieben).
