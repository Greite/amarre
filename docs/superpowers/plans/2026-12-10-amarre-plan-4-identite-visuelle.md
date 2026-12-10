# Amarre : plan 4, identité visuelle

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Donner à Amarre son identité visuelle : nouveau logo (dossier amarré à une bitte), thème Marine (clair) et Graphite (sombre), police Inter, moments de marque dans l'app, icône du tray, habillage du DMG et de l'installeur, docs à jour.

**Architecture:**
- **Assets.** Les sources sont en SVG. `scripts/icons.sh` (resvg, sips, python3) en tire les PNG, l'ICO, le masque du tray et les images de packaging, qui sont tous commités. La CI n'en dépend pas.
- **Thème.** `crates/app/assets/theme.json` (format `ThemeSet`) est embarqué. `ui::theme::install` affecte une fois ses deux `ThemeConfig` à `Theme::light_theme` et `Theme::dark_theme`, puis `apply_theme` (inchangé) choisit le mode. Inter est chargée au même endroit.
- **Vues.** `ui/brand.rs` fournit le logo sans carré (`mark.svg`) en élément GPUI. `status.rs` fournit la teinte d'état de la carte et la couleur forcée des formes sur une ligne sélectionnée.

**Tech Stack:** Rust 1.100, `gpui-kit =0.12.0` (`gpui-component` 0.12, `gpui-pre` 0.3.15), `cargo-packager` 0.11.8. Outils hors projet : `resvg` (`cargo install resvg --locked`), `sips`, `python3`. Aucune nouvelle dépendance Cargo.

**Spec:** `docs/superpowers/specs/2026-12-10-identite-visuelle-design.md` (toutes les sections), plus §6 de `docs/superpowers/specs/2026-12-01-amarre-design.md`, mise à jour par la Task 8.

## Global Constraints

- Branche `feature/visual-identity` depuis `main`. Chaque commit compile. Conventional commits en anglais, sans trailer. À la fin : rebase sur `main`, puis merge `--ff-only`.
- Aucune couleur hexadécimale dans le code Rust des vues : tout passe par `cx.theme()`. Les hex vivent dans `theme.json` et dans les SVG.
- Couleurs de marque : bleu `#3B82F6` (logo, `ring` clair), chanvre `#E8B66B` (corde, SVG uniquement), bleu d'action `#2563EB` dans les deux modes.
- Contraste ≥ 4,5:1 pour tout texte, dans les deux thèmes. L'état n'est jamais signalé par la seule couleur : forme et texte restent.
- Logo flat : aplats, sans dégradé, ombre, texture ni contour.
- Code, commentaires et README en anglais ; docs sous `docs/` en français. Textes de l'UI via i18n (`en.toml` et `fr.toml`, mêmes clés : test `locales_have_same_keys`).
- Public repo : aucun nom de personne, hôte ou adresse dans les fichiers.
- Un plafond accepté porte un commentaire `ponytail:` qui nomme la limite et la voie de montée.

## Review Focus

1. **Bascule de mode en cours d'exécution** (Réglages : Système → Sombre → Clair, ou apparence de l'OS qui change) : le thème Amarre doit rester actif à chaque étape, jamais celui de `gpui-component`. Test dans la Task 2 (`brand_theme_stays_active_across_modes`, mode Système compris).
2. **Ligne sélectionnée de la barre latérale** au-dessus du flou macOS ou de Mica : nom, ligne d'état et forme doivent rester lisibles sur l'aplat bleu, quel que soit le fond derrière la fenêtre. Test dans la Task 5 (`selected_row_contrast`).
3. **Carte d'état en échec** : le message d'erreur en `danger` sur la carte teintée `danger` doit garder 4,5:1. Test dans la Task 5 (`card_tint_keeps_contrast`).
4. **Police absente** : si Inter n'est pas chargée, GPUI retombe sans bruit sur une autre police. Le `TestPlatform` de GPUI ne peut pas le prouver : son `NoopTextSystem` ignore `add_fonts`, et `all_font_names()` y renvoie `[]`. La Task 3 teste donc la famille déclarée par les fichiers et la famille du thème actif (`fonts_declare_inter`, `theme_uses_inter`). L'enregistrement réel est contrôlé au démarrage, sur le backend natif (`tracing::error!` si Inter manque), puis vérifié dans le journal pendant le gate (Task 8).
5. **Badge du tray sur la nouvelle silhouette** : le point de badge ne doit pas fusionner avec le dessin, et sans badge le coin doit rester vide. Test dans la Task 4 (`icon_badge_pixels`, réécrit).

---

### Task 1: Logo, déclinaisons et script de génération

**Files:**
- Modify: `crates/app/icons/icon.svg`
- Create: `crates/app/icons/mark.svg`, `crates/app/icons/tray.svg`, `scripts/icons.sh`
- Regenerate: `crates/app/icons/{32x32,128x128,256x256,512x512,512x512@2x}.png`, `crates/app/icons/icon.ico`
- Create (generated): `crates/app/icons/tray.rgba`
- Modify: `docs/assets/logo-light.svg`, `docs/assets/logo-dark.svg`, `CONTRIBUTING.md`

**Interfaces:**
- Produces: `crates/app/icons/mark.svg` (Task 6), `crates/app/icons/tray.rgba` (32 × 32 × 4 octets, RGBA non prémultiplié, ligne par ligne, seul l'alpha compte ; Task 4), `scripts/icons.sh` (étendu par la Task 7).

- [ ] **Step 1: Créer la branche** : `git switch -c feature/visual-identity`.

- [ ] **Step 2: Dessiner `icon.svg`** d'après le croquis de la spec (§2), viewBox `0 0 1024 1024`, carré `x=100 y=100 824×824 rx=185` en `#3B82F6`. Dossier arrière `#BFD5FD` avec l'onglet en haut à gauche, dossier avant `#FFFFFF`, bitte `#FFFFFF` posée sur le bord haut à droite, corde `#E8B66B` en trait rond uni. L'ordre de peinture est : moitié arrière de l'œil, bitte, moitié avant de l'œil et courant. Les proportions peuvent bouger, pas la composition.

- [ ] **Step 3: Dériver `mark.svg`** : le même dessin sans le carré, viewBox recadré sur le dossier, la bitte et la corde. La corde est coupée au bord du cadre, à l'endroit où le carré la coupait. Les couleurs sont identiques. Le fichier doit se lire sur fond clair comme sombre : le dossier avant blanc reçoit un contour intérieur `#BFD5FD` de 2 % de la largeur. C'est la seule exception à « sans contour », sinon le dossier disparaît sur fond blanc.

- [ ] **Step 4: Dessiner `tray.svg`** : viewBox `0 0 32 32`, une seule couleur `#000000` opaque. Il contient la bitte (tête arrondie plus large que le fût, fût posé sur un trait de base) et l'œil de corde autour du fût, avec un départ de corde vers le haut à droite. Deux contraintes :
  - la moitié avant de l'œil est séparée du fût par une découpe transparente d'environ 1 px (masque SVG), sinon les deux se confondent en monochrome ;
  - aucun pixel dans le coin bas droit `x ≥ 20 et y ≥ 20`, réservé au badge.

- [ ] **Step 5: Écrire `scripts/icons.sh`** (bash, `set -euo pipefail`, s'exécute depuis la racine du dépôt). Il échoue avec un message clair si `resvg` manque, puis :
  - rend `icon.svg` en 32, 128, 256, 512 et 1024 px vers les PNG existants (`512x512@2x.png` = 1024) ;
  - rend `icon.svg` en 16, 24, 32, 48, 64, 128 et 256 px dans un dossier temporaire, puis assemble `icon.ico` au format ICO avec PNG embarqués (en-tête `ICONDIR` + `ICONDIRENTRY`, largeur et hauteur `0` pour 256) ;
  - rend `tray.svg` en 32 px, décode le PNG et écrit `tray.rgba`.

  L'ICO et le RGBA sont produits par un seul `python3 - <<'EOF'` en ligne, avec la bibliothèque standard uniquement. Le décodeur PNG accepte le PNG 8 bits RGBA non entrelacé que sort resvg (filtres 0 à 4) et refuse tout autre format avec une erreur.

- [ ] **Step 6: Lancer le script et vérifier**

Run: `scripts/icons.sh && file crates/app/icons/*.png crates/app/icons/icon.ico && stat -f %z crates/app/icons/tray.rgba`
Expected: les PNG ont les tailles attendues, `icon.ico` est reconnu comme `MS Windows icon resource - 7 icons`, et `tray.rgba` fait `4096`.

- [ ] **Step 7: Validation visuelle.** Montrer au contrôleur (et à l'utilisateur) `256x256.png`, `32x32.png`, `tray.svg` rendu à 32 px, et `mark.svg` sur fond blanc et sur fond `#1C1C1E`. Il faut une approbation explicite avant de continuer : la spec laisse les proportions ouvertes.

- [ ] **Step 8: Refaire `docs/assets/logo-light.svg` et `logo-dark.svg`** : remplacer le groupe de l'icône (lignes du `<g transform="translate(-100 -100)">`) par le contenu de `icon.svg`. Le wordmark `<path>` reste tel quel (`#1F2328` en clair ; l'équivalent existant en sombre).

- [ ] **Step 9: CONTRIBUTING.md** : nouvelle section « Icons ». Les sources sont `crates/app/icons/*.svg` (plus `crates/app/packaging/*.svg`, Task 7). On régénère avec `scripts/icons.sh` après `cargo install resvg --locked`, et on commite les sorties.

- [ ] **Step 10: Commit** : `git commit -m "feat: redraw the logo as a folder moored to a bollard"`.

---

### Task 2: Thème Marine et Graphite

**Files:**
- Create: `crates/app/assets/theme.json`, `crates/app/src/ui/theme.rs`
- Modify: `crates/app/src/ui/mod.rs` (déclare `theme`), `crates/app/src/ui/app.rs:116` (appel d'`install`)
- Test: `crates/app/src/ui/theme.rs` (module `tests`)

**Interfaces:**
- Consumes: `crate::ui::window::apply_theme(choice: ThemeChoice, window: Option<&mut Window>, cx: &mut App)` (inchangé).
- Produces:
  - `pub fn install(cx: &mut App)` : à appeler juste après `gpui_kit::init(cx)` et avant tout `apply_theme` ;
  - `#[cfg(test)] pub(crate) fn contrast(a: Hsla, b: Hsla) -> f32` : ratio WCAG entre deux couleurs opaques, réutilisé par la Task 5 ;
  - thèmes nommés `Amarre Light` et `Amarre Dark`.

- [ ] **Step 1: Écrire les tests** dans `theme.rs` :

```rust
#[test]
fn theme_json_has_light_and_dark() {
    let set: ThemeSet = serde_json::from_str(THEME).unwrap();
    let modes: Vec<_> = set.themes.iter().map(|t| (t.name.as_ref(), t.mode)).collect();
    assert_eq!(modes, [("Amarre Light", ThemeMode::Light), ("Amarre Dark", ThemeMode::Dark)]);
}

#[gpui_kit::test]
fn brand_theme_stays_active_across_modes(cx: &mut TestAppContext) {
    cx.update(|cx| { gpui_kit::init(cx); install(cx) });
    for (choice, name) in [
        (ThemeChoice::Light, "Amarre Light"),
        (ThemeChoice::Dark, "Amarre Dark"),
        (ThemeChoice::Light, "Amarre Light"),
        (ThemeChoice::System, /* apparence du TestAppContext */ "Amarre Light"),
    ] {
        cx.update(|cx| apply_theme(choice, None, cx));
        cx.update(|cx| {
            assert_eq!(cx.theme().theme_name().as_ref(), name);
            assert_eq!(cx.theme().primary, json_color(name, "primary.background"));
        });
    }
}

#[gpui_kit::test]
fn text_contrast(cx: &mut TestAppContext) {
    // Pour chaque mode : foreground/background, muted_foreground/background,
    // muted_foreground/group_box (fond des cartes), primary_foreground/primary,
    // link/background, danger/background : tous >= 4.5.
}
```

`json_color(theme_name, key)` relit `THEME`, trouve la clé dans `colors` et la convertit avec `gpui_kit::component::try_parse_color`. Si l'apparence du `TestAppContext` est sombre, ajuster le nom attendu pour `System` en lisant `cx.window_appearance()`.

- [ ] **Step 2: Lancer les tests et constater l'échec**

Run: `cargo test -p amarre --lib ui::theme`
Expected: FAIL (`theme.json` et `install` n'existent pas).

- [ ] **Step 3: Écrire `theme.json`** au format `ThemeSet` (`name: "Amarre"`, deux thèmes, `radius: 8`, `radius_lg: 12`). Toutes les valeurs du tableau §3 de la spec sont recopiées telles quelles. Clés en plus, pour qu'aucune surface ne reste au neutre shadcn :

| Clé | Light | Dark |
|---|---|---|
| `sidebar.foreground`, `popover.foreground`, `accent.foreground`, `secondary.foreground` | `#0F1B33` | `#F2F2F4` |
| `sidebar.border` | `#D5DEEC` | `#38383B` |
| `popover.background` | `#FFFFFF` | `#232325` |
| `accent.background`, `list.hover.background` | `#E3ECFB` | `#2C2C2E` |
| `secondary.background` | `#EEF3FC` | `#2C2C2E` |
| `secondary.hover.background` | `#E3ECFB` | `#38383B` |
| `list.active.border` | `#2563EB` | `#2563EB` |
| `muted.background` | `#EEF3FC` | `#2C2C2E` |
| `caret` | `#2563EB` | `#60A5FA` |
| `selection.background` | `#3B82F640` | `#3B82F660` |

- [ ] **Step 4: Écrire `theme.rs`** : `const THEME: &str = include_str!("../../assets/theme.json");`, puis `install`. Cette fonction désérialise en `ThemeSet` (le JSON est embarqué : `expect` est acceptable, et le test unitaire le couvre), et affecte `Rc::new(config)` à `Theme::global_mut(cx).light_theme` et `.dark_theme` selon `config.mode`. Doc-comment : rappeler pourquoi le registre n'est pas utilisé (spec §3, « Chargement »). `gpui_kit::init` crée déjà le global `Theme` ; `install` le suppose.

- [ ] **Step 5: Brancher** `crate::ui::theme::install(cx)` dans `app.rs`, ligne suivant `gpui_kit::init(cx);`.

- [ ] **Step 6: Lancer les tests**

Run: `cargo test -p amarre --lib ui::theme`
Expected: PASS (3 tests).

- [ ] **Step 7: Vérification visuelle** : `cargo run -p amarre` en clair, puis en sombre (Réglages). Le bouton Monter est bleu `#2563EB`, la sélection de la barre latérale bleue. Avant la Task 5, le texte de la ligne sélectionnée peut encore manquer de contraste : c'est attendu.

- [ ] **Step 8: Commit** : `git commit -m "feat: add the Marine and Graphite themes"`.

---

### Task 3: Police Inter

**Files:**
- Create: `crates/app/assets/fonts/Inter-{Regular,Medium,SemiBold,Bold}.ttf`, `crates/app/assets/fonts/OFL.txt`
- Modify: `crates/app/src/ui/theme.rs`, `crates/app/assets/theme.json`, `about.hbs`, `crates/app/assets/THIRD-PARTY-LICENSES.txt`, `crates/app/src/ui/about.rs` (test)

**Interfaces:**
- Consumes: `install(cx)` (Task 2).
- Produces : `install` charge aussi les polices ; `pub(crate) const FONTS: [&[u8]; 4]` (les quatre TTF embarqués) ; `font_family: "Inter"` dans les deux thèmes.

Limite des tests : `#[gpui_kit::test]` tourne sur `TestPlatform`, dont le `NoopTextSystem` ignore `add_fonts` et renvoie `[]` pour `all_font_names()` (`gpui-pre` 0.3.15, `platform.rs:1686-1693`). Les backends natifs (`DirectWriteTextSystem`, texte macOS) ne sont pas publics. Les tests vérifient donc les fichiers et le thème. L'enregistrement effectif est contrôlé par l'app elle-même au démarrage.

- [ ] **Step 1: Récupérer Inter** depuis la release officielle `rsms/inter` v4.1 (`Inter-4.1.zip`) : les quatre statiques de `extras/ttf/` et `LICENSE.txt` (renommé `OFL.txt`). Noter la taille totale dans le message de commit.

- [ ] **Step 2: Écrire les tests**

```rust
// theme.rs
#[test]
fn fonts_declare_inter() {
    // Each embedded TTF is a TrueType/OpenType file whose `name` table gives "Inter" as the
    // typographic family (nameID 16), or as the family (nameID 1) when nameID 16 is absent.
    for bytes in FONTS {
        assert_eq!(family_name(bytes).as_deref(), Some("Inter"));
    }
}

#[gpui_kit::test]
fn theme_uses_inter(cx: &mut TestAppContext) {
    cx.update(|cx| { gpui_kit::init(cx); install(cx) });
    for choice in [ThemeChoice::Light, ThemeChoice::Dark] {
        cx.update(|cx| apply_theme(choice, None, cx));
        cx.update(|cx| assert_eq!(cx.theme().font_family.as_ref(), "Inter"));
    }
}

// about.rs
#[test]
fn third_party_list_covers_inter() {
    assert!(THIRD_PARTY.contains("Inter"));
    assert!(THIRD_PARTY.contains("SIL OPEN FONT LICENSE Version 1.1"));
}
```

- [ ] **Step 3: Lancer les tests et constater l'échec**

Run: `cargo test -p amarre --lib -- inter`
Expected: FAIL sur les trois tests (`FONTS` absent, famille du thème par défaut, licence absente de la liste).

- [ ] **Step 4: Charger les polices** dans `install` :
  - `cx.text_system().add_fonts(FONTS.iter().map(|b| Cow::Borrowed(*b)).collect())`, où `FONTS` contient les quatre `include_bytes!` ;
  - si l'appel échoue, ou si `cx.text_system().all_font_names()` ne contient pas `"Inter"` ensuite, journaliser `tracing::error!("Inter is not registered; the UI falls back to the default font")` sans faire échouer l'app. Sur `TestPlatform` ce message sort toujours (liste vide) : il est sans effet, car les tests n'initialisent pas `tracing` ;
  - ajouter `"font_family": "Inter"` aux deux thèmes de `theme.json`.

  `family_name(bytes: &[u8]) -> Option<String>` vit dans le module de tests : il lit la table `name` (en-tête sfnt, enregistrements `platformID` 3, `encodingID` 1, UTF-16BE) avec la bibliothèque standard uniquement.

- [ ] **Step 5: Licence** : ajouter à la fin de `about.hbs` un bloc statique au format des autres entrées (`==== Inter (OFL-1.1) ====`, `- Inter 4.1 (font, crates/app/assets/fonts)`, puis le texte intégral d'`OFL.txt`). Régénérer avec la commande `cargo about generate …` de CONTRIBUTING.md.

- [ ] **Step 6: Lancer les tests**

Run: `cargo test -p amarre --lib -- inter`
Expected: PASS.

- [ ] **Step 7: Commit** : `git commit -m "feat: embed the Inter typeface"`.

---

### Task 4: Icône du tray

**Files:**
- Modify: `crates/app/src/ui/tray.rs:21-98` (constantes, `icon_rgba`), tests du même fichier

**Interfaces:**
- Consumes: `crates/app/icons/tray.rgba` (Task 1).
- Produces: `pub fn icon_rgba(badge: bool) -> Vec<u8>`, signature inchangée.

- [ ] **Step 1: Réécrire `icon_badge_pixels`**

```rust
#[test]
fn icon_badge_pixels() {
    let alpha = |rgba: &[u8], x: usize, y: usize| rgba[(y * SIZE as usize + x) * 4 + 3];
    let (plain, badged) = (icon_rgba(false), icon_rgba(true));
    assert_eq!(plain.len(), 32 * 32 * 4);
    assert_eq!(badged.len(), 32 * 32 * 4);
    assert_eq!(alpha(&plain, DOT, DOT), 0);
    assert_eq!(alpha(&badged, DOT, DOT), 255);
    // The silhouette is drawn, and the badge leaves most of it untouched.
    let drawn = |rgba: &[u8]| (0..32 * 32).filter(|i| rgba[i * 4 + 3] > 127).count();
    assert!(drawn(&plain) > 60);
    // A clear gap separates the dot from the silhouette.
    assert_eq!(alpha(&badged, DOT - DOT_GAP as usize + 1, DOT), 0);
}
```

- [ ] **Step 2: Lancer le test et constater l'échec**

Run: `cargo test -p amarre --lib ui::tray::tests::icon_badge_pixels`
Expected: FAIL. L'anneau actuel est tracé à l'endroit que doit occuper le liseré, ou le nombre de pixels tracés diffère.

- [ ] **Step 3: Implémenter** : `const MASK: &[u8; 4096] = include_bytes!("../../icons/tray.rgba");`. Supprimer `RING_CENTER`, `RING_OUTER` et `RING_INNER`. Garder `DOT`, `DOT_RADIUS` et `DOT_GAP`. L'alpha d'un pixel vaut `MASK[i*4+3]` multiplié par le dégagement autour du point (comme aujourd'hui), le tout combiné par `max` avec le disque du badge. Le RVB reste celui de l'existant (noir en template sur macOS, `[59, 130, 246]` sur Windows). Mettre à jour le doc-comment (« silhouette of the logo »).

- [ ] **Step 4: Lancer les tests du tray**

Run: `cargo test -p amarre --lib ui::tray`
Expected: PASS.

- [ ] **Step 5: Vérification visuelle** sur macOS, barre des menus en clair puis en sombre : la silhouette suit l'apparence, et le badge apparaît pendant une reconnexion.

- [ ] **Step 6: Commit** : `git commit -m "feat: draw the logo silhouette in the tray"`.

---

### Task 5: Sélection de la barre latérale et carte d'état teintée

**Files:**
- Modify: `crates/app/src/ui/status.rs` (`shape_element`, nouvelles fonctions), `crates/app/src/ui/sidebar.rs:181-185,244-280`, `crates/app/src/ui/detail.rs:218-280,299`
- Test: `crates/app/src/ui/status.rs`, `crates/app/src/ui/sidebar.rs`

**Interfaces:**
- Consumes: `install` et `contrast` (Task 2).
- Produces :
  - `pub fn shape_element(shape: Shape, tint: Option<Hsla>, cx: &App) -> AnyElement`. Un `tint` à `Some` remplace la couleur d'état de la forme. Les trois appelants actuels (`detail.rs:248`, `detail.rs:299`, `sidebar.rs:262`) passent `None`, sauf la ligne sélectionnée ;
  - `pub fn card_tone(shape: Shape, cx: &App) -> Option<Hsla>` : `Filled` donne `success`, `Spinner` donne `warning`, `Triangle` donne `danger`, `Ring` donne `None` ;
  - `pub const CARD_TINT: f32 = 0.06;` et `pub const CARD_TINT_BORDER: f32 = 0.4;` (opacités du fond et du bord) ;
  - dans `sidebar.rs` : `pub(crate) fn secondary_text(cx: &App) -> Hsla` (visibilité élargie) et `pub(crate) fn selected_text(cx: &App) -> (Hsla, Hsla)` (nom et ligne d'état d'une ligne sélectionnée : `primary_foreground`, et `primary_foreground.opacity(0.9)`).

- [ ] **Step 1: Écrire les tests**

```rust
// status.rs
#[test]
fn card_tone_follows_shape() { /* Ring -> None ; Filled -> Some(success) ; Spinner -> Some(warning) ; Triangle -> Some(danger) */ }

#[gpui_kit::test]
fn card_tint_keeps_contrast(cx: &mut TestAppContext) {
    // Dans chaque mode, pour chaque ton t (success, warning, danger) :
    // fond = background.blend(t.opacity(CARD_TINT)) ;
    // contrast(foreground, fond), contrast(muted_foreground, fond) >= 4.5 ;
    // et contrast(danger, background.blend(danger.opacity(CARD_TINT))) >= 4.5.
}

// sidebar.rs
#[gpui_kit::test]
fn selected_row_contrast(cx: &mut TestAppContext) {
    // Dans chaque mode :
    // (name, state) = selected_text(cx) ;
    // contrast(name, list_active) >= 4.5 ;
    // contrast(list_active.blend(state), list_active) >= 4.5 ;
    // barre composite = backdrop.blend(sidebar.opacity(SIDEBAR_OPACITY)),
    //   backdrop noir en clair et blanc en sombre (docs/spikes.md, « Fond flouté et contraste ») ;
    // contrast(sidebar_foreground, barre) >= 4.5 ; contrast(composite(secondary_text), barre) >= 4.5.
}
```

- [ ] **Step 2: Lancer les tests et constater l'échec**

Run: `cargo test -p amarre --lib -- card_ selected_row`
Expected: FAIL (fonctions absentes).

- [ ] **Step 3: Implémenter `status.rs`** : le paramètre `tint` de `shape_element`, plus `card_tone`, `CARD_TINT` et `CARD_TINT_BORDER`. Le doc-comment rappelle que la forme et le texte portent l'état, la teinte n'en est que le renfort.

- [ ] **Step 4: Ligne sélectionnée** (`sidebar.rs::render_item`) : quand `ix` est la ligne sélectionnée (`selected_ix`), le nom prend `selected_text(cx).0`, la ligne d'état `.1`, et la forme `shape_element(shape, Some(selected_text(cx).0), cx)`.

- [ ] **Step 5: Carte** (`detail.rs::card`) : avec `card_tone(shape, cx)` à `Some(t)`, fond `theme.background.blend(t.opacity(CARD_TINT))` et bord `t.opacity(CARD_TINT_BORDER)` ; avec `None`, fond `group_box` (couleur des cartes du thème) et bord `border`. Le reste de la carte ne change pas.

- [ ] **Step 6: Lancer les tests de l'UI**

Run: `cargo test -p amarre --lib ui::`
Expected: PASS. Les tests existants de `detail` et de `sidebar` restent verts.

- [ ] **Step 7: Commit** : `git commit -m "feat: tint the status card and invert the selected row"`.

---

### Task 6: Moments de marque

**Files:**
- Create: `crates/app/src/ui/brand.rs`
- Modify: `crates/app/src/ui/mod.rs`, `crates/app/src/ui/window.rs:249` (barre de titre), `crates/app/src/ui/sidebar.rs:117-137` (écran vide), `crates/app/src/ui/about.rs:43-122`, `crates/app/locales/en.toml`, `crates/app/locales/fr.toml`
- Test: `crates/app/src/ui/window.rs`, `crates/app/src/ui/about.rs`

**Interfaces:**
- Consumes: `crates/app/icons/mark.svg`, `crates/app/icons/icon.svg` (Task 1). Inter SemiBold et Bold (Task 3).
- Produces :
  - `pub fn mark(size: Pixels) -> Img` : logo sans carré, à la taille donnée (côté le plus long) ;
  - `pub fn app_icon(size: Pixels) -> Img` : icône complète.

  Les deux lisent un `static LazyLock<Arc<Image>>` construit par `Image::from_bytes(ImageFormat::Svg, include_bytes!(…).to_vec())` : les octets du SVG ne sont copiés qu'une fois par processus.

- [ ] **Step 1: Écrire les tests**

```rust
// window.rs
#[gpui_kit::test]
fn title_bar_shows_the_brand(cx: &mut TestAppContext) {
    // Même installation que close_shortcut_closes_window, puis :
    // VisualTestContext, draw, et vcx.debug_bounds("title-brand") est Some.
}

// sidebar.rs : dans le test existant de l'écran vide (ou un nouveau, sans profil) :
// vcx.debug_bounds("empty-mark").is_some().

// about.rs : dans wheel_over_list_scrolls_the_list ou un test voisin :
// vcx.debug_bounds("about-icon").is_some().
```

- [ ] **Step 2: Lancer les tests et constater l'échec**

Run: `cargo test -p amarre --lib -- title_bar_shows empty about`
Expected: FAIL (sélecteurs absents).

- [ ] **Step 3: `brand.rs`** : `mark` et `app_icon`, tels que décrits dans Interfaces.

- [ ] **Step 4: Barre de titre** : `TitleBar::new().child(h_flex().debug_selector(|| "title-brand".into()).gap_1p5().items_center().child(brand::mark(px(16.))).child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(APP_NAME)))`. `TitleBar` place déjà ses enfants après les feux sur macOS (80 px) et à gauche sur Windows (12 px). Aucun code par plateforme.

- [ ] **Step 5: Écran vide** : au-dessus du texte, `brand::mark(px(96.))` avec `debug_selector("empty-mark")`. Le texte `sidebar.empty` passe en `text_lg` SemiBold et change de valeur :
  - en : `"Moor your first remote folder"` ;
  - fr : `"Amarrez votre premier dossier distant"`.

  Les boutons ne changent pas.

- [ ] **Step 6: About** : en tête, `brand::app_icon(px(96.))` (`debug_selector("about-icon")`), puis `APP_NAME` en `text_2xl` Bold et la phrase `about.tagline` en `muted_foreground`. La suite (version, licence, liens, notices) est inchangée. Clés :
  - `about.tagline` en : `"Mount remote SSH folders as local volumes."` ;
  - fr : `"Montez vos dossiers SSH distants comme des volumes locaux."`.

- [ ] **Step 7: Lancer les tests de l'UI et d'i18n**

Run: `cargo test -p amarre --lib -- ui:: i18n::`
Expected: PASS (`locales_have_same_keys` compris).

- [ ] **Step 8: Vérification visuelle** : `cargo run -p amarre` en clair et en sombre, sur la fenêtre avec des profils, l'écran vide (config vide) et About.

- [ ] **Step 9: Commit** : `git commit -m "feat: show the brand in the title bar, empty screen and About"`.

---

### Task 7: Habillage du DMG et de l'installeur

**Files:**
- Create: `crates/app/packaging/dmg-background.svg`, `crates/app/packaging/nsis-header.svg`, `crates/app/packaging/nsis-sidebar.svg`
- Create (generated): `crates/app/packaging/dmg-background.png`, `crates/app/packaging/nsis-header.bmp`, `crates/app/packaging/nsis-sidebar.bmp`
- Modify: `scripts/icons.sh`, `crates/app/Cargo.toml` (`[package.metadata.packager.dmg]`, `[package.metadata.packager.nsis]`)

**Interfaces:**
- Consumes: `scripts/icons.sh` et son décodeur PNG (Task 1).

- [ ] **Step 1: Dessiner les sources** (aplats uniquement, sans texte : aucune police à rendre) :
  - `dmg-background.svg`, 660 × 400 : fond `#EEF3FC`, flèche `#2563EB` du centre gauche (x 180) vers le centre droit (x 480) à y 200, filet de corde `#E8B66B` discret en bas ;
  - `nsis-sidebar.svg`, 164 × 314 : fond `#3B82F6`, `mark` en blanc et chanvre centré au tiers haut ;
  - `nsis-header.svg`, 150 × 57 : fond blanc, `mark` de 40 px à droite.

- [ ] **Step 2: Étendre `icons.sh`** :
  - le fond du DMG est rendu en 1320 × 800, puis `sips -s dpiWidth 144 -s dpiHeight 144` : Finder l'affiche en 660 × 400, net sur Retina ;
  - les deux images NSIS sont rendues en PNG opaques, puis écrites en BMP 24 bits par le bloc Python (en-tête `BITMAPINFOHEADER`, lignes de bas en haut, alignées sur 4 octets).

- [ ] **Step 3: Configurer `cargo-packager`** dans `crates/app/Cargo.toml` :

```toml
[package.metadata.packager.dmg]
background = "packaging/dmg-background.png"
window-size = { width = 660, height = 400 }
app-position = { x = 180, y = 200 }
application-folder-position = { x = 480, y = 200 }

[package.metadata.packager.nsis]
# (clés existantes inchangées)
header-image = "packaging/nsis-header.bmp"
sidebar-image = "packaging/nsis-sidebar.bmp"
```

- [ ] **Step 4: Générer et vérifier**

Run: `scripts/icons.sh && file crates/app/packaging/*.bmp && sips -g dpiWidth -g pixelWidth crates/app/packaging/dmg-background.png`
Expected: `PC bitmap, Windows 3.x format, 150 x 57 x 24` et `164 x 314 x 24`, `dpiWidth: 144.000`, `pixelWidth: 1320`.

- [ ] **Step 5: DMG local** : `cargo build --release -p amarre && cargo packager --release -p amarre -f dmg`, puis ouvrir le DMG. Le fond s'affiche, l'app et Applications sont posées aux extrémités de la flèche. Corriger les positions si le rendu le demande.

- [ ] **Step 6: Commit** : `git commit -m "feat: brand the DMG window and the installer"`.

- [ ] **Step 7: Dry run de release** (`workflow_dispatch` de `release.yml` sur la branche) : il doit passer au vert. Récupérer l'installeur `windows-x86_64` pour la vérification Windows de la Task 8.

---

### Task 8: Docs et gate

**Files:**
- Modify: `docs/superpowers/specs/2026-12-01-amarre-design.md` (§6 « Direction », lignes 273-278), `docs/ui-checklist.md`, `README.md`, `CLAUDE.md`
- Replace (manuel, utilisateur) : `docs/assets/window-light.png`, `docs/assets/window-dark.png`, `docs/assets/menu.png`

- [ ] **Step 1: Spec principale §6** : la « Direction » devient « Identité Amarre », et renvoie à `2026-12-10-identite-visuelle-design.md`. On y trouve : Inter pour l'UI et la monospace système pour les valeurs techniques ; Marine et Graphite ; bleu d'action et focus ; chanvre réservé au logo. La règle « jamais de hex dans les vues » est conservée, en précisant que les couleurs vivent dans `theme.json`.

- [ ] **Step 2: `docs/ui-checklist.md`** :
  - le contrôle de la ligne 40 (« ring icon ») devient la silhouette de la bitte ;
  - nouvelle section « Visual identity », avec des cases non cochées pour : la marque dans la barre de titre (macOS après les feux, Windows à gauche) ; l'écran vide ; la carte teintée selon chaque état ; la ligne sélectionnée lisible au-dessus d'un fond d'écran sombre et clair ; About ; Inter effectivement chargée, c'est-à-dire que le journal de l'app (`logs_dir()`) ne contient pas `Inter is not registered`, sur macOS comme sur Windows ; les glyphes `⌘`, `…` et les accents français en Inter (infobulles, menus de l'app) ; la fenêtre du DMG ; les pages d'accueil et d'en-tête de l'installeur ; Windows 10 (fond opaque) et Windows 11 (Mica).

- [ ] **Step 3: README** : les captures sont remplacées à l'identique (mêmes chemins). La ligne 159 dit que l'app embarque aussi Inter (SIL OFL 1.1).

- [ ] **Step 4: CLAUDE.md** :
  - Layout : `crates/app/assets/theme.json` (thèmes, source unique des couleurs), `crates/app/assets/fonts/` (Inter), `crates/app/packaging/`, `scripts/icons.sh` ;
  - Gotchas : « The brand theme is assigned to `Theme::light_theme`/`dark_theme` by `ui::theme::install`; `ThemeRegistry` ignores `is_default` in gpui-component 0.12. »

- [ ] **Step 5: Vérification complète**

Run: `cargo fmt --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test -p amarre`
Expected: aucun avertissement, tous les tests passent.

- [ ] **Step 6: Commit** : `git commit -m "docs: document the visual identity"`.

- [ ] **Step 7: Gate manuel (utilisateur)** : il déroule la section « Visual identity » de `docs/ui-checklist.md` sur macOS et sur Windows, avec le DMG et l'installeur du dry run, puis il refait les trois captures du README. Elles sont commitées en `docs: refresh the screenshots`. Ensuite : rebase sur `main` et `git merge --ff-only feature/visual-identity`.
