# Desktop-Kontextmenü unter Windows 11

[Englisch](README.md) · [Chinesisch (vereinfacht)](README.zh-CN.md) · [Chinesisch (traditionell)](README.zh-TW.md) · [Japanisch](README.ja.md) · [Französisch](README.fr.md) · **Deutsch** · [Spanisch](README.es.md) · [Arabisch](README.ar.md)

[Dokumentation](../../docs/de/README.md)

Klicke mit der rechten Maustaste auf eine freie Stelle des Windows-Desktops und öffne **Sirius Workspace**. Das klassische Menü findest du unter **Weitere Optionen anzeigen**. Unter **Einstellungen → Präferenzen und System → Desktop-Kontextmenü** kannst du das Menü aktivieren oder deaktivieren. Die Integration registriert ausschließlich `DesktopBackground`. Die Menüs für Dateien, Ordner, freie Flächen in Ordnern und Laufwerke bleiben unverändert.

## Komponenten und Registrierung

Das moderne Menü erfordert Windows 11 x64 ab Build 26100. Das [Installationsprogramm](../../crates/sirius-setup/build.rs) akzeptiert die beiden optionalen Komponenten nur zusammen oder lässt beide weg. Sie liegen im selben Ordner wie `sirius-app.exe`.

| Komponente | Funktion |
| --- | --- |
| [`SiriusMenu.dll`](menu.cpp) | Implementiert das Untermenü über `IExplorerCommand` in einem COM-Ersatzprozess von Windows. |
| [`SiriusIdentity.msix`](AppxManifest.xml) | Deklariert Paketidentität, COM-Klasse und Desktopbefehl. Windows ermittelt die ausführbare Datei und die DLL anhand des registrierten externen Speicherorts. |

[Paketmanifest](AppxManifest.xml) und [Anwendungsmanifest](../../crates/sirius-app/app.manifest) müssen denselben Paketnamen (`SiriusWorkspace.Desktop`), dieselbe Anwendungs-ID (`SiriusWorkspace`) und denselben Herausgeber (`CN=Sirius Workspace`) angeben.

Das [Installationsprogramm](../../crates/sirius-setup/src/system.rs) aktiviert das Menü bei einer Neuinstallation, lässt ein deaktiviertes Menü beim Upgrade ausgeschaltet und verändert keine Registrierungen anderer Kopien. Fehlen beide Komponenten, verwendet [`sirius-menu`](../../crates/sirius-menu/src/lib.rs) das klassische Menü für das aktuelle Benutzerkonto. Lehnt Windows die moderne Registrierung ab, wechselt Sirius erst zum klassischen Menü, nachdem es die Entfernung der fehlgeschlagenen Registrierung überprüft hat.

## Befehls-IDs

Beim Öffnen des modernen Untermenüs wird `HKCU\Software\SiriusWorkspace\MenuState` ausgelesen, ohne Sirius zu starten. Die Bits 0, 1 und 2 zeigen an, ob die Bereiche vorübergehend ausgeblendet sind, das Layout gesperrt ist oder ein Rückgängig-Verlauf vorliegt. Wenn du eine Aktion auswählst, ruft das Menü die im selben Ordner liegende `sirius-app.exe` mit `--command N` auf. Die [IDs der Desktopbefehle](../../crates/sirius-menu/src/action.rs) bleiben auch bei einer geänderten Menüreihenfolge stabil.

| ID | Aktion |
| --- | --- |
| 1 | Alle Bereiche ein- oder ausblenden |
| 2 | Layout sperren oder entsperren |
| 3 | Gruppe erstellen |
| 4 | Ordnerbereich hinzufügen |
| 5 | Desktop aufräumen |
| 6 | Letzte Änderung rückgängig machen, im modernen Menü bei leerem Verlauf deaktiviert |
| 8 | Auswahl der Arbeitsbereiche öffnen |
| 7 | Einstellungen öffnen |

Bei den IDs 1 und 2 übergibt das moderne Menü zusätzlich `--observed 0` oder `--observed 1`. Hat eine andere Aktion den betreffenden Zustand seit dem Öffnen des Menüs bereits geändert, überspringt Sirius den Befehl. Das klassische Menü sendet nur die ID und schaltet den aktuellen Zustand um.
