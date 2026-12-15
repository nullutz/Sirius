# Panneaux, icônes et règles

[Anglais](../../features/panels.md) · [Chinois simplifié](../../zh-CN/features/panels.md) · [Chinois traditionnel](../../zh-TW/features/panels.md) · [Japonais](../../ja/features/panels.md) · **Français** · [Allemand](../../de/features/panels.md) · [Espagnol](../../es/features/panels.md) · [Arabe](../../ar/features/panels.md)

[Documentation](../README.md)

Utilisez un groupe pour réunir des éléments issus de plusieurs dossiers. Pour suivre le contenu d’un seul dossier au fil de ses modifications, utilisez un panneau de dossier. Dans les deux cas, les panneaux affichent des références à vos fichiers.

## Choisir un panneau

| Objectif | Marche à suivre |
| --- | --- |
| Réunir des icônes | Choisissez **… → Nouveau groupe**. Faites-y glisser des icônes du bureau ou sélectionnez **Ajouter une référence à un fichier** pour référencer un fichier d’un autre dossier. |
| Suivre un dossier | Faites un clic droit sur l’icône de notification et sélectionnez **Ajouter un panneau de dossier**. Le panneau affiche les éléments directement contenus dans le dossier. Utilisez **… → Changer de dossier associé** pour en choisir un autre. |
| Suivre une liste de tâches | Créez une [carte de tâches](workspaces.md#suivre-des-tâches). Seuls les groupes intégrés et personnalisés acceptent les icônes déposées pour les regrouper. |

Cliquez sur le titre d’un panneau ou appuyez sur **F2** pour le renommer. Appuyez sur **Entrée** ou **Tab** pour enregistrer, ou sur **Échap** pour annuler. Renommer un panneau de dossier change uniquement son titre. Utilisez **Masquer le panneau** pour le garder hors de vue. **Supprimer le panneau** efface également ses règles et ses références. Supprimer un panneau partagé affecte tous les espaces de travail.

## Sélectionner et organiser les icônes

Choisissez **… → Vue en liste** ou **Vue en grille** pour modifier l’affichage des fichiers. Tracez un rectangle de sélection à la souris ou utilisez **Ctrl** et **Maj** pour sélectionner plusieurs éléments. Cliquez dans une zone vide du panneau ou du bureau pour effacer la sélection. Utilisez les flèches pour vous déplacer, puis appuyez sur **Entrée** ou double-cliquez pour ouvrir un élément.

- **Affecter un groupe.** Faites glisser les icônes dans un groupe intégré ou personnalisé, ou faites un clic droit et choisissez **Déplacer vers un groupe**. Les affectations manuelles priment sur les règles.
- **Choisir l’ordre.** Déposez les éléments sur la ligne d’insertion. Dans une grille, visez la moitié gauche ou droite d’une icône. Dans une liste, visez la moitié supérieure ou inférieure d’une ligne. Un dépôt dans une zone vide ajoute la sélection à la fin. Appuyez sur **Échap** ou faites un clic droit pour annuler le glisser-déposer.
- **Trier.** Un dépôt fait passer le groupe de destination en **Ordre manuel**. Dans **… → Trier**, choisissez le nom, la date de dernière modification, la taille ou le type. Revenir à l’ordre manuel rétablit l’ordre enregistré. Les panneaux de dossier proposent uniquement des tris automatiques.
- **Garder un élément en tête.** Faites un clic droit et choisissez **Épingler en haut**. Les éléments épinglés sont triés ensemble, avant les autres. Choisissez **Désépingler** pour replacer l’élément dans l’ordre normal du même groupe.

Réordonner un élément classé automatiquement au sein de son groupe le laisse soumis au classement automatique. Pour retirer une affectation manuelle, faites un clic droit sur l’élément du bureau et choisissez **Rétablir le regroupement automatique**.

## Classer les nouveaux fichiers à l’aide de règles

Par exemple, créez un groupe **Rapports**, puis choisissez **… → Ajouter une règle de classement → Extension**. Saisissez `pdf,docx`. Les nouveaux fichiers correspondants du bureau apparaîtront dans Rapports, sauf si une règle antérieure ou une affectation manuelle est prioritaire.

| Règle | Exemple | Critère |
| --- | --- | --- |
| Extension | `pdf,docx` | Extensions séparées par des virgules, sans distinction de casse |
| Préfixe | `Report-` | Début du nom de fichier, sans distinction de casse |
| Expression régulière | `^Report-[0-9]{4}\.pdf$` | Nom du fichier, sensible à la casse par défaut |
| Dossier source | Sélectionnez un dossier Bureau | Dossier parent direct de l’élément |

Sirius vérifie d’abord les affectations manuelles, puis applique la première règle correspondante. À défaut, il essaie les catégories intégrées et, en dernier recours, la boîte de réception. Ces règles s’appliquent aux éléments du bureau. Un panneau de dossier suit toujours son dossier associé.

Appuyez sur **Ctrl + Alt + W** et choisissez **Gérer les règles de classement** pour changer leur ordre, modifier une condition ou une destination, ou supprimer une règle. Dans le menu de notification, **Organiser le bureau** rétablit les catégories intégrées manquantes et relance l’analyse tout en conservant les affectations manuelles.

## Retrouver un élément ou réparer une référence

- Saisissez du texte dans un panneau ou appuyez sur **Ctrl + F** pour filtrer les noms de fichiers par fragment. **Ctrl + A** sélectionne tous les résultats. Appuyez sur **Échap** pour effacer le filtre ou sur **F5** pour relancer l’analyse.
- Les libellés des fichiers masquent la dernière extension. Par exemple, `Editor 6.4.lnk` apparaît sous la forme `Editor 6.4`. Les dossiers et les fichiers dont le nom commence par un point, comme `.gitignore`, conservent leur nom. Les recherches portent toujours sur le nom complet.
- Faites un clic droit sur une référence manquante et choisissez **Localiser le fichier** pour retrouver l’original. Choisissez **Supprimer la référence** pour retirer une référence externe ou rompue sans effacer le fichier.

## Actions qui affectent les fichiers

Faites un clic droit sur un élément et choisissez **Menu contextuel Windows** pour accéder aux commandes natives. Pour agir sur plusieurs éléments, sélectionnez de 2 à 128 éléments vérifiables dans le même dossier et contrôlez le nombre indiqué dans le menu. Les commandes Windows et les dépôts dans d’autres applications peuvent déplacer, exécuter ou supprimer des fichiers. L’annulation de disposition dans Sirius ne peut pas inverser ces actions. Pour déplacer des fichiers dans Sirius, utilisez la fonction distincte d’[aperçu du déplacement](workflows.md#déplacer-des-fichiers-sur-le-disque).
