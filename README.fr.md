# Sirius Workspace 2.6.2.23

[English](README.md) · [简体中文](README.zh-CN.md) · [繁體中文](README.zh-TW.md) · [日本語](README.ja.md) · **Français** · [Deutsch](README.de.md) · [Español](README.es.md) · [العربية](README.ar.md)

[Documentation](docs/fr/README.md) · [Architecture](docs/fr/architecture/README.md) · [CLI et MCP](docs/fr/cli-mcp.md)

Sirius Workspace organise votre bureau Windows 11 x64 en panneaux. Chaque espace de travail a sa propre disposition et un raccourci permet de passer de l’un à l’autre. Vous pouvez par exemple réserver un espace aux fichiers d’un projet et partager un panneau d’outils entre tous vos espaces. Regrouper, trier ou épingler des icônes laisse les fichiers à leur emplacement d’origine.

> **Icônes du bureau** · Au premier lancement, Sirius tente de masquer les icônes du bureau Windows pour afficher vos fichiers et dossiers dans des panneaux. Windows masque aussi les icônes système comme la Corbeille. Appuyez sur **Ctrl + Alt + R** pour afficher ou masquer les icônes Windows pendant cette session. Pour désactiver la prise en charge automatique au démarrage, utilisez le menu de la zone de notification.

## Premiers pas

Téléchargez le programme d’installation ou l’archive ZIP portable depuis [GitHub Releases](https://github.com/nullutz/Sirius/releases/latest). Sirius utilise la langue d’affichage de Windows ou, si elle n’est pas prise en charge, l’anglais. Choisissez l’une des huit langues dans **Paramètres → Préférences et système → Langue**.

1. Lancez le programme d’installation ou décompressez toute l’archive portable et ouvrez `sirius-app.exe`. Conservez `sirius-shell.exe`, `sirius-cli.exe` et `sirius-mcp.exe` dans le même dossier. Les deux éditions utilisent le même profil pour votre compte Windows.
2. Dans un panneau, choisissez **… → Nouveau groupe**. Cliquez sur son titre pour le renommer. Faites glisser les icônes jusqu’à la ligne d’insertion ou déplacez le panneau en faisant glisser sa barre de titre.
3. Appuyez sur **Ctrl + Alt + W** pour ouvrir les espaces de travail. Créez un espace à partir d’un modèle, puis parcourez vos espaces avec **Ctrl + Alt + Flèche droite**.

Avant toute mise à jour, exportez un instantané complet via **Paramètres → Disposition et sauvegardes → Exporter un instantané**. Attendez la confirmation de l’enregistrement, puis quittez Sirius depuis la zone de notification. Votre profil se trouve dans `%LOCALAPPDATA%\SiriusWorkspace`. Les instantanés peuvent contenir des chemins privés et du texte de vos cartes. Ne les joignez pas à des signalements publics.

## Trouver une fonctionnalité

| Tâche | Guide |
| --- | --- |
| Installer ou mettre à jour Sirius, rétablir les icônes Windows | [Premiers pas](docs/fr/guide.md) |
| Regrouper par extension, réordonner des éléments ou épingler une icône | [Panneaux, icônes et règles](docs/fr/features/panels.md) |
| Partager un panneau, suivre des tâches ou chercher dans plusieurs espaces | [Espaces de travail et recherche](docs/fr/features/workspaces.md) |
| Aligner les panneaux, régler les couleurs ou récupérer les panneaux d’un autre écran | [Disposition et apparence](docs/fr/features/layout.md) |
| Annuler une modification, enregistrer une disposition ou restaurer un profil | [Sauvegardes et restauration](docs/fr/features/recovery.md) |
| Déplacer des fichiers sur le disque ou proposer d’ouvrir un projet lors d’un changement d’espace | [Déplacement de fichiers et automatisation](docs/fr/features/workflows.md) |

Appuyez sur **Ctrl + Alt + F** pour lancer une recherche ou sur **Ctrl + Alt + Espace** pour afficher ou masquer les panneaux. Si l’application ne répond plus, sélectionnez **Restaurer les icônes du bureau Windows** dans le menu Démarrer ou exécutez `sirius-shell.exe --recover` depuis le dossier du programme.

## Exécuter Sirius à partir des sources

Utilisez Windows 11 x64, la chaîne d’outils Rust MSVC, les outils de développement de bureau C++ de Visual Studio et le SDK Windows. Dans PowerShell, à la racine du dépôt, compilez ensemble les quatre exécutables.

```powershell
cargo build --locked --release -p sirius-app -p sirius-shell -p sirius-cli -p sirius-mcp
```

Quand vous lancez `target\release\sirius-app.exe`, Sirius utilise le profil de votre compte Windows. La version de la chaîne d’outils est fixée dans [rust-toolchain.toml](rust-toolchain.toml). Les liens relatifs vers la documentation renvoient au dépôt des sources.

## Licence

Sirius Workspace est distribué sous [licence MIT](LICENSE).
