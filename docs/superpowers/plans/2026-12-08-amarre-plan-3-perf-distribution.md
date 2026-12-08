# Amarre : plan 3, performance et distribution (jalons 5 et 6)

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Ce plan couvre trois volets :
- **Jalon 5.** Atteindre les trois objectifs mesurables du §1 sur macOS et Windows, avec un banc reproductible.
- **Jalon 6.** Publier Amarre :
  - deux DMG signés Developer ID et notarisés (arm64, x86_64) ;
  - un installeur NSIS x64, non signé pour l'instant, qui enchaîne le MSI de WinFsp ;
  - un updater signé ;
  - une CI de release ;
  - la liste complète des licences tierces.
- **Reports.** Corriger les défauts mineurs relevés au gate 2 et laissés par les plans 1 et 2.

**Architecture:**
- **Banc.** Test ignoré `crates/app/tests/bench.rs`. Il lance un vrai worker `--mount` contre un conteneur OpenSSH dont l'interface sort avec `tc netem` 20 ms (image `bench/Dockerfile`). Le harnais du worker est extrait de `e2e_mount.rs` vers `crates/app/tests/support/`.
- **Réglages.** Ce sont des constantes de `engine::config` et le chemin de lecture de `fs/io.rs`. Une règle d'arrêt fixe quand on garde un réglage.
- **Distribution :**
  - `cargo-packager` 0.11.8, configuré dans `[package.metadata.packager]` de `crates/app/Cargo.toml` ;
  - `cargo-packager-updater` 0.2.3 derrière la feature `updater` du crate `amarre` ;
  - `cargo-about` pour la liste des licences, `cargo-deny` pour la politique de licences ;
  - un workflow `release.yml` déclenché par un tag CalVer, qui publie une release GitHub en brouillon.

**Tech Stack:**
- Rust 1.100 (édition 2024), crates existants.
- Nouvelles dépendances :
  - `cargo-packager-updater =0.2.3` : optionnelle, feature `updater`, macOS et Windows ;
  - `winresource =0.1.34` : build-dependency Windows.
- Outils de CI : `cargo-packager =0.11.8`, `cargo-about =0.9.3`, `cargo-deny =0.22.3`.
- Banc : Docker, `iproute2-tc`.

**Spec:** `docs/superpowers/specs/2026-12-01-amarre-design.md` :
- §1 objectifs ;
- §3 lecture et reconnexion ;
- §4 WinFsp ;
- §6 ;
- §8 ;
- §9 banc ;
- §10 distribution ;
- §11 jalons 5 et 6.

**Décisions de cadrage (utilisateur, 2026-12-08) :**
- **macOS.** Signature Developer ID, hardened runtime et notarisation : l'utilisateur a un compte Apple Developer Program. Deux DMG séparés, arm64 et x86_64.
- **Windows.** Installeur non signé pour l'instant (avertissement SmartScreen attendu). La CI est prête à recevoir un certificat plus tard, sans le prévoir dans ce plan.
- **Périmètre.** Performance, distribution et défauts mineurs.

## Global Constraints

- **Toolchain et licence.**
  - `rust-toolchain.toml` reste `1.100`.
  - Chaque crate reste en `edition = "2024"`, sous `MIT OR Apache-2.0`.
- **Dépendances.**
  - Seules les deux nouvelles dépendances listées plus haut, sauf accord du contrôleur.
  - `gpui-base = "=0.12.0"` peut devenir une dépendance directe (déjà dans l'arbre, version de `gpui-kit`) pour `apply_system_reduce_motion` (Task 9).
  - Licences interdites : GPL, LGPL, AGPL. MPL-2.0 accepté sans modification des fichiers.
  - `deny.toml` (Task 10) fait foi.
- **Version.**
  - CalVer `AAAA.M.N`, sans zéro devant le mois, `N` à partir de 0 dans le mois. C'est du semver valide : `2026.12.0`.
  - Le tag annoté est `v` + la version de `crates/app/Cargo.toml`.
  - Seul le crate `amarre` porte la version publiée.
- **Identité.**
  - Bundle `io.github.greite.amarre`, nom `Amarre`, binaire `amarre`.
  - Le dépôt ne contient aucune donnée personnelle (nom légal, e-mail, Team ID, IP). L'identité de signature écrite dans le dépôt est la chaîne générique `Developer ID Application`, que `codesign -s` résout par sous-chaîne dans le trousseau temporaire de la CI. Tout le reste vient des secrets.
- **Secrets GitHub** (posés par l'utilisateur, jamais par un agent) :
  - `APPLE_CERTIFICATE` : .p12 Developer ID Application en base64 ;
  - `APPLE_CERTIFICATE_PASSWORD` ;
  - `APPLE_API_KEY` et `APPLE_API_ISSUER` ;
  - `APPLE_API_KEY_P8` : contenu de la clé App Store Connect ;
  - `CARGO_PACKAGER_SIGN_PRIVATE_KEY` et `CARGO_PACKAGER_SIGN_PRIVATE_KEY_PASSWORD` : clé minisign de l'updater.
- **Valeurs fixées par ce plan** (constantes, nulle part ailleurs en littéral) :
  - Banc :
    - `NETEM_DELAY = 20 ms` ;
    - seuils : `git status` à chaud < 2 s, lecture ≥ 0,8 × débit `scp`, médiane de `stat` < 1,5 × RTT. RTT = 20 ms en local ; à distance, `AMARRE_BENCH_RTT_MS` (20 ms + médiane de `ping` du client vers l'hôte Docker, mesurée par le contrôleur).
  - Updater :
    - `UPDATE_ENDPOINT = "https://github.com/Greite/amarre/releases/latest/download/latest.json"` ;
    - `UPDATE_FIRST_CHECK = 60 s`, `UPDATE_EVERY = 24 h`.
  - Retry de l'auto-mount : `AUTO_MOUNT_RETRIES = [5 s, 10 s, 20 s, 40 s]`.
  - WinFsp embarqué : `winfsp-2.2.26323.msi`, sha256 `36ce01f9eedbbe6842b7fb4bedc79d7d4f71983e8aceb6877b46a07b331c7e19`, URL `https://github.com/winfsp/winfsp/releases/download/v2.2/winfsp-2.2.26323.msi`.
- **Git.**
  - Travail sur `feature/perf-distribution`, commits conventionnels en anglais, sans trailer d'attribution.
  - Intégration en fast-forward sur `main`.
  - Ne jamais forcer `user.name`/`user.email`.
  - Les implémenteurs ne poussent jamais ; le contrôleur pousse avant toute porte de CI et consigne le run.
  - **Aucun tag ni release sans l'accord explicite de l'utilisateur.**
- **Vérifier.**
  - À la fin de chaque tâche : `cargo fmt --check` et `cargo clippy --workspace --all-targets -- -D warnings`, plus les tests nommés par la tâche.
  - Avec la feature : `cargo clippy -p amarre --all-targets --features updater -- -D warnings` sur macOS (et Windows en CI).
- **Fichiers.** Les listes **Files** omettent les retouches de routine :
  - `lib.rs`, `Cargo.toml` ;
  - `locales/en.toml`, `locales/fr.toml` ;
  - `ui/mod.rs` ;
  - `docs/spikes.md` ;
  - `docs/ui-checklist.md`.
- **Textes.** Chaque texte affiché passe par `t!`, avec parité `en`/`fr` (test `locales_have_same_keys`).
- **Étapes qu'un agent ne peut pas observer** (fenêtres, tray, Gatekeeper, installeur, VM Windows) :
  - elles vont dans `docs/ui-checklist.md`, section « Gate 3 » ;
  - l'utilisateur les déroule à la Task 16 ;
  - une case non vérifiée reste décochée avec sa raison.
- Dans le shell des agents, appeler `/usr/bin/perl` explicitement.

## Review Focus

1. **Mise à jour sans perte.**
   - L'updater ne démonte qu'après un téléchargement réussi et une signature vérifiée. Un échec réseau laisse tous les volumes montés.
   - L'installation ne démarre qu'une fois tous les workers sortis.
   - Tests : Task 14 `download_failure_keeps_mounts`, `install_waits_for_workers`.
2. **Notarisation qui échoue en silence.**
   - `cargo-packager` se contente d'un avertissement s'il ne trouve pas d'identifiants.
   - Le job de release échoue si `xcrun stapler validate` ou `spctl --assess` refuse l'app ou le DMG.
   - Vérification : Task 15, étapes « Verify notarization ».
3. **Détection de la perte d'une session inactive.**
   - Un montage inactif dont le serveur répond aux keepalives reste `Mounted`.
   - Un serveur muet passe en `Reconnecting` sans aucune opération de fichier.
   - Une détection tardive d'une génération déjà remplacée est ignorée.
   - Tests : Task 4 `idle_loss_is_detected`, `idle_healthy_session_stays_up`.
4. **Modifications non enregistrées.**
   - Quitter un brouillon modifié demande confirmation, même s'il est invalide.
   - Annuler garde la sélection et le brouillon ; un brouillon propre ne demande rien.
   - Tests : Task 8 `dirty_switch_cancel_keeps_draft`, `dirty_switch_discard_selects`, `invalid_edit_counts_as_dirty`, `clean_switch_asks_nothing`.
5. **Retry de l'auto-mount borné.**
   - Ne réessaie que `Unreachable`, au lancement seulement.
   - S'arrête sur toute action de l'utilisateur sur le profil, sur sa modification ou sa suppression, et sur Quitter.
   - Tests : Task 7 `auto_mount_retries_unreachable_only`, `user_action_cancels_retry`.

---

## Jalon 5 : performance

### Task 1 : banc et mesure de référence (macOS)

**Files:**
- Create: `bench/Dockerfile`, `crates/app/tests/support/mod.rs`, `crates/app/tests/bench.rs`
- Modify: `crates/app/tests/e2e_mount.rs` (utilise `support::Worker`), `CONTRIBUTING.md` (section « Benchmark »), `docs/superpowers/specs/2026-12-01-amarre-design.md` §9 (ligne Bench : `bench/Dockerfile` + `crates/app/tests/bench.rs`)

**Interfaces:**
- Produces (`crates/app/tests/support/mod.rs`, macOS et Windows) :
  - `pub struct Worker { pub path: PathBuf, pub errors: Vec<String>, pub write_failures: Vec<String>, .. }`, déplacé tel quel depuis `e2e_mount.rs`.
  - `Worker::start(profile: Profile, secret: Option<Secret>, path: PathBuf, home: Option<TempDir>) -> Worker` : lance le worker, accepte le prompt de clé d'hôte inconnue et attend `Mounted`. `e2e_mount.rs::Worker::mount_with` construit son profil puis l'appelle.
  - Les méthodes existantes de `Worker` sont conservées : `send`, `next`, `state`, `finish`, `unmount`, `is_mounted`, `assert_unmounted`, `Drop`.
- Produces (`bench.rs`) : `#[test] #[ignore] fn bench()`. Sortie : un tableau Markdown (mesure, valeur, seuil, OK/KO). Le test échoue si un seuil est manqué.

- [ ] **Step 1 : extraire le harnais.** Déplacer `Worker` (et `EVENT_TIMEOUT`) dans `tests/support/mod.rs`, puis brancher `e2e_mount.rs` dessus. Exécuter `cargo test -p amarre --test e2e_mount -- --include-ignored --test-threads=1` en local avec `AMARRE_TEST_SSH` : PASS, sans changement de comportement.
- [ ] **Step 2 : image du banc.** `bench/Dockerfile` : `FROM amarre-test-sshd`, puis `RUN apk add --no-cache iproute2-tc git`. L'image de base vient de `crates/engine/tests/fixtures/sshd` : `bench.rs` la construit d'abord (`docker build -q -t amarre-test-sshd <fixture>`), puis `docker build -q -t amarre-bench-sshd -f bench/Dockerfile bench`.
- [ ] **Step 3 : écrire `bench()`.**
  - **Serveur.**
    - Si `AMARRE_BENCH_SSH=host:port` est défini (client distant, cas de la VM Windows), le banc utilise ce conteneur déjà lancé et exige `AMARRE_BENCH_RTT_MS`. Il ne fait alors aucun `docker` : le contrôleur a vérifié netem sur l'hôte Docker.
    - Sinon il lance `docker run -d --cap-add NET_ADMIN -p 127.0.0.1:<port libre>:22 amarre-bench-sshd sh -c 'tc qdisc add dev eth0 root netem delay 20ms && exec /usr/sbin/sshd -D -e -h /etc/ssh/ssh_host_ed25519_key'`.
    - En local, il vérifie ensuite que `docker exec <c> tc qdisc show dev eth0` contient `delay 20ms`, et supprime le conteneur au `Drop`.
    - Le conteneur est **toujours** publié sur `127.0.0.1` seulement. Le fixture porte des clés privées publiques et un mot de passe en clair : il ne doit jamais être joignable depuis le réseau.
  - **Données.** Préparées par `ssh -i <clé fixture> test@host` (clé `id_ed25519` copiée dans un fichier temporaire en 0600 ; sous Windows, `icacls` limite l'accès à l'utilisateur courant) :
    - `bench/repo` : dépôt git de 10 000 fichiers dans 100 dossiers, commité. Identité git passée par `GIT_AUTHOR_*`/`GIT_COMMITTER_*` dans le conteneur ;
    - `bench/big` : 1 GiB de `/dev/urandom` ;
    - `bench/stat/f0..f99` : 100 petits fichiers.
  - **Montage.** Profil `Auth::Key` sur la clé fixture, `remote_path=/home/test/bench`, monté par `support::Worker::start`.
  - **Mesures.** Chacune est faite 3 fois, la médiane est retenue :
    1. **git status.** `git -c safe.directory=* status --porcelain` dans `<mount>/repo` une fois à froid, puis chronométré à chaud.
    2. **Lecture.** Débit d'une lecture séquentielle de `big` (`io::copy` vers `io::sink`, tampon 1 MiB), sur un montage neuf pour que le cache de pages soit vide. Il est comparé au débit de `scp -P <port> -i <clé> -o StrictHostKeyChecking=no -o UserKnownHostsFile=<null> test@host:/home/test/bench/big <null>`.
    3. **stat pendant une copie.** Pendant une copie de `big` vers un fichier temporaire local, un `fs::metadata` toutes les 100 ms sur `stat/f<i>`, chaque nom n'étant touché qu'une fois. Le seuil porte sur la médiane ; p95 et max sont aussi affichés. La même série sans copie est affichée comme référence.
- [ ] **Step 4 : mesurer la référence.** `cargo test --release -p amarre --test bench -- --ignored --nocapture`. Le résultat (tableau, machine, commit) va dans `docs/spikes.md`, nouvelle section « Banc (jalon 5) ». Un KO à cette étape est attendu et n'empêche pas de committer.
- [ ] **Step 5 : documenter.** `CONTRIBUTING.md` : prérequis (Docker), commande, client distant. Pour un client distant :
  1. lancer le conteneur sur l'hôte Docker, publié sur `127.0.0.1:<port>` comme en local, avec la commande `tc` ci-dessus ;
  2. vérifier netem **sur l'hôte Docker** : `docker exec <c> tc qdisc show dev eth0` ;
  3. ouvrir depuis l'hôte Docker un tunnel SSH authentifié vers le client : `ssh -N -R 127.0.0.1:<port>:127.0.0.1:<port> <client>`, qui écoute sur la boucle locale du client ;
  4. sur le client : `AMARRE_BENCH_SSH=127.0.0.1:<port>` et `AMARRE_BENCH_RTT_MS` ;
  5. arrêter le tunnel puis supprimer le conteneur à la fin.
  Le `scp` de référence passe par le même tunnel, donc le ratio de lecture reste comparable.
- [ ] **Step 6 : commit** `test(bench): add the spec §1 benchmark against a 20 ms netem sshd`

### Task 2 : réglages macOS jusqu'aux objectifs

**Files:**
- Modify: `crates/engine/src/config.rs`, `crates/engine/src/fs/io.rs` (seulement si le réglage 2 est retenu), `docs/spikes.md`

**Interfaces:**
- Consumes : `bench()` (Task 1), `RemoteFs::request_count()`.
- Produces : constantes de `engine::config` éventuellement modifiées, avec leur justification en commentaire.

- [ ] **Step 1 : règle d'arrêt.**
  - Un seul réglage par run de banc.
  - Un réglage est gardé s'il améliore sa mesure d'au moins 5 % sans dégrader une autre mesure de plus de 5 %.
  - On s'arrête dès que les trois seuils sont atteints.
  - Chaque run est consigné dans « Banc (jalon 5) » : réglage, trois mesures, gardé ou non.
- [ ] **Step 2 : réglages, dans cet ordre, et seulement pour une mesure KO.**
  - **Lecture :**
    1. `READ_INFLIGHT` : 4, puis 8, puis 16. Visé : produit débit × délai ≥ 2,5 MiB en vol par lecture.
    2. Read-ahead : autoriser le fetch de la fenêtre suivante pendant que la précédente est en vol, dans `Prefetch::plan`. On garde au plus `READ_INFLIGHT` requêtes par inode. Le plafond mémoire du commentaire `ponytail:` de `io.rs:129` reste vrai.
  - **`git status` :**
    - compter les requêtes SFTP du run à chaud : instrumentation temporaire, non commitée, où le worker journalise `RemoteFs::request_count()` avant et après le run ;
    - si le nombre de requêtes est proche de 0 et que la mesure reste KO, le goulot est l'adaptateur NFS ou le noyau : **s'arrêter et remonter au contrôleur** avec le profil (`sample amarre` pendant le run).
  - **`stat` :** si KO, mesurer la latence de `stat` avec `READ_INFLIGHT` à sa valeur retenue et à 4. Un écart attribuable à la file TCP partagée se remonte au contrôleur avec les chiffres. Pas de nouveau mécanisme de priorité dans ce plan.
- [ ] **Step 3 : vérifier.** `cargo test -p engine` (Docker) passe avec les réglages retenus, et le banc passe.
- [ ] **Step 4 : commit** `perf(engine): tune the read path for the spec §1 targets`, avec dans le corps le tableau avant/après.

### Task 3 : mesure Windows et décision sur le Cache Manager

**Files:**
- Modify: `docs/spikes.md` ; la spec §2 (« Concurrence dans le worker ») et §4 (`FileInfoTimeout`, `FlushAndPurgeOnCleanup`), selon le résultat

**Interfaces:**
- Consumes : `bench()` avec `AMARRE_BENCH_SSH` ; réglages de la Task 2.

- [ ] **Step 1 : mesurer.**
  - Le contrôleur lance le conteneur du banc sur le Mac (boucle locale seulement), vérifie netem sur le Mac, et ouvre le tunnel inverse vers la VM (CONTRIBUTING, Task 1). Il mesure le `ping` VM → Mac pour `AMARRE_BENCH_RTT_MS`.
  - Il construit le test du banc pour `x86_64-pc-windows-msvc` (`cargo test --release -p amarre --test bench --no-run`, en croisé ou sur la VM).
  - L'utilisateur, ou le contrôleur par la session VNC habituelle, le lance sur la VM avec `AMARRE_BENCH_SSH`.
- [ ] **Step 2 : décider, selon les mesures** :
  - **Les trois seuils sont atteints avec `FileInfoTimeout = 5000`.**
    - La spec §4 note : « Cache Manager étudié au jalon 5, non retenu : objectifs atteints sans lui. »
    - La spec §2 note : « chemin asynchrone de WinFsp non nécessaire ».
    - Le commentaire `ponytail:` de `config.rs:60` est mis à jour en conséquence.
  - **Lecture KO.** Ne pas activer le Cache Manager : il exige une invalidation qui n'est pas spécifiée. **S'arrêter et remonter à l'utilisateur** avec les chiffres et deux options : Cache Manager avec invalidation (nouvelle spec), ou objectif Windows assoupli.
  - **`git status` KO avec 16 threads du dispatcher occupés** (compteur temporaire, non commité). Même remontée, pour le chemin `STATUS_PENDING`.
- [ ] **Step 3 : commit** `docs: record the Windows benchmark and the Cache Manager decision`

## Fiabilité : moteur

### Task 4 : détecter la perte d'une session inactive

**Files:**
- Modify: `crates/engine/src/ssh/session.rs`
- Test: `crates/engine/tests/reconnect.rs`

**Interfaces:**
- Produces : `Session::open` lance une tâche de surveillance. Toutes les `t.keepalive`, elle teste `handle.is_closed()` de la génération courante et, si elle est fermée, appelle `self.lost(generation)`. Elle s'arrête quand le `Session` est libéré (`Weak`, comme `me`).

- [ ] **Step 1 : tests.**
  - `idle_loss_is_detected` :
    1. ouvrir une session avec `TransportConfig { keepalive: 1 s, keepalive_max: 2, .. }` (`open_reconnecting`) ;
    2. `server.pause()` ;
    3. sans aucune opération, `state()` passe à `Reconnecting` en moins de 10 s ;
    4. après `server.unpause()`, l'état revient à `Up` en moins de 40 s (fenêtre de reconnexion de 30 s).
  - `idle_healthy_session_stays_up` : mêmes réglages, 8 s sans opération, l'état reste `Up` et `generation()` ne change pas.
- [ ] **Step 2 : lancer les tests, constater l'échec** de `idle_loss_is_detected` (timeout). Commande : `cargo test -p engine --test reconnect idle_ -- --nocapture`.
- [ ] **Step 3 : implémenter la surveillance.** `lost` garde la garde de génération existante : un appel pour une génération déjà remplacée ne fait rien.
- [ ] **Step 4 : relancer** `cargo test -p engine --test reconnect` : PASS.
- [ ] **Step 5 : commit** `fix(engine): notice a dead idle session without waiting for I/O`

### Task 5 : disque distant plein reconnu

**Files:**
- Modify: `crates/engine/src/error.rs` (variante `DiskFull`), `crates/engine/src/fs/io.rs` (publication des erreurs d'écriture), `crates/engine/src/nfs.rs`, `crates/engine/src/mount/winfsp/` (traductions), `crates/app/src/i18n.rs` si une table l'exige, `docs/superpowers/specs/2026-12-01-amarre-design.md` §8
- Test: `crates/engine/tests/write_faults.rs`, unit test de `error.rs`

**Interfaces:**
- Produces :
  - `Error::DiskFull` et `ErrorKind::DiskFull`, traduits en `NFS3ERR_NOSPC` et `STATUS_DISK_FULL` ;
  - clé i18n `error.disk_full`, avec la cause courte `cause.disk_full` ;
    - `en` : « The remote disk is full. Free some space on the server, then save again. » / « remote disk full » ;
    - `fr` : « Le disque distant est plein. Libérez de la place sur le serveur, puis enregistrez à nouveau. » / « disque distant plein ».
  - `NoSpace` garde son sens actuel (superposition en mémoire).

- [ ] **Step 1 : tests.**
  - `write_faults.rs::disk_full_is_reported_as_disk_full` : remplir le tmpfs de 64 MiB ; l'écriture qui échoue renvoie `ErrorKind::DiskFull`, et le `WriteFailed` publié porte `DiskFull`.
  - `write_faults.rs::io_failure_without_statvfs_stays_io` : serveur lancé avec `start_with_sftp_flags` sans `statvfs@openssh.com` ; même remplissage, l'erreur reste `Io`.
  - Unit test dans `error.rs` : les traductions de `DiskFull`.
- [ ] **Step 2 : lancer** `cargo test -p engine --test write_faults disk_full` : FAIL.
- [ ] **Step 3 : implémenter** `async fn classify_write_error(&self, e: Error, write_len: u32) -> Error` dans `fs/io.rs`.
  - Sur `Error::Io` seulement : `statfs()`.
  - Si `free < u64::from(write_len)`, renvoyer `DiskFull`, sinon l'erreur d'origine.
  - `Unsupported` ou toute autre erreur de `statfs` laisse l'erreur d'origine.
  - Appelée aux trois points qui publient sur `write_errors`, avant publication.
  - Commentaire `ponytail:` : `statvfs` porte sur la racine du montage ; un sous-dossier sur un autre système de fichiers n'est pas distingué.
- [ ] **Step 4 : relancer** les tests de l'étape 1 et `cargo test -p engine --lib` : PASS.
- [ ] **Step 5 : commit** `fix(engine): report a full remote disk as DiskFull`

## Fiabilité et finitions : app

### Task 6 : instance unique, erreurs distinctes et test instable

**Files:**
- Modify: `crates/app/src/instance.rs`, `crates/app/src/ui/app.rs` (`run`, bloc 1)

**Interfaces:**
- Produces : `instance::acquire(dir) -> io::Result<Option<(File, Option<TcpListener>)>>`.
  - Le bind et l'écriture de `app.port` deviennent non fatals : un échec est journalisé en `warn` et donne `None`. La seconde instance perd seulement le réveil.
  - `run` appelle `serve` seulement si un listener existe, et garde le message « cannot lock » pour les seules erreurs d'ouverture et de verrou.

- [ ] **Step 1 : cause du test instable.**
  - Reproduire : `for i in $(seq 50); do cargo test -p amarre --lib instance -- --test-threads=8 || break; done`.
  - Trouver la cause racine (skill `systematic-debugging`) et l'écrire dans le rapport.
  - Si 50 runs passent, relancer en parallèle avec `cargo test -p amarre --lib` complet ; si ça passe toujours, consigner « non reproduit en 50 runs », sans changement spéculatif.
- [ ] **Step 2 : test** `wake_setup_failure_is_not_fatal`. Un `app.port` remplacé par un dossier (écriture impossible) : `acquire` renvoie `Some((_, None))`, et le verrou tient (un second `acquire` renvoie `None`).
- [ ] **Step 3 : lancer** `cargo test -p amarre --lib instance` : FAIL.
- [ ] **Step 4 : implémenter** l'interface, plus la correction de l'étape 1 si une cause a été trouvée.
- [ ] **Step 5 : relancer** `cargo test -p amarre --lib instance` : PASS.
- [ ] **Step 6 : commit** `fix(app): keep the instance lock when the wake listener fails`

### Task 7 : cycle de vie des montages dans `AppState`

**Files:**
- Modify: `crates/app/src/ui/state.rs`, `crates/app/src/ui/app.rs` (`auto_mount`), `docs/ui-checklist.md` (lignes 121 et 221 : retry)
- Test: tests de `ui/state.rs`

**Interfaces:**
- Produces, dans `AppState` :
  - `cleaning: HashSet<PathBuf>` : `Effect::Orphaned { path }` passe par `cx.background_spawn` au lieu de `std::thread::spawn`. `mount(id)` d'un profil dont le point canonicalisé est dans `cleaning` est différé (`after_cleanup: Vec<Uuid>`) et relancé à la fin du nettoyage.
  - `retry: HashMap<Uuid, (usize, Task<()>)>` : armé seulement par `auto_mount` au lancement. Un `Failed { Unreachable }` d'un profil armé programme un nouveau `mount` après `AUTO_MOUNT_RETRIES[n]`. Le retry est retiré :
    - par toute action utilisateur sur ce profil (`mount`, `unmount`, `save`, `delete`) ;
    - par un `Mounted` ;
    - par une erreur d'un autre type ;
    - par `quit`.
  - `Effect::ConfirmForce` et `UnmountRefused` sont ignorés quand `quitting`.

- [ ] **Step 1 : tests**, avec `Fixture` et `fake_start` :
  - `remount_waits_for_orphan_cleanup` : après `Effect::Orphaned`, un `mount` ne lance aucun worker avant la fin du nettoyage, puis en lance un.
  - `auto_mount_retries_unreachable_only` :
    - `Unreachable`, puis un nouveau worker après 5 s (horloge de test GPUI `cx.executor().advance_clock`) ;
    - `AuthRejected` : aucun nouveau worker ;
    - au plus 4 retries.
  - `user_action_cancels_retry` : `unmount(id)` pendant l'attente, puis plus aucun worker.
  - `quit_ignores_late_confirm_force` : `quit`, puis `Event::UnmountFailed` : ni `confirm_force` ni `ShowWindow`.
- [ ] **Step 2 : lancer** `cargo test -p amarre --lib ui::state` : FAIL.
- [ ] **Step 3 : implémenter** l'interface.
- [ ] **Step 4 : relancer** `cargo test -p amarre --lib ui::state` et `cargo test -p amarre --test supervisor` : PASS.
- [ ] **Step 5 : commit** `fix(app): gate remounts on orphan cleanup and retry auto-mount`

### Task 8 : formulaire (modifications non enregistrées, chemins Windows)

**Files:**
- Modify:
  - `crates/app/src/ui/detail.rs`, `crates/app/src/ui/profile_form.rs`, `crates/app/src/ui/sidebar.rs`, `crates/app/src/ui/prompts.rs` (dialogue) ;
  - `crates/app/src/form.rs` (`expand`), `crates/app/src/import.rs` (`to_profiles`) ;
  - spec §6 « Confirmations » (ajout « quitter un profil modifié sans l'enregistrer ») ;
  - `docs/ui-checklist.md` ligne 190 (« Choisir une lettre » : visible seulement en passant un profil dossier en lettre).
- Test: tests de `detail.rs`, `profile_form.rs`, `form.rs`, `import.rs`

**Interfaces:**
- Produces :
  - `ProfileForm::dirty(&self, cx) -> bool` devient public. Il compare les champs bruts du brouillon à ceux du profil enregistré, ou à un brouillon neuf : vrai même si le brouillon est invalide.
  - Tout changement du profil affiché passe par `Detail::request_show(target: Option<Uuid>, window, cx)` : clic ou flèches dans la barre latérale, `⌘N`, clic sur une notification. Si `dirty`, le dialogue `prompts::open_discard` s'ouvre :
    - titre `prompt.discard_title` : « Unsaved changes » / « Modifications non enregistrées » ;
    - corps `prompt.discard_body` : « Your changes to %{name} will be lost. » / « Les modifications de %{name} seront perdues. » ;
    - boutons `cautious()` : Annuler par défaut, puis « Discard changes » / « Abandonner les modifications ».
    - Annuler laisse la sélection et le brouillon intacts ; Abandonner sélectionne la cible.
  - `form::normalize(path: PathBuf) -> PathBuf` reconstruit le chemin depuis `components()` : séparateurs natifs sous Windows, identité sous Unix. Il est appliqué par `expand` et par `import::to_profiles`.
  - `form.error.mount_relative` prend un argument `%{example}`, fourni par l'appelant : `~/Mounts/server` (macOS) ou `~\Mounts\server` (Windows). En `fr` : `serveur`.

- [ ] **Step 1 : tests.**
  - `dirty_switch_cancel_keeps_draft` : modifier le nom, cliquer un autre profil, Annuler. Sélection inchangée, nom modifié conservé.
  - `dirty_switch_discard_selects` : même chose avec Abandonner. Cible affichée, brouillon perdu.
  - `invalid_edit_counts_as_dirty` : port `abc`, changement de sélection, le dialogue s'ouvre.
  - `clean_switch_asks_nothing` : aucun dialogue.
  - `normalize_uses_native_separators` (`cfg(windows)`) : `C:\Users\dev\.ssh/key` donne `C:\Users\dev\.ssh\key`.
  - `import_key_path_is_normalized` (`cfg(windows)`).
  - `mount_relative_example_matches_os`.
- [ ] **Step 2 : lancer** `cargo test -p amarre --lib ui::detail ui::profile_form form import` : FAIL.
- [ ] **Step 3 : implémenter** l'interface.
- [ ] **Step 4 : relancer** les mêmes commandes : PASS.
- [ ] **Step 5 : checklist.** Ajouter à « Gate 3 » : Entrée sur le dialogue d'abandon garde le brouillon ; flèches ↑/↓ avec un brouillon modifié.
- [ ] **Step 6 : commit** `fix(app): ask before discarding profile edits; normalize Windows paths`

### Task 9 : finitions de l'interface

**Files:**
- Modify:
  - `crates/app/src/ui/prompts.rs` (focus du dialogue d'hôte inconnu ; pied de `cautious()`) ;
  - `crates/app/src/ui/import_dialog.rs` (retirer `.autohide(false)` de l'avertissement) ;
  - `crates/app/src/ui/settings.rs` (changement de langue) ;
  - `crates/app/src/ui/window.rs` (réduction des animations relue à l'activation) ;
  - `crates/app/src/ui/status.rs` (glyphe) ;
  - `crates/app/src/ui/sidebar.rs` (engrenage) ;
  - spec §6, « L'anneau qui tourne est la seule animation » : ajouter la limite connue du toast.
- Test: tests des fichiers modifiés

**Interfaces:**
- Produces :
  - **Dialogue d'hôte inconnu.** Le focus initial est sur « Faire confiance », le bouton qu'active Entrée. L'anneau de focus et l'action d'Entrée coïncident.
  - **`cautious()`.** Annuler est un `Button` simple dont `on_click` ferme le dialogue et appelle le rappel d'annulation, à la place de `DialogClose`, qui s'étire. Les deux boutons ont leur largeur naturelle.
  - **Changement de langue.** `window.clear_notifications(cx)` pour chaque fenêtre : aucun toast ne garde l'ancienne langue.
  - **Réduction des animations.** `gpui_base::apply_system_reduce_motion(cx)` à chaque activation de la fenêtre principale (`observe_window_activation`).
  - **Glyphe.** `Shape::Spinner.glyph()` devient `◐` (U+25D0).
  - **Engrenage.** Le pied de la barre latérale place l'engrenage à droite même quand la liste est vide (`justify_end` quand `empty`).
  - **Non-objectifs, consignés dans la checklist avec leur raison :**
    - l'animation d'entrée des toasts sous « réduire les animations » : elle est codée dans `gpui-component` sans test de `reduce_motion`, et le dépôt ne forke pas ;
    - les raccourcis du tray affichés `⌘&` en AZERTY : macOS montre la touche physique de la disposition courante, et le raccourci reste celui de la touche « 1 ».

- [ ] **Step 1 : tests.**
  - `unknown_host_enter_trusts_and_focus_is_on_trust`.
  - `cautious_buttons_keep_natural_width` : les largeurs mesurées par `debug_bounds` diffèrent de la largeur du pied.
  - `language_switch_clears_toasts`.
  - `status_text_and_shape` mis à jour pour `◐`.
  - `empty_sidebar_gear_is_right_aligned` (`debug_bounds`).
- [ ] **Step 2 : lancer** `cargo test -p amarre --lib ui::` : FAIL sur les nouveaux tests.
- [ ] **Step 3 : implémenter.**
- [ ] **Step 4 : relancer** `cargo test -p amarre --lib ui::` : PASS.
- [ ] **Step 5 : checklist.** Ajouter à « Gate 3 » : activer « Réduire les animations » pendant que l'app tourne, puis l'anneau est statique à la réactivation ; le toast « hôtes non importés » disparaît seul.
- [ ] **Step 6 : commit** `fix(app): polish dialogs, toasts, tray glyph and sidebar footer`

## Jalon 6 : distribution

### Task 10 : politique et liste complète des licences

**Files:**
- Create: `deny.toml`, `about.toml`, `about.hbs`, `crates/app/assets/THIRD-PARTY-LICENSES.txt` (généré)
- Delete: `crates/app/assets/notices/` (13 fichiers)
- Modify:
  - `crates/app/src/ui/about.rs` ;
  - `.github/workflows/ci.yml`, job `linux` ;
  - `crates/app/locales/*.toml` (`about.notices` : « Third-party licences » / « Licences tierces ») ;
  - spec §6 « À propos » et §10 (la liste complète est livrée) ;
  - `CONTRIBUTING.md` (régénérer la liste).

**Interfaces:**
- Produces :
  - `deny.toml` `[licenses] allow` : la liste de `docs/spikes.md` (§ licences, ligne 183), plus ce que l'arbre `--features updater` ajoute. Toute nouvelle licence demande l'accord du contrôleur. `[licenses.private] ignore = true`.
  - `about.toml` :
    - `targets = ["aarch64-apple-darwin", "x86_64-apple-darwin", "x86_64-pc-windows-msvc"]` : une seule liste, l'union des trois cibles ;
    - `ignore-build-dependencies = true`, `ignore-dev-dependencies = true` ;
    - `accepted` = la liste de `deny.toml`.
  - Commande de génération, la même en local et en CI : `cargo about generate --workspace --all-features --locked -c about.toml about.hbs -o crates/app/assets/THIRD-PARTY-LICENSES.txt`. Le gabarit donne du texte brut : pour chaque licence, la liste des crates (nom et version), puis le texte une fois.
  - `about.rs` :
    - `const THIRD_PARTY: &str = include_str!("../../assets/THIRD-PARTY-LICENSES.txt")` remplace `NOTICES` ;
    - rendu en `uniform_list` (une ligne par entrée, mono `text_xs`, sans retour à la ligne, défilement horizontal pour les lignes longues) ;
    - le dialogue fait 640 px de large ;
    - le bloc WinFsp reste en tête sous Windows.

- [ ] **Step 1 : générer** la liste et lancer `cargo deny check licenses` : PASS. Une licence refusée se remonte au contrôleur avant de toucher `allow`.
- [ ] **Step 2 : test** `about::tests::third_party_list_covers_bsd_notices`. Chacun des anciens crates BSD-3-Clause (`curve25519-dalek`, `nfs3_server`, `sha1_smol`, `tiny-skia`, etc.) apparaît dans `THIRD_PARTY`.
- [ ] **Step 3 : implémenter** `about.rs`, puis supprimer `assets/notices/`.
- [ ] **Step 4 : CI.** Le job `linux` installe `cargo-about@0.9.3` et `cargo-deny@0.22.3` (`taiki-e/install-action@v2`), puis lance la commande de génération suivie de `git diff --exit-code crates/app/assets/THIRD-PARTY-LICENSES.txt`, et `cargo deny check licenses`.
- [ ] **Step 5 : vérifier** `cargo test -p amarre --lib about` : PASS.
- [ ] **Step 6 : checklist.** Ajouter à « Gate 3 » : la liste défile sans retours à la ligne irréguliers, en clair et en sombre.
- [ ] **Step 7 : commit** `feat(app): ship the full third-party licence list`

### Task 11 : icône et ressources Windows

**Files:**
- Create: `crates/app/icons/icon.svg` (source), `crates/app/icons/{32x32,128x128,256x256,512x512,1024x1024}.png`, `crates/app/icons/icon.ico`
- Modify: `crates/app/build.rs`, `crates/app/Cargo.toml` (`[target.'cfg(windows)'.build-dependencies] winresource = "=0.1.34"`)

**Interfaces:**
- Produces :
  - **Icône.** Tuile carrée arrondie, fond plein de l'accent `rgb(59,130,246)` (la couleur du tray Windows), avec l'anneau du tray en blanc, aux proportions de `tray.rs` (`RING_OUTER`, `RING_INNER`), sans pastille. Les PNG sont rendus depuis le SVG (Quick Look `qlmanage -t -s 1024`, puis `sips -z`). L'`.ico` (16, 32, 48, 256) est produit une seule fois, par exemple avec `uvx --with pillow python -c …`. Seuls les fichiers rendus sont commités, pas de script.
  - **`build.rs` sous Windows.** `winresource::WindowsResource::new()`, avec :
    - `set_icon("icons/icon.ico")` ;
    - `FileDescription = "Amarre"`, `ProductName = "Amarre"` ;
    - `CompanyName` absent ;
    - `LegalCopyright = "MIT OR Apache-2.0"` ;
    - la version de `CARGO_PKG_VERSION`.

- [ ] **Step 1 : dessiner** l'icône et montrer le rendu 1024 px à l'utilisateur. **Son accord est requis avant de committer.**
- [ ] **Step 2 : `build.rs`.** Vérifier : le job CI `windows` compile ; `(Get-Item target\release\amarre.exe).VersionInfo.FileDescription` vaut `Amarre`, dans une étape CI temporaire ou sur la VM.
- [ ] **Step 3 : checklist.** Ajouter à « Gate 3 » : le tray apparaît sous le nom « Amarre » dans Paramètres > Barre des tâches ; l'exe a son icône.
- [ ] **Step 4 : commit** `feat(app): add the app icon and Windows version resource`

### Task 12 : paquet macOS (app et DMG)

**Files:**
- Create: `crates/app/macos/Info.plist` (clés fusionnées)
- Delete: `scripts/macos-dev-bundle.sh`
- Modify:
  - `crates/app/Cargo.toml` (`[package.metadata.packager]`) ;
  - `CONTRIBUTING.md` et `docs/ui-checklist.md` : le bundle de dev se construit avec `cargo packager`, plus avec le script ;
  - `docs/spikes.md` : référence au script ;
  - `.gitignore` (`/dist`).

**Interfaces:**
- Produces, dans `[package.metadata.packager]` :
  - `product-name = "Amarre"`, `identifier = "io.github.greite.amarre"`, `out-dir = "../../dist"` ;
  - `binaries = [{ path = "amarre", main = true }]` ;
  - `icons = ["icons/*.png"]` ;
  - `resources = ["../../LICENSE-MIT", "../../LICENSE-APACHE", "assets/THIRD-PARTY-LICENSES.txt"]` ;
  - `[package.metadata.packager.macos]` :
    - `signing-identity = "Developer ID Application"` ;
    - `info-plist-path = "macos/Info.plist"` ;
    - `minimum-system-version` = la cible de déploiement de la build de release (`MACOSX_DEPLOYMENT_TARGET` du job, 13.0, sauf si `gpui-pre` exige plus) ;
    - pas de `background-app` : la politique d'activation reste gérée à l'exécution, comme au gate 2 ;
  - `[package.metadata.packager.dmg]` : valeurs par défaut.
- `macos/Info.plist` contient `CFBundleDevelopmentRegion = en`, `CFBundleLocalizations = [en, fr]` et `NSHumanReadableCopyright = "MIT OR Apache-2.0"`.
- Bundle de dev : `cargo build -p amarre && cargo packager -p amarre -f app --binaries-dir target/debug`. Avec un certificat Developer ID dans le trousseau, la signature est réelle ; sinon il faut retirer temporairement l'identité, ce que documente CONTRIBUTING.

- [ ] **Step 1 : construire en local** (arm64), sans identifiants de notarisation. Vérifier :
  - `plutil -p dist/Amarre.app/Contents/Info.plist` contient `CFBundleLocalizations` ;
  - `open dist/Amarre.app` lance l'app ;
  - les notifications fonctionnent comme avec l'ancien bundle ; les entrées de checklist qui citaient le script sont réécrites.
- [ ] **Step 2 : checklist.** Ajouter à « Gate 3 » : le sélecteur de fichiers (NSOpenPanel) est en français quand l'app est en français et le système aussi.
- [ ] **Step 3 : commit** `build(app): package the macOS app and DMG with cargo-packager`

### Task 13 : installeur Windows (NSIS et WinFsp)

**Files:**
- Create: `crates/app/windows/winfsp.nsh` (section de préinstallation)
- Modify:
  - `crates/app/Cargo.toml` (`[package.metadata.packager.nsis]`) ;
  - `.github/workflows/ci.yml` (job `windows` : `choco install winfsp --version 2.2.26323 -y`) ;
  - `.gitignore` (`crates/app/windows/*.msi`) ;
  - `README.md` (mention WinFsp et lien dans la section Windows).

**Interfaces:**
- Produces, dans `[package.metadata.packager.nsis]` :
  - `install-mode = "currentUser"` : pas d'UAC pour l'app ni pour ses mises à jour ;
  - `preinstall-section` : contenu de `windows/winfsp.nsh` ;
  - `resources` reste celle de la Task 12.
- `winfsp.nsh` :
  1. lire `HKLM\SOFTWARE\WOW6432Node\WinFsp` `InstallDir` (vue 32 bits explicite) ;
  2. si la valeur existe, ne rien faire ;
  3. sinon, extraire `windows/winfsp-2.2.26323.msi` dans `$PLUGINSDIR` et lancer `ExecShellWait "runas" "msiexec.exe" '/i "$PLUGINSDIR\winfsp-2.2.26323.msi" /qb /norestart'` ;
  4. relire la clé : absente, une `MessageBox` (texte en anglais et en français, via les chaînes de langue NSIS) dit que WinFsp n'est pas installé et que l'app affichera le lien d'installation ; l'installation de l'app continue.
- Le MSI n'est jamais commité. La CI, ou le contrôleur en local, le télécharge à l'URL fixée, vérifie le sha256 fixé, puis le dépose dans `crates/app/windows/`. Une empreinte différente fait échouer la construction.

- [ ] **Step 1 : vérifier `winfsp-ffi` contre WinFsp 2.2.** Pousser avec le pin choco, puis vérifier que le job `windows` passe (`winfsp_mount`, `e2e_mount`).
- [ ] **Step 2 : construire l'installeur** en CI (job temporaire ou `workflow_dispatch` de la Task 15). Artefact : `Amarre_<version>_x64-setup.exe`.
- [ ] **Step 3 : checklist.** Ajouter à « Gate 3 » (VM sans WinFsp, puis avec) :
  - **WinFsp absent :** UAC unique pour WinFsp, l'app est installée et monte.
  - **WinFsp présent :** aucune UAC.
  - **SmartScreen :** avertissement attendu (non signé).
  - **Désinstallation :** propre ; la valeur Run reste, limite connue consignée.
- [ ] **Step 4 : commit** `build(app): NSIS installer chaining the WinFsp 2.2 MSI`

### Task 14 : updater

**Files:**
- Create: `crates/app/src/update.rs`
- Modify:
  - `crates/app/Cargo.toml` : `[features] updater = ["dep:cargo-packager-updater"]`, dépendance optionnelle sous `cfg(any(target_os = "macos", windows))` ;
  - `crates/app/src/ui/state.rs`, `crates/app/src/ui/tray.rs`, `crates/app/src/ui/prompts.rs`, `crates/app/src/ui/app.rs` ;
  - `README.md` : vérification quotidienne, une requête HTTPS vers GitHub ;
  - spec §10 : feature `updater`, ordre téléchargement puis démontage puis installation, relance macOS.
- Test: tests de `update.rs` et de `ui/state.rs`

**Interfaces:**
- Produces (`update.rs`, `#[cfg(feature = "updater")]` pour l'appel réseau, logique pure toujours compilée) :
  - `pub const UPDATE_PUBKEY: &str` : clé publique minisign. L'utilisateur la génère avec `cargo packager signer generate` et pose la clé privée en secret ; elle est publique.
  - `pub struct Available { pub version: String, update: Update }`.
  - `pub fn check() -> Result<Option<Available>, String>` : bloquant, `UpdaterBuilder::new(CARGO_PKG_VERSION, Config { endpoints: [UPDATE_ENDPOINT], pubkey: UPDATE_PUBKEY, windows: Passive })`.
  - `pub fn download(a: &Available) -> Result<Vec<u8>, String>` : le crate vérifie la signature.
  - `pub fn install(a: Available, bytes: Vec<u8>) -> Result<(), String>`. Sous Windows, il ne revient pas : l'installeur est lancé et le processus sort.
  - `pub fn relaunch_command(bundle: &Path, pid: u32) -> std::process::Command` (macOS) : `/bin/sh -c 'while kill -0 <pid> 2>/dev/null; do sleep 0.2; done; open "<bundle>"'`, détaché. Le bundle est l'ancêtre `*.app` de `current_exe()`.
- Produces (`AppState`) :
  - `update: Option<Available>`, renseigné par une tâche lancée dans `run`, après `UPDATE_FIRST_CHECK` puis toutes les `UPDATE_EVERY`, par `cx.background_spawn(check)`. Une erreur est journalisée en `info` et laisse l'état inchangé.
  - Une build sans la feature, ou un exécutable hors d'un `.app` sous macOS, ne vérifie jamais.
  - Tray : entrée `tray.update` « Update to %{version}… » / « Mettre à jour vers %{version}… », au-dessus de « Quitter », seulement si `update` est renseigné.
  - `AppState::install_update(cx)`, après le dialogue `prompts::open_update` :
    - textes : `prompt.update_title`, et `prompt.update_body` « All volumes will be unmounted and Amarre will restart. » / « Tous les volumes seront démontés et Amarre redémarrera. » ;
    - boutons : Annuler, « Install » / « Installer ».
    - Déroulé :
      1. `download` en arrière-plan ; un échec donne un toast d'erreur, et rien n'est démonté ;
      2. la séquence de `quit` (stdin fermés, attente bornée à `QUIT_GRACE`, kill des survivants), sans quitter l'app ;
      3. `install`, en arrière-plan ;
      4. sous macOS, `relaunch_command` puis `cx.quit()`. Un échec d'`install` donne un toast d'erreur, et l'app reste ouverte, sans montage.
  - Pour les tests, `AppState` reçoit les fonctions `download` et `install` par un champ `updater: Rc<dyn Updater>` (trait à deux méthodes) : `cfg(test)` y injecte un faux, la build réelle le module `update`. C'est le seul trait ajouté, imposé par le test de la Review Focus 1.

- [ ] **Step 1 : tests.**
  - `download_failure_keeps_mounts` : un faux `download` en erreur ; les workers ne reçoivent aucun Unmount, et un toast d'erreur est poussé.
  - `install_waits_for_workers` : le faux `install` est appelé seulement après la sortie de tous les workers (`fake_start`).
  - `relaunch_command_waits_for_pid` : arguments de la commande.
  - `tray_shows_update_only_when_available`.
- [ ] **Step 2 : lancer** `cargo test -p amarre --lib update ui::state ui::tray` : FAIL.
- [ ] **Step 3 : implémenter.** La clé publique vient de l'utilisateur : le contrôleur la demande avant cette étape.
- [ ] **Step 4 : relancer** les tests, puis `cargo clippy -p amarre --all-targets --features updater -- -D warnings` : PASS. `cargo deny check licenses` avec la feature : PASS, ou remontée au contrôleur.
- [ ] **Step 5 : commit** `feat(app): signed auto-update from GitHub Releases`

### Task 15 : CI de release

**Files:**
- Create: `.github/workflows/release.yml`
- Modify:
  - `CONTRIBUTING.md` : procédure de release, secrets, `workflow_dispatch` à blanc ;
  - `AGENTS.md` : statut ;
  - `.github/workflows/ci.yml` : retirer `app-windows`, remplacé par `release.yml`.

**Interfaces:**
- Produces, `release.yml` :
  - Déclencheurs : `push: tags: ['v*']` et `workflow_dispatch`. Le dispatch construit, signe et notarise sans publier.
  - Permissions : `contents: write` pour `publish` seulement, `read` ailleurs.
  - **`version`** : échoue si le tag ≠ `v` + `cargo metadata` de `amarre` (sauté en dispatch).
  - **`macos`**, matrice `{ runner: macos-26, arch: aarch64 }` et `{ runner: macos-26-intel, arch: x86_64 }` :
    1. installer `cargo-packager@0.11.8` (`taiki-e/install-action` ou `cargo install --locked`) ;
    2. `cargo build --release -p amarre --features updater` ;
    3. écrire `APPLE_API_KEY_P8` dans `$RUNNER_TEMP/AuthKey.p8` et exporter `APPLE_API_KEY_PATH` ;
    4. `cargo packager -p amarre --release -f app,dmg`, avec `APPLE_CERTIFICATE*`, `APPLE_API_*` et `CARGO_PACKAGER_SIGN_PRIVATE_KEY*` ;
    5. notariser et agrafer le DMG : `xcrun notarytool submit <dmg> --wait` avec la clé API, puis `xcrun stapler staple <dmg>` ;
    6. **Verify notarization** : `xcrun stapler validate` de l'app et du DMG, `spctl --assess --type execute -vv dist/Amarre.app`, `spctl --assess --type open --context context:primary-signature -vv <dmg>`. Tout refus fait échouer le job ;
    7. artefacts : le `.dmg`, `Amarre.app.tar.gz` et son `.sig`, renommés avec l'arch.
  - **`windows`** (`windows-latest`) :
    1. télécharger le MSI WinFsp et vérifier son sha256 fixé ;
    2. `cargo build --release -p amarre --features updater` ;
    3. `cargo packager -p amarre --release -f nsis` ;
    4. artefacts : `*-setup.exe` et son `.sig`.
  - **`publish`** (tag seulement), qui dépend des trois jobs :
    1. assembler `latest.json` avec `jq` : `version` sans le `v`, `notes` = message du tag annoté, `pub_date` en RFC 3339, et `platforms` `macos-aarch64`, `macos-x86_64` (`format: app`), `windows-x86_64` (`format: nsis`). Chaque entrée porte `url` (`https://github.com/Greite/amarre/releases/download/<tag>/<fichier>`) et `signature` (le contenu du `.sig`) ;
    2. `gh release create <tag> --draft --verify-tag --notes-from-tag`, avec tous les artefacts et `latest.json`.
  - Un brouillon n'est pas vu par `releases/latest`. L'utilisateur publie à la main, après la Task 16.

- [ ] **Step 1 : secrets.** L'utilisateur pose les secrets de la liste globale ; le contrôleur lui fournit la liste et les commandes (`base64 -i cert.p12 | pbcopy`, création de la clé API App Store Connect, `cargo packager signer generate`).
- [ ] **Step 2 : run à blanc.** Le contrôleur pousse, puis lance `workflow_dispatch` avec l'accord de l'utilisateur. Les jobs `macos` (×2) et `windows` sont verts, y compris « Verify notarization ». Consigner l'URL du run.
- [ ] **Step 3 : commit** `ci: build, sign, notarize and draft releases from CalVer tags`

### Task 16 : gate 3 et première release

**Files:**
- Modify:
  - `docs/ui-checklist.md` : résultats de « Gate 3 », plus une nouvelle tentative des cases restées décochées au gate 2 (31, 117, 119, 121, 124, 183, 187, 218, 229) quand l'installation réelle le permet ;
  - `crates/app/Cargo.toml` : version CalVer du mois ;
  - `README.md` : section Installation.

- [ ] **Step 1 : version.** Passer `crates/app/Cargo.toml` à `AAAA.M.0`, le mois courant. Commit `chore: release <version>`.
- [ ] **Step 2 : tag.** Avec l'accord de l'utilisateur, le contrôleur crée le tag annoté `v<version>` (message = notes de version, en anglais) et le pousse. `release.yml` produit le brouillon.
- [ ] **Step 3 : gate 3.** L'utilisateur déroule la section sur le DMG arm64 (son Mac), sur le DMG x86_64 (si un Mac Intel est disponible, sinon N/A avec la raison) et sur l'installeur Windows (VM). Sont compris :
  - première ouverture sans alerte Gatekeeper ;
  - lancement à l'ouverture de session sur le vrai HOME (case 119) ;
  - l'objectif de performance noté à la Task 3.
- [ ] **Step 4 : publier.** L'utilisateur publie le brouillon. `https://github.com/Greite/amarre/releases/latest/download/latest.json` répond 200.
- [ ] **Step 5 : test de l'updater.** Avec l'accord de l'utilisateur :
  1. publier une seconde release `AAAA.M.1` (correctif ou documentation) ;
  2. sur les installations de la première, l'entrée « Mettre à jour vers … » apparaît (relancer l'app pour ne pas attendre 60 s) ;
  3. l'installation démonte, installe et relance ;
  4. la version affichée dans « À propos » est la nouvelle.
  Consigner le résultat dans la checklist.
- [ ] **Step 6 : commit** `docs: record gate 3 results`

---

## Couverture de la spec

| Exigence | Tâche |
|---|---|
| §1 objectifs mesurables, §9 banc | 1, 2, 3 |
| §2 chemin asynchrone de WinFsp (si profilage) | 3 (décision) |
| §3 keepalive, 3 absences → `Reconnecting` | 4 |
| §4 Cache Manager « étudié au jalon 5 » | 3 |
| §6 confirmations, état lisible, réduction des animations, « À propos » | 8, 9, 10 |
| §8 cause exacte des erreurs | 5 |
| §10 licences, DMG ×2, signature, notarisation, NSIS + WinFsp, updater, CI de release, CalVer | 10 à 16 |
| §10 risque `cargo-packager` (jalon 6) | réévalué le 2026-12-08 : 0.11.8, dépôt actif ; updater 0.2.3 épinglé avec le packager publié |
| Gate 2, cases non vérifiées | 16 |
| Hors plan | MKDIR 0755 (`nfs3_server` #214/#215, non publié) ; signature Authenticode ; FSKit ; Linux |
