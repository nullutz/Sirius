# Arbeitsbereiche und Suche

[Englisch](../../features/workspaces.md) · [Chinesisch (vereinfacht)](../../zh-CN/features/workspaces.md) · [Chinesisch (traditionell)](../../zh-TW/features/workspaces.md) · [Japanisch](../../ja/features/workspaces.md) · [Französisch](../../fr/features/workspaces.md) · **Deutsch** · [Spanisch](../../es/features/workspaces.md) · [Arabisch](../../ar/features/workspaces.md)

[Dokumentation](../README.md)

Ein Arbeitsbereich speichert Bereiche, Regeln, Symbolzuweisungen und ein Layout für jede Bildschirmkonfiguration. Wenn du den Arbeitsbereich wechselst, ändert sich die Ansicht deines Desktops. Die Dateien bleiben an ihrem Speicherort.

## Einen Arbeitsbereich erstellen

Öffne **Arbeitsbereiche** mit **Strg + Alt + W**. Wähle **Neu aus Vorlage**, entscheide dich für eine Vorlage und gib einen eindeutigen Namen ein. Sirius öffnet den neuen Arbeitsbereich sofort. Mit **Strg + Alt + Pfeil rechts** wechselst du zum jeweils nächsten Arbeitsbereich. Du kannst ihn auch im Menü nach Namen auswählen.

| Vorlage | Ausgangspunkt |
| --- | --- |
| Alltag | Integrierte Kategorien und der Eingang |
| Entwicklung | Zusätzliche Gruppen für Quelldateien wie `.rs` und Projekteinstellungen wie `.toml` |
| Forschung | Zusätzliche Gruppen für Literatur, Datensätze und Manuskripte, etwa `.pdf`, `.csv` und `.tex` |
| Design | Trennt Quelldateien wie `.psd` von exportierten Dateien wie `.png` |
| Minimal | Nur der Eingang und eventuell vorhandene gemeinsam genutzte Bereiche |

Mit **Aktuellen Arbeitsbereich duplizieren** übernimmst du die vorhandenen Gruppen, Regeln und das Layout. Jedes Profil kann bis zu 32 Arbeitsbereiche enthalten. Um einen Arbeitsbereich zu entfernen, wechsle zuerst zu einem anderen und wähle **Arbeitsbereich entfernen**. Die Dateien auf dem Datenträger bleiben erhalten. Für eine separate Kopie auf einem anderen Computer kannst du [einen einzelnen Arbeitsbereich exportieren](recovery.md#einen-arbeitsbereich-übertragen).

## Einen Bereich gemeinsam nutzen

Wenn du deine Werkzeuge in jedem Arbeitsbereich griffbereit haben möchtest, erstelle eine Gruppe, füge deine Verknüpfungen hinzu und wähle **… → In allen Arbeitsbereichen verwenden**. Auch Ordnerbereiche und Karten lassen sich gemeinsam nutzen.

| Gemeinsam genutzt | Für jeden Arbeitsbereich separat |
| --- | --- |
| Titel, Darstellung, Karteninhalt und manuell zugewiesene Elemente | Position und Sichtbarkeit des Bereichs sowie Zuordnungsregeln |

Eine gemeinsam genutzte Gruppe kann je nach Arbeitsbereich unterschiedliche automatisch einsortierte Dateien anzeigen. Falls eine manuelle Zuweisung mit einer privaten Gruppe in einem anderen Arbeitsbereich kollidiert, löse diesen Konflikt vor der Freigabe.

Beendest du die gemeinsame Nutzung, bleibt der Bereich im aktuellen Arbeitsbereich erhalten. In den übrigen Arbeitsbereichen werden die Kopien und die zugehörigen Regeln entfernt. Mit **Bereich entfernen** löschst du ihn überall. Beide Änderungen lassen sich rückgängig machen.

## Aufgaben verfolgen

1. Drücke **Strg + Alt + W**, wähle **Neue Aufgabenkarte** und gib die erste Aufgabe ein.
2. Ergänze auf der Karte über **… → Aufgabe hinzufügen** eine weitere Aufgabe.
3. Hake erledigte Aufgaben ab, um den Fortschritt zu aktualisieren. Mit **Tab** oder den Pfeiltasten navigierst du, mit **Leertaste** oder **Eingabe** aktivierst du das ausgewählte Steuerelement.

Das Abhaken ändert den Verlauf der rückgängig machbaren Layoutänderungen nicht. Machst du das Erstellen der Karte rückgängig, wird die Karte selbst entfernt. Soll beim Abhaken der letzten Aufgabe eine Bestätigung erscheinen, [weise dem Ereignis eine lokale Aktion zu](workflows.md#ein-projekt-bei-einem-ereignis-öffnen). Clients mit L1 können auch [Karten erstellen](../cli-mcp.md#eine-karte-erstellen), die Text, Fortschrittsanzeigen, Checklisten und Aktionsschaltflächen enthalten.

## Arbeitsbereiche durchsuchen

Drücke **Strg + Alt + F**. Die Suche umfasst Bereichstitel, Kartentexte, Aufgaben, gespeicherte Verweise sowie die direkten Inhalte des Desktops und der zugeordneten Ordner. Sie durchsucht Namen und angezeigte Texte, ohne Dokumente zu öffnen.

Gib mehrere Wörter ein, um nur Ergebnisse zu erhalten, die alle Begriffe enthalten. Zum Beispiel findet `report pdf` die Datei `Report-2026.pdf` auch bei ausgeblendeter Erweiterung. Die Liste zeigt bis zu 500 Treffer. Mit einem weiteren Begriff grenzt du die Suche ein.

Wähle ein Ergebnis aus und drücke **Eingabe**. Bei einem Bereich, einer Aufgabe oder einem gespeicherten Verweis gelangst du zum jeweiligen Bereich und Arbeitsbereich. Bei einer eingelesenen Datei öffnet sich der Speicherort im Explorer. Für die Suche in einem einzelnen Bereich nutze den [lokalen Filter](panels.md#ein-element-suchen-oder-einen-verweis-reparieren).
