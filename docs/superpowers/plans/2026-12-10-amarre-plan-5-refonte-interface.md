# Amarre : plan 5, refonte de l'interface

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Refaire le formulaire, le haut du détail, la barre latérale, les Réglages (avec À propos), les dialogues et l'écran vide d'après les maquettes validées.

**Architecture:**
- **`ui/layout.rs`** (nouveau) porte les briques communes : sections, blocs arrondis, rangées libellé / contrôle avec erreurs, tuile d'icône des dialogues. Le formulaire, les Réglages et les dialogues l'utilisent.
- **Détail** : `detail.rs` remplace la carte d'état par un en-tête (nom, pastille, actions) et rend l'écran vide. `status.rs` garde les formes et fournit la teinte de la pastille.
- **Réglages** : `settings.rs` devient un dialogue à rubriques ; `about.rs` ne garde que le contenu du panneau À propos.

**Tech Stack:** Rust 1.100, `gpui-kit =0.12.0` (`gpui-component` 0.12 : `ButtonGroup`, `AlertDialog::icon`, `Button::tooltip`, `Popover` ; icônes `gpui_kit_assets::IconName`, catalogue Lucide complet). Aucune nouvelle dépendance.

**Spec:** `docs/superpowers/specs/2026-12-10-refonte-interface-design.md` (toutes les sections), plus §6 de `docs/superpowers/specs/2026-12-01-amarre-design.md` et §5 de `2026-12-10-identite-visuelle-design.md`, mises à jour par la Task 7.

## Global Constraints

- Branche `feature/ui-redesign` (existe, porte le commit de la spec). Chaque commit compile et passe `cargo clippy -p amarre --all-targets -- -D warnings`. Conventional commits en anglais, sans trailer. À la fin : rebase sur `main`, CI verte sur la tête exacte, puis merge `--ff-only`.
- Aucune couleur en dur dans les vues : `cx.theme()` seulement ; les vignettes de thème lisent `theme.json`.
- L'état n'est jamais porté par la seule couleur : forme (`status::Shape`) et texte partout où il apparaît. L'anneau qui tourne reste la seule animation, statique sous `reduce_motion`.
- Contraste ≥ 4,5:1 pour tout texte, dans les deux thèmes.
- Fenêtre par défaut 900 × 600, minimum 720 × 480 : rien n'est tronqué par une ellipse dans l'en-tête du détail à 720 × 480.
- Textes via i18n, mêmes clés dans `en.toml` et `fr.toml` (test `locales_have_same_keys`). Les clés devenues inutiles sont supprimées.
- Code, commentaires et identifiants en anglais ; docs sous `docs/` en français, sauf `docs/ui-checklist.md` (anglais).
- Dépôt public : aucun nom de personne, d'hôte ou d'adresse privée dans les fichiers.
- Vérification par tâche : `cargo test -p amarre --lib ui::<module>` du module touché, puis `cargo clippy -p amarre --all-targets -- -D warnings`. La suite complète une seule fois, à la Task 7.

## Review Focus

1. **Textes anglais et français les plus longs** dans l'en-tête à 720 × 480 (« Mounted · read-only (server without fsync) · 59 min », nom de profil de 60 caractères) : rien ne sort de la fenêtre, la pastille reste entière. Test dans la Task 2 (`header_fits_minimum_window`, les deux langues, nom long).
2. **Thème sombre** : la pastille teintée et le badge de la ligne sélectionnée restent lisibles. Tests dans la Task 2 (`pill_tint_keeps_contrast`) et la Task 3 (`selected_row_contrast`, étendu au sous-titre).
3. **Clavier seul** : l'aide « ? » s'ouvre sans souris, la colonne des Réglages se parcourt aux flèches, et Entrée dans un dialogue risqué annule toujours. Tests dans la Task 1 (`hide_macos_help_opens_from_keyboard`), la Task 5 (`settings_nav_follows_arrows`) et la Task 6 (tests `changed_host_key_enter_rejects` et `force_dialog_defaults_to_cancel` inchangés, qui doivent rester verts).
4. **Langue changée pendant que les Réglages sont ouverts** : la rubrique affichée reste la même, ses textes changent. Test dans la Task 5 (`language_switch_is_live`, étendu à la rubrique Apparence).
5. **Échec puis remontage** : en échec, pas de bouton d'ouverture et la cause longue s'affiche ; une fois monté, la cause disparaît et l'icône revient. Test dans la Task 2 (`failed_header_shows_cause_without_open`).

---

### Task 1: Briques de mise en page et formulaire

**Files:**
- Create: `crates/app/src/ui/layout.rs`
- Modify: `crates/app/src/ui/mod.rs` (déclare `layout`), `crates/app/src/ui/profile_form.rs` (render `:439-635`, `row` `:418-436`, `port` `:126-133`), `crates/app/locales/{en,fr}.toml` (`[form]`)
- Test: `crates/app/src/ui/layout.rs`, `crates/app/src/ui/profile_form.rs` (modules `tests`)

**Interfaces:**
- Produces (`ui/layout.rs`) :
  - `pub const LABEL_WIDTH: Pixels = px(112.)` ;
  - `pub fn section(title: SharedString, cx: &App) -> Div` : titre en petites capitales, `text_xs`, SEMIBOLD, `muted_foreground` ;
  - `pub fn group(cx: &App) -> Div` : bloc arrondi (`theme.radius`), fond `group_box`, bordure `border`, enfants séparés par une bordure basse sauf le dernier (les appelants ajoutent des `row`) ;
  - `pub fn row(label: SharedString, control: impl IntoElement, errors: &[SharedString], cx: &App) -> Div` : libellé dans une colonne de `LABEL_WIDTH`, contrôle à droite, chaque erreur dessous en `danger` `text_xs` avec `debug_selector("row-error-{i}")` ;
  - `pub fn toggle_row(label: impl IntoElement, switch: impl IntoElement) -> Div` : libellé sur toute la largeur, interrupteur à droite ;
  - `pub fn alert_icon(icon: IconName, tone: Hsla) -> Div` : tuile de 40 px, `rounded(px(10.))`, fond `tone.opacity(0.12)`, icône de 20 px en `tone` (Task 6).
- Bord rouge du champ fautif : `Input::new(..)` reçoit `.border_color(theme.danger)` quand son champ a une erreur (le `Field` du contrôle, comme aujourd'hui).

- [ ] **Step 1: Écrire les tests de `layout.rs`**

```rust
#[gpui_kit::test]
fn row_stacks_errors_under_the_control(cx: &mut TestAppContext) {
    // fenêtre contenant row("Host", div().debug_selector("ctl").w(px(200.)).h(px(24.)),
    //                       &["host error".into(), "port error".into()], cx)
    let ctl = vcx.debug_bounds("ctl").unwrap();
    let (e0, e1) = (vcx.debug_bounds("row-error-0").unwrap(), vcx.debug_bounds("row-error-1").unwrap());
    assert!(e0.top() >= ctl.bottom() && e1.top() >= e0.bottom());
    assert_eq!(e0.left(), ctl.left());
}
```

- [ ] **Step 2: Lancer** `cargo test -p amarre --lib ui::layout` : échec de compilation, `layout` n'existe pas.

- [ ] **Step 3: Écrire `layout.rs`** avec les signatures ci-dessus.

- [ ] **Step 4: Écrire les tests du formulaire**, dans le module `tests` existant (fixture `open(cx, &state, id)`) :
  - `host_and_port_share_a_row` : `debug_bounds("form-host")` et `debug_bounds("form-port")` ont le même `top()`, et le port fait 64 px de large ;
  - `hide_macos_warning_follows_the_switch` (macOS seulement, `#[cfg(target_os = "macos")]`) : `hide-macos-warning` absent, clic sur `hide-macos`, présent ; nouveau clic, absent ;
  - `hide_macos_help_opens_from_keyboard` (macOS seulement) : Tab depuis l'interrupteur `hide-macos` jusqu'à ce que `hide-macos-help` ait le focus, `space`, puis `debug_bounds("hide-macos-help-text")` existe ;
  - `password_hint_only_for_password` : `auth-hint` présent seulement quand `auth == AUTH_PASSWORD`.

- [ ] **Step 5: Lancer** `cargo test -p amarre --lib ui::profile_form` : les quatre nouveaux tests échouent.

- [ ] **Step 6: Refaire le render du formulaire** avec `layout` (spec §3) :
  - section « Serveur » : `row(form.name)`, `row(form.host)` dont le contrôle est `h_flex` de `Input::new(&self.host).debug_selector("form-host")`, du libellé `form.port` en `muted_foreground`, et `Input::new(&self.port).w(px(64.)).debug_selector("form-port")` ; erreurs `Field::Host` puis `Field::Port` ; `row(form.user)`, `row(form.remote_path)` (monospace) ;
  - section « Authentification » : `row(form.method, ButtonGroup::new("auth")…)`, trois `Button` (`auth-agent`, `auth-key`, `auth-password`), sélection `self.auth` ; si `AUTH_PASSWORD`, `div().debug_selector("auth-hint")` avec `form.password_hint` en `muted_foreground` sous le groupe ; si `AUTH_KEY`, `row(form.key_path, picker)` ;
  - section « Montage » : `row(form.mount_point, mount)` ; sous Windows, `mount` commence par `ButtonGroup::new("mount-kind")` (`mount-drive`, `mount-folder`) au lieu du `RadioGroup` ; `toggle_row(form.auto_mount, Switch::new("auto-mount"))` ; sous macOS, `toggle_row` dont le libellé est `h_flex` de `form.hide_macos` et d'un `Button::new("hide-macos-help").ghost().xsmall().icon(IconName::CircleQuestionMark).tooltip(form.hide_macos_description)`, ouvrant au clic un `Popover` (`debug_selector("hide-macos-help-text")`) avec le même texte ; si `hide_macos_metadata`, `div().debug_selector("hide-macos-warning")` en `warning`, `form.hide_macos_warning` ;
  - port : `Input::new` à la place de `NumberInput::new` ; l'`InputState` garde `validate` (chiffres seulement) ; retirer `.step/.min/.max` devenus inutiles ;
  - retirer `row` local, `v_form`, `field`, `RadioGroup`, `NumberInput` des imports ; le pied ne change pas.

- [ ] **Step 7: Textes.** Ajouter dans `[form]` (fr / en) :
  - `method = "Méthode"` / `"Method"` ;
  - `password_hint = "Demandé si nécessaire lors d'un test ou d'un montage."` / `"Asked when needed, for a test or a mount."` ;
  - `hide_macos_warning = "Les tags et commentaires Finder sont perdus au démontage."` / `"Finder tags and comments are lost on unmount."` ;
  - `server = "Serveur"` / `"Server"`, `mount = "Montage"` / `"Mount"` (titres de section ; « Authentification » réutilise `form.auth`).

- [ ] **Step 8: Lancer** `cargo test -p amarre --lib ui::layout ui::profile_form i18n` puis clippy : tout passe.

- [ ] **Step 9: Commit** : `feat: lay the profile form out in grouped sections`.

---

### Task 2: En-tête du détail

**Files:**
- Modify: `crates/app/src/ui/detail.rs` (`header` `:~212`, `card` `:~234-330`, render `:~362-390`), `crates/app/src/ui/status.rs` (`CARD_TINT*`, `card_tone`, tests), `crates/app/locales/{en,fr}.toml` (`[detail]`)
- Test: `crates/app/src/ui/detail.rs`, `crates/app/src/ui/status.rs`

**Interfaces:**
- Produces (`status.rs`) : `pub const TINT: f32 = 0.06`, `pub const TINT_BORDER: f32 = 0.4`, `pub fn tone(shape: Shape, cx: &App) -> Option<Hsla>` (renommage de `CARD_TINT`, `CARD_TINT_BORDER`, `card_tone`, même corps ; utilisés aussi par la Task 3).
- Produces (`detail.rs`) : `fn pill(&self, status: &Status, cx: &App) -> Div` (`debug_selector("detail-pill")`).

- [ ] **Step 1: Écrire les tests** dans `detail.rs` (fixture `open`, plus `vcx.simulate_resize(size(px(720.), px(480.)))`) :
  - `header_fits_minimum_window` : pour `Language::Fr` puis `Language::En` (`locale_lock`), profil renommé sur 60 caractères, statut `Mounted { read_only: true, since: now - 59 min }` : `detail-pill`, `detail-name` et `detail-toggle` ont `right() <= viewport.width` ; la pastille est sous le nom (`pill.top() >= name.bottom()`) ;
  - `failed_header_shows_cause_without_open` : statut `Failed { error: HostKeyChanged }` : `detail-open` absent, `detail-cause` présent et son texte vaut `error_message(HostKeyChanged)` ; statut `Mounted` ensuite : `detail-cause` absent, `detail-open` présent.
- Dans `status.rs`, renommer `card_tint_keeps_contrast` en `pill_tint_keeps_contrast` et `card_tone_follows_shape` en `tone_follows_shape`.

- [ ] **Step 2: Lancer** `cargo test -p amarre --lib ui::detail ui::status` : échec (sélecteurs absents, noms inconnus).

- [ ] **Step 3: Renommer dans `status.rs`** et adapter les imports de `detail.rs`.

- [ ] **Step 4: Écrire l'en-tête** (spec §4) et supprimer `card` :
  - ligne 1 : `h_flex().flex_wrap().gap_2().items_center()` avec le nom (`text_xl`, SEMIBOLD, `debug_selector("detail-name")`, retour à la ligne permis), la pastille, `div().flex_1()`, puis les actions ;
  - pastille : `h_flex().gap_1p5().px_2().py_0p5().rounded_full()`, forme `shape_element(shape, None, cx)`, texte `status_view` suivi de `" · " + format_duration(since)` si monté ; fond `background.blend(tone.opacity(TINT))` et bordure `tone.opacity(TINT_BORDER)`, sinon `group_box` et `border` ;
  - actions : si monté, `Button::new("open").ghost().icon(IconName::FolderOpen).tooltip_with_action(t!(if cfg!(windows) { "detail.open_explorer" } else { "detail.open_finder" }), &OpenInFiles, Some(CONTEXT))` (`debug_selector("detail-open")`) ; puis `Button::new("toggle").primary()` (`debug_selector("detail-toggle")`) inchangé ;
  - ligne 2 : `format!("{}@{}:{} → {}", user, host, remote_path, mount_point)` en monospace `text_sm` `muted_foreground`, retour à la ligne permis (`mount_point` calculé comme dans l'ancien `card`) ;
  - échec : `div().debug_selector("detail-cause").text_sm().text_color(danger).child(error_message(e))` sous la route ; le texte de la pastille devient `status.failed_short`.

- [ ] **Step 5: Textes.** `[detail]` : supprimer `open` et `since` ; ajouter `open_finder` (« Ouvrir dans le Finder » / « Open in Finder ») et `open_explorer` (« Ouvrir dans l'Explorateur » / « Open in Explorer »). `[status]` : ajouter `failed_short = "Échec"` / `"Failed"`.

- [ ] **Step 6: Lancer** `cargo test -p amarre --lib ui::detail ui::status i18n` puis clippy : tout passe.

- [ ] **Step 7: Commit** : `feat: replace the status card with a detail header`.

---

### Task 3: Barre latérale

**Files:**
- Modify: `crates/app/src/ui/sidebar.rs` (`render_item` `:~232-298`, tests)
- Test: `crates/app/src/ui/sidebar.rs`

**Interfaces:**
- Consumes: `status::{status_view, shape_element, Shape}` ; `sidebar::selected_text(cx) -> (Hsla, Hsla)`.
- Produces: `fn subtitle(p: &Profile, status: &Status) -> String` (privée, testée).

- [ ] **Step 1: Écrire les tests** :
  - `#[test] subtitle_omits_unmounted` (sous `locale_lock(Language::Fr)`) : démonté → `"nas.local"` ; monté → `"nas.local · Monté"` ; reconnexion 2 → `"nas.local · Reconnexion 2/5"` ;
  - `badge_per_row` : avec la fixture (3 profils), `sidebar-badge-0..2` existent, et chaque badge est dans le coin bas droit de sa tuile `sidebar-tile-{i}` (`badge.right() > tile.right() - px(6.)`, `badge.bottom() > tile.bottom() - px(6.)`) ;
  - étendre `selected_row_contrast` au sous-titre (`selected_text().1` sur `primary`).

- [ ] **Step 2: Lancer** `cargo test -p amarre --lib ui::sidebar` : échec.

- [ ] **Step 3: Refaire la ligne** (spec §5) : tuile `div().size(px(30.)).rounded(px(8.))` (`debug_selector("sidebar-tile-{ix}")`), fond `background` et bordure `border` (sur la ligne sélectionnée : `primary_foreground.opacity(0.18)` et `.opacity(0.35)`), icône `IconName::Server` 16 px en `secondary_text` (sélectionnée : `primary_foreground`) ; badge `absolute`, `right(-4) bottom(-4)`, cercle de 16 px fond `background`, bordure `border` (sélectionnée : `primary`), contenant `shape_element(shape, None, cx)` (`debug_selector("sidebar-badge-{ix}")`) ; à droite, le nom et `subtitle`.

- [ ] **Step 4: Lancer** `cargo test -p amarre --lib ui::sidebar` puis clippy : tout passe.

- [ ] **Step 5: Commit** : `feat: show sidebar rows as server tiles with a state badge`.

---

### Task 4: Écran vide dans le détail

**Files:**
- Modify: `crates/app/src/ui/sidebar.rs` (body vide `:~120-145`, champ `importable`, `SidebarEvent::Import`, pied), `crates/app/src/ui/detail.rs` (render), `crates/app/src/ui/window.rs` (abonnement `SidebarEvent`), `crates/app/locales/{en,fr}.toml`
- Test: `crates/app/src/ui/detail.rs`, `crates/app/src/ui/window.rs`

**Interfaces:**
- `SidebarEvent` devient `{ New, Settings }` ; `Detail` gagne `importable: usize`, calculé quand la liste des profils devient vide (même `import::read_hosts().len()` que l'ancien `Sidebar::sync`).

- [ ] **Step 1: Écrire les tests** :
  - dans `window.rs`, `title_bar_shows_the_brand` reste tel quel (`empty-icon` existe sans profil) et on ajoute `empty_screen_sits_in_the_detail` : `empty-icon.left()` est à droite de `sidebar-settings.right()` ;
  - dans `detail.rs`, `empty_screen_actions` : sans profil, `empty-new` existe ; clic dessus → `empty-new` et `empty-icon` absents, `form-host` présent (un brouillon a `pane = Some` mais `shown = None` et la liste reste vide : c'est le formulaire qui doit s'afficher, sinon le premier profil est impossible à créer).

- [ ] **Step 2: Lancer** `cargo test -p amarre --lib ui::window ui::detail` : échec.

- [ ] **Step 3: Déplacer l'écran vide** (spec §8) dans le render de `Detail` quand `config.profiles` est vide **et** `self.pane` est `None` : `brand::app_icon(px(96.)).debug_selector("empty-icon")`, titre `sidebar.empty`, phrase `empty.subtitle_mac` ou `empty.subtitle_pc` (`cfg!(windows)`), `Button::new("empty-new").primary()` (`sidebar.new`) → `request_show(None)`, et si `importable > 0` `Button::new("empty-import")` (`sidebar.import_one` / `import_many`) → `import_dialog::open`. La barre latérale garde toujours sa `List` et son pied complet (« Nouvelle connexion » à gauche, roue à droite) ; supprimer `importable`, `sync` s'il ne sert plus qu'à ça, et `SidebarEvent::Import`.

- [ ] **Step 4: Textes.** Nouvelle section `[empty]` : `subtitle_mac = "Un dossier d'un serveur SSH apparaît comme un disque sur ce Mac."` / `"A folder on an SSH server shows up as a disk on this Mac."`, `subtitle_pc` (« sur ce PC » / « on this PC »).

- [ ] **Step 5: Lancer** `cargo test -p amarre --lib ui::window ui::detail ui::sidebar i18n` puis clippy : tout passe.

- [ ] **Step 6: Commit** : `feat: move the empty screen to the detail pane`.

---

### Task 5: Réglages à rubriques et À propos

**Files:**
- Modify: `crates/app/src/ui/settings.rs` (tout le fichier), `crates/app/src/ui/about.rs` (`open` supprimée, `content` devient `panel`), `crates/app/src/ui/theme.rs` (couleurs des vignettes), `crates/app/src/ui/app.rs:~150-156` (actions), `crates/app/src/ui/window.rs` (`SidebarEvent::Settings`), `crates/app/src/ui/prompts.rs:631` (test), `crates/app/locales/{en,fr}.toml` (`[settings]`)
- Test: `crates/app/src/ui/settings.rs`, `crates/app/src/ui/about.rs`

**Interfaces:**
- Produces :
  - `pub enum Page { General, Appearance, Connections, Support, About }` dans `settings.rs` ;
  - `pub fn open(state: &Entity<AppState>, page: Page, window: &mut Window, cx: &mut App)` ;
  - `pub fn panel(scroll: &UniformListScrollHandle, cx: &App) -> impl IntoElement` dans `about.rs` (sans le bouton de mise à jour, passé dans Assistance) ;
  - `pub(crate) struct Preview { pub sidebar: Hsla, pub background: Hsla, pub primary: Hsla, pub border: Hsla }` et `pub(crate) fn preview(mode: ThemeMode) -> Preview` dans `theme.rs`, lues dans `THEME` (clés `sidebar.background`, `background`, `primary.background`, `border`).
- Consumes: `layout::{section, group, row, toggle_row}` ; `import_dialog::open` ; `state.updates`.

- [ ] **Step 1: Écrire les tests** :
  - `about_action_opens_about_page` : `open_main_window`, dispatch `About`, dessin : `about-icon` et `settings-nav-about` existent ;
  - `check_updates_follows_updater` : `open(.., Page::Support, ..)` avec `updates = false` : `check-updates` absent ; avec `true` : présent ;
  - `settings_nav_follows_arrows` : `open(.., Page::General, ..)`, focus sur la colonne, `down` : `settings-page-appearance` existe ;
  - `theme_preview_reads_json` (dans `theme.rs`) : `preview(ThemeMode::Light).primary == json_color("Amarre Light", "primary.background")`, idem en sombre ;
  - `language_switch_is_live` : ouvrir sur `Page::Appearance`, changer la langue : « Appearance » puis « Apparence » parmi les libellés, rubrique inchangée ;
  - `wheel_over_list_scrolls_the_list` (dans `about.rs`) : ouvre `settings::open(.., Page::About, ..)` au lieu d'`about::open`, assertions inchangées.

- [ ] **Step 2: Lancer** `cargo test -p amarre --lib ui::settings ui::about ui::theme` : échec.

- [ ] **Step 3: Écrire le dialogue** (spec §6) : `window.open_dialog` sans titre, `.w(px(640.))`, contenu `h_flex().h(px(400.))` :
  - colonne de 180 px fond `sidebar`, titre `settings.title`, cinq `Button::new("settings-nav-{page}").ghost()` avec leur icône (`Settings`, `SunMoon`, `Server`, `LifeBuoy`, `Info`), la page active en `primary` ; `↑` / `↓` changent de page quand la colonne a le focus ;
  - panneau `debug_selector("settings-page-{page}")`, titre de la rubrique (`text_lg`, SEMIBOLD), contenu :
    - Général : `toggle_row` lancement à l'ouverture de session (texte `settings.launch_at_login`, sous-texte `settings.launch_at_login_hint`), `row(settings.language, Select)` ;
    - Apparence : section `settings.theme`, trois vignettes 110 × 70 dessinées avec `preview(Light)` / `preview(Dark)` (Système : moitié de chaque), libellés `settings.theme_*`, la choisie entourée de `ring` ; phrase `settings.theme_system_hint` ;
    - Connexions : `row` avec `import.title`, sous-texte `settings.import_hint`, `Button::new("import")` (`settings.import`) qui ferme le dialogue puis ouvre `import_dialog::open` ;
    - Assistance : section `settings.updates`, rangée `about.version` + `Button::new("check-updates")` (`settings.check`) seulement si `updates`, sous-texte `settings.updates_hint` ; section `settings.diagnostics`, rangée `settings.logs` + `Button::new("open-logs")` (`settings.open_logs`) ;
    - À propos : `about::panel`.
- Callers : `OpenSettings` → `Page::General`, `About` → `Page::About` (`app.rs`), `SidebarEvent::Settings` → `Page::General` (`window.rs`), test `menu_dialog_stays_off_prompt` (`prompts.rs`).

- [ ] **Step 4: Textes** `[settings]` : ajouter `general`, `appearance`, `connections`, `support`, `about` (noms des rubriques), `launch_at_login_hint` (« Amarre démarre sans fenêtre et monte les connexions marquées « Monter au lancement ». »), `theme_system_hint` (« « Système » suit le réglage clair ou sombre de macOS ou de Windows. »), `import`, `import_hint` (« Crée une connexion par hôte de votre configuration SSH. Vous choisissez lesquels avant l'import. »), `updates`, `updates_hint` (« Amarre vérifie les mises à jour une minute après le lancement, puis chaque jour. »), `check` (« Rechercher »), `diagnostics`, `logs` (« Journaux »), `open_logs` (« Ouvrir le dossier ») ; versions anglaises équivalentes. Supprimer les clés que plus rien n'utilise.

- [ ] **Step 5: Lancer** `cargo test -p amarre --lib ui::settings ui::about ui::theme ui::prompts i18n` puis clippy : tout passe.

- [ ] **Step 6: Commit** : `feat: turn settings into a paged dialog that hosts About`.

---

### Task 6: Dialogues

**Files:**
- Modify: `crates/app/src/ui/prompts.rs` (`open_prompt`, `cautious`, `open_secret`, `SecretPrompt::render`, `open_force`, `open_discard`, `open_update`, `open_up_to_date`), `crates/app/src/ui/profile_form.rs` (`confirm_delete`), `crates/app/src/ui/import_dialog.rs` (render), `crates/app/locales/{en,fr}.toml` (`[prompt]`)
- Test: `crates/app/src/ui/prompts.rs`

**Interfaces:**
- Consumes: `layout::{alert_icon, group}`.

- [ ] **Step 1: Écrire les tests** :
  - `secret_prompt_remember_is_off_and_named` (macOS) : à l'ouverture d'un prompt de mot de passe, la case `remember` n'est pas cochée et son libellé vaut `t!("prompt.remember_keychain")` ;
  - `secret_prompt_hides_remember_without_vault` : `can_remember = false` : pas de case `remember` ;
  - `prompt_has_icon` : chaque dialogue ouvert par la fixture (clé inconnue, clé changée, mot de passe, forcer) a `debug_bounds("alert-icon")`.

- [ ] **Step 2: Lancer** `cargo test -p amarre --lib ui::prompts` : échec.

- [ ] **Step 3: Appliquer D1** (spec §7) : chaque `open_alert_dialog` reçoit `.icon(alert_icon(..).debug_selector("alert-icon"))` : `KeyRound` + `primary` (mot de passe, phrase de passe), `ShieldAlert` + `primary` (clé inconnue), `TriangleAlert` + `danger` (clé changée, forcer, abandonner, supprimer), `Download` + `primary` (mise à jour), `Info` + `primary` (à jour). Dans `cautious`, le bouton Annuler devient `.primary()` ; l'ordre et le focus ne changent pas. Clé changée : l'empreinte reçue est dans un bloc `mono` avec bordure `danger` et fond `danger.opacity(0.06)`, l'enregistrée avec bordure `border`. `SecretPrompt` : libellé `prompt.remember_keychain` (macOS) ou `prompt.remember_credential_manager` (Windows). Import : la liste des hôtes passe dans `layout::group`.

- [ ] **Step 4: Textes** `[prompt]` : remplacer `remember` par `remember_keychain` (« Mémoriser dans le trousseau » / « Remember in Keychain ») et `remember_credential_manager` (« Mémoriser dans le Gestionnaire d'identification » / « Remember in Credential Manager »).

- [ ] **Step 5: Lancer** `cargo test -p amarre --lib ui::prompts ui::import_dialog ui::profile_form i18n` puis clippy : tout passe.

- [ ] **Step 6: Commit** : `feat: give every dialog a severity icon`.

---

### Task 7: Docs, suite complète et gate

**Files:**
- Modify: `docs/superpowers/specs/2026-12-01-amarre-design.md` (§6), `docs/superpowers/specs/2026-12-10-identite-visuelle-design.md` (§5), `docs/superpowers/specs/2026-12-10-refonte-interface-design.md` (statut), `docs/ui-checklist.md`, `CLAUDE.md` (ligne de statut : plan 5)
- Regenerate (gate) : `docs/assets/window-light.png`, `docs/assets/window-dark.png`

- [ ] **Step 1: Spec principale §6** : « Fenêtre principale » décrit l'en-tête (nom, pastille, actions, route) et la ligne en tuile + badge ; « Comportements » : écran vide dans le détail, prompts avec icône, « Mémoriser » décochée par défaut et nommée selon le coffre, À propos dans les Réglages. Spec d'identité §5 : « Carte d'état » et « About » renvoient à la spec de refonte. Spec de refonte : statut « implémenté, gate manuel en attente ».

- [ ] **Step 2: `docs/ui-checklist.md`** : remplacer les contrôles de la carte teintée et du dialogue About par une section « UI redesign » : en-tête à 720 × 480 en français et en anglais, pastille et badge pour chaque état en clair et en sombre, aide « ? » au clavier, avertissement du masquage, cinq rubriques des Réglages (dont « Rechercher » absent sans updater), icône de chaque dialogue, Annuler principal dans les dialogues risqués, écran vide avec et sans hôtes importables, formulaire Windows (lettre / dossier). Cases non cochées.

- [ ] **Step 3: Lancer la suite** : `cargo fmt --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test -p amarre` : tout passe.

- [ ] **Step 4: Commit** : `docs: describe the redesigned interface`.

- [ ] **Step 5: Gate manuel (utilisateur)** : il déroule « UI redesign » de `docs/ui-checklist.md` sur macOS et Windows, puis refait les deux captures du README (`docs: refresh the screenshots`). Ensuite : rebase sur `main`, push, CI verte sur la tête exacte, `git merge --ff-only feature/ui-redesign`.
