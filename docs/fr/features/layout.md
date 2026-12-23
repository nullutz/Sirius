# Disposition et apparence

[English](../../features/layout.md) · [简体中文](../../zh-CN/features/layout.md) · [繁體中文](../../zh-TW/features/layout.md) · [日本語](../../ja/features/layout.md) · **Français** · [Deutsch](../../de/features/layout.md) · [Español](../../es/features/layout.md) · [العربية](../../ar/features/layout.md)

[Documentation](../README.md)

Chaque espace de travail mémorise une disposition par combinaison d’écrans. Disposez les panneaux une première fois avec un écran externe connecté, puis une seconde fois sur le seul écran du portable. Sirius pourra rappeler la disposition correspondante lorsque vous reconnecterez l’écran.

## Disposer les panneaux

| Objectif | Action |
| --- | --- |
| Déplacer et aligner | Faites glisser la barre de titre. Des repères apparaissent près des bords des autres panneaux visibles sur le même écran. Relâchez pour aligner le panneau, éloignez-vous pour ignorer le repère ou appuyez sur **Échap** pour annuler. |
| Redimensionner ou replier | Faites glisser le coin inférieur droit. Cliquez sur la zone vide de la barre de titre (ou double-cliquez sur le titre) pour replier ou déplier le panneau. |
| Immobiliser un panneau | Choisissez **… → Verrouiller la position**. Utilisez **Verrouiller la disposition** dans le menu de notification pour verrouiller l’ensemble. |
| Éliminer les chevauchements | Appuyez sur **Ctrl + Alt + W** et choisissez **Disposer les panneaux visibles en mosaïque**. Sirius traite chaque écran séparément et ignore les panneaux verrouillés, masqués ou associés à des écrans déconnectés. Annulez toute la réorganisation avec **Ctrl + Z**. |
| Masquer un panneau | Choisissez **… → Masquer le panneau**. Rétablissez-le via **Visibilité des panneaux** dans le menu de notification. |

**Ctrl + Alt + Espace** masque ou affiche temporairement tous les panneaux. Pour utiliser la souris, ouvrez **Espaces de travail** et activez **Double-cliquer sur une zone vide du bureau pour afficher ou masquer les panneaux**. Cette option reste active pour la session en cours. Si Sirius ne peut pas déterminer si la zone est vide, il ignore le double-clic.

## Retrouver un panneau après un changement d’écran

Sirius suspend l’enregistrement de la disposition pendant les changements d’écran ou de mise à l’échelle. Attendez que la configuration se stabilise avant d’apporter des modifications.

1. Vérifiez **Visibilité des panneaux** dans le menu de notification. Si tous les panneaux ont disparu après **Win + D**, cliquez sur l’icône de notification pour les rétablir.
2. Si vous avez débranché un écran, choisissez **Rappeler les panneaux hors ligne**. Les panneaux redeviennent temporairement accessibles. Faites glisser un panneau rappelé pour enregistrer une nouvelle position sur un écran disponible.
3. Si vous avez du mal à distinguer deux écrans du même modèle, [enregistrez un instantané](recovery.md#exporter-un-instantané-complet). Ouvrez **Paramètres → Disposition et sauvegardes → Associer un écran**, identifiez l’écran à l’aide de ses coordonnées et choisissez **Créer une association distincte**. Le même menu permet de supprimer une association manuelle.

## Personnaliser un panneau

Choisissez **… → Paramètres → Apparence des panneaux**. Le panneau actuel est présélectionné. Vous pouvez en choisir un autre, même masqué. Pour accéder aux préréglages rapides, utilisez **… → Apparence**.

- Choisissez une teinte sur la bande, puis ajustez la saturation et la luminosité dans la zone de couleur. Vous pouvez aussi saisir six chiffres hexadécimaux, par exemple `4285F4`, puis appuyer sur **Entrée**. Utilisez les flèches pour affiner le réglage et **Page précédente** ou **Page suivante** pour changer de teinte.
- Réglez l’opacité (25 à 100 %), la taille des icônes (16 à 96) ou le rayon des coins (0 à 64). Les dimensions s’adaptent à l’échelle de l’écran. Faites glisser pour prévisualiser, relâchez pour enregistrer ou appuyez sur **Échap** pour annuler.
- **Rétablir l’apparence par défaut** réinitialise ces quatre paramètres pour le panneau sélectionné. Après confirmation, **Appliquer à tous** les copie sur tous les panneaux de l’espace actuel. Les panneaux partagés répercutent le changement dans les autres espaces. Une seule annulation suffit pour revenir en arrière.

## Régler le rendu

Ouvrez **Paramètres → Préférences et système** pour activer **Panneaux sombres** ou utiliser le GPU via **Accélération matérielle**. Si un panneau passe au rendu logiciel, choisissez **Réessayer le rendu** une fois le périphérique de nouveau opérationnel.

L’effet **Verre dépoli** est désactivé par défaut. Il nécessite l’accélération matérielle, une opacité inférieure à 100 % pour que l’arrière-plan soit visible et la prise en charge de la transparence par Windows. Le rendu logiciel suspend l’effet. Le mode **Économie d’énergie** rend les panneaux opaques et suspend l’effet sans écraser les valeurs d’opacité enregistrées.
