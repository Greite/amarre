# Amarre — refonte de l'interface

Date : 2026-12-10
Statut : implémenté et publié (2026.12.5) ; gate manuel du 2026-12-10 passé, sauf quatre vérifications partielles laissées non cochées (`docs/ui-checklist.md`, section « UI redesign »)

## 1. Objectif

Rendre l'app jolie et plus lisible, sur toutes ses surfaces : formulaire, haut du détail, barre latérale, Réglages, À propos, dialogues et écran vide. L'identité visuelle (palette Marine / Graphite, Inter, logo) ne change pas : `2026-12-10-identite-visuelle-design.md` reste la référence des couleurs et des polices. Cette spec en remplace les « moments de marque » qui touchent au détail (carte d'état) et à About.

Tailles de référence : fenêtre par défaut 900 × 600, minimum 720 × 480 (`ui/window.rs`). Chaque écran ci-dessous tient au minimum sans tronquer un état ni masquer une action.

### Décisions

| Surface | Décision |
|---|---|
| Formulaire | Groupes façon Réglages système : sections titrées, blocs arrondis, libellé à gauche, champ à droite |
| Haut du détail | En-tête sur une ligne (nom, pastille d'état, actions), route `distant → local` dessous ; plus de carte d'état |
| Barre latérale | Une tuile d'icône serveur par ligne, l'état en badge qui garde sa forme |
| Réglages | Dialogue à panneaux, avec une colonne de rubriques ; About devient le dernier panneau |
| Dialogues | Alignés à gauche, icône en tuile teintée selon la gravité, boutons à droite |
| Écran vide | Sobre : logo, titre, une phrase, deux boutons |
| Mise en œuvre | Un module `ui/layout.rs` partagé par le formulaire, les Réglages et les dialogues |

## 2. Briques communes : `ui/layout.rs`

Un seul système de mise en page, construit sur les composants `gpui-kit` déjà utilisés. Pas de dépendance nouvelle, pas de composant `setting::Settings` de `gpui-component` (il impose un champ de recherche et une navigation en arbre).

- `section(titre)` : titre de section en petites capitales, `muted_foreground`.
- `group(rangées)` : bloc arrondi, fond et bordure du thème (un `div` stylé), séparateurs fins entre les rangées.
- `row(libellé, contrôle)` : libellé dans une colonne de 112 px, contrôle à droite ; une erreur optionnelle s'affiche sous le contrôle, en `danger`, avec le champ fautif encadré en `danger`. Plusieurs erreurs s'empilent, chacune avec son texte.
- `toggle_row(libellé, interrupteur)` : libellé sur toute la largeur, interrupteur à droite.
- `alert_icon(icône, couleur)` : tuile d'icône des dialogues, passée à `AlertDialog::icon` (§7).
- Contrôles segmentés : `ButtonGroup` de `gpui-component` à la place des `RadioGroup` horizontaux.

La largeur de la colonne des libellés est une constante de `layout.rs` : c'est une mise en page, pas un réglage du moteur (`engine::config` n'est pas concerné). Couleurs uniquement par les jetons du thème ; icônes Lucide du catalogue `gpui_kit_assets::IconName`.

## 3. Formulaire

Trois sections, dans cet ordre :

- **Serveur** : Nom ; Hôte et Port sur une même rangée (Port : champ de 64 px, chiffres seulement, sans boutons − / +) ; Utilisateur ; Dossier distant (monospace).
- **Authentification** : rangée « Méthode » avec le segment Agent SSH / Clé / Mot de passe.
  - Clé : rangée « Clé privée », champ monospace et « Choisir… ».
  - Mot de passe : aide sous le segment, « Demandé si nécessaire lors d'un test ou d'un montage. » (un test lit aussi le coffre, et un test de brouillon peut demander le secret sans proposer de le mémoriser).
- **Montage** :
  - macOS : Point de montage (monospace) et « Choisir… ».
  - Windows : segment Lettre de lecteur / Dossier ; liste des lettres, ou champ et « Choisir… ».
  - « Monter au lancement » (interrupteur).
  - macOS seulement : « Masquer les fichiers macOS (._*, .DS_Store) », interrupteur et bouton d'aide « ? » (`circle-question-mark`).
    - L'aide longue (`form.hide_macos_description`) s'ouvre au survol et au clavier : le bouton prend le focus, Entrée ou Espace ouvre le même texte dans une bulle. Elle n'est plus affichée en permanence.
    - Option active : un avertissement court reste visible sous la rangée, en `warning` : « Les tags et commentaires Finder sont perdus au démontage. » L'option jette ces métadonnées (spec principale §3), le texte ne doit pas se cacher derrière l'aide.

Pied inchangé : « Supprimer » à gauche, « Tester » et « Enregistrer » à droite, résultat du test et « Appliqué au prochain montage » comme aujourd'hui. Les messages d'erreur existants (`[form.error]`) ne changent pas, seule leur place change.

## 4. Haut du détail

Remplace la carte d'état teintée.

- **Ligne 1** : nom du profil (titre), pastille d'état, puis les actions alignées à droite.
  - Pastille : forme d'état (`status::shape_element`) et texte d'état (`status_view`), suivis de « · durée » quand le volume est monté. Fond et bordure teintés du ton de l'état à faible opacité (les constantes `CARD_TINT*` deviennent celles de la pastille) ; neutre quand démonté.
  - Actions : bouton icône `folder-open` quand le volume est monté, avec l'info-bulle « Ouvrir dans le Finder » (« Ouvrir dans l'Explorateur » sous Windows), puis le bouton principal Monter, Démonter ou Réessayer. Pas d'icône d'ouverture en échec.
- **Ligne 2** : `user@host:chemin → point de montage`, en monospace, `muted_foreground`.
- **Échec** : la pastille dit « Échec » seul ; la cause longue (`[error]`) s'affiche en entier sous la route, en `danger`.
- **Petite fenêtre** : la ligne 1 passe à la ligne au lieu de tronquer : la pastille descend sous le nom, entière. Les deux actions forment un groupe qui reste à droite et passe à la ligne d'un bloc. La route passe aussi à la ligne. Rien n'est coupé par une ellipse.

Mesuré sur maquette : en 900 × 600, en-tête d'une ligne avec « Monté · lecture seule (serveur sans fsync) · 3 min » ; en 720 × 480, pastille sous le nom, entière, sans débordement horizontal.

## 5. Barre latérale

- Filtre en haut, inchangé.
- Chaque ligne : une tuile de 30 px avec l'icône Lucide `server`, le nom, et un sous-titre « hôte · état court » sur une seule ligne : « Échec » sans la cause, « Monté » sans la lecture seule ; l’hôte s’abrège, jamais l’état. La cause et la lecture seule sont dans l’en-tête du détail. Le sous-titre omet l’état quand le profil est démonté.
- **Badge** en bas à droite de la tuile : la forme d'état, jamais une simple pastille de couleur. ● monté, anneau qui tourne pendant connexion, reconnexion et démontage (statique si l'OS réduit les animations), ▲ échec, ○ démonté. La couleur ne fait que renforcer la forme.
- Ligne sélectionnée : fond `primary`, tuile et texte en clair, badge cerclé de `primary`.
- Pied inchangé : « Nouvelle connexion » à gauche, réglages (icône `settings`) à droite. Quand la barre est trop étroite, le libellé se coupe par une ellipse et l'icône reste visible.

## 6. Réglages et À propos

Un dialogue dans la fenêtre principale, comme aujourd'hui, large de 640 px, dont le contenu mesure 400 px de haut (les marges du dialogue s'y ajoutent). Colonne de rubriques de 180 px à gauche, panneau à droite.

| Rubrique | Icône | Contenu |
|---|---|---|
| Général | `settings` | « Lancer à l'ouverture de session », avec sa phrase d'explication ; Langue |
| Apparence | `sun-moon` | Thème en trois vignettes : Système (moitié claire, moitié sombre), Clair, Sombre ; une phrase sur « Système » |
| Connexions | `server` | « Importer depuis ~/.ssh/config », phrase d'explication, bouton « Importer… » qui ouvre le dialogue d'import |
| Assistance | `life-buoy` | Mises à jour : la version installée, et « Rechercher » seulement si `state.updates` (sans updater ou depuis un DMG en lecture seule, la version seule). Diagnostic : « Ouvrir le dossier » des journaux |
| À propos | `info` | Logo 64 px, « Amarre », version, licence, accroche, lien vers le dépôt, mention WinFsp (Windows), licences tierces en défilement |

- Les vignettes de thème lisent leurs couleurs dans `theme.json` (thèmes clair et sombre), jamais de hex en dur.
- `settings::open` prend la rubrique à afficher. L'action `About` (menu de l'app ; le tray n'a pas d'entrée À propos) ouvre la fenêtre principale et ce dialogue sur « À propos ». Le dialogue About séparé disparaît : `ui/about.rs` ne garde que le contenu du panneau et ses tests.
- Navigation au clavier : `↑` / `↓` dans la colonne, Tab vers le panneau.

## 7. Dialogues

Tous les dialogues (clé d'hôte inconnue ou changée, mot de passe, phrase de passe, forcer le démontage, modifications non enregistrées, supprimer, mise à jour) suivent `layout::alert_icon(icône, couleur)`, passé à `AlertDialog::icon` ; le dialogue d'import est un dialogue de liste, sans tuile de gravité :

- tuile d'icône de 40 px à gauche, teintée selon la gravité : `primary` pour une demande (`key-round` pour un secret, `shield-alert` pour une clé inconnue, `download` pour une mise à jour), `danger` pour une action risquée (`triangle-alert`) ;
- titre, puis le texte, alignés à gauche ; boutons à droite.

Cas particuliers :

- **Clé changée** : empreintes enregistrée et reçue dans des blocs monospace, la nouvelle bordée de `danger`. « Annuler » est le bouton principal, « Remplacer la clé » un bouton `danger` à teinte douce ; de même pour forcer le démontage, abandonner les modifications et supprimer.
- **Mot de passe, phrase de passe** : chemin de la clé sous le titre pour une phrase de passe (comme aujourd'hui), champ masqué avec le focus. Case « Mémoriser dans le trousseau » (macOS) ou « Mémoriser dans le Gestionnaire d'identification » (Windows), **décochée par défaut**, absente quand `can_remember` est faux.
- **Import** : liste des hôtes avec case à cocher, alias et `user@host:port` en monospace, bouton « Importer N » (clé `import.confirm`).

## 8. Écran vide

Sans profil, dans la zone de détail (la barre latérale garde son filtre et son pied) : logo 96 px, « Amarrez votre premier dossier distant », une phrase (« Un dossier d'un serveur SSH apparaît comme un disque sur ce Mac. », « sur ce PC » sous Windows), puis « Nouvelle connexion » (principal) et « Importer N hôtes » (chemin `~/.ssh/config` dans l'info-bulle), masqué quand N = 0.

## 9. Textes

Nouvelles clés, en français et en anglais : aide du mot de passe, avertissement du masquage, info-bulle d'ouverture (par OS), libellés « Mémoriser » par OS, titres et phrases des rubriques des Réglages, phrase de l'écran vide (par OS). Les clés devenues inutiles sont supprimées (`detail.open`, `prompt.remember`). Les textes d'état et d'erreur existants ne changent pas.

## 10. Docs mises à jour

Dans le commit qui change le comportement :

- spec principale §6 : Fenêtre principale (en-tête au lieu de la carte d'état, tuiles de la barre latérale), Comportements (écran vide, prompts, « Mémoriser » décochée, À propos dans les Réglages) ;
- spec d'identité §5 : la carte d'état et About renvoient à cette spec ;
- `docs/ui-checklist.md` : contrôles de l'en-tête à 720 × 480, du badge par état, des panneaux des Réglages, de l'aide « ? » au clavier, des dialogues ; les contrôles de la carte teintée et du dialogue About sont remplacés ;
- README : captures `window-light.png` et `window-dark.png` refaites.

## 11. Tests

- `layout::row` : une erreur s'affiche sous le contrôle ; deux erreurs s'empilent (Hôte et Port).
- En-tête du détail à 720 × 480 (`debug_bounds`) : la pastille la plus longue est entière et dans la fenêtre ; pas de bouton d'ouverture en échec.
- Barre latérale : le test `badge_per_row` vérifie la position du badge sur chaque rangée ; la forme de chaque état est vérifiée par le test des formes de `status.rs`.
- Pastille : le contraste texte / fond teinté reste ≥ 4,5:1 dans les deux thèmes (remplace `card_tint_keeps_contrast`).
- Réglages : l'action `About` ouvre le panneau « À propos » ; « Rechercher » est absent quand `updates` est faux ; les tests de la liste des licences tierces suivent le panneau.
- Mot de passe : « Mémoriser » décochée à l'ouverture, absente sans `can_remember`.
- Masquage : l'avertissement court apparaît quand l'option est active, et disparaît sinon.
- Vérification visuelle sur macOS et Windows, en clair et en sombre, aux deux tailles de fenêtre, via `docs/ui-checklist.md`.

## 12. Hors périmètre

- Menu du tray, notifications, raccourcis clavier : inchangés.
- Nouvelles animations : l'anneau qui tourne reste la seule.
- Palette, police, logo : inchangés.
- Linux (pas de build d'app).
