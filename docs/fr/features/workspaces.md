# Espaces de travail et recherche

[Anglais](../../features/workspaces.md) · [Chinois simplifié](../../zh-CN/features/workspaces.md) · [Chinois traditionnel](../../zh-TW/features/workspaces.md) · [Japonais](../../ja/features/workspaces.md) · **Français** · [Allemand](../../de/features/workspaces.md) · [Espagnol](../../es/features/workspaces.md) · [Arabe](../../ar/features/workspaces.md)

[Documentation](../README.md)

Un espace de travail conserve les panneaux, les règles, les affectations des icônes et une disposition par configuration d’écrans. Changer d’espace modifie l’affichage du bureau. Les fichiers restent à leur emplacement.

## Créer un espace de travail

Appuyez sur **Ctrl + Alt + W** pour ouvrir **Espaces de travail**. Choisissez **Créer à partir d’un modèle**, sélectionnez un modèle et saisissez un nom unique. Sirius ouvre aussitôt le nouvel espace. Utilisez **Ctrl + Alt + Flèche droite** pour parcourir les espaces ou sélectionnez un espace par son nom dans le menu.

| Modèle | Configuration initiale |
| --- | --- |
| Quotidien | Catégories intégrées et boîte de réception |
| Développement | Ajoute des groupes pour les fichiers sources comme `.rs` et les paramètres de projet comme `.toml` |
| Recherche | Ajoute des groupes pour la bibliographie, les jeux de données et les manuscrits, notamment `.pdf`, `.csv` et `.tex` |
| Conception | Sépare les fichiers sources comme `.psd` des fichiers exportés comme `.png` |
| Minimal | Commence avec la boîte de réception et les éventuels panneaux partagés |

Utilisez **Dupliquer l’espace actuel** pour reprendre vos groupes, règles et disposition. Chaque profil peut contenir jusqu’à 32 espaces. Pour en supprimer un, passez d’abord à un autre espace, puis choisissez **Supprimer un espace de travail**. Les fichiers sur le disque restent intacts. Pour obtenir une copie indépendante à transférer sur un autre ordinateur, [exportez un espace de travail](recovery.md#transférer-un-espace-de-travail).

## Partager un panneau

Pour retrouver un panneau d’outils dans tous vos espaces, créez un groupe personnalisé, ajoutez vos raccourcis, puis choisissez **… → Partager entre les espaces de travail**. Vous pouvez aussi partager des panneaux de dossier et des cartes.

| Éléments partagés entre les espaces | Éléments propres à chaque espace |
| --- | --- |
| Titre, apparence, contenu des cartes et éléments affectés manuellement | Position du panneau, visibilité et règles de classement |

Un groupe partagé peut afficher des fichiers classés automatiquement différents selon l’espace. Si une affectation manuelle entre en conflit avec un groupe privé d’un autre espace, résolvez ce conflit avant de partager le panneau.

Désactivez le partage pour conserver le panneau dans l’espace actuel et supprimer ses copies et les règles associées ailleurs. Choisissez **Supprimer le panneau** pour le retirer de tous les espaces. Vous pouvez annuler ces deux opérations.

## Suivre des tâches

1. Appuyez sur **Ctrl + Alt + W**, choisissez **Nouvelle carte de tâches** et saisissez la première tâche.
2. Sur la carte, utilisez **… → Ajouter une tâche** pour en ajouter une autre.
3. Cochez les éléments pour mettre à jour la progression. Utilisez **Tab** ou les flèches pour vous déplacer, puis **Espace** ou **Entrée** pour activer une commande.

Cocher un élément préserve l’historique d’annulation de la disposition. Annuler la création de la carte supprime la carte elle-même. Pour recevoir une invite lorsque vous cochez le dernier élément, [associez une action locale](workflows.md#ouvrir-un-projet-lors-dun-événement). Les clients disposant du niveau L1 peuvent également [créer des widgets](../cli-mcp.md#créer-un-widget) avec du texte, des indicateurs de progression, des listes de tâches et des boutons d’action.

## Chercher dans tous les espaces

Appuyez sur **Ctrl + Alt + F**. La recherche porte sur les titres des panneaux, le texte des cartes, les tâches, les références enregistrées et les éléments directement contenus dans les dossiers Bureau et les dossiers associés. Elle compare les noms et le texte affiché sans ouvrir les documents.

Saisissez plusieurs mots pour exiger leur présence simultanée dans un résultat. Par exemple, `report pdf` peut trouver `Report-2026.pdf` même quand son extension est masquée. La liste affiche jusqu’à 500 résultats. Ajoutez un terme pour affiner la recherche.

Sélectionnez un résultat et appuyez sur **Entrée**. Un panneau, une tâche ou une référence enregistrée vous amène au panneau et à l’espace correspondants. Pour un fichier trouvé lors de l’analyse, Sirius ouvre son emplacement dans l’Explorateur. Pour chercher dans un seul panneau, utilisez le [filtre local](panels.md#retrouver-un-élément-ou-réparer-une-référence).
