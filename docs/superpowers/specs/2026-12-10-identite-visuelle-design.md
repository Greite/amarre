# Amarre — identité visuelle

Date : 2026-12-10
Statut : validé en brainstorming, en attente de relecture de la spec écrite

## 1. Objectif

Donner à Amarre une identité visuelle propre, au-delà du thème par défaut de `gpui-component` (noir et blanc, bleu du logo absent de l'app), et refaire le logo pour qu'on comprenne qu'une amarre retient un dossier.

Niveau retenu : **identité forte**. L'app ne doit plus ressembler à un utilitaire système générique. Elle reste flat, sobre dans le détail, et lisible.

Cette spec remplace la « Direction » de la spec principale (§6 de `2026-12-01-amarre-design.md`), qui est mise à jour dans le même commit que l'implémentation.

### Décisions

| Sujet | Décision |
|---|---|
| Niveau | Identité forte : palette propre, police de marque, moments de marque |
| Logo | Dossier (onglet en haut à gauche), bitte d'amarrage posée sur son bord haut à droite, œil de l'amarre autour de la bitte, la corde part hors cadre ; flat |
| Couleurs de marque | Bleu `#3B82F6` (logo) et chanvre `#E8B66B` (corde) |
| Thème clair | Marine : surfaces légèrement bleutées |
| Thème sombre | Graphite : gris neutre, proche du sombre natif de macOS |
| Police | Inter embarquée ; monospace système inchangée |
| Thème dans le code | `crates/app/assets/theme.json` au format `ThemeSet` de `gpui-component`, source unique |
| Icônes | Sources SVG, rendus générés par `scripts/icons.sh` et commités |

## 2. Logo

Fond carré arrondi `#3B82F6`, sans dégradé ni ombre. Dossier à deux plans : arrière (avec l'onglet) `#BFD5FD`, avant blanc. Bitte bleu nuit `#0F1B33`, comme dans le fond du DMG (tête arrondie plus large que le fût), posée sur le bord haut du dossier, à droite. Corde chanvre `#E8B66B` en trait uni, sans texture ni contour : l'œil fait le tour du fût (moitié arrière masquée par le fût), le courant part vers le coin haut droit et sort du cadre. Sens : le dossier local est amarré au serveur distant.

Croquis validé (proportions à affiner, l'esprit ne change pas) :

```svg
<svg xmlns="http://www.w3.org/2000/svg" width="1024" height="1024" viewBox="0 0 1024 1024">
<defs><clipPath id="sq"><rect x="100" y="100" width="824" height="824" rx="185"/></clipPath></defs>
<rect x="100" y="100" width="824" height="824" rx="185" fill="#3B82F6"/>
<g clip-path="url(#sq)" stroke-linecap="round" stroke-linejoin="round"><path d="M196 430 Q196 400 226 400 H410 Q436 400 451 420 L482 470 H798 Q828 470 828 500 V776 Q828 806 798 806 H226 Q196 806 196 776 Z" fill="#BFD5FD"/><rect x="196" y="522" width="632" height="284" rx="32" fill="#fff"/><path d="M568 396 A104 38 0 0 1 776 396" fill="none" stroke="#E8B66B" stroke-width="38"/><g fill="#0F1B33"><rect x="630" y="286" width="84" height="184"/><rect x="596" y="246" width="152" height="72" rx="36"/></g><path d="M568 396 A104 38 0 0 0 776 396 C832 390 887 345 960 296" fill="none" stroke="#E8B66B" stroke-width="38"/></g></svg>
```

Dans `icon.svg`, le dessin est réduit à 88 % autour du centre pour laisser une marge d'environ 120 px entre le dossier et le bord de la tuile ; la corde, prolongée, sort toujours du cadre.

Lisible à 32 px : le dossier et la bitte restent identifiables. Le croquis respecte déjà la marge de la grille d'icônes macOS (carré de 824 dans 1024).

### Déclinaisons

| Fichier | Contenu |
|---|---|
| `crates/app/icons/icon.svg` | Icône d'app, source unique du logo |
| `crates/app/icons/tray.svg` | Silhouette monochrome : bitte et œil de corde, sans le carré ni le dossier, lisible à 16 pt |
| `docs/assets/logo-light.svg`, `logo-dark.svg` | Nouvelle icône et wordmark Inter actuel (chemins existants réutilisés) |

## 3. Palette

Toutes les couleurs de l'interface viennent de `theme.json`. Aucune valeur hexadécimale dans les vues (règle inchangée de la spec principale). Le chanvre n'apparaît que dans les SVG ; il n'a pas de jeton de thème.

Chargement : au démarrage, avant le premier `apply_theme`, `theme.json` (embarqué par `include_str!`) est désérialisé en `ThemeSet`, et ses deux `ThemeConfig` sont affectés une fois pour toutes à `Theme::light_theme` et `Theme::dark_theme`. Le registre n'est pas utilisé : dans `gpui-component` 0.12, `ThemeRegistry::load_themes_from_str` ajoute les noms mais ignore `is_default` et ne change pas les défauts. `Theme::change` ne lit ces défauts que s'il crée le global `Theme` ; sinon il réapplique `light_theme` et `dark_theme`. L'affectation unique tient donc à travers les changements de mode et le suivi du système. `apply_theme` reste inchangé.

Le bleu des actions est `#2563EB` dans les deux modes : un texte blanc sur `#3B82F6` ne donne que 3,68:1, contre 5,17:1 sur `#2563EB`. `#3B82F6` reste la couleur du logo et de l'anneau de focus.

| Rôle (clés `ThemeConfig`) | Amarre Light (Marine) | Amarre Dark (Graphite) |
|---|---|---|
| `background` | `#FFFFFF` | `#1C1C1E` |
| `foreground` | `#0F1B33` | `#F2F2F4` |
| `muted.foreground` | `#5B6B85` | `#9A9AA0` |
| `border`, `input.border` | `#D5DEEC` | `#38383B` |
| `sidebar.background` | `#EEF3FC`, semi-transparent au-dessus du flou ou de Mica | `#161618`, idem |
| `group_box.background` (cartes) | `#F4F8FF` | `#232325` |
| `primary.background` / `.foreground` | `#2563EB` / `#FFFFFF` | `#2563EB` / `#FFFFFF` |
| `primary.hover.background` / `primary.active.background` | `#1D4ED8` / `#1E40AF` | `#396EF0` / `#1D4ED8` |
| Sélection de la barre latérale : aplat `primary` peint par la ligne (`gpui-component` plafonne `list.active.background` à 20 % d'opacité) | `#2563EB`, texte `#FFFFFF`, sous-titre `#FFFFFF` à 92 % (4,63:1 ; 90 % donne 4,4999:1) | idem |
| `ring` | `#3B82F6` | `#60A5FA` |
| `link` | `#2563EB` | `#60A5FA` |
| `danger.background` | `#D82323` | `#F87171` |
| `success.background` | `#11803A` | `#4ADE80` |
| `button.danger.foreground` | `#7F1D1D` | `#FECACA` |

`success` et `danger` servent aussi de couleur de texte (résultat du test, erreurs) : en clair, ils sont assombris au plus proche dans la même teinte pour atteindre 4,5:1 sur fond, carte et `secondary`. Le survol du bouton principal sombre (`#396EF0`) garde 4,5:1 sous le texte blanc. Le bouton danger (`Button::danger`) écrit par défaut en `danger` sur une teinte de `danger` (3,64:1 en clair, 4,49:1 en sombre) : `button.danger.foreground` le fonce en clair et l'éclaircit en sombre pour tenir 4,5:1 au repos, au survol et à l'appui.

Les autres clés gardent les valeurs par défaut de `gpui-component`, sauf si le contraste l'exige. Rayons : un cran au-dessus des valeurs par défaut (`radius` 8, `radius.lg` 12).

Contraste ≥ 4,5:1 (spec principale, §accessibilité), vérifié par le test `text_contrast` de `theme.rs` dans les deux modes pour : texte sur fond et sur barre latérale ; texte atténué sur fond, sur carte et sur barre latérale ; texte de bouton principal, au repos et au survol ; lien sur fond ; `danger` et `success` en texte sur fond, sur carte et sur `secondary` ; `warning` sur carte (`group_box`) ; texte du bouton danger sur ses teintes au repos, au survol et à l'appui. Le sous-titre sur sélection est calculé à part (4,63:1). Mesures du brouillon : texte atténué sur barre latérale 4,85 (clair), sous-titre sur sélection 4,63, texte atténué sur carte 5,61 (sombre).

## 4. Typographie

Inter, en fichiers statiques Regular, Medium, SemiBold et Bold (environ 1,6 Mio), embarquée par `include_bytes!` et chargée au démarrage par `TextSystem::add_fonts` avant l'ouverture de la première fenêtre. `font_family` vaut `Inter` dans les deux thèmes. La monospace reste celle du système (valeurs techniques : hôte, chemins, port).

Licence SIL OFL 1.1 : un bloc statique dans `about.hbs`, pour que `THIRD-PARTY-LICENSES.txt`, généré par `cargo about` et vérifié par la CI, la contienne.

## 5. Moments de marque

- **Barre de titre** : `icon.svg` (l'icône complète) en petit et « Amarre » en Inter SemiBold, à droite des boutons de fenêtre sur macOS et à gauche sur Windows. Le bas de la barre latérale ne change pas.
- **Écran vide** (aucun profil) : `icon.svg` en grand, un titre d'accroche, puis les actions « Nouvelle connexion » et « Importer depuis ~/.ssh/config ». Les textes passent par i18n (fr, en).
- **Haut du détail** (ex-carte d'état) : remplacé par l'en-tête à pastille d'état décrit dans `2026-12-10-refonte-interface-design.md` §4.
- **About** : devenu la dernière rubrique des Réglages, décrite dans `2026-12-10-refonte-interface-design.md` §6.

## 6. Tray

`tray.svg` est rendu en masque alpha 32×32 (16 pt @2x), commité en RGBA brut (4 Kio) et embarqué par `include_bytes!` : aucun décodeur PNG. `icon_rgba` remplace l'anneau dessiné en code par ce masque. Le reste ne change pas : badge en bas à droite, icône template sur macOS, couleur fixe sur Windows.

## 7. Génération des assets

`scripts/icons.sh` (macOS) prend les SVG sources et produit :

- les PNG de l'icône dans l'app (32 et 256) et `icon.ico` (16 à 256, PNG embarqués) ;
- `Assets.car`, l'icône de l'app sur macOS 26 et suivants (`CFBundleIconName`) : un document Icon Composer compilé par `actool` (Xcode 26 ou plus), avec la couleur de la tuile comme fond et, comme unique calque, le dessin de `icon.svg` recadré sur la tuile, sans la tuile. macOS le masque lui-même ; un `.icns` seul serait posé sur une plaque grise. `actool` y inscrit des UUID : chaque exécution le réécrit, on ne le commite que si `icon.svg` a changé ;
- `icon.icns` : `icon.svg` tel quel, tuile arrondie et marge comprises. Il sert aux macOS antérieurs à 26 et à l'icône du volume DMG, que macOS ne masque jamais ;
- `tray.rgba` ;
- le fond du DMG et les images NSIS (§8).

Outils requis : `resvg` (installé avec `cargo install`, c'est un outil, pas une dépendance du projet), `actool` (Xcode 26 ou plus), ainsi que `sips`, `iconutil` et `python3`, présents sur macOS. Python ne sert qu'à assembler l'ICO et le RGBA. Le script est idempotent, sauf pour `Assets.car` (UUID d'`actool`, voir plus haut) ; ses sorties sont commitées, et la CI n'en dépend pas. CONTRIBUTING.md documente son usage.

## 8. Packaging

- **DMG** : fond Marine 660×460 avec sa version @2x. En haut, l'icône, le nom « Amarre » et la consigne « Drag Amarre to Applications » (en anglais : un seul DMG pour toutes les langues), en Inter embarquée. Au milieu, la flèche de l'app (x 180) vers Applications (x 480), à y 215. En bas, sous les libellés des icônes, un port en aplats : ponton, bitte bleu nuit `#0F1B33` avec sa corde chanvre, trois plans de vagues bleues. Déclaré dans `[package.metadata.packager.dmg]` : `background`, `window-size`, `app-position`, `application-folder-position`. `window-size` donne les bornes extérieures de la fenêtre : 460 plus les 68 px de la barre de titre et de la barre d'outils de macOS 26 (hauteur 528). La barre de chemin, si l'utilisateur l'affiche, ne masque que le bas de la mer.
- **NSIS** : `header-image` (150×57) et `sidebar-image` (164×314), au format BMP.
- Sources dans `crates/app/packaging/`.

## 9. Docs mises à jour

- Spec principale §6 : la « Direction » renvoie à cette spec (police Inter, palette, moments de marque).
- `docs/ui-checklist.md` : contrôle de l'icône du tray (bitte au lieu de l'anneau), plus des contrôles visuels pour la barre de titre, l'écran vide, la carte d'état teintée, About et les fenêtres du DMG et du NSIS.
- README : logo clair et sombre régénéré ; captures `window-light.png`, `window-dark.png` et `menu.png` refaites à la main sur macOS, avec l'app lancée.

## 10. Tests

- Test unitaire : `theme.json` se désérialise en `ThemeSet`, il contient un thème clair et un thème sombre, et les paires de §3 atteignent 4,5:1. Le test lit les couleurs du JSON, pas des constantes dupliquées.
- Test GPUI (`#[gpui_kit::test]`) : après l'initialisation de l'app, on enchaîne `apply_theme` clair → sombre → clair, et on vérifie à chaque étape le thème **actif** : nom `Amarre Light` ou `Amarre Dark`, et `cx.theme().primary` égal à la valeur du JSON. Le test du JSON seul passerait même si l'UI restait sur le thème par défaut.
- Test unitaire : `tray.rgba` fait 32 × 32 × 4 octets, son alpha n'est pas vide, et le badge se compose toujours dans le coin attendu.
- Vérification visuelle : l'app en clair et en sombre sur macOS, les contrôles de `docs/ui-checklist.md` sur macOS et Windows, le DMG et l'installeur d'un dry run de release.

## 11. Hors périmètre

- Thèmes supplémentaires ou choix de couleur d'accent par l'utilisateur.
- Animations de marque.
- Monospace de marque.
- Linux (pas de build d'app).
