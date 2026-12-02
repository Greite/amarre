# Amarre : plan 2, app GPUI (jalon 4)

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Livrer l'app de bureau `amarre` sur macOS et Windows. Elle comprend :
- une fenêtre GPUI (barre latérale des profils, détail, formulaire, prompts) ;
- une icône de tray ;
- un supervisor qui pilote un worker `--mount`/`--test` par montage ;
- les profils dans `config.toml` et les secrets dans le coffre de l'OS ;
- l'import de `~/.ssh/config`, le montage automatique, le lancement à l'ouverture de session ;
- l'interface en français et en anglais.

**Architecture:** Le crate `app` devient lib + bin. Les modules sans UI se compilent et se testent sur les trois OS, Linux compris :
- `cli` ;
- `config` ;
- `i18n` ;
- `vault` ;
- `supervisor` ;
- `form` ;
- `import` ;
- `instance`.

Le module `ui` (GPUI, tray, lancement au login) n'existe que sur macOS et Windows. Le supervisor lance le binaire courant en `--mount <id>` ou `--test <id>` et lit son stdout sur un thread dédié par worker. Ce thread pousse dans un canal non borné, que GPUI draine au premier plan. L'entité GPUI `AppState` porte la config, le supervisor, la file des prompts et les résultats de test ; toutes les vues l'observent. Le moteur ne change qu'aux Tasks 2 (deux événements du protocole et le dossier de logs) et 3 (masquage facultatif des fichiers `._*` et `.DS_Store`).

**Tech Stack:**
- Rust 1.100 (édition 2024).
- UI : `gpui-kit =0.12.0` (GPUI `gpui-pre =0.3.15`, `gpui-component` 0.12.0) et `tray-icon =0.27.0` (menus `muda` 0.22).
- Coffre : `keyring-core` 1, avec `apple-native-keyring-store` 1 et `windows-native-keyring-store` 1.
- Système : `auto-launch` 0.6, `rust-i18n` 4, `sys-locale` 0.3, `toml` 1, `dirs` 7.
- Divers : `futures` 0.3, `tracing-appender` 0.2.

**Spec:** `docs/superpowers/specs/2026-12-01-amarre-design.md` (§2 protocole et cycle de vie, §5, §6, §7, §8, §9 UI, §11 jalon 4).

**Suite :** le plan 3 (jalons 5 et 6 : banc, réglages de performance, packaging, signature, updater, liste complète des licences tierces) sera écrit à la fin de ce plan.

## Global Constraints

- **Toolchain.** `rust-toolchain.toml` passe à `channel = "1.100"` (GPUI exige `str::trim_prefix`, voir `docs/spikes.md`, « GPUI + tray »). Chaque crate reste en `edition = "2024"`, sous licence `MIT OR Apache-2.0`.
- **Dépendances du crate `app`.**
  - Partout :
    - `engine` (path) ;
    - `tokio` (`full`), uniquement pour le worker et le nettoyage des orphelins ;
    - `uuid` ;
    - `serde` (`derive`) ;
    - `toml = "1"` ;
    - `dirs = "7"` ;
    - `rust-i18n = "4"` ;
    - `sys-locale = "0.3"` ;
    - `keyring-core = "1"` ;
    - `futures = "0.3"` ;
    - `tracing`, `tracing-subscriber`, `tracing-appender` (mêmes versions que `engine`).
  - `cfg(target_os = "macos")` : `apple-native-keyring-store = { version = "1", features = ["keychain"] }`.
  - `cfg(windows)` : `windows-native-keyring-store = "1"`.
  - `cfg(any(target_os = "macos", windows))` :
    - `gpui-kit = "=0.12.0"` ;
    - `tray-icon = "=0.27.0"` ;
    - `auto-launch = "0.6"`.
  - Dev :
    - `tempfile` ;
    - `keyring-core` avec son module `mock` ;
    - sur macOS et Windows, `gpui-kit` avec la feature `test-support`, et `gpui = { package = "gpui-pre", version = "=0.3.15", features = ["test-support"] }`. L'alias est nécessaire : la macro `#[gpui_kit::test]` émet des chemins `gpui::` littéraux.
  - Rien d'autre sans l'accord du contrôleur.
  - Licences interdites : GPL, LGPL, AGPL. Le MPL-2.0 est accepté tant que les fichiers ne sont pas modifiés.
  - La Task 18 vérifie l'arbre complet.
- **Linux.** Pas de GPUI, de tray, de lancement au login ni de magasin de coffre sur Linux. `ui` et `login` sont `#[cfg(any(target_os = "macos", windows))]`. Sur Linux, le binaire sans argument affiche l'usage et sort en 2. Le job CI `linux` compile et teste le reste.
- **Protocole worker.** Le supervisor lit le stdout de chaque worker **en continu**, sur un `std::thread` qui n'attend jamais l'UI : l'émission des événements est bloquante côté worker (`Output::emit`). L'UI ignore `Event::Log` : le worker a son propre fichier de log.
- **Secrets.** Ils transitent par stdin seulement :
  - jamais par argv, l'environnement, `config.toml` ou un log ;
  - écrits au coffre seulement si « Mémoriser » est coché, et seulement après `Mounted` ou `Tested` ;
  - effacés à la suppression du profil, et après un `Failed { AuthRejected }` obtenu avec un secret lu au coffre ;
  - **liés à l'identité SSH** (`vault::Identity` : hôte, port, utilisateur, authentification avec le chemin de la clé). Un secret du coffre n'est lu, écrit ou effacé que pour un run dont l'identité est celle du profil **enregistré** au moment de l'opération. Changer l'identité d'un profil enregistré efface ses secrets. Un brouillon non enregistré, ou d'une autre identité, ne touche jamais le coffre.
- **Coffre.** Service `amarre`, compte `<profile-id>/password` ou `<profile-id>/passphrase` (spec §5).
- **Chemins.** Un chemin non UTF-8 (point de montage, clé) est refusé à la frontière du formulaire et du sélecteur de fichiers : `engine::worker::protocol::encode` panique dessus.
- **UI.** Spec §6, avec les règles suivantes :
  - **Textes.**
    - Chaque texte affiché passe par `t!`, avec une clé présente dans `locales/en.toml` et `locales/fr.toml` (test de parité, Task 5).
    - Aucun texte d'erreur brut : on passe par `ErrorKind::i18n_key()`.
    - Les textes par défaut de gpui-component n'existent pas en français, donc chaque dialogue, liste et select reçoit ses propres libellés (`ok_text`, `cancel_text`, `search_placeholder`, `placeholder`).
  - **Apparence.**
    - Couleurs par tokens `cx.theme()` seulement (`success`, `warning`, `danger`, `muted_foreground`, `primary`…), jamais de hex dans `ui/`. Le tray (Task 10) dessine son icône en RGBA : c'est la seule exception.
    - Icônes Lucide (`gpui_kit::assets::IconName` ou `gpui_kit::component::IconName`), jamais d'emoji. Les icônes absentes de `gpui_kit::assets::Assets` sont ajoutées par `icon_assets!`, pas par `AllAssets`.
    - Un seul élément animé : le `Spinner` (états de connexion), statique quand `cx.reduce_motion()`. `gpui_kit::init` lit le réglage de l'OS. Aucune transition ailleurs : les dialogues et les toasts sont créés avec leur transition désactivée si l'API le permet (`entrance`), sinon le contrôleur tranche.
  - **Raccourcis.** `cmd-` sur macOS, `ctrl-` sur Windows, choisis par `cfg!(target_os = "macos")`. `KeyBinding::new` ne connaît pas `secondary-`.
- **Fenêtre.** Toujours ouverte par `gpui_kit::open_window`, qui pose le `Root` dont dépendent les dialogues et les notifications. `application().with_assets(..).with_quit_mode(QuitMode::Explicit)`, comme dans le spike.
- **Valeurs fixées par ce plan** (constantes dans `supervisor` ou `ui`, nulle part ailleurs en littéral) :
  - `QUIT_GRACE = 15 s` : le délai d'un démontage propre forcé par le worker (`UNMOUNT_GRACE`, 10 s), plus la marge du démontage forcé ;
  - rafraîchissement de la durée de montage : 30 s ;
  - identité d'app : `io.github.greite.amarre`, nom `Amarre`.
- **Git.** Travail sur `feature/app-gpui`, commits conventionnels, intégration en fast-forward sur `main`. **Ne jamais forcer `user.name`/`user.email`.**
- **Fichiers.** Les listes **Files** omettent les retouches de routine, que les implémenteurs peuvent faire librement :
  - `lib.rs`, `Cargo.toml`, `ci.yml` ;
  - `locales/en.toml`, `locales/fr.toml` ;
  - `ui/mod.rs`, `docs/spikes.md`.
- **Vérifier.**
  - `cargo test -p amarre --lib <module>` ; les modules `ui::…` seulement sur macOS ou Windows.
  - `cargo test -p amarre --test <fichier>` pour les tests d'intégration.
  - À la fin de chaque tâche : `cargo clippy --workspace --all-targets -- -D warnings` et `cargo fmt --check`.
  - Les tests Docker (`tests/support`, Task 7) tournent sur le job `linux` et en local avec Docker.
- **Étapes qu'un agent ne peut pas observer** (clics, menus du tray, dialogues, Dock, notifications) :
  - l'implémenteur lance l'app (`cargo run -p amarre`), en fait une capture (`screencapture -x`) quand c'est utile, et rapporte le reste « non vérifié par l'implémenteur » ;
  - chaque étape va dans `docs/ui-checklist.md` (créé à la Task 9, complété par chaque tâche UI) ;
  - le contrôleur fait dérouler cette checklist par l'utilisateur à deux portes : après la Task 10 (coquille et tray) et à la Task 18 (tout, macOS et Windows).
- Dans le shell des agents, `perl` est un builtin factice : appeler `/usr/bin/perl` explicitement.

## Review Focus

1. **Instance unique avant tout nettoyage d'orphelins.** Une seconde instance ne doit jamais démonter les volumes vivants de la première. Le verrou est pris avant tout appel à `cleanup_orphan`, sinon l'app sort. Tests : Task 9 `second_lock_is_refused` ; lecture de l'ordre dans `ui::run`.
2. **Drainage continu du stdout.** Un worker qui émet beaucoup d'événements pendant que l'UI ne lit pas le canal finit quand même (pas de blocage sur un pipe plein). Test : Task 7 `unread_events_never_block_worker`.
3. **Secrets.**
   - Jamais sur argv, dans l'environnement, dans `config.toml` ou dans un log.
   - Écrits seulement après un succès avec « Mémoriser ».
   - Effacés avec le profil, et après un `AuthRejected` obtenu avec un secret lu au coffre.
   - Jamais envoyés à un autre hôte : un brouillon testé ou un profil modifié (A → B) ne reçoit pas le secret de A, et un effet tardif d'un run de A n'écrit ni n'efface rien une fois le profil passé à B.

   Tests : Task 4 `toml_never_holds_secrets`, Task 6, Task 7 `remembered_only_after_success` et `stale_vault_secret_is_forgotten`, Task 8 `delete_profile_forgets_secrets`, `draft_of_other_host_never_reads_vault`, `identity_change_forgets_old_secret`, `late_effects_of_old_identity_are_dropped` (Test et Mount).
4. **Quitter.** Le stdin de chaque worker est fermé, l'attente est bornée à `QUIT_GRACE`, puis les survivants sont tués ; l'app ne reste jamais bloquée. Test : Task 7 `shutdown_ends_connecting_worker`.
5. **Clé d'hôte changée.**
   - Le bouton par défaut est Annuler.
   - Ni Entrée ni Échap ne remplacent la clé ; seul un clic sur « Remplacer la clé » répond `Accept`.

   Vérifications : Task 14 `changed_host_key_enter_rejects`, plus la checklist manuelle.
6. **Routage des prompts.**
   - Une réponse part au worker et à l'`id` du prompt affiché, jamais à un autre.
   - Les prompts sont servis un par un, dans l'ordre.
   - Un worker qui meurt ferme ses prompts en attente.

   Tests : Task 7 `exit_closes_prompts`, Task 8 `prompts_are_served_in_order`.
7. **Chemins non UTF-8.** Ils sont refusés par le formulaire et par le sélecteur, sans panique. Test : Task 12 `non_utf8_paths_are_rejected` (Unix).
8. **`config.toml` illisible.** Il est mis de côté, jamais écrasé en silence. Test : Task 4 `invalid_file_is_set_aside`.
9. **État jamais signalé par la seule couleur.** La forme et le texte suffisent sans couleur ; l'anneau est la seule animation, statique sous « réduire les animations ». Test : Task 11 `status_text_and_shape`, plus la checklist.
10. **Masquage des fichiers macOS.** Il ne touche que les noms exacts `.DS_Store` et `._*`, et seulement si l'option du profil est active. Désactivée, rien ne change par rapport au plan 1. Le nettoyage avant `rmdir` n'efface que ces noms, jamais un autre fichier. Tests : Task 3 `hidden_names_rule`, `rmdir_removes_only_hidden_leftovers`, `disabled_option_changes_nothing`.

---

## Jalon 4 : app GPUI

### Task 1 : toolchain 1.100, crate `app` en lib + bin

**Files:**
- Modify: `rust-toolchain.toml` (`channel = "1.100"`)
- Create: `crates/app/src/lib.rs`, `crates/app/src/cli.rs`
- Modify: `crates/app/src/main.rs`

**Interfaces:**
- Produces :
  ```rust
  // cli.rs
  pub enum Cli { Worker(engine::worker::Mode), App { background: bool }, Invalid }
  /// `args` sans argv[0]. `--mount|--test <uuid>` → Worker ; rien → App { background: false } ;
  /// `--background` seul → App { background: true } ; tout le reste → Invalid.
  pub fn parse(args: impl IntoIterator<Item = std::ffi::OsString>) -> Cli;
  ```
- `main.rs`
  - Porte `#![cfg_attr(windows, windows_subsystem = "windows")]` : sous Windows, une console s'ouvrirait, et sa fermeture tuerait l'app.
  - N'est plus `#[tokio::main]`. `Worker` construit un runtime multi-thread (`tokio::runtime::Runtime::new()`) et sort par `std::process::exit(rt.block_on(run(mode)))`.
  - `App` et `Invalid` affichent l'usage sur stderr et sortent en 2. `App` sera branché sur `ui::run` à la Task 9.

- [ ] **Step 1 : tests** (`cli.rs`)

```rust
#[test] fn worker_flags() { /* ["--mount", id] → Worker(Mount(id)) ; ["--test", id] → Worker(Test(id)) */ }
#[test] fn app_modes() { /* [] → App { background: false } ; ["--background"] → App { background: true } */ }
#[test] fn invalid_args() { /* ["--mount"], ["--mount", "pas-un-uuid"], ["--mount", id, "x"], ["--nope"], ["--background", "x"] → Invalid */ }
```

- [ ] **Step 2 : vérifier l'échec** — `cargo test -p amarre --lib cli` → échec de compilation.
- [ ] **Step 3 : implémenter** `parse`, `lib.rs` (`pub mod cli;`) et `main`. Corriger les nouveaux avertissements de clippy 1.100 dans tout le workspace, sans changer de comportement.
- [ ] **Step 4 : vérifier**
  - `cargo test -p amarre --lib cli` → PASS.
  - `cargo clippy --workspace --all-targets -- -D warnings` → propre.
  - `cargo test -p engine --lib` → PASS.
  - Sur la CI : jobs `macos` et `windows` verts, E2E compris. Ils prouvent que les pipes du worker fonctionnent avec `windows_subsystem = "windows"`.
- [ ] **Step 5 : commit** — `build: Rust 1.100 and app crate split into lib and bin`

### Task 2 : protocole : `UnmountFailed`, `WriteFailed`, dossier de logs

**Files:**
- Modify: `crates/engine/src/worker/protocol.rs`, `crates/engine/src/worker/run.rs`
- Modify: `crates/app/tests/worker_protocol.rs`, `crates/app/tests/e2e_mount.rs`
- Modify: `docs/superpowers/specs/2026-12-01-amarre-design.md` (§2, liste « Worker → UI »)

**Interfaces:**
- Produces, dans `Event` :
  - `UnmountFailed { error: ErrorKind, detail: String }`. Échec **non terminal** d'un `Unmount` : l'état reste `Mounted`. Il est émis à la place du seul `tracing::warn!` de `run.rs` (branche `Err(e) =>` de `wait_attempt`, quand `terminal` est `None`). Le `warn!` reste, pour le fichier de log.
  - `WriteFailed { path: String, error: ErrorKind }`. Émis par `log_write_error`, avec le chemin distant en UTF-8 avec pertes, en plus du `tracing::error!` existant. `log_write_error` reçoit `&Output`.
- `init_logging` fait `std::fs::create_dir_all(&dir)` avant `tracing_appender`. Sans cela, le message « Error reading the log directory/files: No such file or directory » apparaît sur stderr.

- [ ] **Step 1 : tests**

```rust
// protocol.rs
#[test] fn new_events_round_trip() { /* UnmountFailed et WriteFailed : encode → decode_event identiques ; la forme JSON porte "type": "unmount_failed" / "write_failed" */ }
// tests/worker_protocol.rs (Docker)
// test_mode_missing_remote_path : en plus, le stderr capturé ne contient pas "Error reading the log directory".
// tests/e2e_mount.rs
#[cfg(target_os = "macos")] #[test] fn busy_unmount_reports_event() {
    /* --mount → Mounted ; ouvrir un fichier du montage et garder le handle ; Unmount { force: false }
       → Event::UnmountFailed { error: MountPointBusy, .. }, aucun State ; Unmount { force: true } → Unmounted, code 0 */ }
// disk_full_reports_error_to_app : exiger aussi au moins un Event::WriteFailed.
```

- [ ] **Step 2 : vérifier l'échec** — `cargo test -p engine --lib worker::protocol` → échec de compilation.
- [ ] **Step 3 : implémenter**, puis ajouter les deux événements à la spec (§2), avec une ligne d'explication chacun.
- [ ] **Step 4 : vérifier**
  - `cargo test -p engine --lib worker` → PASS.
  - `cargo test -p amarre --test worker_protocol` → PASS (Docker).
  - Localement sur macOS, avec la configuration de la Task 22 du plan 1 : `cargo test -p amarre --test e2e_mount -- --include-ignored --test-threads=1` → PASS.
  - CI verte.
- [ ] **Step 5 : commit** — `feat(engine): structured unmount and write failure events`

### Task 3 : masquage facultatif de `._*` et `.DS_Store`

Décision de l'utilisateur (relecture du plan 2) : option par profil, désactivée par défaut, à la manière de `noappledouble` de macFUSE.

**Files:**
- Modify: `crates/engine/src/profile.rs`, `crates/engine/src/fs/mod.rs` (et les fichiers de `fs/` touchés), `crates/engine/src/worker/run.rs`
- Modify: chaque appel de `RemoteFs::new` (tests compris)
- Create: `crates/engine/tests/remote_fs_hidden.rs`
- Modify: `crates/app/tests/e2e_mount.rs`
- Modify: `docs/superpowers/specs/2026-12-01-amarre-design.md` (§1 : retirer le filtrage du hors-périmètre et ajouter l'option aux fonctionnalités v1 ; §3 : la règle ; §12 : retirer la ligne AppleDouble)

**Interfaces:**
- Produces :
  ```rust
  // profile.rs
  pub struct Profile { /* champs existants */ #[serde(default)] pub hide_macos_metadata: bool }
  // fs/mod.rs
  /// `.DS_Store`, ou un nom qui commence par `._` (octets exacts, sans normalisation).
  pub fn is_macos_metadata(name: &[u8]) -> bool;
  impl RemoteFs {
      pub fn new(session: Arc<Session>, root: Vec<u8>, follow_symlinks: bool, hide_macos_metadata: bool) -> Arc<RemoteFs>;
  }
  ```
- **Avec l'option active**, pour un nom où `is_macos_metadata` est vrai :
  - `readdir` ne liste pas l'entrée ;
  - `lookup` (donc `lookup_path`) renvoie `NotFound` sans requête SFTP ;
  - `create`, `mkdir`, `symlink` et `rename` vers ce nom renvoient `PermissionDenied`, sans requête SFTP ;
  - `rename` **depuis** ce nom renvoie `NotFound` ;
  - `rmdir` qui échoue en `NotEmpty` : relister le dossier distant ; si toutes les entrées restantes sont des métadonnées macOS, les supprimer, puis refaire `rmdir` une fois. Sinon, `NotEmpty`. Sans ce nettoyage, supprimer depuis le Finder un dossier qui contient des `._*` cachés échouerait.
- **Désactivée**, aucun changement. Le worker passe `profile.hide_macos_metadata` à `RemoteFs::new`.
- L'UI expose l'option à la Task 12.

- [ ] **Step 1 : tests**

```rust
// fs/mod.rs
#[test] fn hidden_names_rule() { /* ".DS_Store", "._a", "._" → vrai ; ".DS_Store2", "a._b", "_.a", ".ds_store" → faux */ }
// tests/remote_fs_hidden.rs (Docker)
#[tokio::test] async fn hidden_entries_are_invisible() { /* côté serveur : a, ._a, .DS_Store ; readdir → [a] ; lookup("._a") → NotFound */ }
#[tokio::test] async fn creating_hidden_names_is_refused() { /* create("._x"), mkdir(".DS_Store"), rename(a → "._a") → PermissionDenied ; rien côté serveur */ }
#[tokio::test] async fn rmdir_removes_only_hidden_leftovers() {
    /* d/ avec seulement ._f et .DS_Store → rmdir Ok, d absent côté serveur ;
       e/ avec ._f et g → rmdir NotEmpty, ._f et g toujours là */ }
#[tokio::test] async fn disabled_option_changes_nothing() { /* même arbre, option désactivée : readdir liste les trois, create("._x") Ok */ }
// tests/e2e_mount.rs (macOS)
#[cfg(target_os = "macos")] #[test] fn finder_style_copy_with_hidden_metadata() {
    /* profil avec hide_macos_metadata ; fichier local avec un xattr (`xattr -w com.example.k v f`) ;
       `cp f <montage>/f` → code 0, contenu identique côté serveur, aucun "._f" côté serveur ;
       `rm -r` d'un dossier du montage qui contient des ._* créés côté serveur → code 0 */ }
```

- [ ] **Step 2 : vérifier l'échec** — `cargo test -p engine --lib fs` → échec de compilation.
- [ ] **Step 3 : implémenter.**
  - **Porte.** Si `finder_style_copy_with_hidden_metadata` échoue parce que macOS ne tolère pas le refus de `._f` : s'arrêter et le rapporter, sans contourner. Le contrôleur tranche, par exemple entre `PermissionDenied` et `Unsupported`.
  - Mettre à jour la spec.
- [ ] **Step 4 : vérifier**
  - `cargo test -p engine --lib fs` → PASS.
  - `cargo test -p engine --test remote_fs_hidden` → PASS (Docker).
  - Localement sur macOS : `cargo test -p amarre --test e2e_mount -- --include-ignored --test-threads=1` → PASS.
- [ ] **Step 5 : commit** — `feat(engine): optional hiding of macOS metadata files`

### Task 4 : `config.toml` : profils et réglages

**Files:**
- Create: `crates/app/src/config.rs`

**Interfaces:**
- Produces :
  ```rust
  #[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
  pub struct Config { #[serde(default)] pub settings: Settings, #[serde(default)] pub profiles: Vec<Profile> }
  #[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)] #[serde(default)]
  pub struct Settings { pub launch_at_login: bool, pub language: Language, pub theme: ThemeChoice }
  #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)] #[serde(rename_all = "snake_case")]
  pub enum Language { #[default] Auto, Fr, En }
  #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)] #[serde(rename_all = "snake_case")]
  pub enum ThemeChoice { #[default] System, Light, Dark }
  pub enum Loaded { Fresh(Config), Existing(Config), Recovered { config: Config, backup: PathBuf } }
  /// `dirs::config_dir()/amarre/config.toml` : ~/Library/Application Support (macOS), %APPDATA% (Windows).
  pub fn default_path() -> Option<PathBuf>;
  pub fn load(path: &Path) -> std::io::Result<Loaded>;
  /// Crée le dossier parent, écrit `config.toml.tmp`, puis le renomme : jamais de fichier à moitié écrit.
  pub fn save(path: &Path, config: &Config) -> std::io::Result<()>;
  ```
- Fichier absent → `Fresh(Config::default())`. Fichier illisible (TOML ou schéma) :
  - le renommer en `config.invalid-<secondes unix>.toml`, dans le même dossier ;
  - renvoyer `Recovered` avec une config par défaut.

  L'UI le signale à la Task 8.

- [ ] **Step 1 : tests** (avec `tempfile`)

```rust
#[test] fn round_trip() { /* deux profils (MountTarget::Path + Auth::Key, MountTarget::Drive('X') + Auth::Password), réglages non par défaut ; save puis load → Existing(égal) */ }
#[test] fn missing_file_is_fresh() {}
#[test] fn invalid_file_is_set_aside() { /* "profiles = 3" → Recovered ; backup existe avec le contenu d'origine ; config.toml n'existe plus */ }
#[test] fn partial_settings_use_defaults() { /* "[settings]\nlanguage = \"fr\"" → theme System, launch_at_login false */ }
#[test] fn toml_never_holds_secrets() { /* le texte sauvé d'un profil Password ne contient ni "secret" ni "passphrase" ; Profile n'a pas de champ secret (le test fige ce contrat) */ }
```

- [ ] **Step 2 : vérifier l'échec** — `cargo test -p amarre --lib config` → échec.
- [ ] **Step 3 : implémenter.**
- [ ] **Step 4 : vérifier** — `cargo test -p amarre --lib config` → PASS.
- [ ] **Step 5 : commit** — `feat(app): profiles and settings in config.toml`

### Task 5 : i18n (fr, en)

**Files:**
- Create: `crates/app/src/i18n.rs`, `crates/app/locales/en.toml`, `crates/app/locales/fr.toml`, `crates/app/build.rs`

**Interfaces:**
- `lib.rs` : `rust_i18n::i18n!("locales", fallback = "en");`. `build.rs` : `println!("cargo:rerun-if-changed=locales");`. Sans cette ligne, une modification d'un `.toml` peut ne pas être recompilée.
- Produces :
  ```rust
  /// "fr" si `language` vaut Fr, ou Auto avec une locale système qui commence par "fr" ; sinon "en".
  pub fn resolve(language: Language, system: Option<&str>) -> &'static str;
  /// rust_i18n::set_locale(resolve(language, sys_locale::get_locale().as_deref())).
  /// La locale est globale au processus ; elle vaut aussi pour gpui-component.
  pub fn apply(language: Language);
  /// t!(kind.i18n_key()) : message utilisateur d'une erreur du moteur.
  pub fn error_message(kind: ErrorKind) -> String;
  ```
- Les deux fichiers commencent avec :
  - les 14 clés `error.*` d'`ErrorKind::i18n_key` ;
  - les clés `status.*` du §6 : `mounted`, `mounted_read_only`, `connecting`, `reconnecting` (`%{attempt}/%{max}`), `unmounting`, `failed` (`%{cause}`), `unmounted`.

  Les tâches suivantes ajoutent leurs clés dans les deux fichiers. Chaque message d'erreur dit ce qui s'est passé et quoi faire.

- [ ] **Step 1 : tests**

```rust
#[test] fn locales_have_same_keys() { /* parser en.toml et fr.toml avec `toml`, aplatir en clés pointées, ensembles égaux ; aucune valeur vide */ }
#[test] fn every_error_kind_is_translated() {
    /* tableau de tous les ErrorKind, rendu exhaustif par un `match` sans joker dans le test ;
       chaque i18n_key() existe dans les deux fichiers aplatis */ }
#[test] fn resolve_rules() { /* (Auto, Some("fr-FR")) → "fr" ; (Auto, Some("en-US")) → "en" ; (Auto, None) → "en" ; (En, Some("fr-FR")) → "en" ; (Fr, None) → "fr" */ }
```

- [ ] **Step 2 : vérifier l'échec** — `cargo test -p amarre --lib i18n` → échec.
- [ ] **Step 3 : implémenter.** `t!` doit accepter une clé dynamique (`t!(key)`). Si `rust-i18n` 4 le refuse, utiliser `rust_i18n::t!(key.as_ref())` ou `_rust_i18n_translate`, et le noter dans le rapport.
- [ ] **Step 4 : vérifier** — `cargo test -p amarre --lib i18n` → PASS.
- [ ] **Step 5 : commit** — `feat(app): French and English locales`

### Task 6 : coffre des secrets

**Files:**
- Create: `crates/app/src/vault.rs`

**Interfaces:**
- Produces :
  ```rust
  pub const SERVICE: &str = "amarre";
  #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
  pub enum Slot { Password, Passphrase }
  impl Slot {
      /// Password → Some(Password), Key → Some(Passphrase), Agent → None.
      pub fn for_auth(auth: &Auth) -> Option<Slot>;
      /// PromptKind::Password → Some(Password), Passphrase → Some(Passphrase), HostKey → None.
      pub fn for_prompt(kind: &PromptKind) -> Option<Slot>;
  }
  /// Ce à quoi un secret est lié. `auth` inclut le chemin de la clé.
  #[derive(Clone, Debug, PartialEq)]
  pub struct Identity { pub host: String, pub port: u16, pub user: String, pub auth: Auth }
  impl Identity { pub fn of(p: &Profile) -> Self; }
  /// Installe le magasin natif (keychain::Store sur macOS, windows_native_keyring_store::Store sur
  /// Windows) avec keyring_core::set_default_store. Ailleurs, ou en cas d'échec : warn, coffre inactif.
  pub fn init();
  /// NoEntry → None ; toute autre erreur → warn (sans la valeur) et None : l'UI demandera le secret.
  pub fn load(id: Uuid, slot: Slot) -> Option<Secret>;
  pub fn store(id: Uuid, slot: Slot, secret: &Secret) -> keyring_core::Result<()>;
  /// Les deux comptes du profil ; NoEntry compte comme un succès.
  pub fn forget(id: Uuid) -> keyring_core::Result<()>;
  ```
- Compte : `format!("{id}/password")` ou `format!("{id}/passphrase")`. `keyring_core::Error` est `#[non_exhaustive]`.

- [ ] **Step 1 : tests.** `keyring_core::mock::Store` est installé une fois par un `Once`, et chaque test utilise un `Uuid::new_v4()` distinct.

```rust
#[test] fn identity_covers_auth_target() { /* même profil, chemin de clé différent → identités différentes ; nom ou point de montage différent → identiques */ }
#[test] fn store_then_load() { /* store(Password) puis load(Password) == Some ; load(Passphrase) == None */ }
#[test] fn forget_removes_both_and_tolerates_missing() { /* store les deux, forget → load None ×2 ; forget à nouveau → Ok */ }
#[test] fn slots() { /* for_auth et for_prompt, tous les cas */ }
```

- [ ] **Step 2 : vérifier l'échec** — `cargo test -p amarre --lib vault` → échec.
- [ ] **Step 3 : implémenter.**
- [ ] **Step 4 : vérifier** — `cargo test -p amarre --lib vault` → PASS.
- [ ] **Step 5 : commit** — `feat(app): OS credential vault for secrets`

### Task 7 : supervisor : processus et machine d'états

**Files:**
- Create: `crates/app/src/supervisor.rs`, `crates/app/tests/supervisor.rs`
- Modify: `docs/superpowers/specs/2026-12-01-amarre-design.md` (§7 : « Quitter » ferme le stdin des workers, attente bornée à 15 s, puis kill)

**Interfaces:**
- Produces :
  ```rust
  pub const QUIT_GRACE: Duration = Duration::from_secs(15);
  #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)] pub enum Run { Mount, Test }
  #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)] pub struct Key { pub id: Uuid, pub run: Run }
  #[derive(Clone, Debug, PartialEq)]
  pub enum Status { Unmounted, Connecting, Reconnecting { attempt: u32 },
                    Mounted { path: String, read_only: bool, since: Instant }, Unmounting, Failed { error: ErrorKind } }
  pub enum WorkerMsg { Event(Event), Exited }
  #[derive(Debug, PartialEq)]
  pub enum Effect {
      Prompt { key: Key, prompt: u32, kind: PromptKind },
      PromptsClosed { key: Key },
      ConfirmForce { id: Uuid },
      UnmountRefused { id: Uuid, error: ErrorKind },     // UnmountFailed hors MountPointBusy
      /// `identity` : celle du run (copiée au `start`), que l'AppState compare au profil enregistré.
      StoreSecret { id: Uuid, identity: Identity, slot: Slot, secret: Secret },
      ForgetSecret { id: Uuid, identity: Identity, slot: Slot },
      Tested { id: Uuid, result: Result<(), ErrorKind> },
      Lost { id: Uuid, error: ErrorKind },               // Failed d'un montage qui avait été Mounted
      Orphaned { path: PathBuf },                        // worker de montage mort sans Unmounted ni Failed
      WriteFailed { id: Uuid, path: String, error: ErrorKind },
  }
  pub struct Supervisor { /* exe, workers: HashMap<Key, Worker>, statuses: HashMap<Uuid, Status>, tx */ }
  impl Supervisor {
      pub fn new(exe: PathBuf) -> (Self, futures::channel::mpsc::UnboundedReceiver<(Key, WorkerMsg)>);
      /// `vault_secret` : secret lu au coffre, envoyé dans Start. Erreur si ce Key tourne déjà.
      /// Le `Worker` garde `Identity::of(profile)` pour les effets de coffre. Sous #[cfg(test)],
      /// `last_start: Option<(Key, bool)>` note si un secret a été envoyé (avant même le spawn).
      pub fn start(&mut self, run: Run, profile: &Profile, vault_secret: Option<Secret>) -> std::io::Result<()>;
      /// Sans worker pour ce Key (mort entre-temps, ou tests sans processus) : « Mémoriser » est quand même
      /// enregistré et l'écriture ignorée. Sous #[cfg(test)], la dernière réponse est gardée dans
      /// `last_reply: Option<(Key, u32, PromptAnswer, bool)>` pour les tests de l'UI (Tasks 8 et 14).
      pub fn reply(&mut self, key: Key, prompt: u32, answer: PromptAnswer, remember: bool);
      pub fn unmount(&mut self, id: Uuid, force: bool);
      pub fn status(&self, id: Uuid) -> Status;          // Unmounted par défaut
      pub fn is_running(&self, key: Key) -> bool;
      pub fn apply(&mut self, key: Key, msg: WorkerMsg) -> Vec<Effect>;
      /// Ferme tous les stdin (le worker démonte proprement, et force après 10 s).
      pub fn into_shutdown(self) -> Shutdown;
  }
  pub struct Shutdown(/* Vec<Child> */);
  impl Shutdown { /// Bloquant : try_wait toutes les 50 ms jusqu'à `grace`, puis kill + wait des survivants.
      pub fn wait(self, grace: Duration); }
  ```
- **Lancement.**
  - `Command::new(exe)` avec `--mount` ou `--test` et l'id ; stdin et stdout pipés, stderr vers `Stdio::null()`.
  - Puis une ligne `Command::Start { profile, secret }` sur stdin.
  - Un `std::thread` par worker lit stdout ligne à ligne (`decode_event`) et envoie `(key, WorkerMsg::Event(..))`. Une ligne illisible donne un `tracing::warn!` et est ignorée. À l'EOF, il envoie `WorkerMsg::Exited`.
  - Les écritures sur stdin sont synchrones. `// ponytail:` lignes de moins de 64 KiB, lues en continu par le worker ; une erreur d'écriture (worker mort) est ignorée, `Exited` suivra.
- **`apply`.** Mount = run `Mount`, Test = run `Test`.

  | Message reçu | Effet |
  |---|---|
  | `State(Connecting)` | statut Connecting |
  | `State(Mounted)` | statut Mounted, `since = Instant::now()` ; `StoreSecret` si un secret attend « Mémoriser » |
  | `State(Reconnecting { attempt })` | statut Reconnecting |
  | `State(Unmounted)` | statut Unmounted |
  | `State(Failed { error, .. })` sur Mount | statut Failed ; `Lost` si le statut précédent était Mounted, Reconnecting ou Unmounting |
  | `State(Failed { error, .. })` sur Test | `Tested(Err(error))` |
  | `State(Failed { AuthRejected, .. })` avec un `vault_secret` | en plus, `ForgetSecret` |
  | `State(Tested)` | `Tested(Ok)`, plus `StoreSecret` si « Mémoriser » |
  | `Prompt` | `Effect::Prompt` |
  | `UnmountFailed { MountPointBusy }` | statut Mounted (avec le même `since`), `ConfirmForce` |
  | autre `UnmountFailed` | statut Mounted, `UnmountRefused` |
  | `WriteFailed` | `Effect::WriteFailed` |
  | `Log` | rien |
  | `Exited` | `child.wait()`, retrait du worker, `PromptsClosed` |

  Précisions :
  - `unmount()` passe le statut à Unmounting.
  - Un secret attendant « Mémoriser » est jeté au premier Failed.
  - À l'`Exited` d'un Mount dont le statut n'est ni Unmounted ni Failed : statut `Failed { Io }`, `Lost`, et sur macOS `Orphaned { path }` (point de montage du profil, gardé par le `Worker`) si le statut était Mounted, Reconnecting ou Unmounting.
  - Les statuts des Tests ne sont pas stockés.

- [ ] **Step 1 : tests**

```rust
// supervisor.rs : apply seul, sans processus (workers absents : apply met à jour les statuts quand même)
#[test] fn mount_lifecycle() { /* Connecting → Mounted → Reconnecting{1} → Mounted → Unmounted : statuts dans l'ordre, aucun effet */ }
#[test] fn failure_after_mount_is_lost() { /* Mounted puis Failed{SessionLost} → [Lost] ; Connecting puis Failed → [] */ }
#[test] fn reply_without_worker_keeps_remember() { /* apply Prompt{3, Password} (le slot vient du PromptKind gardé par apply) ; reply(Key Test, 3, Secret, remember: true) sans worker → pas de panique ; puis Tested → [Tested(Ok), StoreSecret{slot: Password}] */ }
#[test] fn busy_unmount_asks_to_force() { /* Mounted, unmount(false) → Unmounting, UnmountFailed{MountPointBusy} → Mounted (même since) + [ConfirmForce] */ }
#[test] fn exit_closes_prompts() { /* Prompt{7} puis Exited → [PromptsClosed] ; Mount sans état terminal → Failed{Io} */ }
// tests/supervisor.rs : vrai binaire (env!("CARGO_BIN_EXE_amarre"))
#[test] fn unreachable_host_fails() { /* Test vers 127.0.0.1:<port fermé> → Connecting, Failed{Unreachable}, Exited ; apply → Tested(Err(Unreachable)) */ }
#[test] fn shutdown_ends_connecting_worker() { /* TcpListener muet ; Mount → Connecting ; into_shutdown().wait(QUIT_GRACE) rend la main en moins de 5 s et le processus est mort */ }
#[cfg(unix)] #[test] fn unread_events_never_block_worker() {
    /* exe = script sh (tempdir, chmod +x) qui ignore ses arguments, écrit 200 000 lignes Log valides puis sort ;
       on ne lit pas le canal avant que le processus ait fini (try_wait en boucle, 30 s max) ; puis on compte les messages */ }
// Docker (support d'engine, comme worker_protocol.rs)
#[test] fn remembered_only_after_success() { /* Test, profil Password sans secret → Prompt(Password) → reply(Secret, remember: true) → Tested ;
    effets : StoreSecret avec ce secret, émis seulement à Tested */ }
#[test] fn stale_vault_secret_is_forgotten() { /* Test, mauvais mot de passe en vault_secret → Failed{AuthRejected} → [Tested(Err), ForgetSecret] */ }
```

Les tests d'intégration lisent le canal avec un délai de 30 s : `futures::executor::block_on` dans un thread, ou un adaptateur vers `std::sync::mpsc::recv_timeout`. Le dépassement fait échouer le test.

- [ ] **Step 2 : vérifier l'échec** — `cargo test -p amarre --lib supervisor` → échec.
- [ ] **Step 3 : implémenter**, puis mettre à jour la spec §7.
- [ ] **Step 4 : vérifier**
  - `cargo test -p amarre --lib supervisor` → PASS.
  - `cargo test -p amarre --test supervisor` → PASS (Docker en local, sinon job `linux`).
- [ ] **Step 5 : commit** — `feat(app): worker supervisor`

### Task 8 : `AppState`, l'entité GPUI au-dessus du supervisor

**Files:**
- Create: `crates/app/src/ui/mod.rs` (déclarations seulement), `crates/app/src/ui/state.rs`

**Interfaces:**
- Consumes : `Config` (Task 4), `vault` (Task 6), `Supervisor` (Task 7).
- Produces :
  ```rust
  /// `can_remember` : l'identité du run est celle du profil enregistré ; sinon la case « Mémoriser » est masquée.
  pub struct PendingPrompt { pub key: Key, pub prompt: u32, pub kind: PromptKind, pub profile: String, pub can_remember: bool }
  pub enum TestState { Running, Done(Result<(), ErrorKind>) }
  pub struct Notice { pub tag: String, pub title: String, pub body: String, pub error: bool }
  pub enum AppEvent { ShowWindow, ConfirmForce(Uuid), Notify(Notice), Quit }
  pub struct AppState { pub config: Config, /* config_path, supervisor, prompts: VecDeque<PendingPrompt>,
                        tests: HashMap<Uuid, TestState>, pending_delete: HashSet<Uuid> */ }
  impl EventEmitter<AppEvent> for AppState {}
  impl AppState {
      /// Crée le Supervisor et lance la tâche `cx.spawn` qui draine son canal vers `handle`.
      pub fn new(config: Config, config_path: PathBuf, exe: PathBuf, cx: &mut Context<Self>) -> Self;
      pub fn handle(&mut self, key: Key, msg: WorkerMsg, cx: &mut Context<Self>);
      pub fn status(&self, id: Uuid) -> Status;
      pub fn prompt(&self) -> Option<&PendingPrompt>;      // tête de la file
      pub fn test_state(&self, id: Uuid) -> Option<&TestState>;
      /// Toujours le profil enregistré : secret = vault::load(id, Slot::for_auth(..)).
      pub fn mount(&mut self, id: Uuid, cx: &mut Context<Self>);
      pub fn unmount(&mut self, id: Uuid, force: bool, cx: &mut Context<Self>);
      pub fn toggle(&mut self, id: Uuid, cx: &mut Context<Self>);  // monte si Unmounted|Failed, sinon démonte
      pub fn unmount_all(&mut self, cx: &mut Context<Self>);
      /// `profile` peut être un brouillon : le coffre n'est lu que si un profil enregistré de même id
      /// a la même `Identity`.
      pub fn test(&mut self, profile: Profile, cx: &mut Context<Self>);
      pub fn answer(&mut self, answer: PromptAnswer, remember: bool, cx: &mut Context<Self>);
      pub fn save_profile(&mut self, profile: Profile, cx: &mut Context<Self>) -> std::io::Result<()>;
      pub fn delete_profile(&mut self, id: Uuid, cx: &mut Context<Self>);
      pub fn add_profiles(&mut self, profiles: Vec<Profile>, cx: &mut Context<Self>) -> std::io::Result<()>;
      pub fn set_settings(&mut self, settings: Settings, cx: &mut Context<Self>) -> std::io::Result<()>;
      /// Ferme les stdin, puis attend `Shutdown::wait(QUIT_GRACE)` sur un thread
      /// (`cx.background_spawn`), puis émet `AppEvent::Quit`.
      pub fn quit(&mut self, cx: &mut Context<Self>);
  }
  ```
- **Exécution des effets** (`handle`, puis `cx.notify()`).

  | Effet | Action |
  |---|---|
  | `Prompt` | ajout à la file ; `ShowWindow` si c'est la tête |
  | `PromptsClosed` | retrait des prompts de ce `Key` |
  | `ConfirmForce` | `AppEvent::ConfirmForce` |
  | `StoreSecret`, `ForgetSecret` | ignorés (`tracing::info!`, sans la valeur) sauf si le profil enregistré `id` existe et que `Identity::of(enregistré) == identity` ; alors `vault::store` (échec → `Notify` d'erreur) ou `vault::forget` |
  | `Tested` | `TestState::Done` |
  | `Lost`, `WriteFailed`, `UnmountRefused` | `Notify` (erreur, `tag` = id du profil, texte via `t!`) |
  | échec de `Supervisor::start` (pas un effet) | `Notify` (erreur, `tag` = id du profil, `error.io`) |
  | `Orphaned` | `engine::mount::cleanup_orphan(path)` sur un thread, avec un runtime tokio `current_thread` (macOS) |

- **Règles.**
  - `delete_profile` d'un profil monté : `unmount(id, false)` et `pending_delete`. La suppression (config sauvée, `vault::forget`) a lieu au statut Unmounted.
  - `save_profile` et `add_profiles` sauvent la config tout de suite.
  - `save_profile` d'un profil existant dont l'`Identity` change : `vault::forget(id)` **avant** la sauvegarde. Le montage en cours garde ses identifiants en mémoire (worker) ; le prochain montage redemandera le secret.
  - Un `Loaded::Recovered` au démarrage produit un `Notify`, émis par la Task 9.

- [ ] **Step 1 : tests** (`#[gpui_kit::test]` avec `TestAppContext`, et le magasin mock de la Task 6). Ces tests ne lancent pas de processus : ils appellent `handle`.

```rust
#[gpui_kit::test] fn prompts_are_served_in_order(cx: &mut TestAppContext) {
    /* deux Prompt de deux Key → prompt() = le premier, ShowWindow émis une fois ; answer → tête = le second */ }
#[gpui_kit::test] fn exit_drops_pending_prompts(cx: &mut TestAppContext) { /* Prompt puis Exited du même Key → prompt() == None */ }
#[gpui_kit::test] fn success_stores_remembered_secret(cx: &mut TestAppContext) {
    /* handle d'un Effect via le chemin réel : reply(remember) puis Event Tested → vault::load == Some */ }
#[gpui_kit::test] fn delete_profile_forgets_secrets(cx: &mut TestAppContext) { /* profil démonté avec secret au coffre → delete → absent de config et du coffre, fichier sauvé */ }
#[gpui_kit::test] fn draft_of_other_host_never_reads_vault(cx: &mut TestAppContext) {
    /* A enregistré (Password, secret au coffre) ; test(brouillon de A avec host B) → last_start = (Key Test, false) ;
       test(A inchangé) → (Key Test, true) ; un prompt du run B a can_remember = false */ }
#[gpui_kit::test] fn identity_change_forgets_old_secret(cx: &mut TestAppContext) {
    /* A enregistré avec secret ; save_profile(A avec host B) → coffre vide ; mount(A) → last_start = (Key Mount, false) */ }
#[gpui_kit::test] fn late_effects_of_old_identity_are_dropped(cx: &mut TestAppContext) {
    /* Test : run de A, Prompt(Password), answer(Secret, remember) ; save_profile(host B) ; Event Tested → coffre vide.
       Mount : même scénario avec Key Mount et Event Mounted → coffre vide.
       Forget : secret de B au coffre, run de A avec vault_secret ; profil passé à B puis secret de B stocké ; Failed{AuthRejected} du run de A → secret de B intact */ }
#[gpui_kit::test] fn delete_mounted_profile_waits_for_unmount(cx: &mut TestAppContext) { /* statut Mounted → delete → profil encore là ; Event Unmounted → supprimé */ }
#[gpui_kit::test] fn lost_mount_notifies(cx: &mut TestAppContext) { /* Mounted puis Failed{SessionLost} → AppEvent::Notify avec tag = id */ }
```

- [ ] **Step 2 : vérifier l'échec** — `cargo test -p amarre --lib ui::state` → échec.
- [ ] **Step 3 : implémenter.**
- [ ] **Step 4 : vérifier** — `cargo test -p amarre --lib ui::state` → PASS (macOS).
- [ ] **Step 5 : commit** — `feat(app): GPUI app state over the supervisor`

### Task 9 : coquille de l'app : instance unique, fenêtre, Dock, démarrage, quitter

**Files:**
- Create: `crates/app/src/instance.rs`, `crates/app/src/ui/app.rs`, `crates/app/src/ui/window.rs`, `docs/ui-checklist.md`
- Modify: `crates/app/src/main.rs` (`Cli::App` → `amarre::ui::run(background)` sur macOS et Windows)

**Interfaces:**
- Produces :
  ```rust
  // instance.rs (tous OS)
  /// Ouvre `<dir>/app.lock` et prend `File::try_lock`. Ok(None) si une autre instance le tient.
  pub fn acquire(dir: &Path) -> std::io::Result<Option<std::fs::File>>;
  // ui/app.rs
  pub fn run(background: bool) -> !;
  // ui/window.rs
  pub fn open_main_window(state: &Entity<AppState>, cx: &mut App);  // ou l'active si elle existe
  ```
- **Ordre de `run`**, à garder tel quel (Review Focus 1) :
  1. Verrou d'instance dans `dirs::data_dir()/amarre`. S'il est pris : sortir en 0. `// ponytail:` la seconde instance ne réveille pas la première ; sur macOS, `on_reopen` couvre la relance par le Finder.
  2. Journal de l'app : `data_dir/amarre/logs/app.log`, rotation quotidienne, 7 fichiers, comme le worker.
  3. `config::load`, `i18n::apply`, `vault::init`.
  4. Démarrage de GPUI :
     - `gpui_kit::application().with_assets(..).with_quit_mode(QuitMode::Explicit)` ;
     - `on_reopen` → `open_main_window` ;
     - `run(|cx| …)`, dans lequel : `gpui_kit::init`, `cx.set_app_identity`, création de l'`AppState`, `Notify` si la config a été récupérée.
  5. Sur macOS, sur un thread : `cleanup_orphan` pour chaque profil `MountTarget::Path`, avec un runtime `current_thread`. **Ensuite seulement**, au premier plan : `mount` de chaque profil `auto_mount`. Sous Windows, montage direct.
  6. Sauf `background` : `open_main_window`.
- **Fenêtre et Dock.**
  - `open_main_window` : `TitleBar::window_options()`, taille 900 × 600 centrée, minimum 720 × 480.
    - `window_background` : `Blurred` sur macOS, `MicaBackdrop` sous Windows.
    - La barre latérale peint `cx.theme().sidebar` avec une opacité de 0,85 ; le reste est opaque.
    - Si la capture montre un texte illisible ou un contraste sous 4,5:1, revenir à `Opaque` et le noter dans `docs/spikes.md`.
  - Sur macOS : `cx.set_activation_policy(ActivationPolicy::Regular)` puis `cx.activate(true)` à l'ouverture. Un `on_window_closed` repasse en `Accessory` quand `cx.windows()` est vide.
  - Thème : `ThemeChoice::System` → `Theme::sync_system_appearance`, plus `observe_window_appearance`. `Light`/`Dark` → `Theme::change`.
- **Squelette de la fenêtre** (`window.rs`) : `TitleBar::new()`, puis `h_resizable` avec la barre latérale (240 px, de 180 à 400) et le détail. Les Tasks 11 et 12 les remplissent ; d'ici là, deux panneaux vides.
- **Actions** (`actions!(amarre, [...])`, liées au contexte de la fenêtre) :
  - `Filter` : ⌘F ;
  - `NewProfile` : ⌘N ;
  - `Save` : ⌘S ;
  - `OpenInFiles` : ⌘O ;
  - `ToggleMount` : Entrée, dans la liste ;
  - `CloseWindow` : ⌘W ;
  - `Quit` : ⌘Q sur macOS, au niveau de l'app.
- **Menus.** Sur macOS, `cx.set_menus` : menu « Amarre » avec À propos, Réglages…, séparateur, Quitter. `Quit` → `AppState::quit`, puis `cx.quit()` sur `AppEvent::Quit`.
- `docs/ui-checklist.md` : une section par OS, avec une case à cocher par vérification manuelle. Les tâches UI suivantes y ajoutent leurs lignes.

- [ ] **Step 1 : tests**

```rust
// instance.rs
#[test] fn second_lock_is_refused() { /* acquire(tmp) → Some(f) ; acquire(tmp) → None ; drop(f) ; acquire(tmp) → Some */ }
```

- [ ] **Step 2 : vérifier l'échec** — `cargo test -p amarre --lib instance` → échec.
- [ ] **Step 3 : implémenter.**
- [ ] **Step 4 : vérifier**
  - `cargo test -p amarre --lib instance` → PASS.
  - `cargo run -p amarre` → capture : fenêtre, barre de titre transparente, deux panneaux, thème de l'OS.
  - Lancer une seconde instance : elle sort en 0.
  - Checklist :
    - fermer la fenêtre retire l'icône du Dock, l'app vit ;
    - relance par le Finder ou `open` → la fenêtre revient ;
    - ⌘Q quitte ;
    - `--background` n'ouvre pas de fenêtre.
- [ ] **Step 5 : commit** — `feat(app): app shell with single instance, window and startup sequence`

### Task 10 : tray

**Files:**
- Create: `crates/app/src/ui/tray.rs`

**Interfaces:**
- Produces :
  ```rust
  #[derive(Clone, Debug, PartialEq)]
  pub struct Entry { pub id: Uuid, pub label: String }
  /// Une entrée par profil, dans l'ordre de la config.
  /// Le libellé est « <forme> <nom> », avec la forme ● Mounted, ◌ Connecting|Reconnecting|Unmounting,
  /// ▲ Failed, ○ Unmounted. Sous Windows, les 9 premiers sont préfixés de « &N » (mnémonique Win32).
  pub fn entries(profiles: &[Profile], status: impl Fn(Uuid) -> Status) -> Vec<Entry>;
  /// Vrai dès qu'un profil est Reconnecting ou Failed.
  pub fn badge(profiles: &[Profile], status: impl Fn(Uuid) -> Status) -> bool;
  /// Icône 32 × 32 dessinée en code : un anneau, plus un point plein en bas à droite si `badge`.
  /// macOS : icône template (alpha seul). Windows : couleur fixe lisible sur les deux thèmes de la barre des tâches.
  pub fn icon_rgba(badge: bool) -> Vec<u8>;
  pub fn install(state: &Entity<AppState>, cx: &mut App);   // crée le tray dans le callback de run
  ```
- **Menu.**
  - Entrées des profils, puis séparateur, « Tout démonter », « Ouvrir Amarre… », séparateur, « Quitter ».
  - Sur macOS, les 9 premières entrées ont l'accélérateur `CmdOrCtrl+N`.
  - Un clic sur un profil appelle `toggle`. Si un prompt arrive, `ShowWindow` ouvre la fenêtre.
  - « Ouvrir Amarre… » appelle `open_main_window` ; « Quitter » appelle `AppState::quit`.
- **Mise à jour.** `cx.observe(&state, …)` recalcule `entries` et `badge`. Le menu est reconstruit (`set_menu`) seulement si `entries` change, et l'icône (`set_icon` / `set_icon_templated`) seulement si `badge` change.
- Événements : `MenuEvent::set_event_handler` → `futures` mpsc → `cx.spawn`, comme dans le spike. Le `TrayIcon` vit jusqu'à `AppEvent::Quit`.

- [ ] **Step 1 : tests**

```rust
#[test] fn entry_labels() { /* 4 profils dans les 4 états → formes attendues ; sous Windows, préfixes &1.. ; le 10e sans préfixe */ }
#[test] fn badge_rule() { /* Reconnecting → vrai ; Failed → vrai ; Mounted/Connecting/Unmounted → faux */ }
#[test] fn icon_badge_pixels() { /* coin bas droit : alpha 0 sans badge, 255 avec ; centre de l'anneau : alpha 0 dans les deux cas ; taille 32*32*4 */ }
```

- [ ] **Step 2 : vérifier l'échec** — `cargo test -p amarre --lib ui::tray` → échec.
- [ ] **Step 3 : implémenter.**
- [ ] **Step 4 : vérifier**
  - `cargo test -p amarre --lib ui::tray` → PASS.
  - Capture de la barre des menus.
  - Checklist :
    - le menu liste les profils ;
    - un clic monte puis démonte ;
    - ⌘1 dans le menu ouvert (macOS), touche « 1 » sous Windows ;
    - badge visible pendant une reconnexion (couper le Wi-Fi) ;
    - « Quitter » démonte tout et retire l'icône.
- [ ] **Step 5 : commit** — `feat(app): tray menu with per-profile state and badge`
- [ ] **Step 6 : porte manuelle n° 1.** Le contrôleur fait dérouler à l'utilisateur la checklist des Tasks 9 et 10 sur macOS. Les échecs sont corrigés avant la Task 11.

### Task 11 : barre latérale

**Files:**
- Create: `crates/app/src/ui/status.rs`, `crates/app/src/ui/sidebar.rs`

**Interfaces:**
- Produces :
  ```rust
  // status.rs
  pub enum Shape { Filled, Spinner, Triangle, Ring }
  /// Forme + texte (§6) : Mounted → (Filled, "Monté" | "Monté · lecture seule (serveur sans fsync)") ;
  /// Connecting → (Spinner, "Connexion…") ; Reconnecting{n} → (Spinner, "Reconnexion n/5") ;
  /// Unmounting → (Spinner, "Démontage…") ; Failed{e} → (Triangle, "Échec · <message court>") ; Unmounted → (Ring, "Démonté").
  pub fn status_view(status: &Status) -> (Shape, String);
  /// Élément 12 px :
  /// - Filled : rond plein `success` ;
  /// - Spinner : `Spinner` de gpui-component, icône `LoaderCircle`, couleur `warning` ;
  /// - Triangle : `IconName::TriangleAlert`, couleur `danger` ;
  /// - Ring : rond bordé de `muted_foreground`.
  pub fn shape_element(shape: Shape, cx: &App) -> AnyElement;
  // sidebar.rs
  pub fn filter<'a>(profiles: &'a [Profile], query: &str) -> Vec<&'a Profile>;  // nom, hôte ou utilisateur, sans casse
  pub struct Sidebar { /* state: Entity<AppState>, filter: Entity<InputState>, list: Entity<ListState<ProfileList>> */ }
  pub enum SidebarEvent { Selected(Option<Uuid>), New, Import, Settings }
  ```
- `5` (le maximum de tentatives) vient de `engine::config::SessionConfig::default().max_attempts`, pas d'un littéral.
- **Contenu de la barre latérale.**
  - En haut : un champ de filtre ; ⌘F y met le focus.
  - Ensuite la `List` (`ListDelegate` : `perform_search` → `filter`). Chaque ligne porte la forme, le nom, et la ligne d'état en `muted_foreground`.
  - ↑ et ↓ sont fournis par `List`. Entrée → `toggle` du profil sélectionné.
  - En bas : « Nouvelle connexion » (⌘N) et un bouton d'icône Réglages (`IconName::Settings`, infobulle).
- **Écran vide (aucun profil).**
  - « Aucune connexion ».
  - « Importer N hôtes depuis ~/.ssh/config », si `import::candidates` (Task 15) en compte au moins un. D'ici la Task 15, le bouton est masqué.
  - « Nouvelle connexion ».
- **Sélection.** La sélection initiale est le premier profil. Elle survit au filtrage tant que le profil reste visible.

- [ ] **Step 1 : tests**

```rust
// status.rs
#[test] fn status_text_and_shape() { /* chaque Status → forme et texte attendus en fr et en ; lecture seule ; Reconnecting 2 → "2/5" ;
                                       aucune forme n'est partagée par deux états de sens différent */ }
// sidebar.rs
#[test] fn filter_matches_name_host_user() { /* casse ignorée ; requête vide → tout ; ordre préservé */ }
#[gpui_kit::test] async fn enter_toggles_selected(cx: &mut TestAppContext) {
    /* fenêtre de test avec deux profils ; AppState créé avec un exe inexistant ; press "down" puis "enter"
       → AppEvent::Notify dont le tag est l'id du second profil (échec de lancement : le mount a bien été demandé pour lui) */ }
```

- [ ] **Step 2 : vérifier l'échec** — `cargo test -p amarre --lib ui::status ui::sidebar` → échec.
- [ ] **Step 3 : implémenter.**
- [ ] **Step 4 : vérifier**
  - `cargo test -p amarre --lib ui::status` et `cargo test -p amarre --lib ui::sidebar` → PASS.
  - Capture en clair et en sombre.
  - Checklist :
    - navigation clavier complète ;
    - focus visible ;
    - anneau statique avec « Réduire les animations » (Réglages système → Accessibilité).
- [ ] **Step 5 : commit** — `feat(app): sidebar with filter, state shapes and empty state`

### Task 12 : détail : formulaire et validation

**Files:**
- Create: `crates/app/src/form.rs`, `crates/app/src/ui/profile_form.rs`

**Interfaces:**
- Produces :
  ```rust
  // form.rs (tous OS, sans GPUI)
  #[derive(Clone, Debug, PartialEq)]
  pub enum MountChoice { Path(String), Drive(Option<char>) }
  #[derive(Clone, Debug, PartialEq)]
  pub enum AuthChoice { Agent, Key(String), Password }
  #[derive(Clone, Debug, PartialEq)]
  pub struct Draft { pub name: String, pub host: String, pub port: String, pub user: String,
                     pub remote_path: String, pub mount: MountChoice, pub auth: AuthChoice, pub auto_mount: bool,
                     pub hide_macos_metadata: bool }
  #[derive(Clone, Copy, Debug, PartialEq, Eq)]
  pub enum Field { Name, Host, Port, User, RemotePath, MountPoint, KeyPath }
  pub struct Context<'a> {
      pub id: Uuid, pub others: &'a [Profile], pub mount_table: &'a [String],
      pub drive_in_use: &'a dyn Fn(char) -> bool, pub mounted_here: bool,
  }
  impl Draft {
      pub fn from_profile(p: &Profile) -> Self;
      /// Nom « Nouvelle connexion » (t!), port 22, utilisateur = $USER / %USERNAME%, remote_path "~", auth Agent ;
      /// point de montage : ~/Mounts/<nom> (macOS), première lettre libre en descendant depuis Z: (Windows,
      /// engine::mount::winfsp::first_free_drive_letter + check_drive_free).
      pub fn new_default() -> Self;
      /// Erreurs par champ (clé i18n `form.error.*`), ou le Profile.
      pub fn validate(&self, cx: &Context) -> Result<Profile, Vec<(Field, &'static str)>>;
  }
  ```
- **Règles de validation**, une clé i18n par cas :
  - nom, hôte, utilisateur, chemin distant : non vides après `trim` ;
  - port : entier de 1 à 65535 ;
  - point de montage, chemin :
    - absolu, `~/` développé ;
    - pas utilisé par un autre profil ;
    - absent de `mount_table`, sauf si `mounted_here` ;
    - s'il existe : un dossier vide, ou ne contenant que `.DS_Store` ;
  - point de montage, lettre : libre selon `drive_in_use`, sauf si `mounted_here` ; pas utilisée par un autre profil ;
  - clé privée : le fichier existe ;
  - **tout chemin issu d'un sélecteur ou d'un `PathBuf` non UTF-8 est refusé** (`form.error.path_not_utf8`).

  Les messages disent quoi faire, par exemple : « Ce dossier contient des fichiers. Choisissez un dossier vide ou inexistant. »
- **Vue** (`ProfileForm`).
  - Utilise `v_form()` et `field()`, un `Input` par champ. Port : `NumberInput`.
  - Point de montage :
    - macOS : un `Input` et un bouton « Choisir… » (`cx.prompt_for_paths`, dossiers) ;
    - Windows : `RadioGroup` Lettre/Dossier, avec un `Select` des lettres libres ou un dossier.
  - Authentification : `RadioGroup` Agent/Clé/Mot de passe, et pour la clé un chemin avec « Choisir… ».
  - `Switch` « Monter au lancement ».
  - `Switch` « Masquer les fichiers macOS (._*, .DS_Store) », avec une description : « Le Finder ne laisse plus ces fichiers sur le serveur. Les métadonnées étendues (tags, commentaires) ne sont plus copiées. »
  - Les erreurs s'affichent sous chaque champ, en `danger`, au fil de la saisie.
  - « Enregistrer » (⌘S) est désactivé tant que le brouillon égale le profil enregistré ou qu'il y a une erreur. Après l'enregistrement d'un profil monté : « Appliqué au prochain montage ».
  - « Supprimer » : `AlertDialog` de confirmation, puis `delete_profile`.
  - ⌘N crée un brouillon `new_default()`, enregistré seulement par « Enregistrer ».
- La table des montages vient de `engine::mount::read_mount_table()` sur macOS (cibles) ; elle est vide sous Windows.

- [ ] **Step 1 : tests**

```rust
// form.rs
#[test] fn validation_table() { /* un cas par règle : champ attendu et clé ; un brouillon valide → Profile égal à l'attendu */ }
#[test] fn mount_point_rules() { /* dossier avec seulement .DS_Store → ok ; avec un fichier → erreur ; déjà dans la table → erreur, sauf mounted_here */ }
#[test] fn drive_rules() { /* lettre prise → erreur ; prise mais mounted_here → ok ; prise par un autre profil → erreur */ }
#[test] fn round_trip_profile() { /* from_profile puis validate → même Profile (même id) */ }
#[cfg(unix)] #[test] fn non_utf8_paths_are_rejected() { /* Draft construit depuis un PathBuf non UTF-8 (OsStr::from_bytes) → erreur path_not_utf8, pas de panique */ }
// ui/profile_form.rs
#[gpui_kit::test] async fn save_enabled_only_when_dirty(cx: &mut TestAppContext) {
    /* profil chargé → Enregistrer désactivé ; saisir dans Hôte → activé ; ⌘S → config sauvée, désactivé à nouveau */ }
```

- [ ] **Step 2 : vérifier l'échec** — `cargo test -p amarre --lib form` → échec.
- [ ] **Step 3 : implémenter.**
- [ ] **Step 4 : vérifier**
  - `cargo test -p amarre --lib form` et `cargo test -p amarre --lib ui::profile_form` → PASS.
  - Checklist :
    - sélecteurs de dossier et de clé ;
    - erreurs en ligne ;
    - suppression confirmée.
- [ ] **Step 5 : commit** — `feat(app): profile form with inline validation`

### Task 13 : détail : carte d'état, Tester, Ouvrir

**Files:**
- Create: `crates/app/src/ui/detail.rs`

**Interfaces:**
- Produces :
  ```rust
  /// « 42 s », « 5 min », « 2 h 05 », « 3 j » (fr) / « 42 s », « 5 min », « 2 h 05 », « 3 d » (en), via t!.
  pub fn format_duration(d: Duration) -> String;
  pub struct Detail { /* state, form: Entity<ProfileForm>, selected: Option<Uuid> */ }
  ```
- **En-tête.** Le nom, puis `user@host:path` en monospace.
- **Carte d'état.**
  - Forme et texte (Task 11), point de montage en monospace, durée depuis `since`.
  - Rafraîchissement toutes les 30 s par une tâche `cx.spawn` ; la tâche vit avec la vue.
  - Bouton principal : « Monter », ou « Démonter » (`toggle`).
  - « Ouvrir » (⌘O), actif si Mounted : `cx.open_with_system(path)`.
- **Tester.** En bas, à côté d'« Enregistrer ».
  - Valide le brouillon puis appelle `AppState::test(profile)`. Un brouillon d'une autre identité que le profil enregistré est testé sans le coffre (Task 8) : le secret est demandé, sans « Mémoriser ».
  - Le résultat s'affiche en ligne sous le formulaire : `Spinner` pendant `Running`, puis « Connexion réussie » (`success`), ou l'erreur traduite (`danger`) avec ce qu'il faut faire.
- **Erreurs d'un échec de montage.** La carte affiche le message traduit complet et un bouton « Réessayer » (= `mount`).

- [ ] **Step 1 : tests**

```rust
#[test] fn duration_format() { /* 0 s, 59 s, 60 s, 3599 s, 3600 s, 7500 s, 90 000 s, en fr et en */ }
```

- [ ] **Step 2 : vérifier l'échec** — `cargo test -p amarre --lib ui::detail` → échec.
- [ ] **Step 3 : implémenter.**
- [ ] **Step 4 : vérifier**
  - `cargo test -p amarre --lib ui::detail` → PASS.
  - Checklist, contre le sshd local de la Task 22 du plan 1 :
    - Tester ;
    - Monter ;
    - Ouvrir dans le Finder ;
    - durée qui avance ;
    - Démonter.
- [ ] **Step 5 : commit** — `feat(app): detail view with state card, test and open`

### Task 14 : dialogues des prompts et confirmations

**Files:**
- Create: `crates/app/src/ui/prompts.rs`

**Interfaces:**
- Consumes : `AppState::prompt()`, `answer()`, `AppEvent::ConfirmForce`.
- **Mécanique.** La vue racine observe l'`AppState`. Quand la tête de file change et qu'aucun dialogue de prompt n'est ouvert, elle ouvre le dialogue de la tête (`window.open_dialog`). Quand la tête disparaît (`PromptsClosed`), elle ferme le dialogue.
- **Dialogues.**
  - **Hôte inconnu.**
    - Titre « Hôte inconnu : <hôte> ».
    - L'empreinte SHA256 en monospace, sélectionnable.
    - « Faire confiance » (primaire, Entrée) → `Accept` ; « Annuler » (Échap) → `Reject`.
  - **Clé changée.**
    - `AlertDialog` en `warning`, qui affiche l'ancienne et la nouvelle empreinte et explique le risque.
    - « Annuler » est le bouton par défaut : Entrée et Échap → `Reject`.
    - « Remplacer la clé » (`danger`) n'est accessible qu'au clic ou par Tab puis Espace.
  - **Mot de passe ou passphrase.**
    - Une vue enfant `SecretPrompt` : `Input` masqué avec `mask_toggle()`, `Checkbox` « Mémoriser » (décochée, absente si `can_remember` est faux), et le chemin de la clé pour une passphrase.
    - « Se connecter » (Entrée) → `Secret` + `remember` ; « Annuler » → `Reject`.
    - Le champ est vidé (`set_value("")`) dès la réponse.
  - **Forcer le démontage** (`ConfirmForce`).
    - `AlertDialog` : « Des fichiers sont ouverts sur <nom>. Forcer le démontage peut perdre les modifications non enregistrées. »
    - « Annuler » est le bouton par défaut ; « Forcer » (`danger`) → `unmount(id, true)`.
- Libellés `ok_text` et `cancel_text` toujours passés (pas de texte anglais de gpui-component).

- [ ] **Step 1 : tests** (fenêtre de test, `cx.set_reduce_motion(true)`)

```rust
#[gpui_kit::test] async fn prompt_opens_and_closes_dialog(cx: &mut TestAppContext) {
    /* handle(Prompt HostKey) → dialogue trouvé (id "prompt-dialog") ; handle(Exited) → dialogue fermé */ }
#[gpui_kit::test] async fn changed_host_key_enter_rejects(cx: &mut TestAppContext) {
    /* Prompt HostKey { previous: Some(..) } ; press "enter" → la file est vide et `last_reply` (Task 7) vaut Reject */ }
#[gpui_kit::test] async fn secret_prompt_sends_remember(cx: &mut TestAppContext) {
    /* Prompt Password ; saisir "pw", cocher Mémoriser, Entrée → reply Secret("pw"), remember = true */ }
```

- [ ] **Step 2 : vérifier l'échec** — `cargo test -p amarre --lib ui::prompts` → échec.
- [ ] **Step 3 : implémenter.**
- [ ] **Step 4 : vérifier**
  - `cargo test -p amarre --lib ui::prompts` → PASS.
  - Checklist :
    - hôte inconnu (vider l'entrée de `known_hosts`) ;
    - clé changée (fausse entrée dans `known_hosts`) : Entrée annule ;
    - mot de passe mémorisé : le second montage ne demande plus ;
    - dossier ouvert dans le Terminal puis Démonter → confirmation de forçage.
- [ ] **Step 5 : commit** — `feat(app): modal dialogs for worker prompts and force unmount`

### Task 15 : import de `~/.ssh/config`

**Files:**
- Create: `crates/app/src/import.rs`, `crates/app/src/ui/import_dialog.rs`

**Interfaces:**
- Produces :
  ```rust
  // import.rs (tous OS)
  /// Lit ~/.ssh/config (absent → vide), puis engine::ssh::config_import::import_ssh_config.
  pub fn read_hosts() -> Vec<ImportedHost>;
  /// Hôtes pas encore importés : même (host, port, user effectif) qu'un profil existant → exclu.
  pub fn candidates(hosts: Vec<ImportedHost>, existing: &[Profile]) -> Vec<ImportedHost>;
  /// Profil : nom = alias, utilisateur = User ou l'utilisateur courant, remote_path "~",
  /// auth = Key(IdentityFile) si présent, sinon Agent ; point de montage par défaut (Draft::new_default)
  /// avec le nom de l'alias, une lettre distincte par profil sous Windows.
  pub fn to_profiles(hosts: &[ImportedHost], existing: &[Profile]) -> Vec<Profile>;
  ```
- **Dialogue.** Une `Checkbox` par candidat, toutes cochées, avec l'alias et `user@host:port` en monospace. « Importer N » appelle `add_profiles`. Il est ouvert par l'écran vide (Task 11) et par un bouton « Importer depuis ~/.ssh/config » des réglages (Task 16).
- `// ponytail:` les fichiers `Include` sont lus par `ssh2-config`, et leurs blocs `Match` ne sont pas neutralisés (plan 1, revue finale). C'est une copie unique, relue par l'utilisateur dans le dialogue.

- [ ] **Step 1 : tests**

```rust
#[test] fn candidates_skip_existing() { /* deux hôtes dont un égal à un profil (host, port, user) → un candidat */ }
#[test] fn profile_defaults() { /* IdentityFile → Key ; sans → Agent ; sans User → utilisateur courant ; remote_path "~" */ }
#[test] fn distinct_default_mount_points() { /* trois hôtes → trois points de montage distincts */ }
```

- [ ] **Step 2 : vérifier l'échec** — `cargo test -p amarre --lib import` → échec.
- [ ] **Step 3 : implémenter.** Brancher le bouton de l'écran vide.
- [ ] **Step 4 : vérifier**
  - `cargo test -p amarre --lib import` → PASS.
  - Checklist :
    - le compteur N de l'écran vide ;
    - l'import crée les profils ;
    - un second import ne propose plus ces hôtes.
- [ ] **Step 5 : commit** — `feat(app): import hosts from ssh config`

### Task 16 : réglages, lancement au login, À propos

**Files:**
- Create: `crates/app/src/ui/login.rs`, `crates/app/src/ui/settings.rs`, `crates/app/src/ui/about.rs`
- Create: `crates/app/assets/notices/<crate>.txt`, un fichier par dépendance BSD-3-Clause du binaire macOS ou Windows (au moins `nfs3_server` 0.11.1) : licence et avis de copyright copiés depuis le crate publié. La liste vient de `cargo metadata` ; la Task 18 la recoupe.

**Interfaces:**
- Produces :
  ```rust
  // login.rs
  /// AutoLaunchBuilder : app_name "io.github.greite.amarre", app_path = current_exe(), args ["--background"],
  /// MacOSLaunchMode::LaunchAgent, WindowsEnableMode::CurrentUser.
  pub fn set(enabled: bool) -> Result<(), auto_launch::Error>;
  /// Au démarrage : si settings.launch_at_login, réactiver (le chemin de l'exécutable a pu changer) ; sinon désactiver si actif.
  pub fn reconcile(enabled: bool);
  ```
- **Réglages** (dialogue, depuis la barre latérale ou le menu macOS) :
  - `Switch` « Lancer à l'ouverture de session » ;
  - `Select` Langue : Automatique, Français, English. Effet immédiat : `i18n::apply`, `cx.refresh_windows()`, menu du tray reconstruit ;
  - `RadioGroup` Thème : Système, Clair, Sombre. Effet immédiat ;
  - « Ouvrir le dossier des logs » : `create_dir_all`, puis `cx.open_with_system(data_dir/amarre/logs)` ;
  - « Importer depuis ~/.ssh/config ».

  Chaque changement passe par `set_settings` (config sauvée). Une erreur de `login::set` remet le switch à sa valeur et notifie.
- **À propos.**
  - Nom, version (`CARGO_PKG_VERSION`), licence `MIT OR Apache-2.0`, lien du dépôt.
  - Sous Windows : « WinFsp - Windows File System Proxy, Copyright (C) Bill Zissimopoulos » avec le lien `https://github.com/winfsp/winfsp` (spec §10).
  - Les avis BSD-3-Clause des dépendances de la plateforme (`include_str!`), dont `nfs3_server` sur macOS.
  - La liste complète des licences tierces est produite au plan 3, avec le packaging.

- [ ] **Step 1 : tests**

```rust
// settings.rs
#[gpui_kit::test] async fn language_switch_is_live(cx: &mut TestAppContext) {
    /* set_settings(language: En) → rust_i18n::locale() == "en" et la vue rend "Settings" ; Fr → "Réglages" ; config sauvée */ }
```

- [ ] **Step 2 : vérifier l'échec** — `cargo test -p amarre --lib ui::settings` → échec.
- [ ] **Step 3 : implémenter.** Appeler `login::reconcile` dans `ui::run`, après `config::load`.
- [ ] **Step 4 : vérifier**
  - `cargo test -p amarre --lib ui::settings` → PASS.
  - Checklist :
    - le switch crée puis retire `~/Library/LaunchAgents/io.github.greite.amarre.plist` (macOS) ou la valeur `HKCU\…\Run` (Windows) ;
    - après une reconnexion de session, l'app démarre sans fenêtre et monte les profils `auto_mount` ;
    - langue et thème à chaud ;
    - dossier des logs ;
    - À propos.
- [ ] **Step 5 : commit** — `feat(app): settings, launch at login and about`

### Task 17 : notifications

**Files:**
- Create: `crates/app/src/ui/notifications.rs`, `scripts/macos-dev-bundle.sh`

**Interfaces:**
- Consumes : `AppEvent::Notify(Notice)` (Task 8).
- Produces :
  ```rust
  /// Notice → SystemNotification { tag, title, body, actions: vec![] }.
  pub fn system(notice: &Notice) -> SystemNotification;
  pub fn install(state: &Entity<AppState>, cx: &mut App);   // abonnement à AppEvent::Notify
  ```
- **Comportement.**
  - Chaque `Notify` est montré dans la fenêtre si elle est ouverte : `window.push_notification`, avec `Notification::error` ou `info` et l'id dérivé du `tag`, si bien qu'une nouvelle notification remplace la précédente du même profil.
  - Il part toujours en notification système : `cx.show_system_notification(system(&notice))`.
  - Le `tag` remplace la notification précédente du même profil : pas de rafale pendant un disque plein.
  - Un clic sur la notification système (`on_system_notification_response`) ouvre la fenêtre sur ce profil.
- **Limites, à noter dans `docs/spikes.md`.**
  - Sur macOS, GPUI ignore les notifications système hors d'un bundle `.app`. Décision de l'utilisateur : les vérifier dès ce plan, avec un bundle de développement (ci-dessous).
  - Sous Windows, `set_app_identity` enregistre un AUMID à la volée : la notification système est vérifiable dès maintenant.
- **Bundle de développement macOS** : `scripts/macos-dev-bundle.sh [--release]`.
  - Il lance `cargo build -p amarre` et crée `target/<profil>/Amarre.app`, avec `Contents/MacOS/amarre` (copie) et un `Contents/Info.plist` :
    - `CFBundleIdentifier` = `io.github.greite.amarre` ;
    - `CFBundleName` = `Amarre` ;
    - `CFBundleExecutable` = `amarre` ;
    - `CFBundlePackageType` = `APPL` ;
    - `CFBundleShortVersionString` = la version du crate.
  - Il signe le bundle ad hoc (`codesign --force --sign -`).
  - Il n'est ni distribué ni notarié : le packaging reste au plan 3.
  - La checklist macOS lance l'app par `open target/debug/Amarre.app` pour les notifications et pour le lancement au login. Le worker part de `current_exe()`, donc depuis le bundle.

- [ ] **Step 1 : tests**

```rust
#[test] fn system_notification_fields() { /* tag, titre, corps repris ; pas d'actions */ }
#[gpui_kit::test] async fn notify_shows_in_window(cx: &mut TestAppContext) { /* Notify émis → une notification dans la fenêtre de test */ }
```

- [ ] **Step 2 : vérifier l'échec** — `cargo test -p amarre --lib ui::notifications` → échec.
- [ ] **Step 3 : implémenter.**
- [ ] **Step 4 : vérifier**
  - `cargo test -p amarre --lib ui::notifications` → PASS.
  - Checklist Windows : la panne « disque plein » du plan 1 (VHD de 64 MiB, `WriteFile` + `CloseHandle` sans flush) fait apparaître la notification de l'app (spec §9).
  - Checklist macOS, avec le bundle de développement : sur la même panne, notification système (après l'autorisation demandée la première fois) et toast dans la fenêtre ; un clic sur la notification ouvre la fenêtre sur le profil.
- [ ] **Step 4b : bundle.** `bash scripts/macos-dev-bundle.sh` → `plutil -lint target/debug/Amarre.app/Contents/Info.plist` OK et `codesign --verify target/debug/Amarre.app` OK.
- [ ] **Step 5 : commit** — `feat(app): in-app and system notifications for mount failures`

### Task 18 : CI, checklist, nettoyage et intégration

**Files:**
- Delete: `spikes/gpui-tray/`
- Modify: `.github/workflows/ci.yml`
  - Remplacer le job `spike-gpui-windows` par `app-windows` : `cargo build --release -p amarre` et artefact `amarre-windows` (7 jours).
  - Ajouter `cargo test -p amarre --lib` aux jobs `macos` et `windows`.
  - Relever les `timeout-minutes` si un build GPUI les dépasse.
- Modify: `README.md` (lancer l'app, emplacement de `config.toml` et des logs), `docs/ui-checklist.md`, `docs/spikes.md`
- Modify: `docs/superpowers/specs/2026-12-01-amarre-design.md` : §7 déjà fait (Task 7) ; §10, préciser que la liste complète des licences tierces arrive au plan 3 avec le packaging

- [ ] **Step 1 : licences.** Lister les licences de l'arbre (`cargo metadata --format-version 1` filtré par `jq` sur `.packages[].license`). Aucune GPL, LGPL ou AGPL hors d'une branche `OR` permissive ; le MPL-2.0 est accepté sans modification. Consigner le résultat dans `docs/spikes.md`.
- [ ] **Step 2 : CI.** Pousser la branche (avec l'accord de l'utilisateur), puis attendre les 4 jobs verts.
- [ ] **Step 3 : porte manuelle n° 2.** Le contrôleur fait dérouler `docs/ui-checklist.md` à l'utilisateur, sur macOS (build local) et sur Windows 11 (artefact `amarre-windows`). Les échecs sont corrigés, et les résultats consignés dans la checklist, comme `docs/spikes.md`, « Vérifications ».
- [ ] **Step 4 : commit** — `chore: replace GPUI spike with the app build and record UI checks`
- [ ] **Step 5 : intégrer.** Après la revue finale de la branche : `git rebase main`, puis `git switch main && git merge --ff-only feature/app-gpui`. Ne pas pousser `main` sans l'accord explicite de l'utilisateur.

---

## Couverture de la spec par ce plan

| Spec | Tâches |
|---|---|
| §1 fonctionnalités v1 : profils, auth, coffre, known_hosts dans l'UI, import, tray, auto-mount, login ; masquage `._*` | 3, 4, 6, 10, 12, 14, 15, 16 |
| §2 protocole (événements structurés), cycle de vie (stdin fermé, orphelins) | 2, 7, 9 |
| §3 masquage facultatif des métadonnées macOS | 3 |
| §5 profils TOML, secrets, clés d'hôte, agent, import | 4, 6, 12, 14, 15 |
| §6 direction, fenêtre, états, barre des menus, clavier, comportements, accessibilité | 9 à 17 |
| §7 supervisor | 7, 8, 9 |
| §8 messages d'erreur traduits, journal de l'app, dossier des logs | 5, 9, 16 |
| §9 UI : machine d'états du supervisor, validation du formulaire (`TestAppContext`) ; notification de l'E2E Windows | 7, 8, 12, 17 |
| §10 mentions WinFsp et BSD-3-Clause dans « À propos » | 16 ; liste complète → plan 3 |
| §11 jalon 4 | 1 à 18 |
| §12 AppleDouble | tranché : option par profil, Task 3 |
