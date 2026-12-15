# Layout und Darstellung

[Englisch](../../features/layout.md) · [Chinesisch (vereinfacht)](../../zh-CN/features/layout.md) · [Chinesisch (traditionell)](../../zh-TW/features/layout.md) · [Japanisch](../../ja/features/layout.md) · [Französisch](../../fr/features/layout.md) · **Deutsch** · [Spanisch](../../es/features/layout.md) · [Arabisch](../../ar/features/layout.md)

[Dokumentation](../README.md)

Jeder Arbeitsbereich speichert ein eigenes Layout für jede Bildschirmkonfiguration. Ordne die Bereiche einmal mit angeschlossenem externen Monitor und einmal nur auf dem Laptopbildschirm an. Wenn du den Monitor wieder anschließt, kann Sirius das passende Layout aufrufen.

## Bereiche anordnen

| Ziel | Vorgehen |
| --- | --- |
| Verschieben und ausrichten | Ziehe den Bereich an der Titelleiste. In der Nähe der Kanten anderer sichtbarer Bereiche auf demselben Bildschirm erscheinen Hilfslinien. Lass los, um den Bereich einrasten zu lassen, ziehe ihn weiter, um die Hilfslinie zu verlassen, oder brich mit **Esc** ab. |
| Größe ändern oder einklappen | Ziehe an der rechten unteren Ecke. Ein Doppelklick auf die Titelleiste klappt den Bereich ein oder wieder aus. |
| Position fixieren | Wähle **… → Position sperren**. Mit **Layout sperren** im Menü des Infobereichs sperrst du das gesamte Layout. |
| Überlappungen beseitigen | Drücke **Strg + Alt + W** und wähle **Sichtbare Bereiche nebeneinander anordnen**. Sirius ordnet die Bereiche für jeden Bildschirm separat an. Gesperrte und ausgeblendete Bereiche sowie Bereiche auf getrennten Bildschirmen bleiben unverändert. Mit **Strg + Z** machst du die gesamte Anordnung rückgängig. |
| Einen Bereich ausblenden | Wähle **… → Bereich ausblenden**. Über **Sichtbarkeit der Bereiche** im Menü des Infobereichs blendest du ihn wieder ein. |

Mit **Strg + Alt + Leertaste** blendest du alle Bereiche vorübergehend aus oder wieder ein. Für die Bedienung per Maus öffnest du **Arbeitsbereiche** und aktivierst **Bereiche per Doppelklick auf eine freie Desktopfläche ein- oder ausblenden**. Diese Option gilt nur für die laufende Sitzung. Kann Sirius die freie Fläche nicht sicher erkennen, ignoriert es den Doppelklick.

## Einen Bereich nach einem Bildschirmwechsel finden

Sirius setzt das Speichern des Layouts aus, während sich die Bildschirmkonfiguration oder Skalierung ändert. Warte mit der Bearbeitung, bis die Konfiguration stabil ist.

1. Prüfe **Sichtbarkeit der Bereiche** im Menü des Infobereichs. Sind nach **Win + D** alle Bereiche verschwunden, blende sie über das Symbol im Infobereich wieder ein.
2. Hast du einen Monitor getrennt, wähle **Bereiche von getrennten Bildschirmen zurückholen**. Die Bereiche erscheinen vorübergehend auf einem verfügbaren Bildschirm. Ziehe einen zurückgeholten Bereich an die gewünschte Stelle, um seine neue Position zu speichern.
3. Wenn zwei Monitore desselben Modells schwer zu unterscheiden sind, [speichere eine Momentaufnahme](recovery.md#eine-vollständige-momentaufnahme-exportieren). Öffne **Einstellungen → Layout und Sicherungen → Monitor zuordnen**, identifiziere den Bildschirm anhand seiner Koordinaten und wähle **Eigene Zuordnung erstellen**. Im selben Menü kannst du die manuelle Zuordnung wieder entfernen.

## Darstellung eines Bereichs anpassen

Wähle **… → Einstellungen → Darstellung der Bereiche**. Der aktuelle Bereich ist bereits ausgewählt. Du kannst auch einen anderen Bereich auswählen, selbst wenn er ausgeblendet ist. Voreinstellungen findest du unter **… → Darstellung**.

- Wähle den Farbton auf dem Streifen und passe Sättigung und Helligkeit im Farbfeld an. Alternativ gibst du sechs Hexadezimalziffern wie `4285F4` ein und drückst **Eingabe**. Mit den Pfeiltasten nimmst du Feinjustierungen vor, mit **Bild auf** und **Bild ab** wechselst du den Farbton.
- Stelle Deckkraft (25–100 %), Symbolgröße (16–96) und Eckenradius (0–64) ein. Die Größen richten sich nach der Bildschirmskalierung. Beim Ziehen siehst du eine Vorschau. Lass los, um zu speichern, oder drücke **Esc**, um abzubrechen.
- **Standarddarstellung wiederherstellen** setzt die vier Einstellungen für den ausgewählten Bereich zurück. **Auf alle anwenden** überträgt sie nach deiner Bestätigung auf alle Bereiche im aktuellen Arbeitsbereich. Bei gemeinsam genutzten Bereichen wirkt sich die Änderung auch auf andere Arbeitsbereiche aus. Du kannst den Vorgang in einem Schritt rückgängig machen.

## Grafikdarstellung anpassen

Unter **Einstellungen → Präferenzen und System** kannst du **Dunkle Bereiche** aktivieren oder mit **Hardwarebeschleunigung** die GPU für die Darstellung nutzen. Wechselt ein Bereich zur Softwaredarstellung, wähle **Darstellung erneut versuchen**, sobald das Gerät wieder verfügbar ist.

**Milchglaseffekt** ist standardmäßig deaktiviert. Damit der Hintergrund durchscheint, müssen Hardwarebeschleunigung und Transparenzeffekte in Windows aktiv sein und die Deckkraft muss unter 100 % liegen. Bei Softwaredarstellung pausiert der Effekt. Der **Energiesparmodus** macht die Bereiche undurchsichtig und setzt den Effekt aus. Die gespeicherten Werte für die Deckkraft bleiben erhalten.
