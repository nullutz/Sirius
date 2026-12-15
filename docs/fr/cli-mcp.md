# CLI et MCP

[English](../cli-mcp.md) · [简体中文](../zh-CN/cli-mcp.md) · [繁體中文](../zh-TW/cli-mcp.md) · [日本語](../ja/cli-mcp.md) · **Français** · [Deutsch](../de/cli-mcp.md) · [Español](../es/cli-mcp.md) · [العربية](../ar/cli-mcp.md)

[Documentation](README.md)

Utilisez `sirius-cli.exe` dans vos scripts ou `sirius-mcp.exe` pour connecter un client du protocole MCP (Model Context Protocol). Les deux accèdent aux mêmes outils. L’application Sirius en cours d’exécution vérifie les autorisations, applique les modifications et demande votre accord avant de déplacer des fichiers ou de lancer des applications.

## Activer l’accès local

Lancez `sirius-app.exe`. Dans les paramètres, activez **CLI / MCP** et confirmez. Vous pouvez aussi ouvrir **Contrôle et automatisation** depuis le menu de notification et activer L0.

**Les autres programmes de votre session Windows peuvent utiliser les autorisations que vous accordez.** L’accès local est désactivé par défaut. Dans **Contrôle et automatisation**, choisissez séparément L1, L2 et L3. Activer une autorisation n’en accorde aucune autre.

Sirius conserve sur ce PC le réglage L0, vos choix pour L1 à L3, les dossiers autorisés et les actions enregistrées sous L4. Les autorisations révoquées individuellement le restent après un redémarrage. Si vous mettez à jour une version qui enregistrait uniquement L0, seul ce réglage est repris. Chaque session utilise un nouveau jeton d’accès.

| Accès | Possibilités du client |
| --- | --- |
| L0 | Lire la disposition des écrans et des panneaux, les noms des espaces et des instantanés, le contenu des widgets, l’historique et les identifiants des actions enregistrées. Les noms des icônes nécessitent L2. |
| L1 | Créer et mettre à jour des widgets. |
| L2 | Lire les noms des icônes, modifier le regroupement et l’ordre, éditer les panneaux, gérer les espaces et les instantanés de disposition, envoyer des lots et annuler des modifications de disposition. Modifier le contenu d’un widget nécessite toujours L1. |
| L3 | Prévisualiser et demander des déplacements de fichiers sur le disque entre des dossiers autorisés. Les aperçus peuvent révéler les noms des fichiers. Chaque déplacement nécessite une confirmation locale. |
| L4 | Demander le lancement d’une application ou d’un lanceur de projet enregistré localement en précisant son identifiant. Chaque lancement nécessite une confirmation locale. |

Attendez la fin des opérations en cours. Désactiver L0 ou choisir **Désactiver l’accès et révoquer toutes les autorisations** efface les permissions enregistrées, les autorisations d’accès aux dossiers et les actions enregistrées. Le jeton en cours est invalidé et les associations d’automatisation sont supprimées.

## Utiliser la CLI

Ouvrez PowerShell dans le dossier contenant `sirius-app.exe`. Les deux premières commandes fonctionnent hors connexion. Les suivantes utilisent L0.

```powershell
.\sirius-cli.exe tools
.\sirius-cli.exe schema move_desktop_items
.\sirius-cli.exe get_topology_and_layout
.\sirius-cli.exe list_workspaces
.\sirius-cli.exe read sirius://panels
'{"preview":true}' | .\sirius-cli.exe organize_desktop_items -
```

Utilisez `sirius-cli.exe [call] <tool> [JSON | -]`. Omettez l’argument pour envoyer un objet vide ou indiquez `-` pour lire un seul objet JSON encodé en UTF-8 sur l’entrée standard. Le code de sortie vaut `0` en cas de succès, `1` si l’application refuse la requête et `2` en cas d’erreur d’argument ou de communication.

Utilisez `read` avec `sirius://monitors`, `sirius://workspaces`, `sirius://panels` ou `sirius://history`. Pour obtenir les détails d’un panneau, y compris les composants d’un widget, remplacez le nombre dans `sirius://panels/7` par un `panel_id` actuel.

## Connecter un client MCP

Choisissez **Contrôle et automatisation → Afficher le chemin de l’exécutable MCP stdio** et copiez le chemin absolu. Définissez-le comme commande de démarrage du serveur dans votre client. Par exemple, remplacez le chemin de cette configuration TOML par le vôtre.

```toml
[mcp_servers.sirius]
command = 'C:\Tools\Sirius Workspace\sirius-mcp.exe'
```

Le transport par défaut est stdio. `sirius-cli.exe --stdio` fournit la même interface. Le client peut lister les outils avant le démarrage de l’application. À chaque appel d’outil ou lecture de ressource, la CLI et le serveur stdio recherchent l’application en cours d’exécution depuis le même dossier d’installation. Si la variable `SIRIUS_TOKEN` est définie, ils utilisent exclusivement ce jeton. Pour rétablir la détection automatique, supprimez cette variable de l’environnement du client et redémarrez le client.

### HTTP sur l’interface de bouclage (facultatif)

Récupérez le jeton de session dans **Contrôle et automatisation → Afficher le jeton de session (HTTP / mode de compatibilité)**. Transmettez-le au processus serveur via `SIRIUS_TOKEN` et exécutez `.\sirius-mcp.exe --http 8765`. Configurez le client pour envoyer des requêtes POST à `http://127.0.0.1:8765/mcp` avec les en-têtes suivants.

```http
Origin: http://127.0.0.1:8765
Authorization: Bearer <session-token>
Content-Type: application/json
Accept: application/json, text/event-stream
```

Pour MCP `2026-07-28`, le client doit également envoyer `MCP-Protocol-Version` et `MCP-Method` conformément au corps de la requête, ainsi que `MCP-Name` pour les appels d’outils et les lectures de ressources. Lorsque le jeton change, redémarrez le serveur HTTP avec le nouveau jeton et mettez à jour les identifiants du client. Ne conservez le jeton ni dans vos scripts ni dans le dépôt de code.

## Soumettre une modification

1. Appelez `get_topology_and_layout`. Une réponse positive contient `ok: true`, un champ `revision` au premier niveau et un objet `data` avec `workspace_id`, `panels` et `snapshots`. Les appels d’outils MCP renvoient cette réponse dans `structuredContent`.
2. Vérifiez la cible et prévisualisez la modification si l’outil le permet. Utilisez la valeur actuelle de `revision` comme `expected_revision` et générez un `operation_id` unique par écriture.
3. Si la révision est périmée, relisez la disposition et examinez les modifications intervenues entre-temps. Après une interruption, consultez `sirius://history` et vérifiez le résultat réel avant de réessayer. Réutilisez le même identifiant et les mêmes arguments uniquement pour répéter une requête à l’identique.

Cet exemple de niveau L2 crée un groupe virtuel dans l’espace actif. Vérifiez l’espace de travail avant de l’exécuter.

```powershell
$layout = .\sirius-cli.exe get_topology_and_layout | ConvertFrom-Json
if (-not $layout.ok) { throw "Cannot read the current layout" }
@{
    title = "Projects"
    expected_revision = $layout.revision
    operation_id = [guid]::NewGuid().ToString()
} | ConvertTo-Json -Compress | .\sirius-cli.exe create_panel -
```

| Tâche | Outils et arguments |
| --- | --- |
| Gérer les espaces | `create_workspace` accepte `name` ainsi qu’un `template` facultatif (`default`, `coding`, `research`, `design` ou `clean`) ou `copy_current: true`. Utilisez `switch_workspace` avec `workspace_id`. |
| Modifier les groupes | `create_panel` prend `title` en argument. Utilisez `panel_id` avec `update_panel` ou `delete_panel`. La suppression d’un panneau laisse les fichiers sur le disque. |
| Enregistrer ou restaurer une disposition | `snapshot_layout` et `restore_layout` prennent `name` en argument. Chaque espace accepte jusqu’à 16 dispositions nommées. `delete_layout_snapshot` exige à la fois le nom exact et `workspace_id`. |
| Mettre à jour un widget | `upsert_widget_content` accepte `title` et `components`. Ajoutez `panel_id` pour remplacer le contenu d’un widget existant. Utilisez `schema upsert_widget_content` pour connaître les types et les champs des composants. |
| Regrouper des modifications | `batch` accepte de 1 à 64 entrées dans `commands`, chacune au format `{"tool":"create_panel","arguments":{"title":"Inbox 2"}}`. Indiquez les métadonnées d’écriture uniquement au premier niveau. Chaque commande exige sa propre autorisation. |
| Annuler | `undo_last_transaction` annule la dernière modification réversible de la disposition. Il ne peut annuler ni un déplacement de fichier ni un lancement d’application. |

Un lot applique toutes les modifications en une seule transaction. Les recherches et modifications d’icônes individuelles, les lots imbriqués, les annulations, les déplacements de fichiers et les lancements doivent rester en dehors de `batch`. Sirius refuse les écritures qui laisseraient la disposition inchangée.

## Créer un widget

Cet exemple crée une liste de lecture dans l’espace actif. L0 permet aux clients d’en lire le texte. Activez L1 pour créer ou modifier le widget.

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

Pour remplacer le widget, indiquez le `panel_id` renvoyé, la liste complète des composants, une révision à jour et un nouvel identifiant d’opération. Un widget accepte de 1 à 64 composants et jusqu’à 128 éléments de liste de tâches aux identifiants uniques. Les autres types de composants comprennent `Text`, `KeyValue`, `ProgressBar` (0 à 1), `Divider`, `Status` et `ActionButton`. Les boutons nécessitent un [identifiant d’action enregistré localement](features/workflows.md#ouvrir-un-projet-lors-dun-événement).

## Organiser les icônes par nom

**Ces outils modifient le regroupement et l’ordre d’affichage. Les fichiers restent en place.** L2 est nécessaire même pour les recherches d’icônes et les aperçus par icône. Ces outils couvrent les groupes intégrés et virtuels de l’espace actif. Les panneaux de dossier et les widgets sont exclus.

```powershell
.\sirius-cli.exe list_desktop_items
'{"query":"Editor","kind":"shortcut"}' | .\sirius-cli.exe search_desktop_items -
```

La recherche accepte un nom sans chemin ni caractères génériques. `contains` (par défaut), `prefix` et `suffix` ignorent la casse. Réglez `match` sur `exact` pour rechercher un nom complet en respectant la casse ou un alias de raccourci sans `.lnk` ni `.url`. Filtrez par `panel_id` ou `panel_title` unique, `kind`, `assigned` (groupe affecté manuellement) et `pinned` (épinglé en haut). Utilisez `data.next_offset` comme valeur de `offset` pour la page suivante jusqu’à ce que cette valeur soit nulle. La valeur de `limit` est de 50 par défaut et de 200 au maximum.

Pour prévisualiser le déplacement d’un raccourci, transmettez l’objet suivant à `move_desktop_items`. Remplacez l’identifiant de l’espace, le nom, l’identifiant de l’élément et la cible par les valeurs de vos propres résultats.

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

| Outil | Effet |
| --- | --- |
| `move_desktop_items` | Affecte les éléments à `target_panel_id` ou à un `target_panel_title` unique. Omettez `position` pour les ajouter à la fin. |
| `reorder_desktop_items` | Réordonne les éléments dans leur groupe actuel. Chaque élément requiert `position`. |
| `pin_desktop_items` | Épingle un élément en haut sans modifier son affectation à un groupe. |
| `unpin_desktop_items` | Désépingle un élément en préservant son affectation à un groupe. |
| `reset_desktop_items` | Supprime une affectation manuelle. Les éléments du bureau retrouvent le regroupement automatique. Les références aux éléments externes sont retirées. |

Chaque appel accepte de 1 à 100 éléments. Fournissez le `name` exact et ajoutez le `item_id` renvoyé pour distinguer les homonymes. Relancez la recherche après une reconnexion. Les positions commencent à zéro. Sirius retire d’abord la sélection, puis insère les éléments dans l’ordre de la requête, dans la section des éléments épinglés ou dans la section ordinaire. Utilisez des positions consécutives pour conserver une séquence groupée.

Vérifiez dans l’aperçu les groupes partagés, car d’autres espaces peuvent être affectés. Pour valider, réglez `preview` sur `false` dans la requête d’origine et ajoutez `expected_revision` et un nouvel `operation_id`. Un seul élément manquant, en double ou ambigu entraîne le rejet de toute la requête.

Pour le regroupement par règles, `organize_desktop_items` avec le seul argument `{"preview":true}` renvoie les totaux au niveau L0. Ajouter `groups` ou appliquer des modifications exige L2.

## Déplacer des fichiers ou lancer des applications

**`confirm_move` change l’emplacement des fichiers sur le disque.** Commencez par [autoriser des dossiers ou enregistrer un lanceur localement](features/workflows.md). Utilisez `list_actions` pour obtenir les identifiants des actions et, si L3 est activé, les `root_ids` autorisés.

1. Appelez `preview_move` avec 1 à 100 fichiers ordinaires. Par exemple, remplacez les identifiants et le nom dans `{"files":[{"root_id":1,"name":"notes.txt"}],"destination_id":2,"conflict":"abort"}`. Par défaut, `abort` interrompt l’opération en cas de conflit. Choisissez `skip` pour ignorer les doublons ou `rename` pour ajouter un numéro.
2. Vérifiez les noms proposés. Dans les cinq minutes, transmettez `data.id` comme `preview_id` à `confirm_move` avec les métadonnées d’écriture. Vérifiez les détails dans Sirius et confirmez localement.

Pour lancer une action enregistrée, appelez `run_action` avec `action_id` et les métadonnées d’écriture. Chaque requête exige une approbation locale. En cas de coupure de la connexion, vérifiez si l’application a démarré avant de réessayer.
