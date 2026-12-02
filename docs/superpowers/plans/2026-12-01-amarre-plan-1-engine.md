# Amarre : plan 1, moteur et montage sans UI (jalons 1 à 3)

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Livrer le binaire `amarre`, dont le mode worker (`--mount` / `--test`, piloté en JSON lines sur stdin/stdout) monte un dossier SFTP sur macOS (NFSv3 local) et sur Windows (WinFsp), avec caches, écritures acquittées et reconnexion.

**Architecture:** Workspace Cargo avec `crates/engine` (lib : SSH, `RemoteFs`, adaptateurs NFS/WinFsp, worker), `crates/winfsp-ffi` (lib : liaisons FFI écrites à la main pour l'API C de WinFsp, contenu Windows seulement) et `crates/app` (bin : pour l'instant, uniquement l'aiguillage vers le worker ; l'UI GPUI arrive au plan 2). Le serveur NFSv3 est la crate `nfs3_server`, utilisée telle quelle. Les tests d'intégration tournent contre un vrai OpenSSH en Docker (Linux), les tests E2E contre le sshd local des runners macOS et Windows.

**Tech Stack:** Rust 1.97 (édition 2024), tokio, russh 0.65, russh-sftp 4.0 (feature `raw-string`), nfs3_server 0.11.1 (nfs3_client 0.9 pour les tests), WinFsp 2.1 par liaisons maison (`windows-sys` 0.101), ssh2-config 0.9, serde/serde_json, thiserror 2, tracing.

**Spec:** `docs/superpowers/specs/2026-12-01-amarre-design.md`

**Suite :** le plan 2 (jalon 4, app GPUI) et le plan 3 (jalons 5 et 6, performance et distribution) seront écrits à la fin de ce plan, à partir des résultats des spikes et des interfaces réellement livrées.

## Global Constraints

- Toolchain `1.97` fixée par `rust-toolchain.toml`, `edition = "2024"`, licence `MIT OR Apache-2.0` sur chaque crate.
- Dépendances : `russh = "0.65"`, `russh-sftp = { version = "4.0", features = ["raw-string"] }`, `nfs3_server = "0.11.1"` (BSD-3-Clause, cible Unix), `nfs3_client = { version = "0.9", features = ["tokio"] }` (dev-dependency), `windows-sys = "0.101"` (MIT OR Apache-2.0, cible Windows uniquement, dans `winfsp-ffi` et `engine` ; features listées aux Tasks 19 et 20), `ssh2-config = "0.9"`, `tokio = { version = "1", features = ["full"] }`, `serde`/`serde_json`, `thiserror = "2"`, `tracing`. Autorisées en plus : `uuid` (Task 6), `dirs` (Task 7), `futures` et `bytes` (Task 14), `libc` (`getuid`, Task 16), `tracing-appender` (Task 21) ; en dev-dependencies `sha2` et `tempfile` ; `objc2-net-fs` seulement si le plan B de la Task 2 est retenu. Pas de crate d'aléa : le `generation` NFS est `SystemTime::now()` en nanosecondes, tronqué en `u64`. Aucune autre dépendance sans justification dans le message de commit.
- WinFsp n'est pas une dépendance Cargo. Les crates `winfsp` et `winfsp-sys` sont interdites dans `crates/` : elles sont sous GPL-3.0 sans exception, Amarre est `MIT OR Apache-2.0`. La crate du workspace `winfsp-ffi` (Task 19) déclare elle-même la partie de l'API C de WinFsp 2.1 dont l'adaptateur a besoin et charge `winfsp-x64.dll` à l'exécution (`LoadLibraryW` + `GetProcAddress`). Ni bibliothèque d'import, ni `/DELAYLOAD`, ni `build.rs`, ni WinFsp installé sur la machine de build.
- Valeurs fixées par la spec, à reprendre telles quelles dans `engine::config` (Tasks 8 et 9), et nulle part ailleurs en littéral :
  - TTL du cache d'attributs, du cache de listings et du cache négatif : **5 s** ;
  - cache de handles : **256 entrées**, fermeture après **5 s** d'inactivité ;
  - read-ahead : de **128 KiB** à **8 MiB** ;
  - taille d'une requête SFTP : `limits@openssh.com` si disponible, sinon **32 KiB** ;
  - canaux : **1** métadonnées + **3** données ; fenêtre SSH **16 MiB** (`TransportConfig`, Task 8) ;
  - keepalive **15 s**, coupure après **3** réponses manquées (`TransportConfig`, Task 8) ;
  - reconnexion : attente des opérations jusqu'à **30 s**, **5** tentatives au maximum.
- Valeurs propres au plan, dans `engine::config` (Task 9) : délai d'une requête SFTP `request_timeout = 30 s`, backoff de reconnexion `backoff_base = 1 s` doublé à chaque tentative, plafonné à `backoff_max = 16 s`. Ajoutée à la Task 20 : `WINFSP_DISPATCHER_THREADS: u32 = 16`, nombre de threads du dispatcher WinFsp (le maximum par défaut de WinFsp), avec un commentaire `// ponytail:` : callbacks synchrones ; le chemin asynchrone de WinFsp (`STATUS_PENDING` puis `FspFileSystemSendResponse`) seulement si le profilage du plan 3 montre des threads du dispatcher saturés.
- macOS : `mount_nfs -o vers=3,tcp,port=P,mountport=P,locallocks,soft,intr,timeo=400,retrans=2,rsize=1048576,wsize=1048576,acregmax=5,acdirmax=5 localhost:/<export> <point>`, avec `<export>` = les 8 premiers caractères de l'id du profil. Options de verrou décidées par le spike de la Task 2 (`docs/spikes.md`, « Montage NFS macOS ») : `locallocks` seul, la seule variante où `flock`/`lockf` ne finit pas en `ENOTSUP`. Point de montage par défaut `~/Mounts/<nom du profil>`.
- Windows : `FileInfoTimeout = 5000` ms (Cache Manager inactif à cette valeur, mesuré au spike de la Task 3), drapeaux `CaseSensitiveSearch` et `FlushAndPurgeOnCleanup`. Lettre par défaut : la première libre en descendant depuis `Z:`.
- Écritures (spec §3 et §4) : un appel d'écriture ne répond qu'après **tous** les acquittements SFTP. Un `WRITE` NFS demandé en `DATA_SYNC`/`FILE_SYNC`, `COMMIT` et le `flush` WinFsp passent par `fsync@openssh.com`. On ne répond jamais un niveau de stabilité inférieur à celui demandé (RFC 1813 §3.3.7) : si le `fsync` échoue, l'opération échoue. Serveur qui n'annonce pas `fsync@openssh.com` → **montage en lecture seule**.
- Les secrets ne passent que par stdin. Tout type qui en porte un a un `Debug` qui affiche `***`.
- Noms de fichiers : octets bruts (`Vec<u8>`) de bout en bout, sans normalisation Unicode.
- Git : travail sur `feature/engine-headless-mount`, commits conventionnels, intégration en fast-forward sur `main`. **Ne jamais forcer `user.name`/`user.email`.**
- Les tâches Windows se vérifient sur le runner `windows-latest` (WinFsp installé par `choco install winfsp -y`). Le spike UI (Task 4) demande une machine Windows 11 x64 avec écran.
- Les listes **Files** omettent les retouches de routine : `lib.rs`, `Cargo.toml`, `ci.yml`, `tests/support/mod.rs`, `docs/spikes.md` ; les implémenteurs peuvent les modifier.
- Vérifier = `cargo test -p engine --lib <module>` pour les tests unitaires, `cargo test -p engine --test <fichier>` pour les fichiers d'intégration. `-- --include-ignored` seulement pour les tests qui demandent `AMARRE_TEST_SSH` (Tasks 20 et 22), jamais pour un `#[ignore = "Task 15"]`.
- Étapes qu'un agent ne peut pas observer (fenêtre et tray de la Task 4, échec visible seulement sur le runner Windows aux Tasks 19 et 20) : l'implémenteur les rapporte « non vérifié par l'implémenteur », et le contrôleur vérifie (capture d'écran, log CI).
- Dans le shell des agents, `perl` est un builtin dont `flock` et `alarm` sont factices : appeler `/usr/bin/perl` explicitement.

## Review Focus

1. **Rename par-dessus un fichier ouvert** (sauvegarde atomique d'un éditeur) : après `rename(tmp → a)`, une lecture de `a` renvoie le nouveau contenu, jamais celui de l'ancien handle en cache. Test : Task 14 `rename_over_cached_file_serves_new_content`.
2. **Noms non UTF-8 ou en NFD créés côté serveur** : ils sont listés, et on peut faire `lookup` puis les lire avec exactement les mêmes octets. Test : Task 13 `non_utf8_and_nfd_names_round_trip`.
3. **Dossier de plus de 10 000 entrées parcouru en plusieurs pages NFS** : chaque entrée sort exactement une fois. Test : Task 17 `readdirplus_pagination_yields_each_entry_once`.
4. **Fichier de plus de 4 GiB** : une écriture à l'offset 5 GiB, puis la relecture et la taille, sont exactes (pas de troncature 32 bits). Test : Task 14 `write_and_read_beyond_4gib`.
5. **`remote_path` relatif ou commençant par `~`** : il est résolu par `realpath` côté serveur, la racine du montage est le dossier attendu, et un chemin inexistant donne `RemotePathMissing`. Test : Task 9 `remote_path_resolution`.
6. **Niveau de stabilité NFS** : `committed` n'est jamais plus faible que `stable` ; `COMMIT` et les `WRITE` stables échouent si le `fsync` échoue ; sans `fsync@openssh.com`, tout `WRITE` donne `NFS3ERR_ROFS`. Tests : Task 17, sur le fil avec `nfs3_client`.
7. **Reconnexion entre une écriture `UNSTABLE` et son `COMMIT`** : le serveur a pu perdre son cache. Le `COMMIT` (ou le `fsync`/`flush`) doit échouer, et pas réussir sur l'ancien contenu avec le même verifier. Le retry unique de la Task 15 refait toute l'opération `RemoteFs` (génération relue, contrôle de continuité refait), jamais le seul appel SFTP. Tests : Task 15 `fsync_refuses_after_reconnect_with_lost_cache`, Task 17 `commit_refused_after_reconnect_with_lost_cache`.
8. **Frontière FFI WinFsp** : chaque structure a la taille et les offsets des en-têtes de WinFsp 2.1 (assertions évaluées à la compilation) ; aucune panique ne traverse un callback ; un contexte de fichier n'est libéré qu'à `Close` ; l'adaptateur n'est libéré qu'après `FspFileSystemStopDispatcher`. Tests : Task 19 (assertions de disposition, `create_and_delete_without_mount`), Task 20 (`panic_in_callback_is_unexpected_io_error`, `winfsp_mount`).

---

## Jalon 1 : spikes de risque

### Task 1 : squelette du workspace, CI et sondes des runners

**Files:**
- Create: `Cargo.toml`, `rust-toolchain.toml`, `.gitignore`, `LICENSE-MIT`, `LICENSE-APACHE`
- Create: `crates/engine/Cargo.toml`, `crates/engine/src/lib.rs`
- Create: `.github/workflows/ci.yml`
- Create: `ci/setup-sshd-macos.sh`, `ci/setup-sshd-windows.ps1`

**Interfaces:**
- Produces: variables d'environnement CI `AMARRE_TEST_SSH=user@127.0.0.1:22` et `AMARRE_TEST_SSH_KEY=<chemin de clé privée sans passphrase>`, exportées par les deux scripts. Elles sont consommées par les Tasks 20 et 22. Les tests qui en dépendent sont `#[ignore]` sans condition, lisent les deux variables et font `panic!` avec un message clair si l'une manque (jamais de saut silencieux) ; la CI les lance avec `--include-ignored`.

- [ ] **Step 1 : créer la branche et le workspace**

`git switch -c feature/engine-headless-mount`. Le workspace a `members = ["crates/*"]`, `exclude = ["spikes"]` et `resolver = "3"`. `crates/engine/src/lib.rs` est vide pour l'instant. `.gitignore` contient `target/`.

- [ ] **Step 2 : écrire `ci/setup-sshd-macos.sh`**

Le script génère une clé ed25519 sans passphrase dans `$RUNNER_TEMP`, l'ajoute à `~/.ssh/authorized_keys`, active sshd (`sudo launchctl load -w /System/Library/LaunchDaemons/ssh.plist`), ajoute la clé d'hôte locale à `~/.ssh/known_hosts` (`ssh-keyscan`) et vérifie avec `ssh -o BatchMode=yes -i KEY $USER@127.0.0.1 'echo ok'`, puis `echo 'ls' | sftp -b - -i KEY $USER@127.0.0.1`, puis `echo bye | sftp -vvv -b - -i KEY $USER@127.0.0.1 2>&1 | grep -c 'fsync@openssh.com'` (extension annoncée par le `sftp-server` du runner). Il exporte `AMARRE_TEST_SSH`/`AMARRE_TEST_SSH_KEY` dans `$GITHUB_ENV`.

- [ ] **Step 3 : écrire `ci/setup-sshd-windows.ps1`**

`Add-WindowsCapability -Online -Name OpenSSH.Server~~~~0.0.1.0`, `Start-Service sshd`, clé dans `C:\ProgramData\ssh\administrators_authorized_keys` (ACL : Administrators et SYSTEM uniquement), puis les mêmes vérifications `ssh`/`sftp` (comptage `fsync@openssh.com` compris) et le même export.

- [ ] **Step 4 : écrire `.github/workflows/ci.yml`**

Déclencheurs : `push` et `pull_request`. Trois jobs :
- `linux` : `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`.
- `macos` : clippy et tests, plus `ci/setup-sshd-macos.sh`.
- `windows` : `choco install winfsp -y`, vérification que `C:\Program Files (x86)\WinFsp\bin\winfsp-x64.dll` existe, `ci/setup-sshd-windows.ps1`, clippy et tests.

- [ ] **Step 5 : pousser et lire le résultat**

Le dépôt GitHub n'existe pas encore. **Demander à l'utilisateur** la visibilité du dépôt, puis lancer `gh repo create Greite/amarre --<visibilité> --source . --push`, puis `gh run watch`.
Attendu : les 3 jobs sont verts et les étapes de sonde affichent `ok` et une ligne de listing sftp.

- [ ] **Step 6 : consigner les sondes**

Créer `docs/spikes.md`, section « Runners CI » : ce qui a marché sur chaque OS, et le comptage `fsync@openssh.com` de chaque OS ; en cas d'échec, l'erreur exacte et la décision prise. Si sshd est impossible sur un runner, les E2E de cet OS passent en checklist manuelle (Task 22, Step 6). Si le comptage vaut 0 sous Windows, tout montage Windows sera en lecture seule : le signaler au contrôleur, qui tranche le sort des scénarios d'écriture Windows de la Task 22.

- [ ] **Step 7 : commit**

`git add -A && git commit -m "chore: workspace skeleton, CI on macOS/Windows/Linux, runner sshd probes"`

### Task 2 : spike, montage NFS sans root (macOS)

**Files:**
- Modify: `docs/spikes.md` (section « Montage NFS macOS »)
- Le code du spike reste dans un clone hors dépôt (`/tmp/nfs3`) : rien n'est commité.

- [ ] **Step 1 : lancer le serveur d'exemple**

```bash
git clone https://github.com/Vaiz/nfs3 /tmp/nfs3 && cd /tmp/nfs3
mkdir -p /tmp/nfs-src && echo hello > /tmp/nfs-src/a.txt
cargo run --release -p nfs3_server --example mirrorfs --features fs_util -- /tmp/nfs-src 127.0.0.1 11111
```

Le serveur écoute sur le port `11111`. Les arguments de `mirrorfs` sont ceux de l'exemple réel du dépôt cloné (lire son source) : adapter la commande ci-dessus si elle diffère.

- [ ] **Step 2 : monter en utilisateur normal**

```bash
mkdir -p ~/Mounts/spike
lock() { perl -MFcntl=:flock -e 'open(my $f, ">>", $ARGV[0]) or die "open: $!\n"; flock($f, LOCK_EX | LOCK_NB) or die "flock: $!\n"; print "flock ok\n"' "$1"; }
for locks in nolocks,locallocks locallocks; do
  echo "== $locks"
  mount_nfs -o vers=3,tcp,port=11111,mountport=11111,$locks,soft,intr,timeo=400,retrans=2,rsize=1048576,wsize=1048576,acregmax=5,acdirmax=5 localhost:/ ~/Mounts/spike
  cat ~/Mounts/spike/a.txt && echo x > ~/Mounts/spike/b.txt && lock ~/Mounts/spike/a.txt
  umount ~/Mounts/spike
done
```

Attendu, pour chaque jeu d'options : `hello`, puis `b.txt` présent dans `/tmp/nfs-src`, puis un démontage sans erreur, **le tout sans `sudo`**. Noter pour chacun si le `flock` exclusif affiche `flock ok` ou son erreur.

- [ ] **Step 3 : si le Step 2 échoue, essayer le plan B NetFS**

Écrire un binaire jetable avec `objc2-net-fs` (ou un appel FFI à `NetFSMountURLSync`) qui monte `nfs://localhost:P/` sur `~/Mounts/spike` avec l'option `MountAtMountDir`, puis refaire les mêmes vérifications.

- [ ] **Step 4 : consigner**

Dans `docs/spikes.md`, noter la commande ou l'API qui marche, le message d'erreur exact de chaque échec, la version de macOS, et le jeu d'options de verrou retenu : celui dont le `flock` exclusif réussit (si les deux réussissent, garder `nolocks,locallocks`). Résultat : `locallocks` seul (`nolocks` fait échouer tout verrou en `ENOTSUP`).
**Porte :** si ni `mount_nfs` ni NetFS ne montent sans root, s'arrêter et revenir à la spec avec l'utilisateur. Sinon, la Task 18 utilise la voie et les options de verrou retenues, et la chaîne d'options de la spec (§4) est alignée dessus.

- [ ] **Step 5 : commit**

`git commit -am "docs(spikes): record unprivileged NFS mount result"`

### Task 3 : spike, WinFsp « hello »

Historique : ce spike jetable utilise la crate `winfsp` (winfsp-rs). Le code livré ne l'utilise pas, parce qu'elle est sous GPL-3.0 sans exception : il passe par les liaisons maison de la Task 19. Les mesures restent valables pour Amarre : le Cache Manager, `FileInfoTimeout` et le démontage dépendent du pilote WinFsp 2.1, que la crate ne fait qu'appeler.

**Files:**
- Create: `spikes/winfsp-hello/` (package autonome avec sa propre table `[workspace]`, hors du workspace racine par `exclude = ["spikes"]` ; supprimé à la fin du jalon 3)
- Modify: `.github/workflows/ci.yml` (job `spike-winfsp`, retiré avec la crate)
- Modify: `docs/spikes.md`

- [ ] **Step 1 : écrire le système de fichiers minimal**

`spikes/winfsp-hello` implémente `FileSystemContext` et `AsyncFileSystemContext` pour un FS en lecture seule à un seul fichier, `hello.txt` contenant `hello`. La lecture passe par `read_async`, qui compte ses appels (`AtomicU64`). Il utilise `winfsp = "=0.13.2"`, en dépendance et en `[build-dependencies]` (feature `delayload`), avec un `build.rs` qui appelle `winfsp::build::winfsp_link_delayload()`. `main` lit `T` en argument, appelle `winfsp_init()`, construit `VolumeParams` (`case_sensitive_search(true)`, `file_info_timeout(T)`, `flush_and_purge_on_cleanup(true)`), puis `FileSystemHost::new_async`, `mount("X:")` et `start()`, dort 30 s, et affiche le compteur de `read_async` en sortant.

- [ ] **Step 2 : job CI**

Le job `spike-winfsp` installe WinFsp et lance le binaire deux fois, avec `T = 5000` puis `T = 4294967295` (`u32::MAX`). Chaque fois : binaire en arrière-plan, attente 5 s, `Get-Content X:\hello.txt` (attendu : `hello`) et `cmd /c dir X:\`, puis une ouverture unique de `X:\hello.txt` sans tampon .NET (`FileStream` avec `bufferSize = 1`) : lire, revenir à 0, relire, fermer ; enfin lecture du compteur affiché. Si la relecture n'a pas atteint `read_async`, le Cache Manager est actif pour ce `T`.

- [ ] **Step 3 : consigner**

Noter dans `docs/spikes.md` les points de friction de la crate : build, `delayload`, signatures réellement nécessaires ; et, pour chaque `T`, si le Cache Manager est actif. La section WinFsp de la spec (§4, marquée en attente) et la Task 22 Step 5 suivent ce résultat.
**Porte :** un échec bloquant ici → revenir à l'utilisateur avant la Task 19.

- [ ] **Step 4 : commit**

`git add -A && git commit -m "chore(spikes): WinFsp hello filesystem on CI"`

### Task 4 : spike, GPUI + gpui-component + tray-icon

**Files:**
- Create: `spikes/gpui-tray/` (package autonome avec sa propre table `[workspace]`, hors du workspace racine par `exclude = ["spikes"]` ; supprimé à la fin du plan 2)
- Modify: `docs/spikes.md`

- [ ] **Step 1 : choisir le couple GPUI / gpui-component**

`gpui-component` 0.12.0 dépend de `gpui-pre =0.3.15` ou de `gpui-fast`, et non de `gpui` 0.2.2. Lire le README de `gpui-component` 0.12 et prendre la combinaison qu'il documente.

- [ ] **Step 2 : écrire le spike**

Une fenêtre avec un `Button` et un `Input` de `gpui-component`, thème clair/sombre suivant l'OS, barre de titre transparente. Une `TrayIcon` (`tray-icon = "0.27"`) avec un menu de 2 entrées : un clic met à jour un compteur affiché dans la fenêtre, et « Quitter » ferme l'app. Fermer la fenêtre laisse l'app vivante dans le tray.

- [ ] **Step 3 : vérifier sur macOS (cette machine)**

`cargo run` : le menu du tray répond, le compteur change dans la fenêtre, et l'app survit à la fermeture de la fenêtre. Non observable par un agent : rapporter « non vérifié par l'implémenteur » ; le contrôleur vérifie sur capture d'écran.

- [ ] **Step 4 : vérifier sur Windows 11**

Même vérification sur une machine ou une VM Windows 11 x64. **Demander à l'utilisateur** d'exécuter le binaire si aucune machine Windows n'est accessible à l'agent.

- [ ] **Step 5 : consigner et commiter**

Noter dans `docs/spikes.md` les crates et features retenues, la façon de faire tourner tray et GPUI sur le même thread principal, et les limites (Mica, flou de fenêtre).
`git add -A && git commit -m "chore(spikes): GPUI + tray-icon coexistence"`

**Porte du jalon 1 :** montrer `docs/spikes.md` à l'utilisateur avant d'entamer le jalon 2.

---

## Jalon 2 : `engine`

### Task 5 : erreurs

**Files:**
- Create: `crates/engine/src/error.rs`
- Modify: `crates/engine/src/lib.rs`, `crates/engine/Cargo.toml`

**Interfaces:**
- Produces :
  - `pub enum Error` (`thiserror`), variantes : `AuthRejected`, `HostKeyUnknown { fingerprint: String }`, `HostKeyChanged { fingerprint: String, previous: String }`, `Unreachable(String)`, `RemotePathMissing(String)`, `NotFound`, `PermissionDenied`, `AlreadyExists`, `NotEmpty`, `Unsupported`, `SessionLost`, `MountPointBusy(String)`, `WinFspMissing`, `Io(String)` ;
  - `pub type Result<T> = std::result::Result<T, Error>` ;
  - `#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)] pub enum ErrorKind`, une variante par variante d'`Error`, en `snake_case` ;
  - `Error::kind(&self) -> ErrorKind` ;
  - `ErrorKind::i18n_key(self) -> &'static str`, au format `"error.<snake_case>"` ;
  - `impl From<russh_sftp::client::error::Error> for Error`.

Correspondance de chaque variante, reprise telle quelle par `to_nfsstat` (Task 16) et `to_ntstatus` (Task 20), en `match` exhaustif sur `ErrorKind` (sans `_`), et testée variante par variante :

| `ErrorKind` | `nfsstat3` | `NTSTATUS` |
|---|---|---|
| `NotFound` | `NFS3ERR_NOENT` | `STATUS_OBJECT_NAME_NOT_FOUND` |
| `PermissionDenied` | `NFS3ERR_ACCES` | `STATUS_ACCESS_DENIED` |
| `AlreadyExists` | `NFS3ERR_EXIST` | `STATUS_OBJECT_NAME_COLLISION` |
| `NotEmpty` | `NFS3ERR_NOTEMPTY` | `STATUS_DIRECTORY_NOT_EMPTY` |
| `Unsupported` | `NFS3ERR_NOTSUPP` | `STATUS_NOT_SUPPORTED` |
| `MountPointBusy` | `NFS3ERR_IO` | `STATUS_SHARING_VIOLATION` |
| `Io`, `SessionLost` | `NFS3ERR_IO` | `STATUS_UNEXPECTED_IO_ERROR` |
| `AuthRejected`, `HostKeyUnknown`, `HostKeyChanged`, `Unreachable`, `RemotePathMissing`, `WinFspMissing` (avant montage seulement) | `NFS3ERR_IO` | `STATUS_UNEXPECTED_IO_ERROR` |

Les chemins d'écriture (`WRITE`/`COMMIT` NFS, `write`/`flush` WinFsp) ont leur propre correspondance, plus étroite (spec §3 ; Tasks 17 et 20).

- [ ] **Step 1 : tests**

```rust
#[test] fn sftp_status_maps_to_kind() {
    assert_eq!(Error::from(sftp_status(StatusCode::NoSuchFile)).kind(), ErrorKind::NotFound);
    assert_eq!(Error::from(sftp_status(StatusCode::PermissionDenied)).kind(), ErrorKind::PermissionDenied);
    assert_eq!(Error::from(sftp_status(StatusCode::OpUnsupported)).kind(), ErrorKind::Unsupported);
    assert_eq!(Error::from(sftp_status(StatusCode::Failure)).kind(), ErrorKind::Io);
}
#[test] fn transport_errors_are_session_lost() {
    assert_eq!(Error::from(SftpError::Timeout).kind(), ErrorKind::SessionLost);
    assert_eq!(Error::from(SftpError::IO("broken pipe".into())).kind(), ErrorKind::SessionLost);
}
#[test] fn i18n_keys() { assert_eq!(ErrorKind::HostKeyChanged.i18n_key(), "error.host_key_changed"); }
```

`sftp_status(code)` est un helper de test qui construit `SftpError::Status(Status { id: 0, status_code: code, error_message: String::new(), language_tag: String::new() })`.

- [ ] **Step 2 : vérifier l'échec**

`cargo test -p engine --lib error` → erreurs de compilation (symboles absents).

- [ ] **Step 3 : implémenter**

Correspondance : `Status(NoSuchFile)` → `NotFound`, `Status(PermissionDenied)` → `PermissionDenied`, `Status(OpUnsupported)` → `Unsupported`, tout autre `Status` → `Io(message)`, `IO`/`Timeout`/`UnexpectedBehavior` → `SessionLost`, `Limited`/`UnexpectedPacket` → `Io`. `Status(Failure)` reste `Io` ici : `RemoteFs` en tire `AlreadyExists`/`NotEmpty` (Task 13).

- [ ] **Step 4 : vérifier**

`cargo test -p engine --lib error` → PASS.

- [ ] **Step 5 : commit**

`feat(engine): error taxonomy with kinds and i18n keys`

### Task 6 : profil et protocole du worker

**Files:**
- Create: `crates/engine/src/profile.rs`, `crates/engine/src/worker/mod.rs` (déclare `pub mod protocol;`), `crates/engine/src/worker/protocol.rs`

**Interfaces:**
- Produces (`engine::profile`), tout en `#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]`, sauf `Secret`, qui n'a pas de `derive(Debug)` :
  - `pub struct Profile { pub id: Uuid, pub name: String, pub host: String, pub port: u16, pub user: String, pub remote_path: String, pub mount_point: MountTarget, pub auth: Auth, pub auto_mount: bool }`
  - `#[serde(tag = "kind", rename_all = "snake_case")] pub enum Auth { Agent, Key { path: PathBuf }, Password }`
  - `#[serde(tag = "kind", content = "value", rename_all = "snake_case")] pub enum MountTarget { Path(PathBuf), Drive(char) }`
  - `#[serde(transparent)] pub struct Secret(String)`, avec `Secret::new(String)`, `Secret::expose(&self) -> &str`, et un `Debug` manuel qui écrit `Secret(***)`.
- Produces (`engine::worker::protocol`). Tous les types du protocole dérivent `Debug, Clone, PartialEq, Serialize, Deserialize`. `Command` et `Event` sont en `#[serde(tag = "type", rename_all = "snake_case")]`. Les autres enums gardent le tag externe par défaut de serde, avec `#[serde(rename_all = "snake_case")]` : une variante unitaire devient une chaîne (`"connecting"`), une variante à champs devient un objet (`{"reconnecting":{"attempt":2}}`).
  - `pub enum Command { Start { profile: Profile, secret: Option<Secret> }, PromptReply { id: u32, answer: PromptAnswer }, Unmount { force: bool } }`
  - `pub enum PromptAnswer { Accept, Reject, Secret { value: Secret } }`
  - `pub enum Event { State { state: MountState }, Prompt { id: u32, kind: PromptKind }, Log { level: LogLevel, msg: String } }`
  - `pub enum MountState { Connecting, Mounted { path: String, read_only: bool }, Reconnecting { attempt: u32 }, Tested, Unmounted, Failed { error: ErrorKind, detail: String } }`
  - `pub enum PromptKind { HostKey { host: String, fingerprint: String, previous: Option<String> }, Passphrase { key_path: PathBuf }, Password }`
  - `pub enum LogLevel { Info, Warn, Error }`
  - `pub fn encode<T: Serialize>(v: &T) -> String` (une ligne JSON, sans `\n` final), `pub fn decode_command(line: &str) -> Result<Command, serde_json::Error>` et `pub fn decode_event(line: &str) -> Result<Event, serde_json::Error>` (utilisé par les tests de `crates/app`).

- [ ] **Step 1 : tests**

```rust
#[test] fn secret_debug_is_redacted() {
    let c = Command::Start { profile: sample_profile(), secret: Some(Secret::new("hunter2".into())) };
    assert!(!format!("{c:?}").contains("hunter2"));
}
#[test] fn command_wire_format() {
    assert_eq!(decode_command(r#"{"type":"unmount","force":false}"#).unwrap(), Command::Unmount { force: false });
}
#[test] fn event_wire_format() {
    let line = encode(&Event::State { state: MountState::Reconnecting { attempt: 2 } });
    assert_eq!(line, r#"{"type":"state","state":{"reconnecting":{"attempt":2}}}"#);
    assert!(!line.contains('\n'));
}
#[test] fn start_round_trips() { /* decode_command(&encode(&start)) == start, pour un Command::Start complet */ }
```

`MountState` garde le format externe par défaut de serde : la chaîne attendue ci-dessus fait foi.

- [ ] **Step 2 : vérifier l'échec** — `cargo test -p engine --lib protocol` → échec de compilation.
- [ ] **Step 3 : implémenter** les types. `uuid = { version = "1", features = ["serde", "v4"] }`.
- [ ] **Step 4 : vérifier** — `cargo test -p engine --lib protocol` → PASS.
- [ ] **Step 5 : commit** — `feat(engine): profile types and worker JSON-lines protocol`

### Task 7 : import de `~/.ssh/config`

**Files:**
- Create: `crates/engine/src/ssh/mod.rs` (déclare les sous-modules), `crates/engine/src/ssh/config_import.rs`

**Interfaces:**
- Produces : `pub struct ImportedHost { pub alias: String, pub host: String, pub port: u16, pub user: Option<String>, pub identity_file: Option<PathBuf> }` et `pub fn import_ssh_config(text: &str) -> Vec<ImportedHost>`. La lecture du fichier se fait chez l'appelant (UI, plan 2).

- [ ] **Step 1 : tests**

```rust
const CFG: &str = "Host web\n  HostName web1.example.com\n  User deploy\n  Port 2222\n  IdentityFile ~/.ssh/id_web\nHost *.internal\n  User ops\nHost nas\n";
#[test] fn imports_concrete_hosts_only() {
    let hosts = import_ssh_config(CFG);
    assert_eq!(hosts.iter().map(|h| h.alias.as_str()).collect::<Vec<_>>(), ["web", "nas"]);
    let web = &hosts[0];
    assert_eq!((web.host.as_str(), web.port, web.user.as_deref()), ("web1.example.com", 2222, Some("deploy")));
    assert!(web.identity_file.as_ref().unwrap().ends_with(".ssh/id_web"));
    assert_eq!((hosts[1].host.as_str(), hosts[1].port), ("nas", 22));
}
#[test] fn garbage_yields_empty() { assert!(import_ssh_config("\u{0}\u{1}not a config").is_empty()); }
```

- [ ] **Step 2 : vérifier l'échec**, puis **Step 3 : implémenter** avec `ssh2_config::SshConfig::default().parse(&mut text.as_bytes(), ParseRule::ALLOW_UNKNOWN_FIELDS)`. Ignorer les `Host` qui contiennent `*`, `?` ou `!`. `HostName` vaut l'alias par défaut, `Port` vaut 22 par défaut, `~` est développé avec `dirs::home_dir()`. Une erreur de parsing renvoie une liste vide.
- [ ] **Step 4 : vérifier** — `cargo test -p engine --lib config_import` → PASS.
- [ ] **Step 5 : commit** — `feat(engine): import hosts from ssh_config`

### Task 8 : banc OpenSSH Docker et connexion SSH

**Files:**
- Create: `crates/engine/tests/fixtures/sshd/Dockerfile`, `sshd_config`, `ssh_host_ed25519_key[.pub]`, `ssh_host_ed25519_key_alt[.pub]`, `id_ed25519[.pub]` (sans passphrase), `id_ed25519_enc[.pub]` (passphrase `passphrase`). Ce sont des clés de test, à générer par `ssh-keygen` ; ne jamais les réutiliser ailleurs.
- Create: `crates/engine/tests/support/mod.rs` (commence par `#![allow(dead_code)]` : chaque binaire de test n'en utilise qu'une partie), `crates/engine/tests/ssh_connect.rs`
- Create: `crates/engine/src/ssh/connect.rs`, `crates/engine/src/ssh/known_hosts.rs`, `crates/engine/src/ssh/prompt.rs`
- Modify: `crates/engine/src/ssh/mod.rs` (Task 7 ; déclare les nouveaux sous-modules)
- Create: `crates/engine/src/config.rs` (constantes de transport `KEEPALIVE = 15 s`, `KEEPALIVE_MAX = 3`, `WINDOW_SIZE = 16 MiB` ; complété à la Task 9)

**Interfaces:**
- Produces (`engine::ssh`) :
  - `pub trait Prompter: Send + Sync { fn confirm_host_key(&self, host: &str, fingerprint: &str, previous: Option<&str>) -> impl Future<Output = bool> + Send; fn ask_secret(&self, kind: SecretKind) -> impl Future<Output = Option<Secret>> + Send; }`
  - `pub enum SecretKind { Password, Passphrase { key_path: PathBuf } }`
  - `#[derive(Clone, Copy, Debug)] pub struct TransportConfig { pub keepalive: Duration, pub keepalive_max: usize, pub window: u32 }`, dont `Default` reprend `config::{KEEPALIVE, KEEPALIVE_MAX, WINDOW_SIZE}`. Les tests qui veulent un keepalive de 1 s le règlent ici ;
  - `#[derive(Clone)] pub struct ConnectOptions { pub known_hosts: PathBuf, pub agent_socket: Option<PathBuf>, pub transport: TransportConfig }` ; `ConnectOptions::default_paths()` donne `~/.ssh/known_hosts`, `None` (`SSH_AUTH_SOCK`, ou les pipes Windows) et `TransportConfig::default()`.
  - `#[derive(Clone)] pub struct Credentials` (opaque, `Debug` masqué), conservé pour les reconnexions. `Clone`, comme `ConnectOptions`, parce que le `Reconnector` (Tasks 9 et 21) est `'static`.
  - `pub async fn connect(p: &Profile, secret: Option<Secret>, opts: &ConnectOptions, prompter: &impl Prompter) -> Result<(SshHandle, Credentials)>`
  - `pub async fn reconnect(p: &Profile, creds: &Credentials, opts: &ConnectOptions) -> Result<SshHandle>`, qui ne prompte jamais : une clé d'hôte inconnue ou changée donne directement l'erreur.
  - `pub type SshHandle = russh::client::Handle<ClientHandler>`.
- Produces (tests, `tests/support`) :
  - `TestServer::start() -> TestServer` : réserve un port libre fixe (bind `127.0.0.1:0`, lecture du port, fermeture), puis `docker run -p 127.0.0.1:<port>:22`, si bien que `restart()` garde le port. Si `docker run` échoue sur ce port (course rare), `start` réessaie une fois avec un nouveau port. Même règle pour toutes les variantes `start_*` ;
  - `TestServer::start_with_alt_host_key() -> TestServer` ;
  - `TestServer::profile(&self, auth: Auth) -> Profile`, avec `remote_path = "/home/test"` ;
  - `TestServer::exec(&self, cmd: &str) -> String` : `docker exec -u test -w /home/test <conteneur> sh -c <cmd>` (chemins relatifs à `/home/test`) ;
  - `TestServer::pause(&self)`, `unpause(&self)`, `restart(&self)`, `stop(&self)` ;
  - `fixture_key(name) -> PathBuf`, résolu sous `concat!(env!("CARGO_MANIFEST_DIR"), "/../engine/tests/fixtures")`, valable depuis `engine` comme depuis `app` (Task 21) ; le `Dockerfile` est trouvé sous la même racine ;
  - `private_key_copy(name) -> tempfile::TempPath` : copie de la clé en mode 0600, exigé par `ssh-add` ;
  - `AutoPrompter { accept_host: bool, secret: Option<&'static str> }`, qui implémente `Prompter` et compte ses appels.
  - `Drop` fait `docker rm -f`.

Banc : image `alpine:3.22` (épinglée : OpenSSH ≥ 9.8, d'où le titre de processus `sshd-session: test@…`) avec `openssh-server` et `openssh-sftp-server`. Utilisateur `test` (uid 1000), mot de passe `amarre-bench-7f3kq9` (distinctif, cherché tel quel par `secret_never_on_argv_or_stdout`, Task 21). Le `Dockerfile` fait `chmod 600` sur les clés d'hôte et crée `ln -s /dev/null /home/test/nullf` (un `fsync` sur un périphérique caractère échoue en `EINVAL`, donc `SSH_FX_FAILURE` : Tasks 14 et 17). `Subsystem sftp /usr/lib/ssh/sftp-server`, avec un vrai processus par canal. `PasswordAuthentication yes`. Lancement : `docker run -d -p 127.0.0.1:<port>:22 --tmpfs /home/test/small:size=64m,uid=1000,gid=1000,mode=0755`, `<port>` étant le port réservé par `start`, puis on attend la bannière `SSH-2.0`. Une session se coupe côté serveur avec `exec("pkill -f 'sshd-session: test@'")` (Tasks 15 et 17).

- [ ] **Step 1 : tests d'intégration** (`tests/ssh_connect.rs`, avec un `known_hosts` temporaire par test)

```rust
#[tokio::test] async fn password_auth() { /* Auth::Password + secret "amarre-bench-7f3kq9" → Ok ; ask_secret jamais appelé */ }
#[tokio::test] async fn password_prompted_when_missing() { /* secret None → ask_secret appelé 1 fois, Ok */ }
#[tokio::test] async fn key_auth_plain() { /* Auth::Key{id_ed25519} → Ok */ }
#[tokio::test] async fn key_auth_encrypted_prompts_passphrase() { /* id_ed25519_enc, secret None → SecretKind::Passphrase demandé, Ok */ }
#[tokio::test] async fn wrong_password_is_auth_rejected() { /* kind == ErrorKind::AuthRejected */ }
#[tokio::test] async fn agent_auth() { /* ssh-agent -a <tmp>/s.sock -D ; ssh-add <private_key_copy("id_ed25519")> ; agent_socket = Some(sock) → Ok */ }
#[tokio::test] async fn unknown_host_accepted_is_learned() { /* confirm_host_key appelé 1 fois ; ensuite known_hosts contient l'hôte ; un 2e connect ne prompte plus */ }
#[tokio::test] async fn unknown_host_rejected() { /* accept_host=false → HostKeyUnknown, known_hosts inchangé */ }
#[tokio::test] async fn changed_host_key_shows_previous() {
    /* start_with_alt_host_key ; known_hosts amorcé avec une ligne `[127.0.0.1]:<port du serveur alt>` portant la clé d'hôte PRINCIPALE (fixture ssh_host_ed25519_key.pub) ;
       connect → confirm_host_key reçoit previous == Some(empreinte principale) ;
       refus → HostKeyChanged dont previous == empreinte principale ; acceptation → known_hosts contient la clé alt et plus la principale */ }
#[tokio::test] async fn reconnect_never_prompts() { /* même amorçage ; reconnect → HostKeyChanged dont previous == empreinte principale, aucun appel au prompter */ }
```

- [ ] **Step 2 : vérifier l'échec** — `cargo test -p engine --test ssh_connect` → échec de compilation.

- [ ] **Step 3 : implémenter**

Config russh, construite par `connect` et `reconnect` depuis `opts.transport` (aucun littéral 15 s / 3 / 16 MiB ici) :
- `window_size = transport.window`, `maximum_packet_size = 65535` (russh refuse au-delà) ;
- `keepalive_interval = transport.keepalive`, `keepalive_max = transport.keepalive_max`, `nodelay = true`.

Clé d'hôte :
- `ClientHandler::check_server_key` compare avec `known_hosts` (`russh::keys::check_known_hosts_path`), mémorise la clé reçue dans un `Arc<Mutex<Option<PublicKey>>>`, et refuse la connexion si la clé est inconnue ou changée.
- `connect` demande alors confirmation au prompter, avec l'empreinte `SHA256:` (`fingerprint(HashAlg::Sha256)`). L'ancienne empreinte vient de `known_host_keys_path` (même algorithme).
- Si l'utilisateur accepte, `connect` écrit la clé et rouvre une connexion. Coût : une poignée de main TCP supplémentaire, au premier contact seulement.
- `known_hosts::replace(path, line, host, port, key)` supprime la ligne `line` signalée par `KeyChanged { line }`, puis appelle `learn_known_hosts_path`. Écriture atomique : fichier temporaire puis `rename`.

Authentification :
- **Mot de passe** : une seule tentative.
- **Clé** : `load_secret_key(path, None)`. Si elle renvoie `KeyIsEncrypted`, prendre le secret fourni, sinon le demander par `ask_secret(Passphrase)`.
- **Agent** : `AgentClient::connect_uds(sock)`, ou `connect_env()` sur Unix ; sur Windows, `connect_named_pipe(r"\\.\pipe\openssh-ssh-agent")` puis `connect_pageant()` en repli. Essayer chaque identité avec `authenticate_publickey_with`.
- `AuthResult::Failure` → `AuthRejected`. Un échec TCP ou DNS → `Unreachable`.

- [ ] **Step 4 : vérifier** — `cargo test -p engine --test ssh_connect` (Docker requis) → PASS. Noter dans `docs/spikes.md`, section « Banc », la sortie de `sshd -V` dans le conteneur (version d'OpenSSH dont dépend le motif `sshd-session: test@`).
- [ ] **Step 5 : brancher la CI** — le job `linux` lance ces tests ; les jobs macOS et Windows lancent `cargo test --workspace --lib`.
- [ ] **Step 6 : commit** — `feat(engine): SSH connect with password/key/agent auth and known_hosts prompts`

### Task 9 : configuration et canaux SFTP

**Files:**
- Create: `crates/engine/src/ssh/session.rs`, `crates/engine/tests/session.rs`
- Modify: `crates/engine/src/ssh/mod.rs` (déclare `session`)
- Modify: `crates/engine/src/config.rs` (Task 8)

**Interfaces:**
- Produces :
  - `pub struct SessionConfig { pub data_channels: usize, pub request_timeout: Duration, pub reconnect_window: Duration, pub max_attempts: u32, pub backoff_base: Duration, pub backoff_max: Duration }`, avec `Default` = `3, 30 s, 30 s, 5, 1 s, 16 s`. Keepalive et fenêtre n'y sont pas : ils vivent dans `TransportConfig` (Task 8) ;
  - `pub const CACHE_TTL: Duration = 5 s`, `HANDLE_CACHE_CAP: usize = 256`, `HANDLE_IDLE: Duration = 5 s`, `READAHEAD_MIN: u32 = 128 * 1024`, `READAHEAD_MAX: u32 = 8 * 1024 * 1024`, `DEFAULT_IO_CHUNK: u32 = 32 * 1024`, à côté des constantes de transport de la Task 8 ;
  - `#[derive(Clone, Copy, Debug)] pub struct Extensions { pub posix_rename: bool, pub fsync: bool, pub statvfs: bool, pub read_len: u32, pub write_len: u32 }` ;
  - `pub struct SftpChannels { pub meta: RawSftpSession, pub data: Vec<RawSftpSession>, pub ext: Extensions }` ;
  - `SftpChannels::data_for(&self, ino: u64) -> &RawSftpSession`, qui renvoie `data[ino % len]` ;
  - `pub struct Session` ;
  - `pub type Reconnector = Box<dyn Fn() -> BoxFuture<'static, Result<SshHandle>> + Send + Sync>` ;
  - `async fn Session::open(handle: SshHandle, cfg: SessionConfig, reconnector: Reconnector) -> Result<Arc<Session>>`. Le `reconnector` est stocké dès maintenant, mais seule la Task 15 s'en sert. Les tests de cette tâche passent `Box::new(|| Box::pin(async { Err(Error::SessionLost) }))` ;
  - `async fn Session::channels(&self) -> Result<Arc<SftpChannels>>`, qui attend au plus `reconnect_window` pendant une reconnexion (Task 15) ; asynchrone dès cette tâche pour que les appelants (Tasks 13 et suivantes) écrivent `channels().await?` une fois pour toutes ;
  - `Session::extensions(&self) -> Extensions` : synchrone, dernières extensions connues, mises à jour à chaque reconnexion (Task 15) ;
  - `Session::generation(&self) -> u64` ;
  - `Session::resolve_root(&self, remote_path: &str) -> Result<Vec<u8>>`.

- [ ] **Step 1 : tests**

```rust
#[tokio::test] async fn opens_meta_and_three_data_channels() { /* channels().data.len() == 3 ; ext.posix_rename && ext.fsync sur OpenSSH */ }
#[tokio::test] async fn meta_not_blocked_by_bulk_read() {
    /* exec("dd if=/dev/urandom of=/home/test/big bs=1M count=256") ;
       lancer 64 lectures en parallèle de read_len sur data[0] ;
       pendant qu'elles tournent, chronométrer meta.stat("/home/test") ;
       assert stat terminé avant la dernière lecture */ }
#[tokio::test] async fn remote_path_resolution() {
    assert_eq!(s.resolve_root("").await?, b"/home/test");
    assert_eq!(s.resolve_root("~/small").await?, b"/home/test/small");
    assert_eq!(s.resolve_root("small").await?, b"/home/test/small");
    assert_eq!(s.resolve_root("/nope").await.unwrap_err().kind(), ErrorKind::RemotePathMissing);
}
```

- [ ] **Step 2 : vérifier l'échec** — `cargo test -p engine --test session` → échec de compilation.

- [ ] **Step 3 : implémenter**

Canaux : pour chacun, `channel_open_session()`, `request_subsystem(true, "sftp")`, `RawSftpSession::new(channel.into_stream())`, `init()`, puis `set_timeout(request_timeout.as_secs())` (en secondes). Extensions annoncées dans `Version.extensions` du canal meta. Si `limits@openssh.com` est annoncé : `meta.limits()`, puis `set_limits` sur chaque canal ; `read_len`/`write_len` = limite serveur, sinon `DEFAULT_IO_CHUNK`.

`resolve_root` : `~` et `~/x` deviennent `x` relatif, puis `realpath`, puis `stat`. Si `realpath` ou `stat` renvoie `NotFound` (dossier intermédiaire absent compris), c'est `RemotePathMissing(remote_path)`.

- [ ] **Step 4 : vérifier** — `cargo test -p engine --test session` → PASS, puis **Step 5 : commit** — `feat(engine): SFTP channel pool with extension detection`

### Task 10 : table d'inodes

**Files:**
- Create: `crates/engine/src/fs/mod.rs`, `crates/engine/src/fs/inodes.rs`

**Interfaces:**
- Produces : `pub type Ino = u64; pub const ROOT: Ino = 1;` et `pub struct InodeTable` avec :
  - `new()` ;
  - `ino(&mut self, path: &[u8]) -> Ino` (attribue un nouvel ino si besoin) ;
  - `path(&self, ino: Ino) -> Option<Arc<[u8]>>` ;
  - `rename(&mut self, from: &[u8], to: &[u8])` ;
  - `forget(&mut self, path: &[u8])`.

  Les chemins sont relatifs à la racine du montage, avec `b""` pour la racine.

- [ ] **Step 1 : tests**

```rust
#[test] fn root_is_one_and_ids_are_stable() { let mut t = InodeTable::new(); assert_eq!(t.ino(b""), ROOT); let a = t.ino(b"a"); assert_eq!(t.ino(b"a"), a); assert_ne!(a, ROOT); }
#[test] fn rename_moves_subtree_and_keeps_inos() {
    let mut t = InodeTable::new(); let d = t.ino(b"d"); let f = t.ino(b"d/x/f");
    t.rename(b"d", b"e");
    assert_eq!(t.path(d).as_deref(), Some(&b"e"[..])); assert_eq!(t.path(f).as_deref(), Some(&b"e/x/f"[..]));
    assert_ne!(t.ino(b"d"), d);
}
#[test] fn rename_over_existing_drops_target_ino() { /* ino(b"t") = T ; rename(b"s", b"t") → path(T) == None */ }
#[test] fn prefix_is_component_aware() { /* rename(b"d", b"e") ne touche pas b"dd/f" */ }
```

- [ ] **Step 2 : vérifier l'échec** (`cargo test -p engine --lib inodes`), puis **Step 3 : implémenter**

Deux `HashMap` (`Arc<[u8]> → Ino`, `Ino → Arc<[u8]>`) et un compteur. `rename` parcourt les clés du préfixe `from` + `/`.
`ponytail:` parcours O(n) au rename, à remplacer par un arbre de chemins si le profilage le montre.

- [ ] **Step 4 : vérifier** — `cargo test -p engine --lib inodes` → PASS, puis **Step 5 : commit** — `feat(engine): stable path<->inode table`

### Task 11 : caches à TTL et cache de handles

**Files:**
- Create: `crates/engine/src/fs/cache.rs`, `crates/engine/src/fs/handles.rs`

**Interfaces:**
- Produces :
  - `pub struct TtlCache<K, V>`, avec `new(ttl)`, `get(&self, k: &K, now: Instant) -> Option<V>` (où `V: Clone`), `insert(&mut self, k, v, now)`, `remove(&mut self, k: &K)`, `clear()` ;
  - `#[derive(Hash, Eq, PartialEq, Clone, Copy)] pub enum OpenMode { Read, Write }` ;
  - `pub struct OpenHandle { pub chan: usize, pub handle: SftpHandle }` (`russh_sftp::protocol::SftpHandle`, octets opaques renvoyés par `open`) : un handle SFTP et l'index du canal de données qui l'a ouvert (un handle n'existe que dans ce processus `sftp-server`) ;
  - `pub struct HandleCache`, qui stocke des `Arc<OpenHandle>`, avec :
    - `new(cap, idle)` ;
    - `get(&mut self, ino, mode, now) -> Option<Arc<OpenHandle>>` (rafraîchit l'usage ; l'appelant garde ce clone pendant son opération) ;
    - `insert(&mut self, ino, mode, h: Arc<OpenHandle>, now) -> Vec<Arc<OpenHandle>>` (handles évincés, à fermer par l'appelant sur leur canal `chan`) ;
    - `expire(&mut self, now) -> Vec<Arc<OpenHandle>>` ;
    - `take(&mut self, ino) -> Vec<Arc<OpenHandle>>` ;
    - `drain(&mut self) -> Vec<Arc<OpenHandle>>`.
  - L'expiration et l'éviction LRU sautent les entrées en cours d'utilisation (`Arc::strong_count > 1`) ; si toutes le sont, le cache dépasse `cap` jusqu'à ce qu'une se libère.

- [ ] **Step 1 : tests** (temps injecté par `now`, aucun `sleep`)

```rust
#[test] fn ttl_expires() { let mut c = TtlCache::new(Duration::from_secs(5)); let t0 = Instant::now(); c.insert(1, "a", t0);
    assert_eq!(c.get(&1, t0 + Duration::from_secs(4)), Some("a")); assert_eq!(c.get(&1, t0 + Duration::from_secs(5)), None); }
#[test] fn handle_lru_evicts_least_recent() { /* cap 2 : insert 1, 2, get 1, insert 3 → renvoie [h2] */ }
#[test] fn handle_idle_expiry() { /* insert à t0 ; expire(t0+4s) ne renvoie rien ; expire(t0+5s) renvoie le handle */ }
#[test] fn take_returns_both_modes() { /* Read et Write pour le même ino → take renvoie 2 handles */ }
#[test] fn in_use_handle_is_neither_expired_nor_evicted() { /* clone gardé après get ; expire(t0+10s) ne le renvoie pas ; cap 1 : insert d'un autre ino ne l'évince pas ; clone relâché → expire le renvoie */ }
```

- [ ] **Step 2 : vérifier l'échec** (`cargo test -p engine --lib cache` et `cargo test -p engine --lib handles`), puis **Step 3 : implémenter** : `HashMap` avec horodatage. Éviction LRU par recherche du plus ancien hors usage, en O(n) sur 256 entrées.
- [ ] **Step 4 : vérifier** — les deux mêmes commandes → PASS, puis **Step 5 : commit** — `feat(engine): TTL cache and LRU handle cache`

### Task 12 : heuristique de read-ahead

**Files:**
- Create: `crates/engine/src/fs/readahead.rs`

**Interfaces:**
- Produces : `pub struct ReadAhead`, avec `new()` et `on_read(&mut self, offset: u64, len: u32, file_size: u64) -> Option<Range<u64>>`. Le résultat est la plage à précharger, jamais au-delà de `file_size`.

- [ ] **Step 1 : tests**

```rust
#[test] fn first_read_no_prefetch() { assert_eq!(ReadAhead::new().on_read(0, 4096, 1 << 30), None); }
#[test] fn sequential_grows_window() {
    let mut r = ReadAhead::new(); r.on_read(0, 4096, 1 << 30);
    assert_eq!(r.on_read(4096, 4096, 1 << 30), Some(8192..8192 + 128 * 1024));
    // chaque lecture séquentielle suivante double la fenêtre, plafonnée à 8 MiB
}
#[test] fn window_caps_at_8mib() { /* après 20 lectures séquentielles, len de la plage == 8 MiB */ }
#[test] fn random_read_resets() { /* une lecture à un offset non contigu → None, puis la fenêtre repart de 128 KiB */ }
#[test] fn clamps_to_eof() { /* file_size atteint → plage tronquée, ou None si vide */ }
```

- [ ] **Step 2 : vérifier l'échec** (`cargo test -p engine --lib readahead`), puis **Step 3 : implémenter** (les constantes viennent de `config`).
- [ ] **Step 4 : vérifier** — `cargo test -p engine --lib readahead` → PASS, puis **Step 5 : commit** — `feat(engine): sequential read-ahead heuristic`

### Task 13 : `RemoteFs`, métadonnées

**Files:**
- Modify: `crates/engine/src/fs/mod.rs`
- Create: `crates/engine/src/fs/attr.rs`, `crates/engine/tests/remote_fs_meta.rs`

**Interfaces:**
- Consumes : `Session`, `SftpChannels` (Task 9), `InodeTable` (Task 10), `TtlCache` (Task 11).
- Produces (`engine::fs`) :
  - `pub enum FileKind { File, Dir, Symlink }` ;
  - `pub struct Attr { pub ino: Ino, pub kind: FileKind, pub size: u64, pub perm: u16, pub mtime: SystemTime, pub atime: SystemTime }` ;
  - `pub struct DirEntry { pub name: Vec<u8>, pub attr: Attr }` ;
  - `pub struct SetAttr { pub size: Option<u64>, pub perm: Option<u16>, pub atime: Option<SystemTime>, pub mtime: Option<SystemTime> }` ;
  - `pub struct StatFs { pub total: u64, pub free: u64, pub block_size: u32 }` ;
  - `pub struct Listing { pub entries: Vec<DirEntry> }`, entrées triées par `ino` croissant : construit une fois avec le listing et mis en cache avec lui ; l'ordre par ino sert les cookies READDIRPLUS (Task 16) ;
  - `RemoteFs::new(session: Arc<Session>, root: Vec<u8>, follow_symlinks: bool) -> Arc<RemoteFs>` : synchrone, lit `session.extensions()` une fois ;
  - `RemoteFs::request_count(&self) -> u64` : nombre de requêtes SFTP envoyées (`AtomicU64`, `Relaxed`). Les tests de cache s'en servent ;
  - `RemoteFs::can_fsync(&self) -> bool` : le serveur annonçait `fsync@openssh.com` à la construction (`Session::extensions`, Task 9). Sans lui, les adaptateurs montent en lecture seule (Tasks 17, 20, 21) ;
  - méthodes `async`, toutes en `Result<_>` :
    - lecture : `lookup(parent, name: &[u8]) -> Attr`, `lookup_path(path: &[u8]) -> Attr` (composants séparés par `/`), `getattr(ino) -> Attr`, `readdir(ino) -> Arc<Listing>` (sans `.` ni `..`), `readlink(ino) -> Vec<u8>`, `statfs() -> StatFs` ;
    - écriture de métadonnées : `setattr(ino, SetAttr) -> Attr`, `create(parent, name, perm: u16, exclusive: bool, truncate: bool) -> Attr`, `mkdir(parent, name, perm) -> Attr`, `symlink(parent, name, target: &[u8]) -> Attr` ;
    - suppression et renommage : `remove(parent, name) -> ()`, `rmdir(parent, name) -> ()`, `rename(from_parent, from_name, to_parent, to_name) -> ()`.

- [ ] **Step 1 : tests** (contre `TestServer`)

```rust
#[tokio::test] async fn readdir_fills_attr_cache() {
    /* readdir(ROOT) puis getattr de chaque entrée : aucune requête stat supplémentaire.
       Compter les requêtes avec `fs.request_count()` (Task 13, Produces) : sa valeur ne change pas pendant les getattr */ }
#[tokio::test] async fn negative_lookup_is_cached() { /* 2 lookups de b"absent" → 1 seule requête ; NotFound les deux fois */ }
#[tokio::test] async fn own_create_invalidates_negative_and_listing() { /* lookup absent (NotFound), create, lookup → Ok ; readdir contient le nom */ }
#[tokio::test] async fn server_side_change_visible_after_ttl() { /* exec("touch /home/test/n") ; visible au plus tard après CACHE_TTL */ }
#[tokio::test] async fn mkdir_rmdir_symlink_readlink() {
    /* readlink == target ; avec follow_symlinks=false, getattr(lien).kind == Symlink ;
       avec follow_symlinks=true, l'entrée du lien dans readdir porte les attributs de la cible, et un lien cassé garde ceux du lien ;
       mkdir sur un nom existant → AlreadyExists ; rmdir d'un dossier non vide → NotEmpty */ }
#[tokio::test] async fn rename_overwrites_existing_target() { /* a, b existent ; rename(a → b) → exec("cat b") == contenu de a, a NotFound */ }
#[tokio::test] async fn create_exclusive_on_existing_fails() { /* exclusive=true sur un fichier existant → Err(AlreadyExists), pas de troncature */ }
#[tokio::test] async fn create_truncates_only_when_asked() { /* f contient "abc" ; create(exclusive=false, truncate=false) → Ok, f contient "abc" ; truncate=true → taille 0 */ }
#[tokio::test] async fn non_utf8_and_nfd_names_round_trip() {
    /* exec("cd /home/test && touch $'\\xff\\xfe' && touch $'cafe\\xcc\\x81'") ;
       readdir contient ces octets exacts ; lookup(ROOT, ces octets) → Ok ;
       lookup avec la forme NFC b"caf\xc3\xa9" → NotFound (pas de normalisation) */ }
#[tokio::test] async fn setattr_truncate_and_mtime() { /* size=0 → getattr.size 0 ; mtime fixée → relue identique à la seconde */ }
```

- [ ] **Step 2 : vérifier l'échec** — `cargo test -p engine --test remote_fs_meta` → échec de compilation.

- [ ] **Step 3 : implémenter**

Chemins :
- chemin distant = `root` + `/` + chemin relatif, en octets (`SftpString::from(Vec<u8>)`) ;
- `follow_symlinks` choisit `stat` ou `lstat`. Avec `follow_symlinks`, `readdir` résout chaque entrée lien par un `stat` (lien cassé → attributs du `lstat` conservés).

Caches et invalidation :
- `readdir` boucle `opendir`/`readdir`/`close` sur le canal meta, construit le `Listing` (entrées et index), et remplit le cache d'attributs et la table d'inodes ;
- toute mutation invalide l'attribut de l'entrée, le listing du parent et l'entrée négative.

`rename` :
- capturer l'ino de la cible, s'il existe, **avant** `InodeTable::rename`, qui le retire ;
- `posix_rename` si disponible, sinon `remove(to)` toléré `NotFound`, puis `rename` ;
- ensuite `InodeTable::rename`, puis invalidation des caches d'attributs et de listings (source, cible, deux parents). La fermeture des handles en cache de la cible arrive avec le cache de handles (Task 14).

`create` :
- `exclusive` → `open(CREATE | WRITE | EXCLUDE)` ; sinon `open(CREATE | WRITE)`, plus `TRUNCATE` seulement si `truncate`. Le handle, ouvert sur `data_for(ino)` comme tout handle (Task 14), est refermé aussitôt ;
- si un handle d'écriture est utile juste après, la Task 14 le rouvre.

`SSH_FX_FAILURE` ambigu : après l'échec (`Io`) d'un `create` exclusif, d'un `mkdir` ou d'un `symlink`, un seul `lstat` du nom ; s'il existe → `AlreadyExists`. Après l'échec d'un `rmdir`, si le dossier existe toujours → `NotEmpty`. Sinon l'erreur reste `Io`.

- [ ] **Step 4 : vérifier** — `cargo test -p engine --test remote_fs_meta` → PASS.
- [ ] **Step 5 : commit** — `feat(engine): RemoteFs metadata ops with attr/dir/negative caches`

### Task 14 : `RemoteFs`, lecture, écriture, fsync et pannes d'écriture

**Files:**
- Modify: `crates/engine/src/fs/mod.rs`
- Create: `crates/engine/src/fs/io.rs`, `crates/engine/tests/remote_fs_io.rs`, `crates/engine/tests/write_faults.rs`

**Interfaces:**
- Consumes : `HandleCache`, `OpenHandle` (Task 11), `ReadAhead` (Task 12), `SftpChannels::data_for` (Task 9).
- Produces :
  - `RemoteFs::read(ino, offset: u64, len: u32) -> Result<(Vec<u8>, bool /*eof*/)>` ;
  - `RemoteFs::write(ino, offset: u64, data: &[u8]) -> Result<Attr>`, qui ne rend la main qu'une fois tous les acquittements reçus ;
  - `RemoteFs::fsync(ino) -> Result<()>` ;
  - `RemoteFs::on_write_error(&self) -> broadcast::Receiver<(Vec<u8> /*chemin*/, ErrorKind)>`, consommé par le worker (Task 21) pour l'événement `Log` d'erreur.

- [ ] **Step 1 : tests d'I/O**

```rust
#[tokio::test] async fn read_large_file_matches_sha256() { /* 256 MiB aléatoires côté serveur ; lecture séquentielle par blocs de 1 MiB → même sha256 */ }
#[tokio::test] async fn write_then_read_back() { /* 10 MiB par blocs de 1 MiB → `sha256sum` côté serveur identique */ }
#[tokio::test] async fn write_is_acked_before_return() { /* juste après le retour de write(), exec("stat -c %s") ≥ offset + len */ }
#[tokio::test] async fn write_and_read_beyond_4gib() { /* write(ino, 5 << 30, b"tail") ; getattr.size == (5 << 30) + 4 ; read renvoie b"tail" */ }
#[tokio::test] async fn rename_over_cached_file_serves_new_content() {
    /* écrire a="old", le lire (handle en cache) ; écrire tmp="new" ; rename(tmp → a) ; read(a) == "new" */ }
#[tokio::test] async fn fsync_calls_extension() { /* après un write (handle Write en cache), chaque fsync renvoie Ok et fait croître request_count() d'exactement 1 */ }
#[tokio::test] async fn idle_handles_are_closed() {
    /* n0 = exec("for p in $(pgrep sftp-server); do ls /proc/$p/fd; done | wc -l") ; lecture d'un fichier ;
       attendre HANDLE_IDLE + 2 s ; la même commande renvoie n0 */ }
```

- [ ] **Step 2 : tests de panne** (`tests/write_faults.rs`)

```rust
#[tokio::test] async fn disk_full_fails_the_write_call() {
    /* fichier dans /home/test/small (tmpfs 64 MiB) ; écrire 1 MiB à la fois jusqu'à Err ;
       Err.kind() == ErrorKind::Io ; un message est reçu sur on_write_error() ;
       le préfixe déclaré écrit (somme des Ok) est identique octet pour octet à `head -c N` côté serveur */ }
#[tokio::test] async fn permission_revoked_after_handle_expiry() {
    /* write sur f → Ok ; exec("chmod 0444 f") ; attendre HANDLE_IDLE + 2 s (le handle en cache est fermé) ;
       write suivant → Err(PermissionDenied) ; aucun Ok ne manque côté serveur */ }
#[tokio::test] async fn sshd_killed_beyond_window_fails() { /* docker pause pendant 8 s : le write en cours → Err(SessionLost) en moins de 15 s ; jamais Ok */ }
#[tokio::test] async fn fsync_unadvertised_is_unsupported() { /* TestServer::start_with_sftp_flags("-P fsync") : sftp-server n'annonce plus l'extension → can_fsync() == false ; fsync → Err, kind == Unsupported */ }
#[tokio::test] async fn fsync_refused_is_io_error() {
    /* write sur nullf (lien vers /dev/null, fsync annoncé) → Ok ; fsync → Err, kind == Io (EINVAL → SSH_FX_FAILURE).
       Si le noyau du banc ne le fait pas échouer : le signaler au contrôleur, qui tranche */ }
```

Pour `sshd_killed_beyond_window_fails`, la session est configurée avec `keepalive = 1 s` (dans `ConnectOptions.transport`) et `SessionConfig { reconnect_window: 3 s, max_attempts: 2, backoff_base: 100 ms, .. }` : le test reste rapide. Il ne passe vert qu'à la Task 15 ; d'ici là, il reste en `#[ignore = "Task 15"]`.

Ajouter `TestServer::start_with_sftp_flags(flags: &str)` au support (Task 8) : le conteneur démarre avec `Subsystem sftp /usr/lib/ssh/sftp-server <flags>`. Avec `-P fsync`, OpenSSH refuse la requête **et** retire l'extension de son annonce (`compose_extension` de `sftp-server.c`).

- [ ] **Step 3 : vérifier l'échec** — `cargo test -p engine --test remote_fs_io --test write_faults` → échec de compilation.

- [ ] **Step 4 : implémenter**

Lecture :
- handle `(ino, Read)` pris dans le cache, sinon `open(READ)` sur `data_for(ino)`, puis mise en cache comme `OpenHandle { chan, handle }` ; les handles évincés sont fermés sur leur canal `chan`. Toute requête sur un handle (`read`, `write`, `fsync`, `close`) part sur son canal `chan` ;
- `len` découpé en tranches de `ext.read_len`, lues en parallèle (`futures::future::try_join_all`) ;
- `Eof` signifie fin de fichier : on renvoie une lecture courte avec `eof = true` ;
- préchargement : par inode, un seul tampon `{ start, données | lecture en vol }`. Quand `ReadAhead` renvoie une plage, une tâche ne lit que la partie au-delà de ce qui est déjà en tampon ou en vol ; les lectures suivantes y piochent d'abord. Les tampons vivent dans une LRU globale de 16 inodes (≤ 128 MiB au pire), avec un commentaire `ponytail:` borne par nombre de tampons et non par octets, à revoir si la mémoire du worker compte.

Écriture :
- handle `(ino, Write)` ouvert en `WRITE` sur `data_for(ino)` ;
- `data` découpé en tranches de `ext.write_len` ;
- `write_nowait` pour chaque tranche sur le canal du handle, puis `try_join_all` ;
- la première erreur est renvoyée et publiée sur `on_write_error` ;
- en cas de succès, l'attribut en cache est mis à jour (`size = max`, `mtime = now`), le listing du parent et le tampon de préchargement de l'inode sont invalidés.

`fsync` :
- avec l'extension `fsync` (lue dans `Session::extensions()` à chaque appel), appel `fsync(handle Write)` sur le canal du handle, en ouvrant le handle sur `data_for(ino)` si besoin. Son erreur est renvoyée telle quelle ;
- sans elle, `Err(Error::Unsupported)`. Jamais de succès sans `fsync` réel : c'est ce qui permet aux adaptateurs de ne pas mentir sur la durabilité.

`rename` et `remove` par-dessus un fichier (Task 13) : `HandleCache::take(ino cible)`, avec l'ino capturé avant `InodeTable::rename`, et fermeture des handles retirés sur leur canal. C'est ce que vérifie `rename_over_cached_file_serves_new_content`.

Une tâche de fond, toutes les secondes, appelle `HandleCache::expire` et ferme les handles expirés.

- [ ] **Step 5 : vérifier** — `cargo test -p engine --test remote_fs_io --test write_faults` → PASS (le test ignoré reste ignoré).
- [ ] **Step 6 : commit** — `feat(engine): parallel acked writes, read-ahead, fsync, write-fault tests`

### Task 15 : reconnexion

**Files:**
- Modify: `crates/engine/src/ssh/session.rs`, `crates/engine/src/fs/mod.rs`, `crates/engine/src/fs/io.rs` (Task 14), `crates/engine/tests/write_faults.rs` (Task 14, retrait du `#[ignore]`)
- Create: `crates/engine/tests/reconnect.rs`

**Interfaces:**
- Consumes : `ssh::reconnect` (Task 8).
- Produces :
  - `pub enum SessionState { Up, Reconnecting { attempt: u32 }, Dead(ErrorKind) }` ;
  - `Session::open` garde la signature de la Task 9 ; cette tâche se sert du `reconnector` déjà stocké ;
  - `Session::state(&self) -> watch::Receiver<SessionState>` ;
  - dans `RemoteFs` (privé), par inode : `unsynced: Option<u64>`, la génération de session de la plus ancienne écriture acquittée et pas encore stabilisée par un `fsync` réussi.

- [ ] **Step 1 : tests** (avec `keepalive = 1 s` dans `ConnectOptions.transport`, et `SessionConfig { max_attempts: 8, backoff_base: 250 ms, backoff_max: 2 s, reconnect_window: 30 s, .. }` : environ 12 s de tentatives, de quoi couvrir un `restart()` du conteneur)

```rust
#[tokio::test] async fn restart_is_transparent_for_reads() {
    /* lire un fichier ; restart() du conteneur ; relire → Ok, même contenu ; generation() a augmenté ;
       l'état est passé par Reconnecting { attempt: 1 } puis Up */ }
#[tokio::test] async fn pause_shorter_than_window_recovers() { /* pause 5 s, unpause : un getattr lancé pendant la pause finit en Ok */ }
#[tokio::test] async fn non_idempotent_ops_fail_instead_of_retrying() { /* pause() ; lancer un rename ; le keepalive coupe la session → Err(SessionLost), sans nouvel essai ; puis unpause() */ }
#[tokio::test] async fn dead_after_max_attempts() { /* stop() ; l'état finit en Dead(SessionLost) après max_attempts tentatives ; channels() → Err(SessionLost) */ }
#[tokio::test] async fn fsync_refuses_after_reconnect_with_lost_cache() {
    /* f contient "AAAA", stabilisé ; fs.write(f, 0, "BBBB") → Ok ;
       perte simulée du cache du serveur : exec("printf AAAA > f") puis exec("pkill -f 'sshd-session: test@'") ;
       la reconnexion réussit (generation() a augmenté) ;
       fs.fsync(f) → Err, kind == Io ; on_write_error a publié le chemin de f ;
       sans cette règle, le fsync réussirait sur "AAAA" : c'est la régression visée */ }
#[tokio::test] async fn fsync_after_reconnect_without_pending_writes_is_ok() { /* write + fsync Ok ; pkill → reconnexion ; fsync → Ok (aucune fausse alerte) */ }
#[tokio::test] async fn writes_after_reconnect_sync_normally() { /* write, fsync Ok ; reconnexion ; nouveau write puis fsync → Ok */ }
#[tokio::test] async fn continuity_error_is_reported_once() { /* scénario de perte : 1er fsync → Err ; 2e fsync sans nouvelle écriture → Ok */ }
```

Retirer `#[ignore]` de `sshd_killed_beyond_window_fails` (Task 14).

- [ ] **Step 2 : vérifier l'échec** — `cargo test -p engine --test reconnect` → échec.

- [ ] **Step 3 : implémenter**

Détection : une erreur de transport (`ErrorKind::SessionLost`) remontée par une opération, ou `handle.is_closed()`, déclenche la reconnexion, une seule à la fois, par génération.

Boucle : tentatives `1..=max_attempts`, avec un backoff `min(backoff_base * 2^(n-1), backoff_max)` ; `reconnector()`, puis réouverture des canaux et relecture des extensions. Succès : génération + 1, puis `Up`. Échec : `Dead`.

`channels()` attend sur `watch` jusqu'à `Up` ou `Dead`, au plus `reconnect_window`.

`Session::extensions()` est mis à jour à chaque reconnexion. Un serveur qui n'annonce plus `fsync@openssh.com` après reconnexion fait renvoyer `Err(Unsupported)` aux `fsync` ; les chemins d'écriture des adaptateurs en font une erreur d'E/S (Tasks 17 et 20).

`RemoteFs` :
- quand la génération change, il vide le cache de handles et les tampons de préchargement ;
- il refait **une** fois les opérations idempotentes (`getattr`, `lookup`, `lookup_path`, `readdir`, `read`, `write` à offset, `setattr`, `fsync`, `readlink`, `statfs`) après une erreur de transport. Le nouvel essai enveloppe toute l'opération `RemoteFs` : il relit `generation()` et refait le contrôle de continuité ci-dessous, jamais le seul appel SFTP (sinon un `fsync` réessayé réussirait sur un contenu perdu, Review Focus 7) ;
- les autres opérations (`create`, `mkdir`, `remove`, `rmdir`, `rename`, `symlink`) renvoient l'erreur telle quelle.

Règle de continuité (spec §3) :
- `write` lit `generation()` **avant** d'envoyer ses tranches, puis, une fois tout acquitté, fait `unsynced = Some(min(unsynced.unwrap_or(gen), gen))`. On garde le minimum, car deux écritures concurrentes peuvent se terminer dans le désordre. Une écriture dont une partie a été acquittée sous l'ancienne génération puis rejouée garde donc l'ancienne génération : c'est le cas prudent ;
- `fsync` :
  - si `unsynced == Some(g)` avec `g != generation()`, effacer la marque, publier sur `on_write_error`, puis renvoyer `Err(Io("écritures non stabilisées avant une reconnexion ; contenu non garanti"))`, sans envoyer de `fsync` ;
  - sinon, noter un compteur d'écritures avant l'envoi, envoyer le `fsync`, et en cas de succès n'effacer la marque que si aucune écriture n'est arrivée entre-temps ;
- `remove` et `rename` par-dessus un inode effacent sa marque, puisque son contenu n'est plus joignable ;
- `ponytail:` une reconnexion sans perte réelle donne aussi l'erreur. Pour l'éviter, il faudrait garder une copie des écritures non stabilisées et les rejouer après reconnexion (mémoire bornée, puis écriture forcée en `FILE_SYNC`). À ajouter si ces fausses alertes gênent en pratique.

- [ ] **Step 4 : vérifier** — `cargo test -p engine --test reconnect --test write_faults` → PASS.
- [ ] **Step 5 : commit** — `feat(engine): transparent SSH reconnection with bounded wait`

---

## Jalon 3 : adaptateurs, worker, montage

### Task 16 : adaptateur NFS, lecture et métadonnées

**Files:**
- Create: `crates/engine/src/nfs.rs` (`#[cfg(unix)]`, compilé sous Linux pour la CI) et `crates/engine/tests/nfs_adapter.rs` (`#![cfg(unix)]`)

**Interfaces:**
- Consumes : l'API de `RemoteFs` (Tasks 13 et 14).
- Produces :
  - `pub struct NfsAdapter { fs: Arc<RemoteFs>, uid: u32, gid: u32 }` ;
  - `NfsAdapter::new(fs: Arc<RemoteFs>) -> Self` : `uid`/`gid` du processus (`libc::getuid`/`getgid`) ;
  - `impl nfs3_server::vfs::NfsReadFileSystem for NfsAdapter`, avec `type Handle = FileHandleU64` (la valeur est l'`Ino`) ;
  - `pub fn to_nfsstat(e: &Error) -> nfsstat3` : la table de la Task 5, en `match` exhaustif sur `ErrorKind` (sans `_`), pour les opérations de métadonnées.

- [ ] **Step 1 : tests** (appels directs aux méthodes du trait, sans montage, contre `TestServer`)

```rust
#[test] fn error_mapping() { /* chaque variante d'ErrorKind → le nfsstat3 de la table de la Task 5 */ }
#[tokio::test] async fn readdirplus_resumes_after_cookie() { /* dossier de 5 fichiers ; cookie de la 2e entrée → l'itérateur rend les entrées 3 à 5 puis Eof */ }
#[tokio::test] async fn readdirplus_resumes_after_removed_cookie() { /* cookie d'une entrée supprimée entre deux pages → reprise aux entrées d'ino supérieur, jamais NFS3ERR_BAD_COOKIE (le client macOS traite BAD_COOKIE comme une fin de listing silencieuse) */ }
#[tokio::test] async fn getattr_reports_local_owner() { /* fattr3.uid == getuid() */ }
```

- [ ] **Step 2 : vérifier l'échec** — `cargo test -p engine --test nfs_adapter` → échec de compilation.

- [ ] **Step 3 : implémenter**

Correspondance des types :
- `FileHandleU64` correspond directement à `Ino`, `fileid3` aussi ;
- `Attr` → `fattr3` : type, mode = perm sur les 12 bits bas seulement (RFC 1813 `mode3`, sans bits de type), `nlink` = 1 (fichier) ou 2 (dossier), uid/gid locaux, tailles, horodatages. En lecture seule (`!fs.can_fsync()`), le mode perd ses bits d'écriture (`mode & !0o222`), dans `getattr` comme dans READDIRPLUS.

`readdirplus(dir, cookie)` : liste `fs.readdir(dir)` (`Arc<Listing>`, trié par ino) ; le cookie d'une entrée est son `ino`, `0` = début. La reprise se fait par `entries.partition_point(|e| e.attr.ino <= cookie)` : les inos sont attribués de façon monotone, donc un cookie dont l'entrée a disparu reprend au bon endroit et les nouvelles entrées arrivent en fin. Jamais de `NFS3ERR_BAD_COOKIE` (macOS le traite comme EOF, `nfs_vnops.c`). L'itérateur rend les `DirEntryPlus` suivants puis `NextResult::Eof` ; `nfs3_server` découpe lui-même en pages selon `maxcount`. `readdir` et `fsinfo` gardent leur implémentation par défaut.

- [ ] **Step 4 : vérifier** — `cargo test -p engine --test nfs_adapter` → PASS, puis **Step 5 : commit** — `feat(engine): NFSv3 read-side adapter over RemoteFs`

### Task 17 : écritures NFS, `COMMIT` et lecture seule, testés sur le fil

**Files:**
- Modify: `crates/engine/src/nfs.rs`
- Create: `crates/engine/tests/nfs_wire.rs` (`#![cfg(unix)]`)

**Interfaces:**
- Consumes : `RemoteFs::write`, `fsync`, `can_fsync` (Tasks 13 et 14), `NfsAdapter` (Task 16).
- Produces :
  - `impl nfs3_server::vfs::NfsFileSystem for NfsAdapter` ;
  - `pub async fn serve(adapter: NfsAdapter, export: &str, generation: u64) -> Result<(u16, JoinHandle<io::Result<()>>)>` : `NFSTcpListener::bind_with_generation("127.0.0.1:0", adapter, generation)`, `with_export_name(export)`, port lu par `get_listen_port()`, `handle_forever` lancé en tâche (ces deux méthodes viennent du trait `NFSTcp`, à importer). `generation` fixe le verifier d'écriture : le worker le fixe une seule fois (Task 21).

- [ ] **Step 1 : tests** (`tests/nfs_wire.rs`, de vraies requêtes RPC envoyées par `nfs3_client` à l'adaptateur servi en local, au-dessus de `TestServer`)

Un helper `wire(&TestServer) -> Nfs3Connection` enchaîne `RemoteFs`, `NfsAdapter` et `serve`, puis `Nfs3ConnectionBuilder::new(TokioConnector, "127.0.0.1", "/<export>")` avec `.mount_port(p).nfs3_port(p).connect_from_privileged_port(false).mount()`.

```rust
#[tokio::test] async fn write_honours_each_stable_level() {
    /* pour stable ∈ {UNSTABLE, DATA_SYNC, FILE_SYNC} : WRITE3 de 4 KiB → NFS3_OK ;
       committed == UNSTABLE si stable == UNSTABLE, sinon FILE_SYNC (jamais plus faible que stable) ;
       count == 4096 ; contenu identique côté serveur */ }
#[tokio::test] async fn commit_keeps_verifier() { /* WRITE UNSTABLE puis COMMIT(offset 0, count 0) → NFS3_OK ; verf de COMMIT == verf du WRITE, et identique sur un second COMMIT */ }
#[tokio::test] async fn readdirplus_pagination_yields_each_entry_once() {
    /* exec("mkdir big && cd big && seq 1 10001 | xargs touch") ;
       READDIRPLUS avec maxcount = 8 KiB, en suivant cookie et cookieverf, jusqu'à eof ;
       noms collectés == ensemble des 10 001 noms, sans doublon */ }
#[tokio::test] async fn no_fsync_ext_means_read_only() {
    /* TestServer::start_with_sftp_flags("-P fsync") ; READ → NFS3_OK ;
       WRITE (les trois niveaux), CREATE, SETATTR et COMMIT → NFS3ERR_ROFS ; GETATTR → mode & 0o222 == 0 */ }
#[tokio::test] async fn stable_write_and_commit_fail_when_session_dies() {
    /* config courte de la Task 14 ; docker pause au-delà de la fenêtre :
       WRITE FILE_SYNC et COMMIT → NFS3ERR_IO, jamais NFS3_OK */ }
#[tokio::test] async fn commit_refused_after_reconnect_with_lost_cache() {
    /* WRITE UNSTABLE "BBBB" sur f (qui contenait "AAAA", stabilisé) → NFS3_OK, verf V ;
       exec("printf AAAA > f") puis exec("pkill -f 'sshd-session: test@'") → la reconnexion réussit ;
       COMMIT(f) → NFS3ERR_IO (jamais NFS3_OK avec verf V) ;
       même scénario, puis WRITE FILE_SYNC sur f → NFS3ERR_IO */ }
#[tokio::test] async fn commit_refused_is_nfs3err_io() {
    /* sur nullf (fsync annoncé mais refusé, EINVAL) : WRITE UNSTABLE → NFS3_OK ; COMMIT → NFS3ERR_IO ;
       WRITE DATA_SYNC et FILE_SYNC → NFS3ERR_IO, jamais NFS3_OK */ }
```

- [ ] **Step 2 : vérifier l'échec** — `cargo test -p engine --test nfs_wire` → échec de compilation.

- [ ] **Step 3 : implémenter**

- Lecture seule : `capabilities()` renvoie `ReadOnly` si `!fs.can_fsync()`, ce qui restreint aussi les réponses `ACCESS`. Une seule fonction `ensure_writable()`, appelée en tête de chaque méthode d'écriture, `COMMIT` compris, renvoie `NFS3ERR_ROFS`. On ne dépend donc pas des procédures que `nfs3_server` filtre lui-même. Les bits d'écriture sont retirés des attributs (Task 16).
- `write(id, offset, data, stable)` :
  - `fs.write(ino, offset, data)`, qui répond après tous les acquittements ;
  - si `stable != UNSTABLE`, `fs.fsync(ino)` ;
  - erreurs, correspondance propre au chemin d'écriture (spec §3) : `ensure_writable` → `NFS3ERR_ROFS`, `PermissionDenied` → `NFS3ERR_ACCES`, toute autre → `NFS3ERR_IO` (`to_nfsstat` reste pour les métadonnées) ;
  - en cas de succès, renvoie `(fattr3, UNSTABLE)` pour `UNSTABLE`, `(fattr3, FILE_SYNC)` sinon.
- `commit(id, offset, count)` → `fs.fsync(ino)` sur le fichier entier, ce que la RFC autorise pour toute plage ; toute erreur → `NFS3ERR_IO`.
- `create` → `fs.create(exclusive = false, truncate = sattr3.size == Some(0))` ; `create_exclusive` → `exclusive = true`.
- `remove` : si l'échec vient d'un dossier, essayer `rmdir`, car NFS n'envoie qu'une procédure pour les deux.
- `rename`, `mkdir`, `symlink`, `setattr` : appel direct à `RemoteFs`.

- [ ] **Step 4 : vérifier** — `cargo test -p engine --test nfs_wire --test nfs_adapter` → PASS.
- [ ] **Step 5 : commit** — `feat(engine): RFC 1813 write stability and COMMIT over fsync@openssh.com`

### Task 18 : montage macOS

**Files:**
- Create: `crates/engine/src/mount/mod.rs`, `crates/engine/src/mount/macos.rs` (`#[cfg(target_os = "macos")]` pour les fonctions qui lancent des commandes ; parseurs purs testés partout)
- Create: `crates/engine/tests/macos_mount.rs` (`#![cfg(target_os = "macos")]` ; `nfs3_server` en dev-dependency avec la feature `memfs`)

**Interfaces:**
- Consumes : la voie de montage et les options de verrou retenues à la Task 2 (`mount_nfs`, `locallocks` seul).
- Produces :
  - `pub fn mount_nfs_args(port: u16, export: &str, target: &Path, read_only: bool) -> Vec<OsString>` : `read_only` ajoute `,rdonly` à la fin des options ;
  - `pub fn parse_mount_table(out: &str) -> Vec<MountEntry>`, avec `pub struct MountEntry { pub source: String, pub target: PathBuf, pub fstype: String }` ;
  - `pub fn read_mount_table() -> Result<Vec<MountEntry>>` : lance `/sbin/mount` et passe sa sortie à `parse_mount_table` (utilisé par `cleanup_orphan` et le worker, Task 21) ;
  - `pub fn preflight(target: &Path, table: &[MountEntry]) -> Result<()>` : crée le dossier avec `create_dir_all` s'il manque (sinon `mount_nfs` échoue en `realpath …: No such file or directory`, code 2), puis le canonicalise ; `MountPointBusy` s'il est déjà monté (comparaison avec les cibles de la table, qui sont des chemins canonicalisés) ou non vide (un `.DS_Store` seul ne compte pas) ; `Error::Io` si la cible n'est pas absolue ou finit par `..` ;
  - `pub async fn mount(port, export, target, read_only: bool) -> Result<()>` ;
  - `pub async fn unmount(target, force: bool) -> Result<()>` : `umount`, ou `diskutil unmount force` si `force` ;
  - `pub async fn cleanup_orphan(target: &Path) -> Result<bool>` : force le démontage si `target` canonicalisé apparaît dans la table avec une source `localhost:/…` en `nfs`.

- [ ] **Step 1 : tests**

```rust
#[test] fn mount_args_are_exact() {
    let opts = "vers=3,tcp,port=4242,mountport=4242,locallocks,soft,intr,timeo=400,retrans=2,rsize=1048576,wsize=1048576,acregmax=5,acdirmax=5";
    assert_eq!(mount_nfs_args(4242, "abc", Path::new("/Users/u/Mounts/web"), false),
      ["-o", opts, "localhost:/abc", "/Users/u/Mounts/web"].map(OsString::from));
    assert_eq!(mount_nfs_args(4242, "abc", Path::new("/Users/u/Mounts/web"), true)[1], OsString::from(format!("{opts},rdonly")));
}
#[test] fn parses_macos_mount_output() {
    let t = parse_mount_table("localhost:/abc on /Users/u/Mounts/web (nfs, nodev, nosuid, mounted by u)\n/dev/disk3s1 on / (apfs, local)\n");
    assert_eq!(t[0], MountEntry { source: "localhost:/abc".into(), target: "/Users/u/Mounts/web".into(), fstype: "nfs".into() });
    let s = parse_mount_table("localhost:/abc on /Users/u/Mounts/My Server (nfs, nodev, nosuid, mounted by u)\n");
    assert_eq!(s[0].target, PathBuf::from("/Users/u/Mounts/My Server"));
}
#[test] fn preflight_rejects_non_empty_and_mounted() { /* dossier temporaire avec un fichier → MountPointBusy ; cible présente dans la table → MountPointBusy ; dossier absent → créé, Ok */ }
```

`tests/macos_mount.rs`, contre un `nfs3_server::memfs::MemFs` servi sur `127.0.0.1:0` (pas de SSH, lancé par le job CI `macos`) :

```rust
#[tokio::test] async fn mount_table_holds_canonical_target() {
    /* cible = dossier absent sous un chemin non canonique (TMPDIR, lien vers /private/var) ;
       preflight la crée ; mount → Ok ; read_mount_table() contient target.canonicalize() ;
       cleanup_orphan(chemin non canonique) == Ok(true) ; la table ne la contient plus */ }
#[tokio::test] async fn open_file_makes_unmount_busy() {
    /* mount ; ouvrir un fichier du montage et garder le File ; unmount(force=false) → Err(MountPointBusy) ;
       drop(File) ; unmount(force=false) → Ok. Un cwd du processus dans le montage ne bloque pas umount
       (spike de la Task 2) : le test n'utilise que le fichier ouvert */ }
```

Le chemin de montage peut contenir des espaces (« Mounts/My Server ») : le second cas de `parses_macos_mount_output` le couvre ; la ligne se découpe sur le premier ` on ` et le dernier ` (`.

- [ ] **Step 2 : vérifier l'échec** (`cargo test -p engine --lib mount` et `cargo test -p engine --test macos_mount`), puis **Step 3 : implémenter** : `mount`, `unmount` et `cleanup_orphan` avec `tokio::process::Command` ; `read_mount_table`, synchrone, avec `std::process::Command`. Un code de sortie non nul donne `Error::Io(stderr)` ; `EBUSY` au démontage donne `MountPointBusy` (déclenché par un fichier ouvert, pas par un cwd ; non vérifié avant `open_file_makes_unmount_busy` : si `umount` ne renvoie pas `EBUSY`, le signaler au contrôleur).
- [ ] **Step 4 : vérifier** — `cargo test -p engine --lib mount` et `cargo test -p engine --test macos_mount` (sur macOS) → PASS.
- [ ] **Step 5 : commit** — `feat(engine): macOS NFS mount, unmount, orphan cleanup`

### Task 19 : liaisons FFI WinFsp (`winfsp-ffi`)

`winfsp` 0.13.2 et `winfsp-sys` 0.12.1 sont sous GPL-3.0 sans exception (`docs/spikes.md`, « WinFsp ») ; Amarre est `MIT OR Apache-2.0`. Amarre déclare donc lui-même la partie de l'API C de WinFsp dont l'adaptateur a besoin. WinFsp est sous GPLv3 avec une exception FLOSS (`License.txt` du dépôt WinFsp) qui permet à un programme sous licence conforme à l'Open Source Definition de se lier à `winfsp-x64.dll`. Ne rien reprendre du code de winfsp-rs : les déclarations viennent des en-têtes de WinFsp.

Référence : `inc/winfsp/fsctl.h` et `inc/winfsp/winfsp.h` du tag `v2.1` de github.com/winfsp/winfsp (commit `ddca7bd`), la version qu'installe `choco install winfsp`. Chaque déclaration porte un commentaire `// winfsp v2.1, <fichier>:<ligne>`, et l'en-tête de `sys.rs` rappelle le tag.

**Files:**
- Create: `crates/winfsp-ffi/Cargo.toml` (`name = "winfsp-ffi"`, `license = "MIT OR Apache-2.0"`, `publish = false` ; `windows-sys = { version = "0.101", features = ["Win32_Foundation", "Win32_System_LibraryLoader", "Win32_System_Registry"] }` en `[target.'cfg(windows)'.dependencies]` ; aucune autre dépendance, aucun `build.rs`)
- Create: `crates/winfsp-ffi/src/lib.rs` (`#![cfg(windows)]` : la crate est vide sur les autres OS ; `compile_error!` si `target_arch` n'est pas `x86_64`, seule cible Windows distribuée), `crates/winfsp-ffi/src/sys.rs` (types, constantes, assertions de disposition), `crates/winfsp-ffi/src/load.rs` (chargeur)
- Create: `crates/winfsp-ffi/tests/smoke.rs` (`#![cfg(windows)]`)

**Interfaces:**
- Produces (`winfsp_ffi::sys`, `#[repr(C)]`, noms et ordre des champs du C, `#![allow(non_snake_case, non_camel_case_types)]`). Types Win32 : `NTSTATUS` de `windows-sys` (`i32`), `BOOLEAN` = `u8` (absent de `windows_sys::Win32::Foundation` en 0.101), `ULONG` = `u32`, `SIZE_T` = `usize`, `PWSTR` = `*mut u16`, `PVOID` = `*mut c_void`.
  - `FSP_FSCTL_VOLUME_PARAMS`, **504 octets** (fsctl.h:192-266) : `Version: u16, SectorSize: u16, SectorsPerAllocationUnit: u16, MaxComponentLength: u16, VolumeCreationTime: u64, VolumeSerialNumber: u32, TransactTimeout: u32, IrpTimeout: u32, IrpCapacity: u32, FileInfoTimeout: u32, Flags: u32, Prefix: [u16; 192], FileSystemName: [u16; 16], AdditionalFlags: u32, VolumeInfoTimeout: u32, DirInfoTimeout: u32, SecurityTimeout: u32, StreamInfoTimeout: u32, EaTimeout: u32, FsextControlCode: u32, Reserved32: [u32; 1], Reserved64: [u64; 2]`. Les 32 champs de bits `UINT32 …:1` du C (fsctl.h:206-235) sont regroupés dans `Flags` (MSVC les range à partir du bit de poids faible) ; constantes `pub const` : `CASE_SENSITIVE_SEARCH = 1 << 0`, `CASE_PRESERVED_NAMES = 1 << 1`, `UNICODE_ON_DISK = 1 << 2`, `READ_ONLY_VOLUME = 1 << 9`, `FLUSH_AND_PURGE_ON_CLEANUP = 1 << 14`, `UM_FILE_CONTEXT_IS_USER_CONTEXT2 = 1 << 16`. Les bits V1 (`AdditionalFlags`, fsctl.h:241-246) restent à 0 : le pilote dérive alors tous les délais de `FileInfoTimeout`.
  - `FSP_FSCTL_VOLUME_INFO`, **88 octets** (fsctl.h:268-275) : `TotalSize: u64, FreeSize: u64, VolumeLabelLength: u16 /* en octets */, VolumeLabel: [u16; 32]`.
  - `FSP_FSCTL_FILE_INFO`, **72 octets** (fsctl.h:277-291) : `FileAttributes: u32, ReparseTag: u32, AllocationSize: u64, FileSize: u64, CreationTime: u64, LastAccessTime: u64, LastWriteTime: u64, ChangeTime: u64, IndexNumber: u64, HardLinks: u32, EaSize: u32`.
  - `FSP_FSCTL_DIR_INFO`, **104 octets** (fsctl.h:299-311) : `Size: u16, FileInfo: FSP_FSCTL_FILE_INFO, Padding: [u8; 24] /* union NextOffset/Padding */, FileNameBuf: [u16; 0] /* membre flexible */`.
  - `FSP_FILE_SYSTEM_INTERFACE`, **64 pointeurs** (winfsp.h:193-1093, assertion winfsp.h:1094) : une entrée `Option<unsafe extern "C" fn(…)>` par membre, dans l'ordre du C. Typées, celles de la Task 20, à leur index : 0 `GetVolumeInfo(fs, *mut FSP_FSCTL_VOLUME_INFO)` ; 2 `GetSecurityByName(fs, FileName: PWSTR, PFileAttributes: *mut u32, SecurityDescriptor: PVOID, PSecurityDescriptorSize: *mut usize)` ; 3 `Create(fs, FileName, CreateOptions: u32, GrantedAccess: u32, FileAttributes: u32, SecurityDescriptor: PVOID, AllocationSize: u64, PFileContext: *mut PVOID, FileInfo: *mut FSP_FSCTL_FILE_INFO)` ; 4 `Open(fs, FileName, CreateOptions: u32, GrantedAccess: u32, PFileContext: *mut PVOID, FileInfo)` ; 5 `Overwrite(fs, FileContext: PVOID, FileAttributes: u32, ReplaceFileAttributes: BOOLEAN, AllocationSize: u64, FileInfo)` ; 6 `Cleanup(fs, FileContext, FileName: PWSTR, Flags: u32)` sans retour ; 7 `Close(fs, FileContext)` sans retour ; 8 `Read(fs, FileContext, Buffer: PVOID, Offset: u64, Length: u32, PBytesTransferred: *mut u32)` ; 9 `Write(fs, FileContext, Buffer, Offset: u64, Length: u32, WriteToEndOfFile: BOOLEAN, ConstrainedIo: BOOLEAN, PBytesTransferred: *mut u32, FileInfo)` ; 10 `Flush(fs, FileContext, FileInfo)` ; 11 `GetFileInfo(fs, FileContext, FileInfo)` ; 12 `SetBasicInfo(fs, FileContext, FileAttributes: u32, CreationTime: u64, LastAccessTime: u64, LastWriteTime: u64, ChangeTime: u64, FileInfo)` ; 13 `SetFileSize(fs, FileContext, NewSize: u64, SetAllocationSize: BOOLEAN, FileInfo)` ; 15 `Rename(fs, FileContext, FileName: PWSTR, NewFileName: PWSTR, ReplaceIfExists: BOOLEAN)` ; 18 `ReadDirectory(fs, FileContext, Pattern: PWSTR, Marker: PWSTR, Buffer: PVOID, Length: u32, PBytesTransferred: *mut u32)` ; 26 `SetDelete(fs, FileContext, FileName: PWSTR, DeleteFile: BOOLEAN)`. Toutes renvoient `NTSTATUS` sauf `Cleanup` et `Close`. Les autres (1, 14, 16, 17, 19 à 25, 27 à 32) sont `Option<unsafe extern "C" fn()>`, suivies de `Reserved: [Option<unsafe extern "C" fn()>; 31]`. Convention `extern "C"` : l'en-tête n'en déclare aucune (`FSP_API` = `__declspec(dllimport)`, winfsp.h:38-42) ; sur x64, `"C"` et `"system"` sont la même.
  - `FSP_FILE_SYSTEM`, **792 octets** en 64 bits (winfsp.h:1096-1117, assertion winfsp.h:1118-1121) : tous les champs du C sont déclarés pour pouvoir vérifier la taille (`Version: u16, UserContext: PVOID, VolumeName: [u16; 256], VolumeHandle: HANDLE, EnterOperation, LeaveOperation: Option<…>, Operations: [Option<…>; 22], Interface: *const FSP_FILE_SYSTEM_INTERFACE, DispatcherThread: HANDLE, DispatcherThreadCount: u32, DispatcherResult: NTSTATUS, MountPoint: PWSTR, MountHandle: HANDLE, DebugLog: u32, OpGuardStrategy: i32, OpGuardLock: PVOID /* SRWLOCK */, UmFileContextIsUserContext2: BOOLEAN, UmFileContextIsFullContext: BOOLEAN, UmFlags: u16 /* 3 champs de bits */`). Amarre ne lit et n'écrit que `UserContext`.
  - constantes : `DISK_DEVICE_NAME = "WinFsp.Disk"` (fsctl.h:52), `CLEANUP_DELETE: u32 = 0x01` (winfsp.h:151), `DLL_NAME = "winfsp-x64.dll"` et `REG_KEY = r"SOFTWARE\WOW6432Node\WinFsp"`, valeur `InstallDir` (fsctl.h:48 et 75-77, `FspLoad` winfsp.h:2186-2230).
- Produces (`winfsp_ffi`) :
  - `pub struct Api`, un champ `unsafe extern "C" fn` par fonction exportée par la DLL (toutes `FSP_API`) :
    - `FspFileSystemCreate(DevicePath: PWSTR, VolumeParams: *const FSP_FSCTL_VOLUME_PARAMS, Interface: *const FSP_FILE_SYSTEM_INTERFACE, PFileSystem: *mut *mut FSP_FILE_SYSTEM) -> NTSTATUS` (winfsp.h:1157) ;
    - `FspFileSystemDelete(*mut FSP_FILE_SYSTEM)` (winfsp.h:1167) ;
    - `FspFileSystemSetMountPoint(*mut FSP_FILE_SYSTEM, MountPoint: PWSTR) -> NTSTATUS` (winfsp.h:1187) ;
    - `FspFileSystemRemoveMountPoint(*mut FSP_FILE_SYSTEM)` (winfsp.h:1196) ;
    - `FspFileSystemStartDispatcher(*mut FSP_FILE_SYSTEM, ThreadCount: u32) -> NTSTATUS` (winfsp.h:1212) ;
    - `FspFileSystemStopDispatcher(*mut FSP_FILE_SYSTEM)` (winfsp.h:1219) ;
    - `FspFileSystemAcquireDirectoryBuffer(PDirBuffer: *mut PVOID, Reset: BOOLEAN, PResult: *mut NTSTATUS) -> BOOLEAN` (winfsp.h:1811) ;
    - `FspFileSystemFillDirectoryBuffer(PDirBuffer: *mut PVOID, DirInfo: *mut FSP_FSCTL_DIR_INFO, PResult: *mut NTSTATUS) -> BOOLEAN` (winfsp.h:1813) ;
    - `FspFileSystemReleaseDirectoryBuffer(PDirBuffer: *mut PVOID)` (winfsp.h:1815) ;
    - `FspFileSystemReadDirectoryBuffer(PDirBuffer: *mut PVOID, Marker: PWSTR, Buffer: PVOID, Length: u32, PBytesTransferred: *mut u32)` (winfsp.h:1816) ;
    - `FspFileSystemDeleteDirectoryBuffer(PDirBuffer: *mut PVOID)` (winfsp.h:1819).

    Pas de `FspFileSystemAddDirInfo` : `FspFileSystemReadDirectoryBuffer` termine lui-même la réponse. Pas de `FspFileSystemSetOperationGuardStrategy` : c'est une fonction `static inline` de l'en-tête (winfsp.h:1368), et `FspFileSystemCreate` pose déjà la stratégie fine.
  - `#[derive(Debug, Clone, PartialEq, Eq)] pub enum LoadError { NotInstalled, DllNotFound(u32 /* GetLastError */), MissingSymbol(&'static str) }` ;
  - `pub fn load_from(install_dir: &Path) -> Result<Api, LoadError>` : `LoadLibraryW` du chemin absolu `install_dir\bin\winfsp-x64.dll` (`InstallDir` finit par `\` ; `Path::join` couvre les deux formes), puis `GetProcAddress` de chaque symbole, converti par `transmute` vers son type. Le module n'est jamais libéré (durée du processus) ;
  - `pub fn api() -> Result<&'static Api, LoadError>` : `RegGetValueW(HKEY_LOCAL_MACHINE, REG_KEY, "InstallDir", RRF_RT_REG_SZ, …)` (clé ou valeur absente → `NotInstalled`), puis `load_from`, résultat gardé dans un `OnceLock<Result<Api, LoadError>>`. Contrairement à `FspLoad` (winfsp.h:2212), pas d'essai du nom nu dans le chemin de recherche des DLL : un `winfsp-x64.dll` posé à côté de l'exécutable ou dans le dossier courant ne doit jamais être chargé.

- [ ] **Step 1 : tests**

Dans `src/sys.rs`, évaluées à la compilation (donc aussi par `cargo check --target x86_64-pc-windows-msvc`) :

```rust
const _: () = assert!(size_of::<FSP_FSCTL_VOLUME_PARAMS>() == 504);                  // fsctl.h:266
const _: () = assert!(offset_of!(FSP_FSCTL_VOLUME_PARAMS, Flags) == 36);
const _: () = assert!(offset_of!(FSP_FSCTL_VOLUME_PARAMS, FileSystemName) == 424);
const _: () = assert!(offset_of!(FSP_FSCTL_VOLUME_PARAMS, AdditionalFlags) == 456);  // sizeof V0, fsctl.h:259
const _: () = assert!(size_of::<FSP_FSCTL_VOLUME_INFO>() == 88);                     // fsctl.h:275
const _: () = assert!(size_of::<FSP_FSCTL_FILE_INFO>() == 72);                       // fsctl.h:291
const _: () = assert!(size_of::<FSP_FSCTL_DIR_INFO>() == 104);                       // fsctl.h:311
const _: () = assert!(offset_of!(FSP_FSCTL_DIR_INFO, FileNameBuf) == 104);
const _: () = assert!(size_of::<FSP_FILE_SYSTEM_INTERFACE>() == 64 * size_of::<usize>()); // winfsp.h:1094
const _: () = assert!(offset_of!(FSP_FILE_SYSTEM_INTERFACE, ReadDirectory) == 18 * size_of::<usize>());
const _: () = assert!(offset_of!(FSP_FILE_SYSTEM_INTERFACE, SetDelete) == 26 * size_of::<usize>());
const _: () = assert!(size_of::<FSP_FILE_SYSTEM>() == 792);                          // winfsp.h:1118-1121
const _: () = assert!(offset_of!(FSP_FILE_SYSTEM, UserContext) == 8);
```

`tests/smoke.rs` (pas `#[ignore]` : le job CI `windows` installe WinFsp) :

```rust
#[test] fn bogus_install_dir_is_dll_not_found() {
    assert!(matches!(load_from(Path::new(r"C:\amarre-no-winfsp")), Err(LoadError::DllNotFound(_)))); }
#[test] fn create_and_delete_without_mount() {
    /* api() → Ok ; VolumeParams à zéro puis Version = 504, SectorSize = 4096, SectorsPerAllocationUnit = 1, FileInfoTimeout = 5000,
       Flags = CASE_SENSITIVE_SEARCH | CASE_PRESERVED_NAMES | UNICODE_ON_DISK | UM_FILE_CONTEXT_IS_USER_CONTEXT2, FileSystemName = "amarre-smoke" ;
       interface à zéro (aucun callback) ; FspFileSystemCreate("WinFsp.Disk") == STATUS_SUCCESS et pointeur non nul ;
       UserContext écrit puis relu ; FspFileSystemDelete. Ni SetMountPoint ni StartDispatcher : aucun lecteur n'apparaît */ }
```

- [ ] **Step 2 : vérifier l'échec** — depuis macOS, `cargo check -p winfsp-ffi --target x86_64-pc-windows-msvc` (après `rustup target add x86_64-pc-windows-msvc`) → échec de compilation ; sur le runner Windows, `cargo test -p winfsp-ffi` → idem.

- [ ] **Step 3 : implémenter** `sys.rs` et `load.rs` selon les Interfaces. Chaînes larges : `OsStr::encode_wide` suivi d'un `0`. Un symbole introuvable donne `MissingSymbol("<nom C>")`.

- [ ] **Step 4 : vérifier** — depuis macOS : `cargo check -p winfsp-ffi --target x86_64-pc-windows-msvc` et `cargo clippy -p winfsp-ffi --target x86_64-pc-windows-msvc -- -D warnings` → OK (les assertions de disposition passent) ; `cargo test -p winfsp-ffi` sur macOS compile une crate vide. Job CI `windows` : `cargo test -p winfsp-ffi` → PASS (hors Windows : « non vérifié par l'implémenteur », le contrôleur lit le log CI).
- [ ] **Step 5 : commit** — `feat(winfsp-ffi): hand-written WinFsp 2.1 bindings with runtime DLL loading`

### Task 20 : adaptateur WinFsp

**Files:**
- Create: `crates/engine/src/mount/winfsp/mod.rs` (préflight, lettres, `to_ntstatus`, `WinFspMount`), `crates/engine/src/mount/winfsp/callbacks.rs` (les 16 callbacks `extern "C"`, `guard`, la `static INTERFACE`), `crates/engine/src/mount/winfsp/context.rs` (`FileContext`, tampon de listing, conversions de chemins, de dates et de `FSP_FSCTL_FILE_INFO`) ; le module est `#[cfg(windows)]`. Dans `crates/engine/Cargo.toml`, en `[target.'cfg(windows)'.dependencies]` : `winfsp-ffi = { path = "../winfsp-ffi" }` et `windows-sys = { version = "0.101", features = ["Win32_Foundation", "Win32_Storage_FileSystem", "Wdk_Storage_FileSystem"] }` (constantes `STATUS_*`, `FILE_ATTRIBUTE_*`, `FILE_DIRECTORY_FILE`). Pas de `build.rs`.
- Modify: `crates/engine/src/config.rs` (`WINFSP_DISPATCHER_THREADS`, Global Constraints)
- Create: `crates/engine/tests/winfsp_mount.rs` (`#![cfg(windows)]`)

**Interfaces:**
- Consumes : `winfsp_ffi::{api, Api, LoadError, sys::*}` (Task 19) ; `RemoteFs` (Tasks 13 et 14) : `lookup_path`, `getattr`, `readdir`, `create`, `mkdir`, `setattr`, `remove`, `rmdir`, `rename`, `read`, `write`, `fsync`, `statfs`, `can_fsync`.
- Produces (`engine::mount::winfsp`) :
  - `pub fn to_ntstatus(e: &Error) -> NTSTATUS` : la table de la Task 5, en `match` exhaustif sur `ErrorKind` (sans `_`), pour les callbacks hors écriture ;
  - `pub fn first_free_drive_letter(in_use: impl Fn(char) -> bool) -> Option<char>` (de `Z` vers `D`) : produit pour la lettre par défaut proposée par l'UI du plan 2 ; aucun consommateur dans ce plan ;
  - `pub fn check_drive_free(letter: char) -> Result<()>` : `MountPointBusy` si la lettre est prise ; aucun appel WinFsp ni `RemoteFs` ;
  - `pub fn prepare_dir_target(target: &Path) -> Result<()>` : le parent doit exister (sinon `MountPointBusy`) ; cible absente → `Ok` ; dossier vide → supprimé, puis `Ok` (WinFsp exige un dossier inexistant) ; non vide ou fichier → `MountPointBusy`. Que du `std::fs` ;
  - `pub fn preflight(target: &MountTarget) -> Result<()>` : `Drive` → `check_drive_free`, `Path` → `prepare_dir_target` ;
  - `impl From<winfsp_ffi::LoadError> for Error` : toujours `WinFspMissing`, le détail part dans un `tracing::warn!` ;
  - `pub struct WinFspMount` (`unsafe impl Send` : deux pointeurs bruts, déplacés vers `spawn_blocking` par le worker) ;
  - `WinFspMount::start(fs: Arc<RemoteFs>, rt: tokio::runtime::Handle, target: &MountTarget, label: &str) -> Result<WinFspMount>` : la cible a déjà passé `preflight` (Task 21) ;
  - `WinFspMount::stop(self)` : synchrone et bloquant, c'est `drop(self)` ; le `Drop` fait le démontage, pour qu'un montage oublié libère quand même le volume.

- [ ] **Step 1 : tests**

```rust
#[test] fn drive_letter_picks_highest_free() { assert_eq!(first_free_drive_letter(|c| c == 'Z'), Some('Y')); assert_eq!(first_free_drive_letter(|_| true), None); }
#[test] fn busy_drive_letter_is_mount_point_busy() { assert_eq!(check_drive_free('C').unwrap_err().kind(), ErrorKind::MountPointBusy); }
#[test] fn dir_target_rules() {
    /* dossier temporaire t : t/absent → Ok, non créé ; t/vide (dossier vide) → Ok et supprimé ;
       t/plein (contient un fichier) → MountPointBusy, intact ; t/x/y (parent absent) → MountPointBusy */ }
#[test] fn ntstatus_mapping() { /* chaque variante d'ErrorKind → le NTSTATUS de la table de la Task 5 */ }
#[test] fn load_error_is_winfsp_missing() { assert_eq!(Error::from(LoadError::NotInstalled).kind(), ErrorKind::WinFspMissing); }
#[test] fn panic_in_callback_is_unexpected_io_error() { assert_eq!(guard(|| panic!("boom")), STATUS_UNEXPECTED_IO_ERROR); }
#[test] fn windows_path_to_remote() { /* "\\" → b"" (racine) ; "\\a\\b" → b"a/b" ; nom contenant un surrogate isolé → Err(STATUS_OBJECT_NAME_INVALID) */ }
#[test] fn filetime_conversion() { /* UNIX_EPOCH → 116_444_736_000_000_000 ; UNIX_EPOCH + 1 s → + 10_000_000 */ }
```

`tests/winfsp_mount.rs` (tests `#[ignore]` sans condition, `panic!` si `AMARRE_TEST_SSH` ou `AMARRE_TEST_SSH_KEY` manque) utilise ces deux variables et monte sur une lettre libre :
- `std::fs` : write, read, rename par-dessus un fichier existant, `create_dir`, `read_dir` (3 entrées, sans `.` ni `..` côté `std`), remove_dir_all ;
- `File::create` sur un fichier existant (passe par `Overwrite`) le vide ; `set_len` agrandit puis réduit (`SetFileSize`) ;
- `FlushFileBuffers` (`File::sync_all`) renvoie `Ok` ;
- les métadonnées sont visibles sur un lien symbolique suivi ;
- après `stop`, `check_drive_free(lettre)` est `Ok`.

La casse n'est pas testée ici : le serveur est le NTFS local du runner, qui ne peut pas contenir `Foo` et `foo`. `CASE_SENSITIVE_SEARCH` est vérifié en revue.

- [ ] **Step 2 : vérifier l'échec** sur le runner Windows (`cargo test -p engine --lib mount::winfsp` puis `cargo test -p engine --test winfsp_mount -- --include-ignored`) ; l'implémenteur hors Windows le rapporte « non vérifié par l'implémenteur » et le contrôleur lit le log CI.

- [ ] **Step 3 : implémenter**

Cycle de vie de `WinFspMount` :
1. `winfsp_ffi::api()?` (échec → `WinFspMissing`).
2. `FSP_FSCTL_VOLUME_PARAMS` à zéro, puis : `Version = size_of::<FSP_FSCTL_VOLUME_PARAMS>()`, `SectorSize = 4096`, `SectorsPerAllocationUnit = 1`, `FileInfoTimeout = config::CACHE_TTL` en ms (5000), `Flags = CASE_SENSITIVE_SEARCH | CASE_PRESERVED_NAMES | UNICODE_ON_DISK | FLUSH_AND_PURGE_ON_CLEANUP | UM_FILE_CONTEXT_IS_USER_CONTEXT2`, plus `READ_ONLY_VOLUME` si `!fs.can_fsync()` (sans `fsync@openssh.com`, lecture seule comme sur macOS) ; `FileSystemName = "amarre"` ; `Prefix` vide, donc périphérique `DISK_DEVICE_NAME`. `MaxComponentLength`, `IrpTimeout` et `IrpCapacity` restent à 0 : le pilote met ses valeurs par défaut (255, 5 min, 1000).
3. `adapter = Box::into_raw(Box::new(WinFspAdapter { fs, rt, label, read_only }))`, `label` en UTF-16 tronqué à 32 unités.
4. `FspFileSystemCreate(DISK_DEVICE_NAME, &params, &INTERFACE, &mut ptr)`, puis `(*ptr).UserContext = adapter`.
5. `FspFileSystemSetMountPoint(ptr, "X:" ou chemin absolu)`, puis `FspFileSystemStartDispatcher(ptr, config::WINFSP_DISPATCHER_THREADS)`.
6. Un échec défait les étapes précédentes dans l'ordre inverse (`FspFileSystemDelete`, puis `Box::from_raw(adapter)`) et donne `Error::Io(format!("WinFsp {étape}: {status:#010x}"))`.

`Drop` : `FspFileSystemRemoveMountPoint`, `FspFileSystemStopDispatcher` (rend la main quand plus aucun callback ne tourne), `FspFileSystemDelete`, et seulement alors `Box::from_raw(adapter)`. Libérer l'adaptateur plus tôt laisserait un pointeur pendant aux callbacks en cours.

Concurrence : les callbacks sont synchrones et arrivent sur les `WINFSP_DISPATCHER_THREADS` threads du dispatcher de WinFsp. Chacun fait `adapter.rt.block_on(async { … })` : ce ne sont pas des threads tokio, `block_on` y est permis. Pas de `STATUS_PENDING` ni de `FspFileSystemSendResponse` (winfsp.h:1232-1240) dans ce plan. Verrou de WinFsp : la stratégie fine, posée par `FspFileSystemCreate`, rend `Create`, `Cleanup` avec suppression et `Rename` exclusifs sur le volume ; lectures, écritures et `GetFileInfo` tournent en parallèle (winfsp.h:124-137).

Frontière FFI :
- chaque callback est un `unsafe extern "C" fn` dont le corps passe par `guard(|| …) -> NTSTATUS` : `catch_unwind(AssertUnwindSafe(f))`, une panique donne `tracing::error!` et `STATUS_UNEXPECTED_IO_ERROR`. `Cleanup` et `Close`, sans valeur de retour, ignorent ce statut ;
- adaptateur : `&*((*fs).UserContext as *const WinFspAdapter)` ;
- contexte de fichier : avec `UM_FILE_CONTEXT_IS_USER_CONTEXT2`, `FileContext` est un descripteur propre à chaque ouverture (winfsp.h:179-184 ; sans ce drapeau, WinFsp exige le même nœud pour toutes les ouvertures d'un fichier). `Open` et `Create` écrivent `Box::into_raw(Box<FileContext>)` dans `*PFileContext`, les autres callbacks lisent `&*(FileContext as *const FileContext)`, et seul `Close` fait `Box::from_raw`.

`FileContext` : `{ ino, is_dir, path: Vec<u8>, dir_buffer: DirBuffer }`, avec `DirBuffer(UnsafeCell<PVOID>)` dont le `Drop` appelle `FspFileSystemDeleteDirectoryBuffer`. Pas de drapeau de suppression : le pilote retient la demande de `SetDelete` et la transmet à `Cleanup` par `CLEANUP_DELETE`.

Chemins : `PWSTR` terminé par un NUL, `\a\b` → UTF-8 `a/b` (`\` seul → chemin vide, la racine du montage) → `lookup_path`. Un nom non convertible donne `STATUS_OBJECT_NAME_INVALID`. Dans un listing, un nom serveur non UTF-8 est omis, avec un seul `tracing::warn!` par dossier.

`FSP_FSCTL_FILE_INFO` depuis `Attr` : `FileAttributes` = `FILE_ATTRIBUTE_DIRECTORY` pour un dossier, sinon `FILE_ATTRIBUTE_NORMAL` ; `FileSize = size`, `AllocationSize` = `size` arrondi au multiple de 4096 supérieur ; `CreationTime`, `LastWriteTime` et `ChangeTime` = mtime, `LastAccessTime` = atime, en FILETIME (unités de 100 ns depuis 1601 : `unix_100ns + 116_444_736_000_000_000` ; le spike affichait `01/01/1601` avec des dates nulles) ; `IndexNumber = ino` ; le reste à 0.

Callbacks (les 16 entrées typées de la Task 19 ; toutes les autres restent nulles) :
- `GetVolumeInfo` → `statfs` (1 TiB / 1 TiB si `statvfs` n'est pas annoncé) ; `VolumeLabel` = `label`, `VolumeLabelLength` en octets.
- `GetSecurityByName` → `lookup_path` ; `*PFileAttributes` rempli s'il n'est pas nul ; `*PSecurityDescriptorSize = 0` s'il n'est pas nul (descripteur vide : WinFsp accorde l'accès demandé, spike Task 3).
- `Open` → `lookup_path`, nouveau `FileContext`, `FileInfo`.
- `Create` → `CreateOptions & FILE_DIRECTORY_FILE` : `fs.mkdir` ; sinon `fs.create(exclusive = true, truncate = false)`. `AlreadyExists` donne `STATUS_OBJECT_NAME_COLLISION`. Puis comme `Open`.
- `Overwrite` (ouverture `CREATE_ALWAYS` ou `TRUNCATE_EXISTING` d'un fichier existant) → `setattr(size = 0)`, attributs ignorés.
- `Read` → `fs.read` ; `offset` ≥ taille → `STATUS_END_OF_FILE`.
- `Write` → `WriteToEndOfFile` : offset = taille courante (`getattr`) ; `ConstrainedIo` : pas d'extension au-delà de la taille (longueur tronquée, 0 octet si l'offset la dépasse) ; `FileInfo` depuis l'`Attr` rendu par `fs.write`.
- `Flush` → `FileContext` nul (vidage du volume, winfsp.h:483) : `STATUS_SUCCESS` ; sinon `fs.fsync`, dont l'erreur est renvoyée à `FlushFileBuffers`.
- `GetFileInfo` → `getattr`.
- `SetBasicInfo` → `setattr` avec `atime`/`mtime` pour les dates non nulles (0 = inchangée) ; attributs ignorés.
- `SetFileSize` → `SetAllocationSize == 0` : `setattr(size = NewSize)` ; sinon, troncature seulement si `NewSize` est inférieur à la taille (winfsp.h:550-560).
- `Rename` → `ReplaceIfExists == 0` et cible existante (`lookup_path`) : `STATUS_OBJECT_NAME_COLLISION` ; sinon `fs.rename` avec les inos des deux parents.
- `ReadDirectory` → si `FspFileSystemAcquireDirectoryBuffer(&buf, Reset = (Marker nul))` rend vrai : remplir avec `readdir` par `FspFileSystemFillDirectoryBuffer`, plus `.` et `..` hors de la racine (la racine d'un volume n'en a pas, spike Task 3), puis `FspFileSystemReleaseDirectoryBuffer`. Un statut d'échec est renvoyé tel quel. Enfin `FspFileSystemReadDirectoryBuffer(&buf, Marker, Buffer, Length, PBytesTransferred)`, qui trie, reprend après le marqueur et termine la réponse. Chaque `FSP_FSCTL_DIR_INFO` est construit dans un tampon aligné sur 8 octets de 104 + 2 × 255 octets, avec `Size` = 104 + octets du nom en UTF-16.
- `SetDelete` → si `DeleteFile` et dossier : `readdir` non vide donne `STATUS_DIRECTORY_NOT_EMPTY`. Rien n'est supprimé ici.
- `Cleanup` → `Flags & CLEANUP_DELETE` : `remove` ou `rmdir` dans le dossier parent. Une erreur passe par `tracing::warn!`, puisque `Cleanup` ne renvoie rien.
- `Close` → `Box::from_raw` du contexte.

Lecture seule : `READ_ONLY_VOLUME` ne fait qu'annoncer `FILE_READ_ONLY_VOLUME` (`src/sys/volinfo.c:104` du tag v2.1), le pilote ne bloque rien. Avec `read_only`, `Create`, `Overwrite`, `Write`, `SetBasicInfo`, `SetFileSize`, `Rename` et `SetDelete` renvoient donc eux-mêmes `STATUS_MEDIA_WRITE_PROTECTED`.

Erreurs, correspondance propre au chemin d'écriture (spec §3) : `Write` → `PermissionDenied` donne `STATUS_ACCESS_DENIED`, toute autre erreur `STATUS_UNEXPECTED_IO_ERROR` ; `Flush` → toujours `STATUS_UNEXPECTED_IO_ERROR`. `to_ntstatus` sert aux autres callbacks.

Le worker crée `RemoteFs` avec `follow_symlinks = cfg!(windows)` (Task 21).

- [ ] **Step 4 : vérifier** — job CI `windows` : `cargo test -p engine --lib mount::winfsp` et `cargo test -p engine --test winfsp_mount -- --include-ignored` → PASS. Depuis macOS, seul `winfsp-ffi` se vérifie pour la cible Windows ; `cargo check -p engine --target x86_64-pc-windows-msvc` n'est pas exigé (le script de build d'`aws-lc-sys`, tiré par `russh`, demande probablement une chaîne C Windows) : la CI fait foi.
- [ ] **Step 5 : commit** — `feat(engine): WinFsp adapter over RemoteFs on own FFI bindings`

### Task 21 : worker et binaire `amarre`

**Files:**
- Create: `crates/engine/src/worker/run.rs`
- Modify: `crates/engine/src/worker/mod.rs` (déclare `run`, exporte `run` et `Mode`)
- Create: `crates/app/Cargo.toml` (`[package] name = "amarre"` ; `engine` en dépendance et en dev-dependency), `crates/app/src/main.rs`. Pas de `build.rs` : WinFsp est chargé à l'exécution (Task 19).
- Create: `crates/app/tests/worker_protocol.rs`

**Interfaces:**
- Consumes : `ssh::connect`, `Session`, `RemoteFs`, `NfsAdapter` + `mount::*` (macOS) ou `WinFspMount` (Windows), et le protocole (Task 6).
- Produces :
  - `pub async fn engine::worker::run(mode: Mode) -> i32`, avec `pub enum Mode { Mount(Uuid), Test(Uuid) }` : `main` construit `Mode` depuis argv, et `run` compare cet id à `profile.id` du `Start` ;
  - stdin : lignes `Command` ; stdout : lignes `Event`. La valeur de retour est le code de sortie : 0 après `Unmounted` ou `Tested`, 1 après `Failed`, 2 pour un protocole invalide ;
  - le binaire `amarre` : `--mount <profile-id>` et `--test <profile-id>` lancent le worker sur un runtime tokio multi-thread. L'id passé en argument doit correspondre à `profile.id` dans `Start`, sinon code 2. Sans argument reconnu, il affiche l'usage sur stderr et sort en 2 (l'UI arrive au plan 2).

- [ ] **Step 1 : tests** (`crates/app/tests/worker_protocol.rs`, contre `TestServer`)

Ils lancent `env!("CARGO_BIN_EXE_amarre")` avec `HOME` (et `USERPROFILE`) pointés sur un dossier temporaire, ce qui isole `known_hosts`. Le support Docker vient d'engine : `#[path = "../../engine/tests/support/mod.rs"] mod support;`, avec `engine` en dev-dependency du crate `app` ; ses fixtures sont résolues depuis `CARGO_MANIFEST_DIR` + `/../engine/tests/fixtures` (Task 8), valable depuis `app`. Les tests écrivent les `Command` avec `encode` et lisent les `Event` avec `decode_event`.

```rust
#[test] fn test_mode_happy_path() {
    /* --test : Start(profil mot de passe) → Event::State(Connecting) → Event::Prompt(HostKey) → réponse Accept → State(Tested), code 0 ; le point de montage du profil n'a pas été créé */ }
#[test] fn test_mode_missing_remote_path() { /* remote_path "/nope" → State(Failed { error: RemotePathMissing }), code 1 */ }
#[test] fn secret_never_on_argv_or_stdout() { /* Start avec le secret "amarre-bench-7f3kq9" ; ni `ps -o args` du processus ni aucune ligne de stdout ne contient "amarre-bench-7f3kq9" */ }
#[test] fn password_prompt_round_trip() { /* Start sans secret → Prompt(Password) → PromptReply(Secret) → Tested */ }
#[test] fn mismatched_id_exits_2() { /* --test <id A>, Start dont profile.id == B → code 2, aucun State(Connecting) émis */ }
#[test] fn garbage_first_line_exits_2() { /* première ligne "not json\n" → code 2 */ }
```

- [ ] **Step 2 : vérifier l'échec** — `cargo test -p amarre --test worker_protocol` → échec de compilation.

- [ ] **Step 3 : implémenter** `run`

1. Lire la première ligne et exiger un `Start` dont `profile.id` est l'id de `Mode` ; sinon code 2, sans rien émettre.
2. Initialiser `tracing` vers `<data_dir>/amarre/logs/<profile-id>.log` (rotation quotidienne avec `tracing-appender`, 7 fichiers gardés) ; seuls les `warn` et `error` des cibles `engine` et `amarre` sont aussi émis en `Event::Log`, ceux de `nfs3_server` restent dans le fichier.
3. Mode `Mount` : préparer la cible **avant** `Connecting` (spec §4) : `mount::preflight(target, &read_mount_table()?)` sur macOS, `mount::winfsp::preflight(target)` sur Windows ; un échec émet `Failed` sans `Connecting`. Mode `Test` : rien n'est préparé ni créé. Puis émettre `Connecting`.
4. `connect`, avec un `Prompter` qui émet `Event::Prompt` (id croissant) et attend la `PromptReply` correspondante dans une `HashMap<u32, oneshot::Sender>`, alimentée par la tâche de lecture de stdin. Le `Reconnector` capture des clones de `Profile`, `Credentials` et `ConnectOptions` et appelle `ssh::reconnect`.
5. `Session::open`, puis `resolve_root`. En mode `Test` : émettre `Tested` et sortir (code 0).
6. Monter, avec `fs = RemoteFs::new(session, root, follow_symlinks = cfg!(windows))` :
   - **macOS** : `nfs::serve(NfsAdapter::new(fs), <8 premiers caractères de l'id>, generation)`, avec `generation` = nanosecondes de `SystemTime::now()` tronquées en `u64`, fixé une fois par worker, puis `mount::mount(port, export, target, read_only)`.
   - **Windows** : `WinFspMount::start` ; le démontage (étape 7) appelle `WinFspMount::stop` dans `tokio::task::spawn_blocking`, car il bloque jusqu'à la fin des callbacks en cours.
   - **autres OS** (Linux) : `Failed { error: Unsupported, detail: "platform" }`, code 1.

   `read_only = !fs.can_fsync()`. S'il vaut `true`, émettre d'abord `Log { level: Warn }` : « serveur sans fsync@openssh.com, montage en lecture seule ». Puis émettre `Mounted { path, read_only }`.
7. Boucle `select!` sur trois sources :
   - **stdin** : `Unmount { force }` → démontage. Un `MountPointBusy` produit un `Log` et l'état reste `Mounted`.
   - **EOF** sur stdin → démontage propre, forcé s'il n'a pas abouti en 10 s.
   - **`Session::state()`** : `Reconnecting` et `Up` sont relayés en `Reconnecting { attempt }` et `Mounted`, `Dead` donne le même démontage (propre, forcé après 10 s) puis `Failed`.

   Les erreurs d'écriture (`on_write_error`) sont relayées en `Log { level: Error }`.
8. Émettre `Unmounted` et sortir.

- [ ] **Step 4 : vérifier** — `cargo test -p amarre --test worker_protocol` → PASS.
- [ ] **Step 5 : commit** — `feat: headless worker (--mount/--test) and amarre binary`

### Task 22 : E2E de montage (macOS et Windows)

**Files:**
- Create: `crates/app/tests/e2e_mount.rs` (`#![cfg(any(target_os = "macos", windows))]`)
- Modify: `.github/workflows/ci.yml` (étapes E2E sur les jobs `macos` et `windows`)
- Create: `docs/e2e-checklist.md`, seulement si un runner ne permet pas le sshd local (Task 1)

**Interfaces:**
- Consumes : le binaire (Task 21), `mount::cleanup_orphan` et `read_mount_table` (Task 18, macOS), `check_drive_free` (Task 20, Windows), et `AMARRE_TEST_SSH`/`AMARRE_TEST_SSH_KEY` (Task 1).

- [ ] **Step 1 : préparer un volume distant de 64 MiB pour la panne « disque plein »**

- **macOS** : `hdiutil create -size 64m -fs APFS -volname amarre-small /tmp/amarre-small.dmg && hdiutil attach /tmp/amarre-small.dmg`. Chemin distant : `/Volumes/amarre-small`.
- **Windows** : `diskpart` avec `create vdisk file=C:\amarre-small.vhd maximum=64`, puis `attach`, partition, `format quick fs=ntfs` et `assign letter=S`. Chemin distant : `/S:/`.

Les tests de panne utilisent un second profil dont `remote_path` est ce volume.

- [ ] **Step 2 : tests** (`#[ignore]` sans condition ; `panic!` avec un message clair si `AMARRE_TEST_SSH` ou `AMARRE_TEST_SSH_KEY` manque ; la CI les lance avec `--include-ignored`). Vérifications côté serveur : `ssh …` sur macOS ; sous Windows, `std::fs` sur le chemin réel, puisque le serveur est la machine locale.

```rust
#[test] fn mount_ops_unmount() {
    /* --mount → Mounted { path, read_only: false } (Windows : `true` si la Task 1 a trouvé un sshd sans fsync@openssh.com ; les scénarios d'écriture deviennent alors des vérifications de lecture seule, sur décision du contrôleur) ;
       dans path : create, write, rename par-dessus, remove, mkdir/rmdir via std::fs ;
       chaque effet vérifié côté serveur (`ssh … stat` sur macOS, `std::fs` sous Windows) ; Unmount → Unmounted ; le point de montage n'est plus dans la table */ }
#[test] fn git_clone_and_status() { /* `git clone` d'un dépôt local de 2 000 fichiers vers le montage ; `git status --porcelain` vide, code 0 */ }
#[test] fn copy_1gib_matches_hash() { /* copie de 1 GiB local → montage ; sha256 côté serveur (`ssh … shasum -a 256` sur macOS, `std::fs` + `sha2` sous Windows) == local */ }
#[test] fn disk_full_reports_error_to_app() {
    /* second profil (racine = volume de 64 MiB) ;
       macOS : montage tamponné par défaut, synchroniser explicitement un préfixe puis écrire jusqu'à erreur ; write, close ou sync_all renvoie Err, et Event::Log { level: Error } est émis. Vérifier le préfixe synchronisé côté serveur ; taille/hash des écritures POSIX tamponnées acceptées par le noyau sont des diagnostics, pas une preuve de durabilité ;
       Windows : WriteFile renvoie immédiatement Err et Event::Log { level: Error } est émis ; comparer le préfixe complet des écritures réussies côté serveur. sync_all peut réussir après cette erreur déjà remontée. */ }
#[cfg(target_os = "macos")] #[test] fn disk_full_synchronous_writes_match_server() {
    /* même panne avec O_SYNC ; erreur remontée et préfixe complet des écritures réussies identique côté serveur. */ }
#[test] fn stdin_eof_unmounts() { /* fermer stdin → Unmounted, puis sortie avec le code 0 */ }
#[cfg(target_os = "macos")] #[tokio::test] async fn killed_worker_is_cleaned_up() {
    /* kill -9 du worker après Mounted ; cleanup_orphan(path).await == Ok(true) ; le point de montage n'est plus dans read_mount_table() */ }
#[cfg(windows)] #[test] fn killed_worker_is_cleaned_up() {
    /* kill du worker après Mounted ; check_drive_free(lettre) est Ok en moins de 5 s (WinFsp démonte à la sortie du processus) */ }
```

- [ ] **Step 3 : vérifier**

Localement sur macOS, avec `AMARRE_TEST_SSH=$USER@127.0.0.1:22`, `AMARRE_TEST_SSH_KEY=<clé privée sans passphrase autorisée pour ce compte>`, `AMARRE_TEST_SMALL_VOLUME=/Volumes/amarre-small` (volume de test jetable de l'étape 1) et la session à distance activée :
`cargo test -p amarre --test e2e_mount -- --include-ignored --test-threads=1 --nocapture` → PASS.

- [ ] **Step 4 : brancher la CI**

Ajouter l'étape aux jobs `macos` et `windows`, puis pousser. Attendu : vert sur les deux.

- [ ] **Step 5 : consigner la sémantique des écritures**

Noter dans `docs/spikes.md`, section « Sémantique des écritures » :
- macOS : relever le moment où l'erreur d'écriture tamponnée est remontée (`write`, `fsync` ou `close`), les diagnostics du préfixe accepté et la vérification du préfixe durable avec `O_SYNC`. **Montrer le résultat à l'utilisateur** ;
- Windows : vérifier que `WriteFile` remonte l'erreur immédiatement à `FileInfoTimeout = 5000`, que le préfixe acquitté reste intact et relever le résultat de `sync_all`. Une synchronisation réussie après une erreur déjà remontée n'est pas un défaut. Le Cache Manager (`FileInfoTimeout = u32::MAX`) et l'invalidation qu'il demanderait sont reportés au plan 3.

- [ ] **Step 6 : checklist manuelle**

Si un runner ne permet pas le sshd local (Task 1), écrire `docs/e2e-checklist.md` avec ces mêmes 6 scénarios en étapes manuelles, et la lancer une fois sur cet OS.

- [ ] **Step 7 : nettoyer et intégrer**

Supprimer `spikes/winfsp-hello` et le job `spike-winfsp`. Commit `test: end-to-end mount tests on macOS and Windows`.
Puis, après la revue finale de la branche : `git rebase main` et `git switch main && git merge --ff-only feature/engine-headless-mount`.

---

## Couverture de la spec par ce plan

| Spec | Tâches |
|---|---|
| §2 architecture, protocole, cycle de vie | 6, 21, 22 |
| §3 canaux, inodes, caches, lecture, écriture, sémantique, reconnexion | 9 à 15 |
| §4 NFS macOS (nfs3_server), WinFsp, états, vérifications avant montage | 2, 3, 16 à 21 |
| §5 known_hosts, agent, secrets via stdin, import ssh_config | 7, 8, 21 |
| §8 erreurs, logs | 5, 21 |
| §9 tests unitaires, intégration, pannes, E2E | toutes ; bench → plan 3 |
| §10 licence : liaisons WinFsp sans code GPL | 19 |
| §11 jalons 1 à 3 | 1 à 22 |
| §5 profils TOML + coffre, §6 UI, §7 supervisor, §10 distribution | plans 2 et 3 |
