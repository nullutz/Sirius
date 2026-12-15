# Sauvegardes et restauration

[Anglais](../../features/recovery.md) · [Chinois simplifié](../../zh-CN/features/recovery.md) · [Chinois traditionnel](../../zh-TW/features/recovery.md) · [Japonais](../../ja/features/recovery.md) · **Français** · [Allemand](../../de/features/recovery.md) · [Espagnol](../../es/features/recovery.md) · [Arabe](../../ar/features/recovery.md)

[Documentation](../README.md)

Limitez la restauration à ce qui est nécessaire. Pour retrouver uniquement les icônes du bureau Windows, [rétablissez leur visibilité](../guide.md#restaurer-les-icônes-du-bureau-windows). Si un écran est déconnecté, [rappelez ses panneaux](layout.md#retrouver-un-panneau-après-un-changement-décran) avant de remplacer une disposition.

| Objectif | Commande | Portée |
| --- | --- | --- |
| Annuler la dernière modification | **Ctrl + Z** ou **Annuler la dernière modification** | La dernière modification réversible, même dans un autre espace |
| Annuler plusieurs changements de position | **Disposition et sauvegardes → Revenir à une disposition précédente** | Géométrie et visibilité pour cette configuration d’écrans, jusqu’à cinq dispositions antérieures |
| Conserver une disposition réutilisable | **Contrôle et automatisation → Dispositions nommées de cet espace** | Jusqu’à 16 dispositions nommées par espace |
| Copier un espace | **Espaces de travail → Exporter l’espace actuel** | Un fichier à ajouter comme nouvel espace de travail |
| Sauvegarder avant une mise à jour | **Disposition et sauvegardes → Exporter un instantané** | Tous les espaces, panneaux, règles, associations d’écrans, dispositions et préférences des espaces |

**Aucune de ces opérations ne sauvegarde les fichiers du bureau ni n’annule un déplacement de fichiers.** Conservez une sauvegarde distincte de vos fichiers. Si une opération sur des fichiers s’est arrêtée en cours de route, consultez la rubrique sur les [déplacements interrompus](workflows.md#reprendre-un-déplacement-interrompu).

## Restaurer une disposition

Pour annuler les dernières modifications, appuyez sur **Ctrl + Z** dans un panneau. Sirius conserve normalement jusqu’à 16 modifications. Les profils volumineux peuvent en conserver moins, surtout après un redémarrage. Pour rétablir une disposition antérieure en conservant le contenu des panneaux, déverrouillez la disposition et choisissez **Paramètres → Disposition et sauvegardes → Revenir à une disposition précédente**.

Pour réutiliser une disposition, ouvrez **Contrôle et automatisation** dans le menu de notification. Sous **Dispositions nommées de cet espace**, choisissez **Enregistrer la disposition actuelle** et donnez-lui un nom, par exemple `Presenting`. Vous pouvez laisser l’accès externe désactivé.

Utilisez **Restaurer la disposition** pour rétablir la position, la taille et la visibilité des panneaux concernés sur les écrans actuels. Les panneaux verrouillés ou hors ligne restent en place. **Supprimer l’instantané** retire uniquement la disposition nommée sélectionnée. Vous pouvez annuler cette suppression.

## Transférer un espace de travail

1. Dans l’espace source, appuyez sur **Ctrl + Alt + W** et choisissez **Exporter l’espace actuel**. Choisissez un dossier pour `Workspace-<timestamp>.json`.
2. Sur l’ordinateur de destination, choisissez **Importer en tant que nouvel espace** dans le même menu. Sélectionnez le fichier et choisissez un nom unique. Les espaces existants sont conservés.
3. Vérifiez les dossiers associés et les références externes. L’export contient les chemins et omet les liens de partage avec les autres espaces. Si les chemins ont changé, [rétablissez les références aux éléments manquants](panels.md#retrouver-un-élément-ou-réparer-une-référence).

## Exporter un instantané complet

1. Ouvrez **Paramètres → Disposition et sauvegardes**.
2. Choisissez **Enregistrer un instantané** pour utiliser le dossier local `snapshots`, ou **Exporter un instantané** pour choisir la destination de `Sirius-<timestamp>.json`.
3. Attendez le message **Instantané enregistré** avant de quitter Sirius. Une seule opération sur un instantané peut s’exécuter à la fois. Le fichier reflète l’état au début de l’export.

Pour restaurer les données, choisissez **Importer un instantané** et lisez la demande de confirmation. **Une importation complète remplace l’ensemble des espaces de travail actuels.** Importez uniquement des fichiers de confiance, car Sirius lit les dossiers référencés. Vous pouvez annuler la modification de la disposition. Les associations d’automatisation de la session sont effacées et doivent être reconfigurées. Une importation complète préserve la préférence de prise en charge automatique du bureau.

Les instantanés excluent l’historique d’annulation, les identifiants des clients et les autorisations d’automatisation. Les fichiers d’historique de session et les modèles d’automatisation ne peuvent pas être importés comme instantanés d’espace de travail.

## En cas d’échec de l’enregistrement ou du démarrage

Votre profil se trouve dans `%LOCALAPPDATA%\SiriusWorkspace`.

| Emplacement | Contenu |
| --- | --- |
| `workspaces\default.json` | Session actuelle |
| `history\` | Sessions précédemment enregistrées, utilisées pour la restauration automatique |
| `snapshots\` | Instantanés complets enregistrés localement |
| `recovery\` | Enregistrements de restauration et copies des données endommagées |
| `moves\` | Historique des déplacements de fichiers |
| `logs\` | Journaux de diagnostic |

Si l’enregistrement échoue, vérifiez l’espace libre sur le disque et exportez un instantané vers un autre emplacement tant que Sirius est ouvert. Au démarrage, Sirius vérifie la session enregistrée et l’historique. Si aucune session ne peut être chargée, choisissez un instantané exporté de confiance lorsque Sirius le propose. Gardez vos fichiers de profil, instantanés et journaux confidentiels. Ils peuvent révéler des chemins, des noms de panneaux ou le contenu des cartes.
