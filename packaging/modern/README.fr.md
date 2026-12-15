# Menu contextuel du bureau de Windows 11

[Anglais](README.md) · [Chinois simplifié](README.zh-CN.md) · [Chinois traditionnel](README.zh-TW.md) · [Japonais](README.ja.md) · **Français** · [Allemand](README.de.md) · [Espagnol](README.es.md) · [Arabe](README.ar.md)

[Documentation](../../docs/fr/README.md)

Faites un clic droit sur une zone vide du bureau Windows pour ouvrir **Sirius Workspace**. Le menu classique apparaît sous **Afficher plus d’options**. Pour activer ou désactiver le menu, ouvrez **Paramètres → Préférences et système → Menu contextuel du bureau**. L’intégration enregistre uniquement `DesktopBackground` et laisse inchangés les menus des fichiers, des dossiers, des fonds de dossier et des lecteurs.

## Composants et enregistrement

Le menu moderne nécessite Windows 11 x64, build 26100 ou ultérieur. Le [programme d’installation](../../crates/sirius-setup/build.rs) accepte les deux composants facultatifs ensemble ou les omet tous les deux. Ils se trouvent dans le même dossier que `sirius-app.exe`.

| Composant | Fonction |
| --- | --- |
| [`SiriusMenu.dll`](menu.cpp) | Implémente le sous-menu `IExplorerCommand` dans un processus hôte COM de Windows. |
| [`SiriusIdentity.msix`](AppxManifest.xml) | Déclare l’identité du paquet, la classe COM et la commande du bureau. Windows localise l’exécutable et la DLL à partir de l’emplacement externe enregistré. |

Le [manifeste du paquet](AppxManifest.xml) et le [manifeste de l’application](../../crates/sirius-app/app.manifest) doivent indiquer le même nom de paquet (`SiriusWorkspace.Desktop`), le même identifiant d’application (`SiriusWorkspace`) et le même éditeur (`CN=Sirius Workspace`).

Le [programme d’installation](../../crates/sirius-setup/src/system.rs) active le menu lors d’une première installation, préserve sa désactivation lors d’une mise à jour et respecte les enregistrements appartenant à une autre copie. [`sirius-menu`](../../crates/sirius-menu/src/lib.rs) utilise le menu classique propre à l’utilisateur lorsque les deux composants sont absents. Si Windows refuse l’enregistrement du menu moderne, Sirius ne revient au menu classique qu’après avoir vérifié la suppression de l’enregistrement en échec.

## Identifiants des commandes

L’ouverture du sous-menu moderne lit `HKCU\Software\SiriusWorkspace\MenuState` sans lancer Sirius. Les bits 0, 1 et 2 indiquent respectivement que les panneaux sont temporairement masqués, que la disposition est verrouillée et qu’un historique d’annulation est disponible. Choisir une action appelle le fichier `sirius-app.exe` du même dossier avec `--command N`. Les [identifiants des commandes du bureau](../../crates/sirius-menu/src/action.rs) restent stables lors d’un changement d’ordre du menu.

| ID | Action |
| --- | --- |
| 1 | Afficher ou masquer tous les panneaux |
| 2 | Verrouiller ou déverrouiller la disposition |
| 3 | Créer un groupe |
| 4 | Ajouter un panneau de dossier |
| 5 | Organiser le bureau |
| 6 | Annuler la dernière modification, commande désactivée dans le menu moderne si l’historique est vide |
| 8 | Ouvrir le sélecteur d’espace de travail |
| 7 | Ouvrir les paramètres |

Pour les identifiants 1 et 2, le menu moderne transmet aussi `--observed 0` ou `--observed 1`. Si une autre action a déjà modifié l’état correspondant depuis l’ouverture du menu, Sirius ignore la commande. Le menu classique envoie uniquement l’identifiant et inverse l’état actuel.
