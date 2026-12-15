# Déplacement de fichiers et automatisation

[English](../../features/workflows.md) · [简体中文](../../zh-CN/features/workflows.md) · [繁體中文](../../zh-TW/features/workflows.md) · [日本語](../../ja/features/workflows.md) · **Français** · [Deutsch](../../de/features/workflows.md) · [Español](../../es/features/workflows.md) · [العربية](../../ar/features/workflows.md)

[Documentation](../README.md)

Ouvrez **Contrôle et automatisation** depuis le menu de notification ou les paramètres. Même si l’accès CLI et MCP est désactivé, vous pouvez autoriser des dossiers et enregistrer des actions pour un usage local. Sirius conserve ces choix après un redémarrage. Les associations aux événements expirent à la fin de la session.

Si vous désactivez L0 ou révoquez toutes les autorisations, Sirius supprime les autorisations d’accès aux dossiers et les actions enregistrées. Vous pouvez aussi les révoquer séparément.

## Déplacer des fichiers sur le disque

**Déplacer une icône vers un groupe laisse le fichier en place. Confirmer un déplacement de fichier modifie son chemin sur le disque.** L’annulation de disposition et les instantanés d’espaces de travail ne peuvent pas remettre les fichiers à leur emplacement initial.

1. Choisissez **Dossiers autorisés → Autoriser un dossier**. Autorisez l’accès aux dossiers source et de destination sur des disques locaux. Si la sélection couvre plusieurs dossiers sources, autorisez chacun d’entre eux.
2. Sélectionnez de 1 à 100 fichiers ordinaires dans un panneau. Faites un clic droit et choisissez **Prévisualiser le déplacement de fichiers**. Sirius doit pouvoir vérifier chaque fichier. Les dossiers, liens, fichiers disponibles uniquement en ligne et chemins réseau sont exclus.
3. Sélectionnez une destination autorisée. En cas de conflit de noms, choisissez d’interrompre le traitement du lot, d’ignorer les fichiers en conflit ou de numéroter les nouveaux noms.
4. Vérifiez les chemins et les noms dans **Confirmer le déplacement de fichiers**. Annulez pour laisser les fichiers intacts. Après confirmation, vérifiez le nombre de fichiers déplacés et ignorés.

L’autorisation s’applique au dossier d’origine. Si un autre dossier prend sa place au même emplacement, vérifiez-le avant de lui accorder une autorisation.

Après un déplacement, Sirius met à jour les références vérifiées. Si l’accès [CLI ou MCP](../cli-mcp.md#déplacer-des-fichiers-ou-lancer-des-applications) dispose du niveau L3, les clients peuvent demander des aperçus qui révèlent les noms de fichiers. Chaque déplacement effectif exige toujours une confirmation sur cet ordinateur.

## Reprendre un déplacement interrompu

Un lot peut s’interrompre après le déplacement de certains fichiers. Vérifiez les deux dossiers avant de lancer une nouvelle opération.

- **Des fichiers restent à déplacer.** Vérifiez que les dossiers concernés sont toujours autorisés. Choisissez **Reprendre les déplacements interrompus**, sélectionnez la transaction et examinez-la avant de continuer.
- **Le déplacement est terminé mais une référence pointe vers l’ancien chemin.** Vérifiez que les dossiers d’origine, intermédiaires et de destination sont autorisés. Choisissez **Réparer les références épinglées aux fichiers déplacés**. Sirius vérifie les enregistrements des déplacements terminés et l’identité des fichiers, puis met à jour les références correspondantes dans le profil et l’historique d’annulation. Cette opération laisse les fichiers en place.

Si un ancien chemin a été réutilisé ou si la correspondance est ambiguë, Sirius laisse la référence inchangée. Après avoir vérifié l’emplacement de l’élément, utilisez **Localiser le fichier** sur la référence rompue.

## Ouvrir un projet lors d’un événement

Par exemple, Sirius peut vous proposer d’ouvrir votre éditeur lorsque vous passez à un espace de travail Développement.

1. Passez à l’espace cible. Dans **Contrôle et automatisation → L4 Actions autorisées**, choisissez **Enregistrer un lanceur de projet**. Donnez un identifiant à l’action, par exemple `open_editor`, choisissez un fichier `.exe` local et sélectionnez le dossier du projet. Sirius transmet ce dossier en argument. Utilisez **Enregistrer une application** pour une application sans projet.
2. Vérifiez l’exécutable et le dossier avant d’autoriser l’accès. Sous **À l’ouverture de cet espace**, sélectionnez l’action. Pour déclencher une action lorsque vous terminez une liste de tâches, choisissez **À la fin d’une liste de tâches**.
3. Au prochain événement correspondant, Sirius attend l’enregistrement de la modification et demande votre accord avant le lancement. Quitter l’espace, décocher une tâche terminée ou révoquer l’action peut annuler une demande en attente.

Sélectionnez **Aucune action** pour dissocier une action d’un événement. Enregistrez de nouveau une application si son exécutable change. Les clients autorisés peuvent demander une action enregistrée en indiquant son identifiant. Seul l’utilisateur local peut approuver le lancement.

## Réutiliser les paramètres d’automatisation

Dans **Modèles de flux de travail**, choisissez **Enregistrer le flux actuel comme modèle**. Le fichier `Sirius-Workflow-<name>.json` contient les associations aux événements et les identifiants des actions. Les chemins des applications, les dossiers de projets et les autorisations restent sur l’ordinateur local.

Passez à l’espace de destination et choisissez **Copier depuis un autre espace** ou **Appliquer un fichier modèle**. Enregistrez localement les actions manquantes. Si un identifiant est indisponible, choisissez une autre action approuvée ou laissez l’événement sans action. La confirmation remplace les deux associations de cet espace et annule ses demandes en attente. Appliquer un modèle ne lance aucune application.

Après un redémarrage, réappliquez le modèle ou associez de nouveau les actions aux événements. **Effacer le flux de travail actuel** supprime les deux associations tout en conservant les actions enregistrées et les modèles sauvegardés.
