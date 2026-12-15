# Architecture

[English](../../architecture/README.md) · [简体中文](../../zh-CN/architecture/README.md) · [繁體中文](../../zh-TW/architecture/README.md) · [日本語](../../ja/architecture/README.md) · **Français** · [Deutsch](../../de/architecture/README.md) · [Español](../../es/architecture/README.md) · [العربية](../../ar/architecture/README.md)

[Documentation](../README.md)

Le thread de l’interface Win32 de `sirius-app` gère l’état des espaces de travail. Chaque panneau présente une vue de cet état et de l’index actuel des dossiers. Faire glisser une icône d’un groupe à l’autre modifie son affectation et son ordre d’affichage enregistrés. Le déplacement des fichiers, la visibilité des icônes dans l’Explorateur et l’enregistrement des espaces disposent chacun d’un mécanisme de récupération distinct.

```mermaid
flowchart TB
    C["Clients CLI et MCP"] -->|Canal nommé| A["sirius-app"]
    I["Index des dossiers"] -->|Instantanés des dossiers| A
    A -->|Vues des panneaux| R["Moteur de rendu"]
    A -->|Lance les utilitaires| H["sirius-shell"]
    A <-->|Lecture et écriture| S["Stockage du profil"]
```

## Processus et points d’entrée

| Exécutable | Fonction |
| --- | --- |
| [sirius-app.exe](../../../crates/sirius-app/src/main.rs) | Gère la session, les fenêtres des panneaux et la boucle de messages. Traite les commandes de la zone de notification, les raccourcis, les paramètres et les requêtes de contrôle. |
| [sirius-shell.exe](../../../crates/sirius-shell/src/lib.rs) | Héberge les gestionnaires d’images et de menus contextuels du Shell hors du processus de l’interface. Des instances distinctes surveillent l’application ou restaurent les icônes du bureau de l’Explorateur. |
| [sirius-cli.exe](../../../crates/sirius-cli/src/main.rs) et [sirius-mcp.exe](../../../crates/sirius-mcp/src/main.rs) | Traduisent les appels CLI ou MCP en requêtes destinées à l’application en cours d’exécution. Tous deux utilisent le catalogue d’outils et le protocole de communication par canal nommé de [sirius-ipc](../../../crates/sirius-ipc/src/lib.rs). |
| [sirius-setup.exe](../../../crates/sirius-setup/src/main.rs) | Installe les quatre exécutables pour l’utilisateur actuel. [sirius-menu](../../../crates/sirius-menu/src/lib.rs) gère les commandes du fond du bureau et l’inscription au démarrage de la session. Le [menu moderne](../../../packaging/modern/README.fr.md) utilise aussi une DLL et un paquet MSIX. |

La [procédure de fenêtre](../../../crates/sirius-app/src/win.rs) place les événements de l’application dans la file de la boucle de messages principale. Les boucles imbriquées des boîtes de dialogue et des interactions avec le Shell évitent ainsi un double emprunt mutable de l’état de l’application. Les [threads d’arrière-plan](../../../crates/sirius-app/src/jobs.rs) renvoient leurs résultats par un canal. Un thread dédié enregistre les versions du profil successivement, tandis que les importations et exportations manuelles s’exécutent indépendamment.

## De l’entrée de dossier au groupe

1. [sirius-index](../../../crates/sirius-index/src/lib.rs) demande à Windows l’emplacement des dossiers Bureau personnel et public, y compris en cas de redirection. Il surveille les dossiers et lit leur contenu direct par lots. L’application conserve la dernière liste complète jusqu’à l’arrivée du dernier lot et écarte les résultats des anciennes surveillances ou analyses d’espaces.
2. [`classify`](../../../crates/sirius-app/src/model.rs) traite d’abord les affectations manuelles. Pour les autres éléments du bureau, il examine les [règles de l’utilisateur](../../../crates/sirius-index/src/rules.rs), les catégories intégrées et enfin la boîte de réception. Un panneau de dossier affiche son répertoire indépendamment. La [recherche globale](../../../crates/sirius-app/src/search.rs) rassemble aussi les titres de panneaux, le texte des widgets et les noms de fichiers des différents espaces sans lire le contenu des fichiers.
3. La [logique de placement](../../../crates/sirius-app/src/model/placement.rs) ordonne les lignes obtenues. `Workspace.pins` stocke les affectations manuelles aux groupes. `Panel.top` marque les éléments à afficher en premier et `Panel.order` enregistre l’ordre manuel. Épingler en haut un élément classé automatiquement laisse sa règle en vigueur.
4. Lors d’un [dépôt interne](../../../crates/sirius-app/src/input/file_drag.rs), l’application utilise la position au relâchement pour déterminer le groupe et le point d’insertion. Elle [vérifie la cible et les éléments](../../../crates/sirius-app/src/pins.rs) avant d’appliquer la modification. Un glisser-déposer transmis à une autre application passe par Windows OLE et peut modifier les fichiers sur le disque.

Lorsqu’ils sont disponibles, le numéro de série du volume et l’identifiant du fichier permettent de distinguer le fichier référencé d’un autre qui l’aurait remplacé au même chemin. Suivre un renommage exige un index complet et une correspondance sans ambiguïté. Plusieurs liens physiques peuvent empêcher cette identification. Sans identifiant stable, Sirius vérifie le chemin et les métadonnées enregistrés.

## Validation d’une modification

[`Session`](../../../crates/sirius-app/src/model.rs) contient le document actif des espaces de travail, l’historique d’annulation et les accusés de réception des requêtes de contrôle. Les champs de premier niveau décrivent l’espace actif. Les [autres espaces](../../../crates/sirius-app/src/spaces.rs) se trouvent dans `spaces.others`. Les préférences de rendu s’appliquent à l’ensemble du document.

Toute modification réversible commence par une copie du document actif. `Session::commit` vérifie que la version initiale est toujours à jour, propage les définitions et les affectations des panneaux partagés, puis valide le résultat avant de le publier. Les positions, la visibilité et les règles restent propres à chaque espace. Un conflit entre une affectation partagée et une affectation privée d’un autre espace fait échouer toute la modification.

L’application incrémente la révision, met l’enregistrement en file d’attente et actualise les vues concernées. L’annulation rétablit la version précédente du document pour tous les espaces en préservant les identifiants déjà attribués. Cocher une tâche met à jour les tâches correspondantes dans l’historique afin qu’une annulation ultérieure de la disposition préserve la progression. De même, un déplacement de fichier vérifié actualise les références dans tout l’historique d’annulation.

## Écrans, rendu et saisie

[sirius-platform](../../../crates/sirius-platform/src/sampling.rs) associe les écrans physiques aux zones de travail Windows. [sirius-core](../../../crates/sirius-core/src/display.rs) regroupe les écrans en miroir et calcule une clé de disposition à partir des identités des écrans et de leurs relations de duplication. Réorganiser les mêmes écrans ou modifier leurs fréquences de rafraîchissement conserve la même clé.

Un changement de configuration d’affichage annule le déplacement en cours. [`TopologyGuard`](../../../crates/sirius-core/src/guard.rs) suspend l’enregistrement de la géométrie jusqu’à l’obtention de deux relevés concordants. Si la requête échoue, des zones de travail temporaires peuvent ramener les fenêtres à portée tout en préservant la disposition enregistrée. La [projection de la disposition](../../../crates/sirius-core/src/layout.rs) utilise les DPI, les zones de travail et les points d’ancrage aux bords pour placer les panneaux et conserve leur association aux écrans déconnectés.

Chaque profil d’affichage conserve jusqu’à cinq dispositions antérieures. Un [instantané de disposition nommé](../../../crates/sirius-app/src/control/dispatch.rs) appartient à un seul espace. Sa restauration applique la géométrie et la visibilité aux panneaux concernés et déverrouillés sur les écrans connectés. Elle préserve le contenu des panneaux et les affectations de fichiers.

Chaque panneau possède sa propre fenêtre. [sirius-render](../../../crates/sirius-render/src/backend.rs) utilise la même passe de rendu Direct2D pour le GPU et le rendu logiciel. L’état de la sélection et du défilement est conservé en dehors du moteur de rendu. Après une réinitialisation du périphérique, les ressources graphiques peuvent donc être recréées sans réinitialiser la vue. La [détection de la cible du pointeur](../../../crates/sirius-app/src/panel/submitted.rs) utilise la dernière image soumise pour éviter de sélectionner un autre fichier lorsqu’un défilement ou une mise à jour de l’index attend encore d’être affiché.

## Contrôle local

Le [gestionnaire des requêtes de contrôle](../../../crates/sirius-app/src/control.rs) vérifie les autorisations à chaque requête. L’accès est désactivé par défaut. Les autres processus de la même session Windows peuvent utiliser les autorisations accordées. Les [boutons des widgets](../../../crates/sirius-render/src/widget.rs) référencent des identifiants que l’application recherche dans la liste locale des actions approuvées.

Les [paramètres d’accès local](../../../crates/sirius-app/src/control/access.rs) sont conservés séparément des instantanés d’espace de travail et de l’historique d’annulation. Ils comprennent le réglage L0, les réglages indépendants L1 à L3, les dossiers autorisés et les actions enregistrées sous L4. Pour réutiliser une autorisation, Sirius vérifie l’identité du dossier ou l’empreinte du fichier exécutable d’origine. Les jetons d’accès, les associations aux événements et les confirmations expirent à la fin de la session. Chaque déplacement et chaque lancement nécessitent une confirmation locale.

Les écritures dans les espaces de travail incluent `expected_revision` et `operation_id`. L’application peut renvoyer un accusé de réception conservé pour une requête identique et refuse de réutiliser l’identifiant pour une requête différente. Les [opérations sur les icônes](../../../crates/sirius-app/src/control/items.rs) vérifient également la génération de l’index, car les fichiers peuvent changer entre deux modifications de l’espace. L’application attend la confirmation du thread de stockage avant de signaler la réussite d’une écriture. Le délai du client peut expirer alors que la requête a déjà été transmise. Consultez la révision et l’historique avant de réessayer. Voir [CLI et MCP](../cli-mcp.md).

## Persistance et récupération

Le profil se trouve dans `%LOCALAPPDATA%\SiriusWorkspace`. [sirius-storage](../../../crates/sirius-storage/src/lib.rs) maintient un verrou exclusif sur le profil pendant toute la période allant de la restauration du bureau au dernier enregistrement.

| État | Enregistrement et récupération |
| --- | --- |
| Session · `workspaces/default.json` | Le thread d’écriture conserve une version précédente vérifiée dans `history/`, force l’écriture sur disque d’un fichier temporaire, le vérifie, puis le [renomme dans le même dossier](../../../crates/sirius-storage/src/atomic.rs). Au démarrage, Sirius peut restaurer une version vérifiée de l’historique et ignore les fichiers temporaires non validés. Une interruption peut entraîner la perte de modifications encore en attente en mémoire. |
| Exports d’espaces | Un instantané complet contient tous les espaces et exclut l’historique d’annulation et les accusés de réception. L’export d’un seul espace écarte aussi les autres espaces et les liens de partage. Les exports peuvent contenir des chemins locaux. Une somme de contrôle détecte les données corrompues, sans établir l’identité de l’auteur d’un fichier. |
| Visibilité des icônes de l’Explorateur · `recovery/` | Avant de [prendre en charge le bureau](../../../crates/sirius-app/src/takeover.rs), l’application vérifie que les panneaux couvrent les éléments du bureau et que les commandes de restauration sont disponibles. Un [processus de surveillance et deux enregistrements de restauration](../../../crates/sirius-shell/src/desktop.rs) doivent être prêts avant le masquage des icônes. Une fermeture normale rétablit l’état antérieur. En cas d’arrêt inopiné, l’utilitaire peut le rétablir de façon autonome. |
| Déplacements de fichiers · `moves/` | [sirius-automation](../../../crates/sirius-automation/src/lib.rs) exige une confirmation locale et vérifie de nouveau les fichiers et les dossiers autorisés. Sur un même volume, il renomme le fichier. Entre deux volumes, il copie le fichier et vérifie la destination avant de supprimer la source. Le journal des déplacements utilise la DPAPI Windows de l’utilisateur actuel. |

Le déplacement de fichier et l’enregistrement du profil sont validés séparément. Si Sirius s’arrête entre ces étapes, la [réparation des références](../../../crates/sirius-automation/src/repair.rs) vérifie les enregistrements des déplacements terminés, les autorisations actuelles et l’identité des fichiers. Elle actualise les références correspondantes sans répéter le déplacement. Annuler une modification d’espace ne peut pas remettre les fichiers à leur emplacement initial.
