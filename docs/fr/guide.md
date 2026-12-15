# Premiers pas

[Anglais](../guide.md) · [Chinois simplifié](../zh-CN/guide.md) · [Chinois traditionnel](../zh-TW/guide.md) · [Japonais](../ja/guide.md) · **Français** · [Allemand](../de/guide.md) · [Espagnol](../es/guide.md) · [Arabe](../ar/guide.md)

[Documentation](README.md)

Sirius fonctionne sous Windows 11 x64. Ce guide traduit en français les libellés de l’interface en chinois simplifié. Le bouton **…** ouvre le menu d’un panneau.

## Choisir comment lancer Sirius

| Édition | Marche à suivre |
| --- | --- |
| Avec installation | Lancez le programme d’installation. Il installe Sirius pour l’utilisateur actuel dans `%LOCALAPPDATA%\Programs\Sirius Workspace`, crée des raccourcis pour Sirius et la restauration du bureau dans le menu Démarrer et active le menu contextuel du bureau lors d’une première installation. |
| Portable | Décompressez toute l’archive ZIP dans un dossier permanent. Lancez-y `sirius-app.exe`. Conservez l’utilitaire Shell et les exécutables CLI et MCP dans le même dossier que l’application. |
| Sources | Suivez les instructions pour [exécuter Sirius à partir des sources](../../README.fr.md#exécuter-sirius-à-partir-des-sources) et compiler les quatre programmes. |

Les trois éditions utilisent les mêmes données dans `%LOCALAPPDATA%\SiriusWorkspace`. Vous conservez vos paramètres en changeant d’édition. Quittez l’instance en cours avant d’en lancer une autre.

## Premier lancement

Sirius analyse les dossiers Bureau personnel et public, y compris les emplacements redirigés. Par défaut, il tente de prendre en charge le bureau. Avant de masquer les icônes Windows, il attend la fin de l’analyse et vérifie que les panneaux sont visibles et que l’icône de notification, le raccourci et l’utilitaire de restauration sont prêts. Les panneaux affichent les fichiers et les dossiers. Pendant la prise en charge, Windows masque également les icônes système comme la Corbeille.

1. Faites un clic droit sur l’icône Sirius dans la zone de notification et ouvrez les **Paramètres**. Vérifiez l’état de la prise en charge dans **Préférences et système**. Désactivez **Prendre en charge le bureau au démarrage** pour conserver les icônes Windows à côté des panneaux. **Prendre en charge maintenant** active la prise en charge pour la session en cours.
2. Choisissez **… → Nouveau groupe**. Cliquez sur son titre, saisissez un nom et appuyez sur **Entrée**. Faites glisser une icône dans le nouveau groupe. Le fichier reste dans son dossier d’origine.
3. Cliquez sur l’icône de notification pour masquer ou afficher les panneaux. Faites un clic droit pour ouvrir les paramètres, changer d’espace de travail ou quitter Sirius.

Si les deux jeux d’icônes restent visibles, vérifiez l’état dans **Préférences et système**. Rétablissez les panneaux masqués qui contiennent des éléments du bureau et appuyez sur **F5** dans un panneau pour relancer l’analyse. Si une autre application utilise déjà le raccourci de restauration, Sirius laisse les icônes Windows dans leur état initial.

## Raccourcis globaux

| Raccourci | Fonction |
| --- | --- |
| **Ctrl + Alt + Espace** | Masquer ou afficher temporairement tous les panneaux de Sirius. |
| **Ctrl + Alt + W** | Ouvrir le menu des espaces de travail. |
| **Ctrl + Alt + Flèche droite** | Passer à l’espace suivant. |
| **Ctrl + Alt + F** | Chercher dans tous les espaces. |
| **Ctrl + Alt + R** | Rétablir la visibilité des icônes Windows et désactiver la prise en charge automatique. |

Si un raccourci est indisponible, utilisez le menu de la zone de notification. Dans **Paramètres → Préférences et système**, activez **Lancer à l’ouverture de session** pour démarrer Sirius automatiquement. L’option **Menu contextuel du bureau** ajoute ou supprime les commandes du bureau. En mode classique, faites un clic droit sur le fond du bureau et sélectionnez **Afficher plus d’options**.

## Restaurer les icônes du bureau Windows

Le raccourci **Ctrl + Alt + R** et la commande **Restaurer les icônes Windows et désactiver la prise en charge automatique** du menu de notification rétablissent la visibilité des icônes telle qu’elle était avant la prise en charge. Si les icônes étaient déjà masquées, elles le restent. Quitter normalement Sirius rétablit la visibilité sans modifier la préférence de démarrage.

Si la fenêtre principale ou l’icône de notification ne répond plus, sélectionnez **Restaurer les icônes du bureau Windows** dans le menu Démarrer ou exécutez cette commande dans PowerShell depuis le dossier du programme.

```powershell
.\sirius-shell.exe --recover
```

Si l’Explorateur redémarre, attendez le chargement du bureau et réessayez. Si l’enregistrement de restauration d’origine est illisible, faites un clic droit sur le bureau Windows et réglez manuellement **Affichage → Afficher les éléments du Bureau**.

## Mettre à jour ou supprimer Sirius

- **Mise à jour.** [Exportez d’abord un instantané complet](features/recovery.md#exporter-un-instantané-complet). Attendez la confirmation, quittez Sirius depuis la zone de notification et fermez les clients connectés. Lancez le nouveau programme d’installation ou décompressez la nouvelle édition portable dans un dossier distinct. Certaines anciennes versions peuvent refuser un profil enregistré par une version plus récente. Conservez l’instantané créé avant la mise à jour.
- **Installation interrompue.** Attendez la fermeture du programme d’installation. Laissez les sauvegardes et `.sirius-setup-pending` en place. Relancez le même programme d’installation pour rétablir l’installation précédente. S’il signale que des fichiers ont été modifiés par un autre programme, conservez les sauvegardes.
- **Édition installée.** Quittez Sirius, puis désinstallez-le dans **Paramètres → Applications → Applications installées** de Windows. Les fichiers du bureau, les préférences, les dispositions et les sauvegardes sont conservés.
- **Édition portable.** Désactivez le menu du bureau et le lancement à l’ouverture de session avant de quitter Sirius. Rétablissez les icônes Windows avant de supprimer le dossier du programme.

Vous pouvez ensuite [organiser les icônes à l’aide de règles](features/panels.md) ou [créer un deuxième espace de travail](features/workspaces.md).
