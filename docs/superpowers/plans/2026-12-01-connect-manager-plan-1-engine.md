# Connect Manager : plan 1, moteur et montage sans UI (jalons 1 à 3)

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Livrer le binaire `connect-manager`, dont le mode worker (`--mount` / `--test`, piloté en JSON lines sur stdin/stdout) monte un dossier SFTP sur macOS (NFSv3 local) et sur Windows (WinFsp), avec caches, écritures acquittées et reconnexion.

**Architecture:** Workspace Cargo avec `crates/engine` (lib : SSH, `RemoteFs`, adaptateurs NFS/WinFsp, worker) et `crates/app` (bin : pour l'instant, uniquement l'aiguillage vers le worker ; l'UI GPUI arrive au plan 2). Le serveur NFSv3 est la crate `nfs3_server`, utilisée telle quelle. Les tests d'intégration tournent contre un vrai OpenSSH en Docker (Linux), les tests E2E contre le sshd local des runners macOS et Windows.

**Tech Stack:** Rust 1.97 (édition 2024), tokio, russh 0.65, russh-sftp 4.0 (feature `raw-string`), nfs3_server 0.11.1 (nfs3_client 0.9 pour les tests), winfsp 0.13.2, ssh2-config 0.9, serde/serde_json, thiserror 2, tracing.

**Spec:** `docs/superpowers/specs/2026-12-01-connect-manager-design.md`

**Suite :** le plan 2 (jalon 4, app GPUI) et le plan 3 (jalons 5 et 6, performance et distribution) seront écrits à la fin de ce plan, à partir des résultats des spikes et des interfaces réellement livrées.

## Global Constraints

- Toolchain `1.97` fixée par `rust-toolchain.toml`, `edition = "2024"`, licence `MIT OR Apache-2.0` sur chaque crate.
- Dépendances : `russh = "0.65"`, `russh-sftp = { version = "4.0", features = ["raw-string"] }`, `nfs3_server = "0.11.1"` (BSD-3-Clause, cible Unix), `nfs3_client = "0.9"` (dev-dependency), `winfsp = "=0.13.2"` (cible Windows uniquement), `ssh2-config = "0.9"`, `tokio = { version = "1", features = ["full"] }`. Aucune autre dépendance sans justification dans le message de commit.
- Valeurs fixées par la spec, à reprendre telles quelles dans `engine::config` (Task 9) :
  - TTL du cache d'attributs, du cache de listings et du cache négatif : **5 s** ;
  - cache de handles : **256 entrées**, fermeture après **5 s** d'inactivité ;
  - read-ahead : de **128 KiB** à **8 MiB** ;
  - taille d'une requête SFTP : `limits@openssh.com` si disponible, sinon **32 KiB** ;
  - canaux : **1** métadonnées + **3** données ; fenêtre SSH **16 MiB** ;
  - keepalive **15 s**, coupure après **3** réponses manquées ;
  - reconnexion : attente des opérations jusqu'à **30 s**, **5** tentatives au maximum.
- macOS : `mount_nfs -o vers=3,tcp,port=P,mountport=P,nolocks,locallocks,soft,intr,timeo=400,retrans=2,rsize=1048576,wsize=1048576,acregmax=5,acdirmax=5 localhost:/<export> <point>`. Point de montage par défaut `~/Mounts/<nom du profil>`.
- Windows : `file_info_timeout = 5000` ms, `case_sensitive_search = true`, `flush_and_purge_on_cleanup = true`. Lettre par défaut : la première libre en descendant depuis `Z:`.
- Écritures (spec §3 et §4) : un appel d'écriture ne répond qu'après **tous** les acquittements SFTP. Un `WRITE` NFS demandé en `DATA_SYNC`/`FILE_SYNC`, `COMMIT` et le `flush` WinFsp passent par `fsync@openssh.com`. On ne répond jamais un niveau de stabilité inférieur à celui demandé (RFC 1813 §3.3.7) : si le `fsync` échoue, l'opération échoue. Serveur qui n'annonce pas `fsync@openssh.com` → **montage en lecture seule**.
- Les secrets ne passent que par stdin. Tout type qui en porte un a un `Debug` qui affiche `***`.
- Noms de fichiers : octets bruts (`Vec<u8>`) de bout en bout, sans normalisation Unicode.
- Git : travail sur `feature/engine-headless-mount`, commits conventionnels, intégration en fast-forward sur `main`. **Ne jamais forcer `user.name`/`user.email`.**
- Les tâches Windows se vérifient sur le runner `windows-latest` (WinFsp installé par `choco install winfsp -y`). Le spike UI (Task 4) demande une machine Windows 11 x64 avec écran.

## Review Focus

1. **Rename par-dessus un fichier ouvert** (sauvegarde atomique d'un éditeur) : après `rename(tmp → a)`, une lecture de `a` renvoie le nouveau contenu, jamais celui de l'ancien handle en cache. Test : Task 14 `rename_over_cached_file_serves_new_content`.
2. **Noms non UTF-8 ou en NFD créés côté serveur** : ils sont listés, et on peut faire `lookup` puis les lire avec exactement les mêmes octets. Test : Task 13 `non_utf8_and_nfd_names_round_trip`.
3. **Dossier de plus de 10 000 entrées parcouru en plusieurs pages NFS** : chaque entrée sort exactement une fois. Test : Task 17 `readdirplus_pagination_yields_each_entry_once`.
4. **Fichier de plus de 4 GiB** : une écriture à l'offset 5 GiB, puis la relecture et la taille, sont exactes (pas de troncature 32 bits). Test : Task 14 `write_and_read_beyond_4gib`.
5. **`remote_path` relatif ou commençant par `~`** : il est résolu par `realpath` côté serveur, la racine du montage est le dossier attendu, et un chemin inexistant donne `RemotePathMissing`. Test : Task 9 `remote_path_resolution`.
6. **Niveau de stabilité NFS** : `committed` n'est jamais plus faible que `stable` ; `COMMIT` et les `WRITE` stables échouent si le `fsync` échoue ; sans `fsync@openssh.com`, tout `WRITE` donne `NFS3ERR_ROFS`. Tests : Task 17, sur le fil avec `nfs3_client`.
7. **Reconnexion entre une écriture `UNSTABLE` et son `COMMIT`** : le serveur a pu perdre son cache. Le `COMMIT` (ou le `fsync`/`flush`) doit échouer, et pas réussir sur l'ancien contenu avec le même verifier. Tests : Task 15 `fsync_refuses_after_reconnect_with_lost_cache`, Task 17 `commit_refused_after_reconnect_with_lost_cache`.

---

## Jalon 1 : spikes de risque

### Task 1 : squelette du workspace, CI et sondes des runners

**Files:**
- Create: `Cargo.toml`, `rust-toolchain.toml`, `.gitignore`, `LICENSE-MIT`, `LICENSE-APACHE`
- Create: `crates/engine/Cargo.toml`, `crates/engine/src/lib.rs`
- Create: `.github/workflows/ci.yml`
- Create: `ci/setup-sshd-macos.sh`, `ci/setup-sshd-windows.ps1`

**Interfaces:**
- Produces: variables d'environnement CI `CM_TEST_SSH=user@127.0.0.1:22` et `CM_TEST_SSH_KEY=<chemin de clé privée sans passphrase>`, exportées par les deux scripts. Elles sont consommées par la Task 21.

- [ ] **Step 1 : créer la branche et le workspace**

`git switch -c feature/engine-headless-mount`. Le workspace a `members = ["crates/*"]` et `resolver = "3"`. `crates/engine/src/lib.rs` est vide pour l'instant. `.gitignore` contient `target/`.

- [ ] **Step 2 : écrire `ci/setup-sshd-macos.sh`**

Le script génère une clé ed25519 sans passphrase dans `$RUNNER_TEMP`, l'ajoute à `~/.ssh/authorized_keys`, active sshd (`sudo launchctl load -w /System/Library/LaunchDaemons/ssh.plist`), ajoute la clé d'hôte locale à `~/.ssh/known_hosts` (`ssh-keyscan`) et vérifie avec `ssh -o BatchMode=yes -i KEY $USER@127.0.0.1 'echo ok'` puis `echo 'ls' | sftp -b - -i KEY $USER@127.0.0.1`. Il exporte `CM_TEST_SSH`/`CM_TEST_SSH_KEY` dans `$GITHUB_ENV`.

- [ ] **Step 3 : écrire `ci/setup-sshd-windows.ps1`**

`Add-WindowsCapability -Online -Name OpenSSH.Server~~~~0.0.1.0`, `Start-Service sshd`, clé dans `C:\ProgramData\ssh\administrators_authorized_keys` (ACL : Administrators et SYSTEM uniquement), puis les mêmes vérifications `ssh`/`sftp` et le même export.

- [ ] **Step 4 : écrire `.github/workflows/ci.yml`**

Déclencheurs : `push` et `pull_request`. Trois jobs :
- `linux` : `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`.
- `macos` : clippy et tests, plus `ci/setup-sshd-macos.sh`.
- `windows` : `choco install winfsp -y`, vérification que `C:\Program Files (x86)\WinFsp\bin\winfsp-x64.dll` existe, `ci/setup-sshd-windows.ps1`, clippy et tests.

- [ ] **Step 5 : pousser et lire le résultat**

Le dépôt GitHub n'existe pas encore. **Demander à l'utilisateur** la visibilité du dépôt, puis lancer `gh repo create Greite/connect-manager --<visibilité> --source . --push`, puis `gh run watch`.
Attendu : les 3 jobs sont verts et les étapes de sonde affichent `ok` et une ligne de listing sftp.

- [ ] **Step 6 : consigner les sondes**

Créer `docs/spikes.md`, section « Runners CI » : ce qui a marché sur chaque OS ; en cas d'échec, l'erreur exacte et la décision prise. Si sshd est impossible sur un runner, les E2E de cet OS passent en checklist manuelle (Task 21, Step 6).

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

Le serveur écoute sur le port `P = 11111`.

- [ ] **Step 2 : monter en utilisateur normal**

```bash
mkdir -p ~/Mounts/spike
mount_nfs -o vers=3,tcp,port=P,mountport=P,nolocks,locallocks,soft,intr,timeo=400,retrans=2,rsize=1048576,wsize=1048576,acregmax=5,acdirmax=5 localhost:/ ~/Mounts/spike
cat ~/Mounts/spike/a.txt && echo x > ~/Mounts/spike/b.txt && umount ~/Mounts/spike
```

Attendu : `hello`, puis `b.txt` présent dans `/tmp/nfs-src`, puis un démontage sans erreur, **le tout sans `sudo`**.

- [ ] **Step 3 : si le Step 2 échoue, essayer le plan B NetFS**

Écrire un binaire jetable avec `objc2-net-fs` (ou un appel FFI à `NetFSMountURLSync`) qui monte `nfs://localhost:P/` sur `~/Mounts/spike` avec l'option `MountAtMountDir`, puis refaire les mêmes vérifications.

- [ ] **Step 4 : consigner**

Dans `docs/spikes.md`, noter la commande ou l'API qui marche, le message d'erreur exact de chaque échec, et la version de macOS.
**Porte :** si ni `mount_nfs` ni NetFS ne montent sans root, s'arrêter et revenir à la spec avec l'utilisateur. Sinon, la Task 18 utilise la voie retenue.

- [ ] **Step 5 : commit**

`git commit -am "docs(spikes): record unprivileged NFS mount result"`

### Task 3 : spike, WinFsp « hello »

**Files:**
- Create: `spikes/winfsp-hello/` (crate hors workspace, supprimée à la fin du jalon 3)
- Modify: `.github/workflows/ci.yml` (job `spike-winfsp`, retiré avec la crate)
- Modify: `docs/spikes.md`

- [ ] **Step 1 : écrire le système de fichiers minimal**

`spikes/winfsp-hello` implémente `FileSystemContext` pour un FS en lecture seule à un seul fichier, `hello.txt` contenant `hello`. Il utilise `winfsp = "=0.13.2"`, avec un `build.rs` qui appelle `winfsp::build::winfsp_link_delayload()`. `main` appelle `winfsp_init()`, construit `VolumeParams` (`case_sensitive_search(true)`, `file_info_timeout(5000)`, `flush_and_purge_on_cleanup(true)`), puis `FileSystemHost::new`, `mount("X:")` et `start()`, et dort 30 s.

- [ ] **Step 2 : job CI**

Le job `spike-winfsp` installe WinFsp, lance le binaire en arrière-plan, attend 5 s, puis vérifie avec `Get-Content X:\hello.txt` (attendu : `hello`) et `cmd /c dir X:\`.

- [ ] **Step 3 : consigner**

Noter dans `docs/spikes.md` les points de friction de la crate : build, `delayload`, signatures réellement nécessaires.
**Porte :** un échec bloquant ici → revenir à l'utilisateur avant la Task 19.

- [ ] **Step 4 : commit**

`git add -A && git commit -m "chore(spikes): WinFsp hello filesystem on CI"`

### Task 4 : spike, GPUI + gpui-component + tray-icon

**Files:**
- Create: `spikes/gpui-tray/` (crate hors workspace, supprimée à la fin du plan 2)
- Modify: `docs/spikes.md`

- [ ] **Step 1 : choisir le couple GPUI / gpui-component**

`gpui-component` 0.12.0 dépend de `gpui-pre =0.3.15` ou de `gpui-fast`, et non de `gpui` 0.2.2. Lire le README de `gpui-component` 0.12 et prendre la combinaison qu'il documente.

- [ ] **Step 2 : écrire le spike**

Une fenêtre avec un `Button` et un `Input` de `gpui-component`, thème clair/sombre suivant l'OS, barre de titre transparente. Une `TrayIcon` (`tray-icon = "0.27"`) avec un menu de 2 entrées : un clic met à jour un compteur affiché dans la fenêtre, et « Quitter » ferme l'app. Fermer la fenêtre laisse l'app vivante dans le tray.

- [ ] **Step 3 : vérifier sur macOS (cette machine)**

`cargo run` : le menu du tray répond, le compteur change dans la fenêtre, et l'app survit à la fermeture de la fenêtre.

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
  - `pub enum Error` (`thiserror`), variantes : `AuthRejected`, `HostKeyUnknown { fingerprint: String }`, `HostKeyChanged { fingerprint: String, previous: String }`, `Unreachable(String)`, `RemotePathMissing(String)`, `NotFound`, `PermissionDenied`, `Unsupported`, `SessionLost`, `MountPointBusy(String)`, `WinFspMissing`, `Io(String)` ;
  - `pub type Result<T> = std::result::Result<T, Error>` ;
  - `#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)] pub enum ErrorKind`, une variante par variante d'`Error`, en `snake_case` ;
  - `Error::kind(&self) -> ErrorKind` ;
  - `ErrorKind::i18n_key(self) -> &'static str`, au format `"error.<snake_case>"` ;
  - `impl From<russh_sftp::client::error::Error> for Error`.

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

`cargo test -p engine error` → erreurs de compilation (symboles absents).

- [ ] **Step 3 : implémenter**

Correspondance : `Status(NoSuchFile)` → `NotFound`, `Status(PermissionDenied)` → `PermissionDenied`, `Status(OpUnsupported)` → `Unsupported`, tout autre `Status` → `Io(message)`, `IO`/`Timeout`/`UnexpectedBehavior` → `SessionLost`, `Limited`/`UnexpectedPacket` → `Io`.

- [ ] **Step 4 : vérifier**

`cargo test -p engine error` → PASS.

- [ ] **Step 5 : commit**

`feat(engine): error taxonomy with kinds and i18n keys`

### Task 6 : profil et protocole du worker

**Files:**
- Create: `crates/engine/src/profile.rs`, `crates/engine/src/worker/mod.rs` (déclare `pub mod protocol;`), `crates/engine/src/worker/protocol.rs`

**Interfaces:**
- Produces (`engine::profile`), tout en `#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]` :
  - `pub struct Profile { pub id: Uuid, pub name: String, pub host: String, pub port: u16, pub user: String, pub remote_path: String, pub mount_point: MountTarget, pub auth: Auth, pub auto_mount: bool }`
  - `#[serde(tag = "kind", rename_all = "snake_case")] pub enum Auth { Agent, Key { path: PathBuf }, Password }`
  - `#[serde(tag = "kind", content = "value", rename_all = "snake_case")] pub enum MountTarget { Path(PathBuf), Drive(char) }`
  - `#[serde(transparent)] pub struct Secret(String)`, avec `Secret::new(String)`, `Secret::expose(&self) -> &str`, et un `Debug` manuel qui écrit `Secret(***)`.
- Produces (`engine::worker::protocol`). `Command` et `Event` sont en `#[serde(tag = "type", rename_all = "snake_case")]`. Les autres enums gardent le tag externe par défaut de serde, avec `#[serde(rename_all = "snake_case")]` : une variante unitaire devient une chaîne (`"connecting"`), une variante à champs devient un objet (`{"reconnecting":{"attempt":2}}`).
  - `pub enum Command { Start { profile: Profile, secret: Option<Secret> }, PromptReply { id: u32, answer: PromptAnswer }, Unmount { force: bool } }`
  - `pub enum PromptAnswer { Accept, Reject, Secret { value: Secret } }`
  - `pub enum Event { State { state: MountState }, Prompt { id: u32, kind: PromptKind }, Log { level: LogLevel, msg: String } }`
  - `pub enum MountState { Connecting, Mounted { path: String, read_only: bool }, Reconnecting { attempt: u32 }, Tested, Unmounted, Failed { error: ErrorKind, detail: String } }`
  - `pub enum PromptKind { HostKey { host: String, fingerprint: String, previous: Option<String> }, Passphrase { key_path: PathBuf }, Password }`
  - `pub enum LogLevel { Info, Warn, Error }`
  - `pub fn encode(e: &Event) -> String` (une ligne JSON, sans `\n` final) et `pub fn decode_command(line: &str) -> Result<Command, serde_json::Error>`.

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
#[test] fn start_round_trips() { /* encode puis decode de Command::Start == original */ }
```

`MountState` garde le format externe par défaut de serde : la chaîne attendue ci-dessus fait foi.

- [ ] **Step 2 : vérifier l'échec** — `cargo test -p engine protocol` → échec de compilation.
- [ ] **Step 3 : implémenter** les types. `uuid = { version = "1", features = ["serde", "v4"] }`.
- [ ] **Step 4 : vérifier** — `cargo test -p engine protocol` → PASS.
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
- [ ] **Step 4 : vérifier** — `cargo test -p engine config_import` → PASS.
- [ ] **Step 5 : commit** — `feat(engine): import hosts from ssh_config`

### Task 8 : banc OpenSSH Docker et connexion SSH

**Files:**
- Create: `crates/engine/tests/fixtures/sshd/Dockerfile`, `sshd_config`, `ssh_host_ed25519_key[.pub]`, `ssh_host_ed25519_key_alt[.pub]`, `id_ed25519[.pub]` (sans passphrase), `id_ed25519_enc[.pub]` (passphrase `passphrase`). Ce sont des clés de test, à générer par `ssh-keygen` ; ne jamais les réutiliser ailleurs.
- Create: `crates/engine/tests/support/mod.rs`, `crates/engine/tests/ssh_connect.rs`
- Create: `crates/engine/src/ssh/connect.rs`, `crates/engine/src/ssh/known_hosts.rs`, `crates/engine/src/ssh/prompt.rs`

**Interfaces:**
- Produces (`engine::ssh`) :
  - `pub trait Prompter: Send + Sync { fn confirm_host_key(&self, host: &str, fingerprint: &str, previous: Option<&str>) -> impl Future<Output = bool> + Send; fn ask_secret(&self, kind: SecretKind) -> impl Future<Output = Option<Secret>> + Send; }`
  - `pub enum SecretKind { Password, Passphrase { key_path: PathBuf } }`
  - `pub struct ConnectOptions { pub known_hosts: PathBuf, pub agent_socket: Option<PathBuf> }` ; `ConnectOptions::default_paths()` donne `~/.ssh/known_hosts` et `None` (`SSH_AUTH_SOCK`, ou les pipes Windows).
  - `pub struct Credentials` (opaque, `Debug` masqué), conservé pour les reconnexions.
  - `pub async fn connect(p: &Profile, secret: Option<Secret>, opts: &ConnectOptions, prompter: &impl Prompter) -> Result<(SshHandle, Credentials)>`
  - `pub async fn reconnect(p: &Profile, creds: &Credentials, opts: &ConnectOptions) -> Result<SshHandle>`, qui ne prompte jamais : une clé d'hôte inconnue ou changée donne directement l'erreur.
  - `pub type SshHandle = russh::client::Handle<ClientHandler>`.
- Produces (tests, `tests/support`) :
  - `TestServer::start() -> TestServer` ;
  - `TestServer::start_with_alt_host_key() -> TestServer` ;
  - `TestServer::profile(&self, auth: Auth) -> Profile`, avec `remote_path = "/home/test"` ;
  - `TestServer::exec(&self, cmd: &str) -> String` (`docker exec`) ;
  - `TestServer::pause(&self)`, `unpause(&self)`, `restart(&self)` ;
  - `fixture_key(name) -> PathBuf` ;
  - `AutoPrompter { accept_host: bool, secret: Option<&'static str> }`, qui implémente `Prompter` et compte ses appels.
  - `Drop` fait `docker rm -f`.

Banc : image `alpine:3.22` avec `openssh-server` et `openssh-sftp-server`. Utilisateur `test` (uid 1000), mot de passe `test`. `Subsystem sftp /usr/lib/ssh/sftp-server`, avec un vrai processus par canal. `PasswordAuthentication yes`. Lancement : `docker run -d -p 127.0.0.1::22 --tmpfs /home/test/small:size=64m,uid=1000,gid=1000,mode=0755`. Le port se lit avec `docker port`, et on attend la bannière `SSH-2.0`.

- [ ] **Step 1 : tests d'intégration** (`tests/ssh_connect.rs`, avec un `known_hosts` temporaire par test)

```rust
#[tokio::test] async fn password_auth() { /* Auth::Password + secret "test" → Ok ; ask_secret jamais appelé */ }
#[tokio::test] async fn password_prompted_when_missing() { /* secret None → ask_secret appelé 1 fois, Ok */ }
#[tokio::test] async fn key_auth_plain() { /* Auth::Key{id_ed25519} → Ok */ }
#[tokio::test] async fn key_auth_encrypted_prompts_passphrase() { /* id_ed25519_enc, secret None → SecretKind::Passphrase demandé, Ok */ }
#[tokio::test] async fn wrong_password_is_auth_rejected() { /* kind == ErrorKind::AuthRejected */ }
#[tokio::test] async fn agent_auth() { /* ssh-agent -a <tmp>/s.sock -D ; ssh-add id_ed25519 ; agent_socket = Some(sock) → Ok */ }
#[tokio::test] async fn unknown_host_accepted_is_learned() { /* confirm_host_key appelé 1 fois ; ensuite known_hosts contient l'hôte ; un 2e connect ne prompte plus */ }
#[tokio::test] async fn unknown_host_rejected() { /* accept_host=false → HostKeyUnknown, known_hosts inchangé */ }
#[tokio::test] async fn changed_host_key_shows_previous() {
    /* learn de la clé principale, puis start_with_alt_host_key → confirm_host_key reçoit previous == Some(empreinte principale) ;
       refus → HostKeyChanged ; acceptation → known_hosts contient la clé alt et plus la principale */ }
#[tokio::test] async fn reconnect_never_prompts() { /* reconnect avec une clé d'hôte changée → HostKeyChanged, aucun appel au prompter */ }
```

- [ ] **Step 2 : vérifier l'échec** — `cargo test -p engine --test ssh_connect` → échec de compilation.

- [ ] **Step 3 : implémenter**

Config russh :
- `window_size = 16 * 1024 * 1024`, `maximum_packet_size = 65535` (russh refuse au-delà) ;
- `keepalive_interval = 15 s`, `keepalive_max = 3`, `nodelay = true`.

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

- [ ] **Step 4 : vérifier** — `cargo test -p engine --test ssh_connect` (Docker requis) → PASS.
- [ ] **Step 5 : brancher la CI** — le job `linux` lance ces tests ; les jobs macOS et Windows lancent `cargo test --workspace --lib`.
- [ ] **Step 6 : commit** — `feat(engine): SSH connect with password/key/agent auth and known_hosts prompts`

### Task 9 : configuration et canaux SFTP

**Files:**
- Create: `crates/engine/src/config.rs`, `crates/engine/src/ssh/session.rs`, `crates/engine/tests/session.rs`

**Interfaces:**
- Produces :
  - `pub struct SessionConfig { pub data_channels: usize, pub keepalive: Duration, pub keepalive_max: usize, pub request_timeout: Duration, pub reconnect_window: Duration, pub max_attempts: u32, pub backoff_base: Duration }`, avec `Default` = `3, 15 s, 3, 30 s, 30 s, 5, 1 s` ;
  - `pub const CACHE_TTL: Duration = 5 s`, `HANDLE_CACHE_CAP: usize = 256`, `HANDLE_IDLE: Duration = 5 s`, `READAHEAD_MIN: u32 = 128 * 1024`, `READAHEAD_MAX: u32 = 8 * 1024 * 1024`, `DEFAULT_IO_CHUNK: u32 = 32 * 1024` ;
  - `pub struct Extensions { pub posix_rename: bool, pub fsync: bool, pub statvfs: bool, pub read_len: u32, pub write_len: u32 }` ;
  - `pub struct SftpChannels { pub meta: RawSftpSession, pub data: Vec<RawSftpSession>, pub ext: Extensions }` ;
  - `SftpChannels::data_for(&self, ino: u64) -> &RawSftpSession`, qui renvoie `data[ino % len]` ;
  - `pub struct Session` ;
  - `pub type Reconnector = Box<dyn Fn() -> BoxFuture<'static, Result<SshHandle>> + Send + Sync>` ;
  - `Session::open(handle: SshHandle, cfg: SessionConfig, reconnector: Reconnector) -> Result<Arc<Session>>`. Le `reconnector` est stocké dès maintenant, mais seule la Task 15 s'en sert. Les tests de cette tâche passent `Box::new(|| Box::pin(async { Err(Error::SessionLost) }))` ;
  - `Session::channels(&self) -> Result<Arc<SftpChannels>>`, qui attend au plus `reconnect_window` pendant une reconnexion (Task 15) ;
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

- [ ] **Step 2 : vérifier l'échec.**

- [ ] **Step 3 : implémenter**

Canaux : pour chacun, `channel_open_session()`, `request_subsystem(true, "sftp")`, `RawSftpSession::new(channel.into_stream())`, `init()`, puis `set_timeout(request_timeout)`. Extensions annoncées dans `Version.extensions` du canal meta. Si `limits@openssh.com` est annoncé : `meta.limits()`, puis `set_limits` sur chaque canal ; `read_len`/`write_len` = limite serveur, sinon `DEFAULT_IO_CHUNK`.

`resolve_root` : `~` et `~/x` deviennent `x` relatif, puis `realpath`, puis `stat`. Si `stat` renvoie `NotFound`, c'est `RemotePathMissing(remote_path)`.

- [ ] **Step 4 : vérifier**, puis **Step 5 : commit** — `feat(engine): SFTP channel pool with extension detection`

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

- [ ] **Step 2 : vérifier l'échec**, puis **Step 3 : implémenter**

Deux `HashMap` (`Arc<[u8]> → Ino`, `Ino → Arc<[u8]>`) et un compteur. `rename` parcourt les clés du préfixe `from` + `/`.
`ponytail:` parcours O(n) au rename, à remplacer par un arbre de chemins si le profilage le montre.

- [ ] **Step 4 : vérifier**, puis **Step 5 : commit** — `feat(engine): stable path<->inode table`

### Task 11 : caches à TTL et cache de handles

**Files:**
- Create: `crates/engine/src/fs/cache.rs`, `crates/engine/src/fs/handles.rs`

**Interfaces:**
- Produces :
  - `pub struct TtlCache<K, V>`, avec `new(ttl)`, `get(&self, k: &K, now: Instant) -> Option<V>` (où `V: Clone`), `insert(&mut self, k, v, now)`, `remove(&mut self, k: &K)`, `clear()` ;
  - `#[derive(Hash, Eq, PartialEq, Clone, Copy)] pub enum OpenMode { Read, Write }` ;
  - `pub struct HandleCache<H>`, avec :
    - `new(cap, idle)` ;
    - `get(&mut self, ino, mode, now) -> Option<H>` (rafraîchit l'usage) ;
    - `insert(&mut self, ino, mode, h, now) -> Vec<H>` (handles évincés, à fermer par l'appelant) ;
    - `expire(&mut self, now) -> Vec<H>` ;
    - `take(&mut self, ino) -> Vec<H>` ;
    - `drain(&mut self) -> Vec<H>`.

- [ ] **Step 1 : tests** (temps injecté par `now`, aucun `sleep`)

```rust
#[test] fn ttl_expires() { let mut c = TtlCache::new(Duration::from_secs(5)); let t0 = Instant::now(); c.insert(1, "a", t0);
    assert_eq!(c.get(&1, t0 + Duration::from_secs(4)), Some("a")); assert_eq!(c.get(&1, t0 + Duration::from_secs(5)), None); }
#[test] fn handle_lru_evicts_least_recent() { /* cap 2 : insert 1, 2, get 1, insert 3 → renvoie [h2] */ }
#[test] fn handle_idle_expiry() { /* insert à t0 ; expire(t0+5s) renvoie le handle ; expire(t0+4s) ne renvoie rien */ }
#[test] fn take_returns_both_modes() { /* Read et Write pour le même ino → take renvoie 2 handles */ }
```

- [ ] **Step 2 : vérifier l'échec**, puis **Step 3 : implémenter** : `HashMap` avec horodatage. Éviction LRU par recherche du plus ancien, en O(n) sur 256 entrées.
- [ ] **Step 4 : vérifier**, puis **Step 5 : commit** — `feat(engine): TTL cache and LRU handle cache`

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

- [ ] **Step 2 : vérifier l'échec**, puis **Step 3 : implémenter** (les constantes viennent de `config`).
- [ ] **Step 4 : vérifier**, puis **Step 5 : commit** — `feat(engine): sequential read-ahead heuristic`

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
  - `RemoteFs::new(session: Arc<Session>, root: Vec<u8>, follow_symlinks: bool) -> Arc<RemoteFs>` ;
  - `RemoteFs::request_count(&self) -> u64` : nombre de requêtes SFTP envoyées (`AtomicU64`, `Relaxed`). Les tests de cache s'en servent ;
  - `RemoteFs::can_fsync(&self) -> bool` : le serveur annonce `fsync@openssh.com`. Sans lui, les adaptateurs montent en lecture seule (Tasks 17, 19, 20) ;
  - méthodes `async`, toutes en `Result<_>` :
    - lecture : `lookup(parent, name: &[u8]) -> Attr`, `lookup_path(path: &[u8]) -> Attr` (composants séparés par `/`), `getattr(ino) -> Attr`, `readdir(ino) -> Arc<[DirEntry]>` (sans `.` ni `..`), `readlink(ino) -> Vec<u8>`, `statfs() -> StatFs` ;
    - écriture de métadonnées : `setattr(ino, SetAttr) -> Attr`, `create(parent, name, perm: u16, exclusive: bool) -> Attr`, `mkdir(parent, name, perm) -> Attr`, `symlink(parent, name, target: &[u8]) -> Attr` ;
    - suppression et renommage : `remove(parent, name) -> ()`, `rmdir(parent, name) -> ()`, `rename(from_parent, from_name, to_parent, to_name) -> ()`.

- [ ] **Step 1 : tests** (contre `TestServer`)

```rust
#[tokio::test] async fn readdir_fills_attr_cache() {
    /* readdir(ROOT) puis getattr de chaque entrée : aucune requête stat supplémentaire.
       Compter les requêtes avec `fs.request_count()` (Task 13, Produces) : sa valeur ne change pas pendant les getattr */ }
#[tokio::test] async fn negative_lookup_is_cached() { /* 2 lookups de b"absent" → 1 seule requête ; NotFound les deux fois */ }
#[tokio::test] async fn own_create_invalidates_negative_and_listing() { /* lookup absent (NotFound), create, lookup → Ok ; readdir contient le nom */ }
#[tokio::test] async fn server_side_change_visible_after_ttl() { /* exec("touch /home/test/n") ; visible au plus tard après CACHE_TTL */ }
#[tokio::test] async fn mkdir_rmdir_symlink_readlink() { /* readlink == target ; avec follow_symlinks=false, getattr(lien).kind == Symlink */ }
#[tokio::test] async fn rename_uses_posix_rename_and_overwrites() { /* a, b existent ; rename(a → b) → b a le contenu de a, a NotFound */ }
#[tokio::test] async fn create_exclusive_on_existing_fails() { /* exclusive=true sur un fichier existant → Err, pas de troncature */ }
#[tokio::test] async fn non_utf8_and_nfd_names_round_trip() {
    /* exec("cd /home/test && touch $'\\xff\\xfe' && touch $'cafe\\xcc\\x81'") ;
       readdir contient ces octets exacts ; lookup(ROOT, ces octets) → Ok ;
       lookup avec la forme NFC b"caf\xc3\xa9" → NotFound (pas de normalisation) */ }
#[tokio::test] async fn setattr_truncate_and_mtime() { /* size=0 → getattr.size 0 ; mtime fixée → relue identique à la seconde */ }
```

- [ ] **Step 2 : vérifier l'échec.**

- [ ] **Step 3 : implémenter**

Chemins :
- chemin distant = `root` + `/` + chemin relatif, en octets (`SftpString::from(Vec<u8>)`) ;
- `follow_symlinks` choisit `stat` ou `lstat`.

Caches et invalidation :
- `readdir` boucle `opendir`/`readdir`/`close` sur le canal meta, et remplit le cache d'attributs et la table d'inodes ;
- toute mutation invalide l'attribut de l'entrée, le listing du parent et l'entrée négative.

`rename` :
- `posix_rename` si disponible, sinon `remove(to)` toléré `NotFound`, puis `rename` ;
- ensuite `InodeTable::rename`, `HandleCache::take(ino cible)` avec fermeture des handles retirés, et invalidation des deux parents.

`create` :
- `open(CREATE | WRITE | (EXCLUDE si exclusive) | TRUNCATE si !exclusive)`, puis fermeture du handle ;
- si un handle d'écriture est utile juste après, la Task 14 le rouvre.

- [ ] **Step 4 : vérifier** — `cargo test -p engine --test remote_fs_meta` → PASS.
- [ ] **Step 5 : commit** — `feat(engine): RemoteFs metadata ops with attr/dir/negative caches`

### Task 14 : `RemoteFs`, lecture, écriture, fsync et pannes d'écriture

**Files:**
- Modify: `crates/engine/src/fs/mod.rs`
- Create: `crates/engine/src/fs/io.rs`, `crates/engine/tests/remote_fs_io.rs`, `crates/engine/tests/write_faults.rs`

**Interfaces:**
- Consumes : `HandleCache` (Task 11), `ReadAhead` (Task 12), `SftpChannels::data_for` (Task 9).
- Produces :
  - `RemoteFs::read(ino, offset: u64, len: u32) -> Result<(Vec<u8>, bool /*eof*/)>` ;
  - `RemoteFs::write(ino, offset: u64, data: &[u8]) -> Result<Attr>`, qui ne rend la main qu'une fois tous les acquittements reçus ;
  - `RemoteFs::fsync(ino) -> Result<()>` ;
  - `RemoteFs::on_write_error(&self) -> broadcast::Receiver<(Vec<u8> /*chemin*/, ErrorKind)>`, consommé par le worker (Task 20) pour l'événement `Log` d'erreur.

- [ ] **Step 1 : tests d'I/O**

```rust
#[tokio::test] async fn read_large_file_matches_sha256() { /* 256 MiB aléatoires côté serveur ; lecture séquentielle par blocs de 1 MiB → même sha256 */ }
#[tokio::test] async fn write_then_read_back() { /* 10 MiB par blocs de 1 MiB → `sha256sum` côté serveur identique */ }
#[tokio::test] async fn write_is_acked_before_return() { /* juste après le retour de write(), exec("stat -c %s") ≥ offset + len */ }
#[tokio::test] async fn write_and_read_beyond_4gib() { /* write(ino, 5 << 30, b"tail") ; getattr.size == (5 << 30) + 4 ; read renvoie b"tail" */ }
#[tokio::test] async fn rename_over_cached_file_serves_new_content() {
    /* écrire a="old", le lire (handle en cache) ; écrire tmp="new" ; rename(tmp → a) ; read(a) == "new" */ }
#[tokio::test] async fn fsync_calls_extension() { /* fsync renvoie Ok ; ext.fsync est vrai sur le banc */ }
#[tokio::test] async fn idle_handles_are_closed() { /* après lecture puis HANDLE_IDLE + 1 s, `ls /proc/$(pgrep sftp-server)/fd` ne montre plus le fichier */ }
```

- [ ] **Step 2 : tests de panne** (`tests/write_faults.rs`)

```rust
#[tokio::test] async fn disk_full_fails_the_write_call() {
    /* fichier dans /home/test/small (tmpfs 64 MiB) ; écrire 1 MiB à la fois jusqu'à Err ;
       Err.kind() == ErrorKind::Io ; un message est reçu sur on_write_error() ;
       le préfixe déclaré écrit (somme des Ok) est identique octet pour octet à `head -c N` côté serveur */ }
#[tokio::test] async fn permission_revoked_mid_write() { /* exec("chmod 0444 f") entre deux write → le write suivant est en Err ; aucun Ok ne manque côté serveur */ }
#[tokio::test] async fn sshd_killed_beyond_window_fails() { /* docker pause pendant 8 s : le write en cours → Err(SessionLost) en moins de 15 s ; jamais Ok */ }
#[tokio::test] async fn fsync_unadvertised_is_unsupported() { /* TestServer::start_with_sftp_flags("-P fsync") : sftp-server n'annonce plus l'extension → can_fsync() == false ; fsync → Err, kind == Unsupported */ }
```

Pour `sshd_killed_beyond_window_fails`, la session est configurée avec `keepalive = 1 s`, `reconnect_window = 3 s`, `max_attempts = 2` et `backoff_base = 100 ms` : le test reste rapide. Il ne passe vert qu'à la Task 15 ; d'ici là, il reste en `#[ignore = "Task 15"]`.

Ajouter `TestServer::start_with_sftp_flags(flags: &str)` au support (Task 8) : le conteneur démarre avec `Subsystem sftp /usr/lib/ssh/sftp-server <flags>`. Avec `-P fsync`, OpenSSH refuse la requête **et** retire l'extension de son annonce (`compose_extension` de `sftp-server.c`).

- [ ] **Step 3 : vérifier l'échec.**

- [ ] **Step 4 : implémenter**

Lecture :
- handle `(ino, Read)` pris dans le cache, sinon `open(READ)` puis mise en cache, en fermant les handles évincés ;
- `len` découpé en tranches de `ext.read_len`, lues en parallèle (`futures::future::try_join_all`) ;
- `Eof` signifie fin de fichier : on renvoie une lecture courte avec `eof = true` ;
- préchargement : quand `ReadAhead` renvoie une plage, une tâche la lit dans un tampon par inode (`BTreeMap<u64, Bytes>`, au plus `READAHEAD_MAX` octets) ; les lectures suivantes y piochent d'abord.

Écriture :
- handle `(ino, Write)` ouvert en `WRITE` ;
- `data` découpé en tranches de `ext.write_len` ;
- `write_nowait` pour chaque tranche sur `data_for(ino)`, puis `try_join_all` ;
- la première erreur est renvoyée et publiée sur `on_write_error` ;
- en cas de succès, l'attribut en cache est mis à jour (`size = max`, `mtime = now`), le listing du parent et le tampon de préchargement de l'inode sont invalidés.

`fsync` :
- avec l'extension `fsync`, appel `fsync(handle Write)`, en ouvrant le handle si besoin. Son erreur est renvoyée telle quelle ;
- sans elle, `Err(Error::Unsupported)`. Jamais de succès sans `fsync` réel : c'est ce qui permet aux adaptateurs de ne pas mentir sur la durabilité.

Une tâche de fond, toutes les secondes, appelle `HandleCache::expire` et ferme les handles expirés.

- [ ] **Step 5 : vérifier** — `cargo test -p engine --test remote_fs_io --test write_faults` → PASS (le test ignoré reste ignoré).
- [ ] **Step 6 : commit** — `feat(engine): parallel acked writes, read-ahead, fsync, write-fault tests`

### Task 15 : reconnexion

**Files:**
- Modify: `crates/engine/src/ssh/session.rs`, `crates/engine/src/fs/mod.rs`
- Create: `crates/engine/tests/reconnect.rs`

**Interfaces:**
- Consumes : `ssh::reconnect` (Task 8).
- Produces :
  - `pub enum SessionState { Up, Reconnecting { attempt: u32 }, Dead(ErrorKind) }` ;
  - `Session::open` garde la signature de la Task 9 ; cette tâche se sert du `reconnector` déjà stocké ;
  - `Session::state(&self) -> watch::Receiver<SessionState>` ;
  - dans `RemoteFs` (privé), par inode : `unsynced: Option<u64>`, la génération de session de la plus ancienne écriture acquittée et pas encore stabilisée par un `fsync` réussi.

- [ ] **Step 1 : tests** (avec `keepalive = 1 s`, `backoff_base = 100 ms`, `reconnect_window = 30 s`)

```rust
#[tokio::test] async fn restart_is_transparent_for_reads() {
    /* lire un fichier ; restart() du conteneur ; relire → Ok, même contenu ; generation() a augmenté ;
       l'état est passé par Reconnecting { attempt: 1 } puis Up */ }
#[tokio::test] async fn pause_shorter_than_window_recovers() { /* pause 5 s, unpause : un getattr lancé pendant la pause finit en Ok */ }
#[tokio::test] async fn non_idempotent_ops_fail_instead_of_retrying() { /* rename lancé pendant restart() → Err(SessionLost), pas de double application */ }
#[tokio::test] async fn dead_after_max_attempts() { /* docker stop ; l'état finit en Dead(SessionLost) après 5 tentatives ; channels() → Err(SessionLost) */ }
#[tokio::test] async fn fsync_refuses_after_reconnect_with_lost_cache() {
    /* f contient "AAAA", stabilisé ; fs.write(f, 0, "BBBB") → Ok ;
       perte simulée du cache du serveur : exec("printf AAAA > f") puis exec("pkill -f 'sshd: test'") ;
       la reconnexion réussit (generation() a augmenté) ;
       fs.fsync(f) → Err, kind == Io ; on_write_error a publié le chemin de f ;
       sans cette règle, le fsync réussirait sur "AAAA" : c'est la régression visée */ }
#[tokio::test] async fn fsync_after_reconnect_without_pending_writes_is_ok() { /* write + fsync Ok ; pkill → reconnexion ; fsync → Ok (aucune fausse alerte) */ }
#[tokio::test] async fn writes_after_reconnect_sync_normally() { /* write, fsync Ok ; reconnexion ; nouveau write puis fsync → Ok */ }
#[tokio::test] async fn continuity_error_is_reported_once() { /* scénario de perte : 1er fsync → Err ; 2e fsync sans nouvelle écriture → Ok */ }
```

Retirer `#[ignore]` de `sshd_killed_beyond_window_fails` (Task 14).

- [ ] **Step 2 : vérifier l'échec.**

- [ ] **Step 3 : implémenter**

Détection : une erreur de transport (`ErrorKind::SessionLost`) remontée par une opération, ou `handle.is_closed()`, déclenche la reconnexion, une seule à la fois, par génération.

Boucle : tentatives `1..=max_attempts`, avec un backoff `backoff_base * 2^(n-1)` ; `reconnector()`, puis réouverture des canaux. Succès : génération + 1, puis `Up`. Échec : `Dead`.

`channels()` attend sur `watch` jusqu'à `Up` ou `Dead`, au plus `reconnect_window`.

`RemoteFs` :
- quand la génération change, il vide le cache de handles et les tampons de préchargement ;
- il refait **une** fois les opérations idempotentes (`getattr`, `lookup`, `readdir`, `read`, `write` à offset, `setattr`, `fsync`, `readlink`) après une erreur de transport ;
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
- Create: `crates/engine/src/nfs.rs` (`#[cfg(unix)]`, compilé sous Linux pour la CI) et `crates/engine/tests/nfs_adapter.rs`

**Interfaces:**
- Consumes : l'API de `RemoteFs` (Tasks 13 et 14).
- Produces :
  - `pub struct NfsAdapter { fs: Arc<RemoteFs>, uid: u32, gid: u32 }` ;
  - `NfsAdapter::new(fs: Arc<RemoteFs>) -> Self` : `uid`/`gid` du processus ;
  - `impl nfs3_server::vfs::NfsReadFileSystem for NfsAdapter`, avec `type Handle = FileHandleU64` (la valeur est l'`Ino`) ;
  - `pub fn to_nfsstat(e: &Error) -> nfsstat3`.

- [ ] **Step 1 : tests** (appels directs aux méthodes du trait, sans montage, contre `TestServer`)

```rust
#[test] fn error_mapping() { /* NotFound→NFS3ERR_NOENT, PermissionDenied→NFS3ERR_ACCES, Unsupported→NFS3ERR_NOTSUPP, Io/SessionLost→NFS3ERR_IO */ }
#[tokio::test] async fn readdirplus_resumes_after_cookie() { /* dossier de 5 fichiers ; cookie de la 2e entrée → l'itérateur rend les entrées 3 à 5 puis Eof */ }
#[tokio::test] async fn readdirplus_unknown_cookie_is_bad_cookie() { /* cookie inconnu → NFS3ERR_BAD_COOKIE */ }
#[tokio::test] async fn getattr_reports_local_owner() { /* fattr3.uid == getuid() */ }
```

- [ ] **Step 2 : vérifier l'échec.**

- [ ] **Step 3 : implémenter**

Correspondance des types :
- `FileHandleU64` correspond directement à `Ino`, `fileid3` aussi ;
- `Attr` → `fattr3` : type, mode = perm | bits de type, `nlink` = 1 (fichier) ou 2 (dossier), uid/gid locaux, tailles, horodatages.

`readdirplus(dir, cookie)` : liste `fs.readdir(dir)` ; le cookie d'une entrée est son `ino`, `0` = début. La position du cookie se trouve en O(1) grâce à une `HashMap` `ino → index`, construite avec le listing et gardée avec lui. Cookie absent → `NFS3ERR_BAD_COOKIE`. L'itérateur rend les `DirEntryPlus` suivants puis `NextResult::Eof` ; `nfs3_server` découpe lui-même en pages selon `maxcount`. `readdir` et `fsinfo` gardent leur implémentation par défaut.

- [ ] **Step 4 : vérifier**, puis **Step 5 : commit** — `feat(engine): NFSv3 read-side adapter over RemoteFs`

### Task 17 : écritures NFS, `COMMIT` et lecture seule, testés sur le fil

**Files:**
- Modify: `crates/engine/src/nfs.rs`
- Create: `crates/engine/tests/nfs_wire.rs`

**Interfaces:**
- Consumes : `RemoteFs::write`, `fsync`, `can_fsync` (Tasks 13 et 14), `NfsAdapter` (Task 16).
- Produces :
  - `impl nfs3_server::vfs::NfsFileSystem for NfsAdapter` ;
  - `pub async fn serve(adapter: NfsAdapter, export: &str, generation: u64) -> Result<(u16, JoinHandle<()>)>` : `NFSTcpListener::bind_with_generation("127.0.0.1:0", adapter, generation)`, `with_export_name(export)`, port lu par `get_listen_port()`, `handle_forever` lancé en tâche. `generation` fixe le verifier d'écriture : le worker le tire au hasard une seule fois.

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
       WRITE (les trois niveaux), CREATE, SETATTR et COMMIT → NFS3ERR_ROFS */ }
#[tokio::test] async fn stable_write_and_commit_fail_when_session_dies() {
    /* config courte de la Task 14 ; docker pause au-delà de la fenêtre :
       WRITE FILE_SYNC et COMMIT → NFS3ERR_IO, jamais NFS3_OK */ }
#[tokio::test] async fn commit_refused_after_reconnect_with_lost_cache() {
    /* WRITE UNSTABLE "BBBB" sur f (qui contenait "AAAA", stabilisé) → NFS3_OK, verf V ;
       exec("printf AAAA > f") puis exec("pkill -f 'sshd: test'") → la reconnexion réussit ;
       COMMIT(f) → NFS3ERR_IO (jamais NFS3_OK avec verf V) ;
       même scénario, puis WRITE FILE_SYNC sur f → NFS3ERR_IO */ }
```

Le cas « écriture acquittée puis `fsync` refusé » n'a pas d'injection simple avec OpenSSH. Le code tient en un `?` sur `fs.fsync` avant de construire la réponse ; la revue le vérifie.

- [ ] **Step 2 : vérifier l'échec.**

- [ ] **Step 3 : implémenter**

- Lecture seule : `capabilities()` renvoie `ReadOnly` si `!fs.can_fsync()`, ce qui restreint aussi les réponses `ACCESS`. Chaque méthode d'écriture commence par la même garde, qui renvoie `NFS3ERR_ROFS`. On ne dépend donc pas des procédures que `nfs3_server` filtre lui-même.
- `write(id, offset, data, stable)` :
  - `fs.write(ino, offset, data)`, qui répond après tous les acquittements ;
  - si `stable != UNSTABLE`, `fs.fsync(ino)` ;
  - toute erreur passe par `to_nfsstat` ;
  - en cas de succès, renvoie `(fattr3, UNSTABLE)` pour `UNSTABLE`, `(fattr3, FILE_SYNC)` sinon.
- `commit(id, offset, count)` → `fs.fsync(ino)` sur le fichier entier, ce que la RFC autorise pour toute plage.
- `create` → `fs.create(exclusive = false)` ; `create_exclusive` → `exclusive = true`.
- `remove` : si l'échec vient d'un dossier, essayer `rmdir`, car NFS n'envoie qu'une procédure pour les deux.
- `rename`, `mkdir`, `symlink`, `setattr` : appel direct à `RemoteFs`.

- [ ] **Step 4 : vérifier** — `cargo test -p engine --test nfs_wire --test nfs_adapter` → PASS.
- [ ] **Step 5 : commit** — `feat(engine): RFC 1813 write stability and COMMIT over fsync@openssh.com`

### Task 18 : montage macOS

**Files:**
- Create: `crates/engine/src/mount/mod.rs`, `crates/engine/src/mount/macos.rs` (`#[cfg(target_os = "macos")]` pour les fonctions qui lancent des commandes ; parseurs purs testés partout)

**Interfaces:**
- Consumes : la voie de montage retenue à la Task 2. Si c'est NetFS, `mount_nfs_args` devient `netfs_url(port, export) -> String` et les tests changent en conséquence.
- Produces :
  - `pub fn mount_nfs_args(port: u16, export: &str, target: &Path, read_only: bool) -> Vec<OsString>` : `read_only` ajoute `,rdonly` à la fin des options ;
  - `pub fn parse_mount_table(out: &str) -> Vec<MountEntry>`, avec `pub struct MountEntry { pub source: String, pub target: PathBuf, pub fstype: String }` ;
  - `pub fn preflight(target: &Path, table: &[MountEntry]) -> Result<()>` : crée le dossier s'il manque ; `MountPointBusy` s'il est déjà monté ou non vide ;
  - `pub async fn mount(port, export, target, read_only: bool) -> Result<()>` ;
  - `pub async fn unmount(target, force: bool) -> Result<()>` : `umount`, ou `diskutil unmount force` si `force` ;
  - `pub async fn cleanup_orphan(target: &Path) -> Result<bool>` : force le démontage si `target` apparaît dans la table avec une source `localhost:/…` en `nfs`.

- [ ] **Step 1 : tests**

```rust
#[test] fn mount_args_are_exact() {
    let opts = "vers=3,tcp,port=4242,mountport=4242,nolocks,locallocks,soft,intr,timeo=400,retrans=2,rsize=1048576,wsize=1048576,acregmax=5,acdirmax=5";
    assert_eq!(mount_nfs_args(4242, "abc", Path::new("/Users/u/Mounts/web"), false),
      ["-o", opts, "localhost:/abc", "/Users/u/Mounts/web"].map(OsString::from));
    assert_eq!(mount_nfs_args(4242, "abc", Path::new("/Users/u/Mounts/web"), true)[1], OsString::from(format!("{opts},rdonly")));
}
#[test] fn parses_macos_mount_output() {
    let t = parse_mount_table("localhost:/abc on /Users/u/Mounts/web (nfs, nodev, nosuid, mounted by u)\n/dev/disk3s1 on / (apfs, local)\n");
    assert_eq!(t[0], MountEntry { source: "localhost:/abc".into(), target: "/Users/u/Mounts/web".into(), fstype: "nfs".into() });
}
#[test] fn preflight_rejects_non_empty_and_mounted() { /* dossier temporaire avec un fichier → MountPointBusy ; cible présente dans la table → MountPointBusy ; dossier absent → créé, Ok */ }
```

Le chemin de montage peut contenir des espaces (« Mounts/My Server ») : un cas de `parses_macos_mount_output` le couvre, la sortie de `mount` séparant sur ` on ` et ` (`.

- [ ] **Step 2 : vérifier l'échec**, puis **Step 3 : implémenter** avec `tokio::process::Command`. Un code de sortie non nul donne `Error::Io(stderr)` ; `EBUSY` au démontage donne `MountPointBusy`.
- [ ] **Step 4 : vérifier** — `cargo test -p engine mount` → PASS.
- [ ] **Step 5 : commit** — `feat(engine): macOS NFS mount, unmount, orphan cleanup`

### Task 19 : adaptateur WinFsp

**Files:**
- Create: `crates/engine/src/winfsp/mod.rs`, `crates/engine/src/winfsp/context.rs`, `crates/engine/build.rs` (appelle `winfsp::build::winfsp_link_delayload()` sous `cfg(windows)`)
- Create: `crates/engine/tests/winfsp_mount.rs` (`#![cfg(windows)]`)

**Interfaces:**
- Consumes : l'API de `RemoteFs`, `lookup_path`, `statfs`, `on_write_error`.
- Produces :
  - `pub fn to_ntstatus(e: &Error) -> NTSTATUS` ;
  - `pub fn first_free_drive_letter(in_use: impl Fn(char) -> bool) -> Option<char>` (de `Z` vers `D`) ;
  - `pub struct WinFspMount` ;
  - `WinFspMount::start(fs: Arc<RemoteFs>, rt: tokio::runtime::Handle, target: &MountTarget, label: &str) -> Result<WinFspMount>` : `winfsp_init()` en échec donne `WinFspMissing` ;
  - `WinFspMount::stop(self)`.

- [ ] **Step 1 : tests**

```rust
#[test] fn drive_letter_picks_highest_free() { assert_eq!(first_free_drive_letter(|c| c == 'Z'), Some('Y')); assert_eq!(first_free_drive_letter(|_| true), None); }
#[test] fn busy_drive_letter_is_mount_point_busy() { /* WinFspMount::start sur MountTarget::Drive('C') → Err, kind == MountPointBusy (vérifié avant tout appel WinFsp) */ }
#[test] fn ntstatus_mapping() { /* NotFound→STATUS_OBJECT_NAME_NOT_FOUND, PermissionDenied→STATUS_ACCESS_DENIED, Io/SessionLost→STATUS_UNEXPECTED_IO_ERROR, MountPointBusy→STATUS_SHARING_VIOLATION */ }
```

`tests/winfsp_mount.rs` utilise `CM_TEST_SSH` et monte sur une lettre libre :
- `std::fs` : write, read, rename par-dessus un fichier existant, remove_dir_all ;
- `FlushFileBuffers` (`File::sync_all`) renvoie `Ok` ;
- un nom en casse différente reste un fichier distinct (`Foo` et `foo` coexistent) ;
- les métadonnées sont visibles sur un lien symbolique suivi.

- [ ] **Step 2 : vérifier l'échec** sur le runner Windows (`cargo test -p engine --test winfsp_mount`).

- [ ] **Step 3 : implémenter**

`FileContext` : `{ ino, is_dir, path: Vec<u8>, delete_on_close: AtomicBool, dir_buffer: DirBuffer }`.

Chemins : chemin WinFsp UTF-16 `\a\b` → UTF-8 `a/b` → `lookup_path`. Un nom non convertible donne `STATUS_OBJECT_NAME_INVALID`.

Opérations :
- `read_async`, `write_async` et `read_directory_async` (`AsyncFileSystemContext`) appellent `RemoteFs` directement, avec `spawn_task` = `rt.spawn` ; les autres callbacks font `rt.block_on`.
- `write` gère `write_to_eof` (offset = taille courante) et `constrained_io` (pas d'extension au-delà de la taille).
- `flush` → `fs.fsync`, dont l'erreur est renvoyée à `FlushFileBuffers`.
- `set_delete` vérifie qu'un dossier est vide (`readdir`) ; la suppression elle-même a lieu dans `cleanup` (flag `FspCleanupDelete`). Une erreur à ce moment est publiée en `Log` d'erreur, puisque `cleanup` ne renvoie rien.

`VolumeParams` :
- `file_info_timeout(5000)`, `case_sensitive_search(true)`, `case_preserved_names(true)`, `unicode_on_disk(true)`, `flush_and_purge_on_cleanup(true)` ;
- `filesystem_name("connect-manager")`, `sector_size(4096)`, `sectors_per_allocation_unit(1)` ;
- `read_only_volume(!fs.can_fsync())` : sans `fsync@openssh.com`, le volume est en lecture seule, comme sur macOS.

`get_volume_info` : taille et espace libre depuis `statfs` (valeurs fixes 1 TiB / 1 TiB si `statvfs` n'est pas annoncé), libellé = `label`. `RemoteFs` est créé avec `follow_symlinks = true`.

- [ ] **Step 4 : vérifier** — job CI `windows` : `cargo test -p engine --test winfsp_mount` → PASS.
- [ ] **Step 5 : commit** — `feat(engine): WinFsp adapter over RemoteFs`

### Task 20 : worker et binaire `connect-manager`

**Files:**
- Create: `crates/engine/src/worker/run.rs`
- Create: `crates/app/Cargo.toml`, `crates/app/src/main.rs`
- Create: `crates/app/tests/worker_protocol.rs`

**Interfaces:**
- Consumes : `ssh::connect`, `Session`, `RemoteFs`, `NfsAdapter` + `mount::*` (macOS) ou `WinFspMount` (Windows), et le protocole (Task 6).
- Produces :
  - `pub async fn engine::worker::run(mode: Mode) -> i32`, avec `pub enum Mode { Mount, Test }` ;
  - stdin : lignes `Command` ; stdout : lignes `Event`. La valeur de retour est le code de sortie : 0 après `Unmounted` ou `Tested`, 1 après `Failed`, 2 pour un protocole invalide ;
  - le binaire `connect-manager` : `--mount <profile-id>` et `--test <profile-id>` lancent le worker sur un runtime tokio multi-thread. L'id passé en argument doit correspondre à `profile.id` dans `Start`, sinon code 2. Sans argument reconnu, il affiche l'usage sur stderr et sort en 2 (l'UI arrive au plan 2).

- [ ] **Step 1 : tests** (`crates/app/tests/worker_protocol.rs`, contre `TestServer`)

Ils lancent `env!("CARGO_BIN_EXE_connect-manager")` avec `HOME` (et `USERPROFILE`) pointés sur un dossier temporaire, ce qui isole `known_hosts`. Le support Docker vient d'engine : `#[path = "../../engine/tests/support/mod.rs"] mod support;`, avec `engine` en dev-dependency du crate `app`.

```rust
#[test] fn test_mode_happy_path() {
    /* --test : Start(profil mot de passe) → Event::State(Connecting) → Event::Prompt(HostKey) → réponse Accept → State(Tested), code 0 */ }
#[test] fn test_mode_missing_remote_path() { /* remote_path "/nope" → State(Failed { error: RemotePathMissing }), code 1 */ }
#[test] fn secret_never_on_argv_or_stdout() { /* `ps -o args` du processus ne contient pas "test" ; aucune ligne de stdout ne contient le secret */ }
#[test] fn password_prompt_round_trip() { /* Start sans secret → Prompt(Password) → PromptReply(Secret) → Tested */ }
#[test] fn mismatched_id_exits_2() {}
#[test] fn garbage_first_line_exits_2() {}
```

- [ ] **Step 2 : vérifier l'échec.**

- [ ] **Step 3 : implémenter** `run`

1. Lire la première ligne et exiger `Start`.
2. Initialiser `tracing` vers `<data_dir>/connect-manager/logs/<profile-id>.log` (rotation quotidienne avec `tracing-appender`, 7 fichiers gardés) ; `warn` et `error` sont aussi émis en `Event::Log`.
3. Émettre `Connecting`. Préparer la cible : `preflight` sur macOS, lettre libre ou dossier sur Windows.
4. `connect`, avec un `Prompter` qui émet `Event::Prompt` (id croissant) et attend la `PromptReply` correspondante dans une `HashMap<u32, oneshot::Sender>`, alimentée par la tâche de lecture de stdin.
5. `Session::open`, puis `resolve_root`. En mode `Test` : émettre `Tested` et sortir.
6. Monter :
   - **macOS** : `nfs::serve(NfsAdapter::new(fs), <8 premiers caractères de l'id>, generation)`, avec un `generation: u64` aléatoire tiré une fois par worker, puis `mount::mount(port, export, target, read_only)`.
   - **Windows** : `WinFspMount::start`.

   `read_only = !fs.can_fsync()`. S'il vaut `true`, émettre d'abord `Log { level: Warn }` : « serveur sans fsync@openssh.com, montage en lecture seule ». Puis émettre `Mounted { path, read_only }`.
7. Boucle `select!` sur trois sources :
   - **stdin** : `Unmount { force }` → démontage. Un `MountPointBusy` produit un `Log` et l'état reste `Mounted`.
   - **EOF** sur stdin → démontage forcé.
   - **`Session::state()`** : `Reconnecting` et `Up` sont relayés en `Reconnecting { attempt }` et `Mounted`, `Dead` donne un démontage forcé puis `Failed`.

   Les erreurs d'écriture (`on_write_error`) sont relayées en `Log { level: Error }`.
8. Émettre `Unmounted` et sortir.

- [ ] **Step 4 : vérifier** — `cargo test -p connect-manager --test worker_protocol` → PASS.
- [ ] **Step 5 : commit** — `feat: headless worker (--mount/--test) and connect-manager binary`

### Task 21 : E2E de montage (macOS et Windows)

**Files:**
- Create: `crates/app/tests/e2e_mount.rs`
- Modify: `.github/workflows/ci.yml` (étapes E2E sur les jobs `macos` et `windows`)
- Create: `docs/e2e-checklist.md`, seulement si un runner ne permet pas le sshd local (Task 1)

**Interfaces:**
- Consumes : le binaire (Task 20), `mount::cleanup_orphan` (Task 18), et `CM_TEST_SSH`/`CM_TEST_SSH_KEY` (Task 1).

- [ ] **Step 1 : préparer un volume distant de 64 MiB pour la panne « disque plein »**

- **macOS** : `hdiutil create -size 64m -fs APFS -volname cmsmall /tmp/cmsmall.dmg && hdiutil attach /tmp/cmsmall.dmg`. Chemin distant : `/Volumes/cmsmall`.
- **Windows** : `diskpart` avec `create vdisk file=C:\cmsmall.vhd maximum=64`, puis `attach`, partition, `format quick fs=ntfs` et `assign letter=S`. Chemin distant : `/S:/`.

- [ ] **Step 2 : tests** (`#[ignore]` si `CM_TEST_SSH` est absente ; la CI les lance avec `--include-ignored`)

```rust
#[test] fn mount_ops_unmount() {
    /* --mount → Mounted { path, read_only: false } ; dans path : create, write, rename par-dessus, remove, mkdir/rmdir via std::fs ;
       chaque effet vérifié côté serveur par `ssh … stat` ; Unmount → Unmounted ; le point de montage n'est plus dans la table */ }
#[test] fn git_clone_and_status() { /* `git clone` d'un dépôt local de 2 000 fichiers vers le montage ; `git status --porcelain` vide, code 0 */ }
#[test] fn copy_1gib_matches_hash() { /* copie de 1 GiB local → montage ; sha256 côté serveur == local */ }
#[test] fn disk_full_reports_error_to_app() {
    /* macOS : écrire dans <mount>/small jusqu'à erreur → write, close ou sync_all renvoie Err ;
       Windows : sync_all renvoie Err, et un WriteFile + CloseHandle sans flush produit Event::Log { level: Error } ;
       dans les deux cas, les octets déclarés écrits sont identiques côté serveur */ }
#[test] fn stdin_eof_unmounts() { /* fermer stdin → Unmounted, puis sortie avec le code 0 */ }
#[test] fn killed_worker_is_cleaned_up() { /* kill -9 du worker après Mounted ; cleanup_orphan(path) == Ok(true) ; le point de montage n'est plus dans la table (macOS) ; la lettre est libre (Windows) */ }
```

- [ ] **Step 3 : vérifier**

Localement sur macOS, avec `CM_TEST_SSH=$USER@127.0.0.1:22` et la session à distance activée :
`cargo test -p connect-manager --test e2e_mount -- --include-ignored` → PASS.

- [ ] **Step 4 : brancher la CI**

Ajouter l'étape aux jobs `macos` et `windows`, puis pousser. Attendu : vert sur les deux.

- [ ] **Step 5 : vérifier les deux limites signalées dans la spec**

Noter dans `docs/spikes.md`, section « Sémantique des écritures » :
- si macOS remonte bien l'erreur à `close()`/`fsync()` (résultat de `disk_full_reports_error_to_app`) ;
- sous Windows, le comportement avec un cache actif. **Montrer le résultat à l'utilisateur.** S'il juge la limite du lazy writer inacceptable, passer à `file_info_timeout(0)` et mesurer l'effet au plan 3.

- [ ] **Step 6 : checklist manuelle**

Si un runner ne permet pas le sshd local (Task 1), écrire `docs/e2e-checklist.md` avec ces mêmes 6 scénarios en étapes manuelles, et la lancer une fois sur cet OS.

- [ ] **Step 7 : nettoyer et intégrer**

Supprimer `spikes/winfsp-hello` et le job `spike-winfsp`. Commit `test: end-to-end mount tests on macOS and Windows`.
Puis, après la revue finale de la branche : `git rebase main` et `git switch main && git merge --ff-only feature/engine-headless-mount`.

---

## Couverture de la spec par ce plan

| Spec | Tâches |
|---|---|
| §2 architecture, protocole, cycle de vie | 6, 20, 21 |
| §3 canaux, inodes, caches, lecture, écriture, sémantique, reconnexion | 9 à 15 |
| §4 NFS macOS (dont le patch), WinFsp, états, vérifications avant montage | 2, 3, 16 à 19, 20 |
| §5 known_hosts, agent, secrets via stdin, import ssh_config | 7, 8, 20 |
| §8 erreurs, logs | 5, 20 |
| §9 tests unitaires, intégration, pannes, E2E | toutes ; bench → plan 3 |
| §11 jalons 1 à 3 | 1 à 21 |
| §5 profils TOML + coffre, §6 UI, §7 supervisor, §10 distribution | plans 2 et 3 |
