# Amarre — design

Date : 2026-12-01
Statut : validé en brainstorming, en attente de relecture de la spec écrite

## 1. Objectif

Application desktop en Rust (UI GPUI) qui monte des dossiers distants SSH/SFTP comme des volumes locaux. Elle remplace à la fois le client `sshfs` (libfuse/sshfs, SSHFS-Win) et un gestionnaire graphique type sshfs-win-manager, sans dépendre d'un binaire `sshfs`.

- Plateformes v1 : **macOS** (arm64, x86_64) et **Windows** (x64).
- Public : distribution publique dès la v1 (installeurs signés, auto-update).
- Usages prioritaires : éditer du code dans un IDE (petits fichiers, `stat`/`readdir` intensifs), naviguer et copier dans le Finder ou l'Explorateur, transferts massifs.
- Langues de l'UI : français et anglais dès la v1.

### Critères de succès mesurables

Mesurés par le banc (§9), OpenSSH en Docker avec `tc netem` 20 ms de latence :

| Mesure | Objectif |
|---|---|
| `git status` à chaud, dépôt de 10 000 fichiers | < 2 s |
| Lecture séquentielle d'un gros fichier | ≥ 80 % du débit de `scp` sur le même lien |
| `stat` pendant une copie massive | < 1,5 × RTT |

### Fonctionnalités v1

- Profils de connexion : hôte, port, utilisateur, chemin distant, point de montage (chemin sur macOS ; lettre de lecteur ou dossier sur Windows).
- Authentification : mot de passe, clé privée (avec passphrase), ssh-agent (agent macOS, agent OpenSSH Windows, Pageant).
- Secrets dans le coffre de l'OS (Trousseau macOS, Gestionnaire d'identification Windows), seulement si l'utilisateur coche « Mémoriser ».
- Vérification des clés d'hôte via `~/.ssh/known_hosts`, avec confirmation dans l'UI.
- Import d'hôtes depuis `~/.ssh/config`.
- Icône dans la barre des menus ou la zone de notification : montage et démontage rapides.
- Montage automatique au lancement de l'app, lancement à l'ouverture de session.
- Reconnexion automatique après une perte réseau ou une mise en veille.
- Masquage facultatif, par profil, des fichiers de métadonnées macOS (`.DS_Store`, `._*`), à la manière de `noappledouble` de macFUSE.

### Hors périmètre v1

Statistiques en direct, visionneuse de logs, ProxyJump, options de cache par montage, keyboard-interactive/2FA, import de la config sshfs-win-manager, groupes/tags, cache disque, notifications de changements distants, Linux, Windows arm64.

## 2. Architecture

```mermaid
flowchart LR
  subgraph App["amarre (process UI, GPUI)"]
    UI[Fenêtre GPUI + tray]
    Sup[Supervisor]
    Store[(config.toml + coffre OS)]
  end
  subgraph W1["amarre --mount A"]
    S1[Session SSH russh] --> F1[RemoteFs] --> A1[Adaptateur NFS / WinFsp]
  end
  UI <--> Sup
  Sup <-->|JSON lines stdin/stdout| W1
  Sup --- Store
```

**Un sous-processus par montage.** C'est le même exécutable, lancé en `amarre --mount <profile-id>`. Le mode worker n'initialise jamais GPUI. Un montage qui plante n'entraîne ni l'UI ni les autres montages.

### Workspace Cargo (3 crates)

- `engine` (lib, sans UI)
  - `ssh` : connexion `russh`, authentification (mot de passe, clé, agent), known_hosts, import `ssh2-config`.
  - `fs` : `RemoteFs`, système de fichiers SFTP (§3).
  - `nfs` (`cfg(unix)`, utilisé sur macOS) : adaptateur `nfs3_server` (§4).
  - `mount::winfsp` (`cfg(windows)`) : adaptateur WinFsp, sur `winfsp-ffi` (§4).
  - `worker` : boucle du sous-processus et types du protocole.
- `winfsp-ffi` (lib, contenu `cfg(windows)`) : liaisons FFI écrites à la main pour la partie de l'API C de WinFsp 2.1 qu'utilise l'adaptateur, et chargement de `winfsp-x64.dll` à l'exécution (§4, §10).
- `app` (bin) : UI GPUI (`gpui`, `gpui-component`), supervisor, profils, coffre (`keyring-core`, avec `apple-native-keyring-store` sur macOS et `windows-native-keyring-store` sur Windows ; pas de coffre sous Linux), tray (`tray-icon`), lancement au login (`auto-launch`), i18n (`rust-i18n`, `sys-locale`). Le point d'entrée dirige `--mount`/`--test` vers `engine::worker`.

Pas de trait `Vfs` : `RemoteFs` est la seule implémentation et les adaptateurs l'appellent directement. Un futur adaptateur FSKit l'appellera de la même façon.

### Protocole worker (JSON lines)

Les deux sens sont typés par des `enum` serde dans `engine::worker`.

UI → worker :
- `Start { profile, secret: Option<Secret> }`
- `PromptReply { id, answer }`
- `Unmount { force }`

Worker → UI :
- `State(Connecting | Mounted { path, read_only } | Reconnecting { attempt } | Tested | Unmounted | Failed { error, detail })`
- `Prompt { id, kind: HostKey { host, fingerprint, previous: Option<fingerprint> } | Passphrase { key_path } | Password }`
- `Log { level, msg }`
- `UnmountFailed { error, detail }` : échec non terminal d'un `Unmount` (point occupé) ; le volume reste monté, l'état reste `Mounted`. macOS seulement : sous Windows, l'échec du démontage est terminal.
- `WriteFailed { path, error }` : une écriture distante est perdue ; `path` est relatif à la racine distante (UTF-8 avec pertes).

Le mode `--test` fait le même parcours (connexion, authentification, `stat` du chemin distant) sans monter, puis émet `State(Tested)` ou `Failed`.

Règles :
- Les secrets passent **uniquement par stdin**, jamais par argv ni par l'environnement.
- Le worker ne lit jamais le coffre. C'est l'UI qui le lit et qui répond aux `Prompt`.
- Le supervisor du plan 2 doit drainer stdout en continu, même pendant le démontage : l'émission des événements est bloquante. Il réagit aux événements structurés (`State`, `Prompt`, `UnmountFailed`, `WriteFailed`) et ignore `Log`, sans jamais analyser le texte des logs.

### Cycle de vie

- **Fermeture du stdin du worker** (UI quittée ou plantée) → démontage propre, puis sortie.
- **Mort brutale d'un worker** → au relancement, le supervisor force le démontage des points de montage déclarés mais non servis : `umount -f`/`diskutil unmount force` sur macOS. Sous Windows, le lecteur WinFsp disparaît avec le processus.
- **Reconnexion** dans le worker : le montage reste en place pendant que la session SSH est rétablie (§3).
- **Mise à jour** : l'installation exige que tout soit démonté, ce que l'updater demande. Sous Windows, l'exécutable en cours est verrouillé.

### Concurrence dans le worker

Runtime tokio multi-thread. `nfs3_server` est async et tourne directement dessus. Sous Windows, tous les callbacks WinFsp sont synchrones : ils arrivent sur les threads du dispatcher de WinFsp (16, une constante de `engine::config`) et appellent `Handle::block_on`. Ce ne sont pas des threads tokio, donc sans risque. Chemin asynchrone de WinFsp (`STATUS_PENDING`, puis `FspFileSystemSendResponse`) non nécessaire : au banc du jalon 5, `git status` à chaud passe sous 2 s (1,6 s à 21 ms de RTT) avec les 16 threads du dispatcher (`docs/spikes.md`).

## 3. Moteur de fichiers : `RemoteFs`

Opérations async : `lookup`, `getattr`, `setattr`, `readdir`, `read`, `write`, `create`, `mkdir`, `remove`, `rmdir`, `rename`, `symlink`, `readlink`, `fsync`.

### Canaux SFTP

`sftp-server` d'OpenSSH traite les requêtes d'une session en série. Une connexion SSH porte donc plusieurs sous-systèmes SFTP :
- **1 canal métadonnées** (stat, readdir, rename, etc.) ;
- **3 canaux données**, répartis par fichier. Chacun est un processus `sftp-server` distinct sur le serveur. Un handle SFTP n'existe que dans le processus qui l'a ouvert : `open`, `read`, `write`, `fsync` et `close` d'un fichier passent tous par son canal de données.

La fenêtre SSH est élargie (~16 MiB) pour les liens à forte latence. Les requêtes sont pipelinées : plusieurs requêtes en vol par canal.

### Inodes

Table bidirectionnelle `chemin ↔ u64`, stable pendant toute la durée du montage : les file handles NFS doivent rester valides. Un `rename` met à jour les entrées concernées, sous-arbre compris.

### Cache de métadonnées

- **Attributs** et **listings de dossiers** : TTL de 60 s. Un `git status` à chaud sur 10 000 fichiers à 20 ms de RTT (§1) demande que chaque entrée survive à toute une passe : à 5 s, chaque entrée avait expiré et repartait en `lstat`, un par fichier (30 s mesurées, `docs/spikes.md`, « Banc (jalon 5) »). 60 s est aussi la valeur par défaut d'`acregmax`/`acdirmax` du client NFS de macOS.
- `readdir` remplit le cache d'attributs à partir des attributs renvoyés par SFTP ; NFS READDIRPLUS en profite.
- **Cache négatif** (ENOENT), TTL de 60 s, pour les sondages répétés des IDE et de git.
- Nos propres mutations agissent immédiatement sur le cache. Une écriture acquittée met à jour en place la taille et le `mtime` de l'attribut en cache, sans renouveler son horodatage (les valeurs du serveur sont relues au plus `CACHE_TTL` après la dernière lecture), et retire le listing du dossier parent. Une création, un renommage ou une suppression invalident les entrées touchées (le fichier, son dossier parent et son entrée négative). Une lecture d'attributs ou de listing commencée avant l'une de nos mutations ne met pas en cache sa réponse, plus ancienne ; après une de nos écritures, l'attribut en cache, plus récent, l'emporte. Les changements faits côté serveur sont visibles après au plus `CACHE_TTL` + `KERNEL_ATTR_TTL`, soit 65 s : le noyau (NFS `acregmax`/`acdirmax`, WinFsp `FileInfoTimeout`) garde 5 s de plus un attribut que `RemoteFs` lui a servi en fin de vie. C'est le prix du TTL. Le TTL noyau reste donc court (5 s) ; ses rechargements sont servis par le cache de `RemoteFs`, sans requête SFTP.

### Lecture

- **Cache LRU de handles SFTP ouverts** (~256 entrées, fermeture après 5 s d'inactivité). NFS n'ayant ni open ni close, il évite de rouvrir le fichier à chaque READ. Chaque entrée retient son canal de données ; un handle en cours d'utilisation n'est ni expiré ni évincé.
- **Read-ahead** dès qu'une lecture séquentielle est détectée. La fenêtre grandit de 128 KiB à 8 MiB, en requêtes de la taille annoncée par `limits@openssh.com` (32 KiB sinon). Les lectures aléatoires partent directement. Un bloc lu d'avance est jeté 5 s après sa lecture (`READAHEAD_TTL`), quel que soit le TTL des métadonnées.
- Pas de cache disque : on s'appuie sur le cache de pages du noyau (client NFS macOS). Sous Windows, le Cache Manager est inactif avec `FileInfoTimeout = 5000` (mesuré, voir §4) : chaque lecture arrive à l'adaptateur et passe par le read-ahead.

### Écriture

Règle : **l'adaptateur ne déclare jamais une écriture réussie avant que le serveur SFTP l'ait acquittée.** Cette règle ne s'étend pas aux écritures que le noyau du client accepte dans son cache avant d'appeler l'adaptateur (voir §4).

- Chaque appel d'écriture de l'adaptateur (`WRITE` NFS, `write` WinFsp) est découpé en requêtes SFTP de la taille de `limits@openssh.com`. Ces requêtes partent en parallèle sur le canal de données, et l'appel ne répond qu'une fois **tous** les acquittements reçus. Une seule erreur fait échouer l'appel. SFTP v3 ne distingue que quelques statuts : `SSH_FX_PERMISSION_DENIED` donne `NFS3ERR_ACCES`/`STATUS_ACCESS_DENIED`, et tout le reste donne `NFS3ERR_IO`/`STATUS_UNEXPECTED_IO_ERROR`, sauf le disque distant plein (`SSH_FX_FAILURE` reconnu par `statvfs`, §8), qui donne `NFS3ERR_NOSPC`/`STATUS_DISK_FULL`.
- Le débit vient du parallélisme des requêtes SFTP et, sur les chemins qui le permettent, des appels d'écriture concurrents. Les mutations Windows dépendant de la taille du fichier sont sérialisées dans un montage ; les modifications simultanées d'autres clients distants ne bénéficient pas de cette sérialisation. Aucun acquittement SFTP n'est anticipé.
- Un acquittement SFTP signifie que `sftp-server` a fait son `write(2)` : la donnée est dans le cache de pages du serveur. Elle survit à la perte du réseau, du worker ou du client, mais pas à une coupure de courant du serveur.
- Durabilité sur disque : `fsync@openssh.com` sur le handle ouvert. Il est déclenché par un `WRITE` NFS demandé en `DATA_SYNC` ou `FILE_SYNC`, par `COMMIT` (NFS) et par `flush` (WinFsp, c'est-à-dire `FlushFileBuffers`). Son erreur est renvoyée à l'appelant ; on ne déclare jamais un niveau de stabilité plus fort que celui obtenu (RFC 1813 §3.3.7 et §3.3.21).
- **Serveur sans `fsync@openssh.com`** (extension non annoncée) : rien ne peut être rendu durable, donc **le montage se fait en lecture seule**. L'état passe en `Mounted { read_only: true }` et un `Log` d'avertissement en donne la raison. Un serveur qui annonce l'extension mais refuse la requête fait échouer l'opération concernée (`NFS3ERR_IO`, ou une erreur de `FlushFileBuffers`).
- **Continuité entre écriture et `fsync`.** Une écriture acquittée vit dans le cache de pages du serveur. Si la session SSH a changé depuis (reconnexion), le serveur a pu redémarrer et perdre ce cache sans que rien ne le signale : un `fsync` réussirait alors sur l'ancien contenu. Règle : `RemoteFs` note, par fichier, la génération de session de la plus ancienne écriture non stabilisée. Si cette génération n'est plus la génération courante, le `fsync` suivant **échoue** (`Io`, signalé par un `WriteFailed` avec le chemin), puis la marque est effacée : l'erreur est rapportée une fois, comme une erreur d'écriture différée en POSIX. Ce cas couvre `COMMIT`, les `WRITE` stables et `FlushFileBuffers`. Coût : une reconnexion sans perte réelle donne aussi cette erreur pour les fichiers qui avaient des écritures en attente.
- Une écriture en échec est aussi signalée dans l'UI (`WriteFailed`, avec le chemin du fichier), parce que certains chemins de l'OS ne peuvent pas la remonter à l'application (§4, Windows).
- L'erreur de continuité est signalée une seule fois par fichier : le premier `fsync` ou `WRITE` stable concerné consomme la marque, même s'il précède un `COMMIT`.
- `rename` utilise `posix-rename@openssh.com` (écrasement atomique) quand le serveur l'annonce. Sinon : `remove` de la cible, puis `rename`, repli non atomique qui peut laisser la cible absente si le second appel échoue.

### Sémantique

- Propriétaire distant présenté comme l'utilisateur local (équivalent de `idmap=user`). Les permissions réelles restent appliquées par le serveur.
- Liens symboliques exposés tels quels sur macOS, suivis côté serveur sur Windows.
- `.DS_Store` et `._*` passent tels quels au serveur, comme avec sshfs, sauf si le profil active `hide_macos_metadata` (désactivé par défaut). L'option ne touche que ces noms exacts (octets, sans normalisation). Le client NFS de macOS range les attributs étendus dans des fichiers AppleDouble `._*` et transforme tout refus de les créer en EPERM (`cp` d'un fichier avec attributs étendus échouerait) : ces fichiers vivent donc en mémoire, jamais sur le serveur.
  - **Superposition en mémoire.** Une table du `RemoteFs`, indexée par chemin relatif, porte pour chaque fichier ses octets et ses attributs (mode, dates, taille). `create` (exclusif compris) crée l'entrée ; `lookup`, `getattr`, `setattr` (taille comprise), `read`, `write` et `fsync` la servent ; `remove` la retire. `rename` d'un nom masqué vers un nom masqué déplace l'entrée. Aucune de ces opérations n'envoie de requête SFTP.
  - **Refus.** `rename` entre un nom masqué et un nom visible, dans un sens ou dans l'autre, et `mkdir` ou `symlink` vers un nom masqué renvoient `PermissionDenied`, sans requête SFTP.
  - **Invisibilité.** `readdir` ne liste ni les entrées de la superposition ni les fichiers masqués présents sur le serveur. Un `lookup` d'un nom absent de la superposition répond `NotFound`, même si le fichier existe sur le serveur ; `remove` de ce nom répond `NotFound` et ne touche pas le fichier du serveur.
  - **Dossiers.** Les entrées suivent un `rename` de leur dossier et disparaissent quand un `rmdir` du dossier réussit. Un `rmdir` refusé parce que le dossier distant n'est pas vide le relit : s'il ne reste que des métadonnées macOS, elles sont supprimées et le `rmdir` est refait une fois ; sinon, `NotEmpty`. Sans ce nettoyage, le Finder ne pourrait pas supprimer un dossier qui contient des `._*` cachés.
  - **Plafond.** Au plus `HIDDEN_OVERLAY_MAX` (64 Mio) pour tout le montage. Une écriture ou un agrandissement qui le dépasserait évince d'abord les entrées modifiées le moins récemment, sauf celle qu'on écrit ; leurs inodes sont oubliés. `NoSpace` (`NFS3ERR_NOSPC`, `STATUS_DISK_FULL`) ne sort que si cette entrée seule dépasse le plafond. Une réduction de taille libère la mémoire. Le contenu est perdu au démontage, comme avec `noappledouble` de macFUSE.
  - Observation sur macOS 27.2.1 : un `mv f g` sur le montage n'a envoyé que le renommage de `f`, pas celui de `._f`. Les attributs étendus de `f` n'ont donc pas suivi, option active ou non ; sans l'option, `._f` restait en plus orphelin sur le serveur. Quand le noyau renomme ou supprime `._f`, l'entrée suit.

### Reconnexion

- Keepalive SSH toutes les 15 s ; 3 absences de réponse → `Reconnecting`. Le réveil après une mise en veille est couvert sans hook OS.
- Les opérations en cours attendent jusqu'à 30 s une session rétablie (backoff exponentiel), puis échouent en `EIO`.
- Après une reconnexion, le cache de handles est vidé ; les fichiers sont rouverts à la demande.
- Après 5 tentatives infructueuses → `Failed`. Le montage est démonté proprement.

## 4. Adaptateurs et montage

### macOS : NFSv3 embarqué

- `nfs3_server::vfs::NfsFileSystem` (crate `nfs3_server` 0.11.1, BSD-3-Clause) implémenté sur `RemoteFs`. Handles `FileHandleU64` = inodes de `RemoteFs`. Pas de fork ni de patch.
- Stabilité des écritures (RFC 1813 §3.3.7), selon le niveau `stable` demandé :
  - `UNSTABLE` : écriture acquittée (§3), réponse `committed = UNSTABLE` ;
  - `DATA_SYNC` ou `FILE_SYNC` : écriture acquittée, puis `fsync@openssh.com`, réponse `committed = FILE_SYNC`. Si le `fsync` échoue, `WRITE` échoue (`NFS3ERR_IO`) : on ne répond jamais un niveau inférieur à celui demandé.
- `COMMIT` → `fsync@openssh.com` ; une erreur renvoie `NFS3ERR_IO`.
- Verifier d'écriture : `bind_with_generation(addr, fs, generation)`, avec `generation` = nanosecondes de `SystemTime::now()` au démarrage du worker. Dans `nfs3_server`, ce nombre sert à la fois de verifier et de préfixe des file handles : le changer à une reconnexion rendrait tous les handles `STALE`. Il reste donc constant. La perte possible de données non stabilisées pendant une reconnexion est traitée en refusant le `COMMIT` (règle de continuité, §3) et non en changeant de verifier.
- Lecture seule (serveur sans `fsync@openssh.com`) : `capabilities()` renvoie `ReadOnly` sur le listener de `bind_with_generation` (pour garder le verifier constant), une seule garde partagée refuse chaque procédure d'écriture, `COMMIT` compris (`NFS3ERR_ROFS`), et `getattr`/READDIRPLUS retirent les bits d'écriture (`mode & !0o222`). Montage avec l'option `rdonly` en plus.
- Le client NFS de macOS peut accepter une écriture POSIX tamponnée avant son envoi au serveur. Sur disque plein, une erreur de writeback peut être remontée à un `write()` ultérieur, à `fsync()` ou à `close()` ; un appel suivant peut réussir après consommation de cette erreur. Les tests réels du jalon 3 ont observé des plages manquantes dans le préfixe accepté par le noyau, alors que le préfixe des écritures `O_SYNC` réussies était identique côté serveur. La garantie de durabilité concerne les écritures stables et les synchronisations réussies avant une erreur, pas les écritures tamponnées simplement acceptées par le noyau. Le montage reste tamponné par défaut.
- Limitation de `nfs3_server` 0.11.1 : `MKDIR` ne transmet pas les attributs demandés à l'adaptateur. Le dossier est créé en 0755 moins l'umask distant ; un mode privé demandé (0700) peut ne pas être honoré. Appliquer un `chmod` après création si nécessaire ; cela ne protège pas l'intervalle entre création et changement de mode. Pas de changement du mode par défaut ni de fork.
- Le serveur écoute sur `127.0.0.1:0` : un port aléatoire par worker.
- Montage :
  `mount_nfs -o vers=3,tcp,localhost,port=P,mountport=P,locallocks,soft,intr,timeo=400,retrans=2,rsize=1048576,wsize=1048576,acregmax=5,acdirmax=5 Amarre:/<export> <point>`. Le serveur et l'export sont les noms que montre le Finder : « Amarre » dans la barre latérale, `<export>` comme nom du volume. L'option `localhost` (non documentée, présente dans `mount_nfs` depuis macOS 13, NFS-209) fait se connecter `mount_nfs` à `localhost` quel que soit le serveur nommé dans la source. `<export>` = le nom du profil, en un composant : `/` devient `:` (le Finder l'affiche `/`) et `:` devient `꞉` (U+A789, que le Finder afficherait sinon `/`) ; les caractères de contrôle sont retirés et le nom est coupé à 255 octets ; les 8 premiers caractères de l'id du profil si rien ne reste. Le nettoyage d'un montage orphelin reconnaît aussi la source `localhost:/…` des versions antérieures.
  - `timeo=400,retrans=2` (40 s par tentative) : le timeout noyau doit rester au-dessus de la fenêtre d'attente de reconnexion de `RemoteFs` (30 s), sinon le noyau renvoie une erreur avant la fin de la reconnexion.
  - `locallocks` : verrous locaux, suffisants pour un client unique (SQLite, IDE). Utilisé seul : le spike du jalon 1 a montré que toute autre option de verrou ajoutée fait échouer `flock`/`lockf` en `ENOTSUP`.
  - `soft` : une opération échoue après le timeout au lieu de bloquer le Finder.
  - TTL noyau de 5 s (`KERNEL_ATTR_TTL`), plus court que celui de `RemoteFs` (60 s) auquel il s'ajoute : un changement côté serveur est visible après au plus 65 s (§3).
- Point de montage par défaut : `~/Mounts/<profil>`, modifiable. Il est créé s'il manque (`mount_nfs` exige un dossier existant) ; la table des montages porte le chemin canonicalisé, et les vérifications comparent des chemins canonicalisés.
- Démontage : `umount <point>`. Si des fichiers sont ouverts, l'UI propose de forcer (`diskutil unmount force`).
- **Risque principal** : monter sans root. Validé au jalon 1. Plan B : `NetFS.framework` (`NetFSMountURLSync`, via `objc2`), la voie suivie par FUSE-T.

### Windows : WinFsp

- Adaptateur sur `RemoteFs`, écrit contre l'API C de WinFsp 2.1 (`FspFileSystemCreate`, `FspFileSystemSetMountPoint`, `FspFileSystemStartDispatcher`…) au moyen de liaisons maison, la crate `winfsp-ffi` : structures `#[repr(C)]` reprises des en-têtes de WinFsp, tailles et offsets vérifiés à la compilation. Les crates Rust `winfsp`/`winfsp-sys` ne sont pas utilisées, parce qu'elles sont sous GPL-3.0 (§10).
- `winfsp-x64.dll` est chargée à l'exécution : dossier d'installation lu dans le registre (`HKLM\SOFTWARE\WOW6432Node\WinFsp`, valeur `InstallDir`), `LoadLibraryW` du chemin complet `bin\winfsp-x64.dll`, puis `GetProcAddress` de chaque fonction. Ni bibliothèque d'import ni `/DELAYLOAD` : le build n'a pas besoin de WinFsp, et le binaire démarre sans lui. DLL ou clé de registre absentes → `WinFspMissing`.
- Appels synchrones (§2) : chaque callback appelle `RemoteFs` par `Handle::block_on`. Aucune panique ne traverse la frontière FFI : elle devient `STATUS_UNEXPECTED_IO_ERROR`.
- Montage sur une lettre de lecteur (par défaut la première libre en partant de `Z:`) ou sur un dossier : absent, ou vide et alors supprimé juste avant le montage (WinFsp exige un dossier inexistant). Libellé du volume = nom du profil.
- `FileInfoTimeout = 5000` (`KERNEL_ATTR_TTL`, §3) : cache de métadonnées WinFsp actif, court parce qu'il s'ajoute au TTL de `RemoteFs`. Cache Manager : **inactif** à 5000 ms, mesuré au spike du jalon 1 (`docs/spikes.md`, « WinFsp » : une relecture et une réouverture repassent par le callback `read` de l'adaptateur ; la mesure s'arrête là, le read-ahead du moteur (§3) peut ensuite les servir sans requête SFTP). Le pilote WinFsp 2.1 ne l'active qu'avec `FileInfoTimeout = u32::MAX`. La v1 garde 5000 : pas de cache de données du Cache Manager sous Windows. Cache Manager étudié au jalon 5, non retenu : objectifs atteints sans lui, avec 8 lectures SFTP en vol sous Windows (`READ_INFLIGHT`, 4 sous macOS ; `docs/spikes.md`).
- `write` répond après les acquittements (§3) ; `flush` fait `fsync@openssh.com` et renvoie son erreur à `FlushFileBuffers`. `cleanup` ne renvoie rien, donc aucune erreur n'y est différée. Pour la lecture seule (serveur sans `fsync@openssh.com`), drapeau `ReadOnlyVolume` ; WinFsp ne fait que l'annoncer, l'adaptateur refuse donc lui-même toute modification (`STATUS_MEDIA_WRITE_PROTECTED`).
- `FlushAndPurgeOnCleanup` : si le Cache Manager est actif, les données en cache sont poussées au serveur à la fermeture du dernier handle, au lieu d'attendre le lazy writer. Sans effet à 5000 ms ; gardé au cas où le Cache Manager serait activé un jour.
- **Limite** (attendue seulement avec le Cache Manager actif) : une écriture faite par le lazy writer après le retour de `WriteFile` n'a plus d'appelant. Une application qui n'appelle pas `FlushFileBuffers` ne voit pas l'échec : il apparaît seulement dans le message système « Échec de l'écriture différée » et dans la notification de l'app (§3), comme sur un partage SMB. À 5000 ms, le test réel sur disque plein confirme que `WriteFile` remonte immédiatement l'erreur, avec un préfixe acquitté identique côté serveur. `FlushFileBuffers` peut ensuite réussir si la synchronisation des écritures restantes réussit : l'erreur d'écriture a déjà été remontée.
- Volume déclaré sensible à la casse, conformément au serveur.
- Erreurs SFTP traduites en `NTSTATUS`.
- WinFsp absent au démarrage : message dans l'UI avec un lien d'installation. L'installeur de l'app enchaîne normalement le MSI WinFsp (§10).

### États d'un montage

```mermaid
stateDiagram-v2
  [*] --> Connecting
  Connecting --> Prompting: clé d'hôte inconnue / secret manquant
  Prompting --> Connecting: réponse UI
  Connecting --> Mounted
  Connecting --> Failed
  Mounted --> Reconnecting: session perdue / réveil de veille
  Reconnecting --> Mounted
  Reconnecting --> Failed: après 5 tentatives
  Mounted --> Unmounting: Unmount ou fermeture de stdin
  Unmounting --> [*]
  Failed --> [*]
```

Vérifications avant `Connecting` : lettre de lecteur déjà prise, dossier non vide (un `.DS_Store` seul, déposé par le Finder, ne compte pas) ou déjà monté. Elles échouent immédiatement avec un message explicite.

## 5. Données et sécurité

### Frontière locale macOS

Le serveur NFS écoute uniquement sur loopback et filtre les identités AUTH_SYS au niveau RPC. AUTH_SYS n'est pas une authentification forte : les identités sont déclarées par le client. Le nom d'export est visible dans la table des montages et n'est pas un secret. Le montage est destiné à un environnement local de confiance, pas à un Mac partagé avec des comptes locaux non fiables.

### Profils

Fichier `config.toml`, dans `~/Library/Application Support/amarre/` (macOS) ou `%APPDATA%\amarre\` (Windows).

Champs : `id` (uuid), `name`, `host`, `port`, `user`, `remote_path`, `mount_point`, `auth = agent | key { path } | password`, `auto_mount`, `hide_macos_metadata` (masquage de `.DS_Store` et `._*`, §3 ; `false` si absent).

Réglages globaux dans le même fichier : `launch_at_login`, `language = auto | fr | en`, `theme = system | light | dark`.

Aucun secret dans le TOML.

### Secrets

`keyring-core` (trousseau macOS, gestionnaire d'identification Windows), service `amarre`, compte `<profile-id>/<password|passphrase>`. Écriture seulement si « Mémoriser » est coché dans le prompt, et seulement après un montage ou un test réussi. Effacement :

- quand le profil est supprimé ;
- après un échec `AuthRejected` obtenu avec un secret lu au coffre ;
- quand l'identité SSH d'un profil enregistré change (hôte, port, utilisateur ou authentification, chemin de la clé compris).

Un secret n'est lu, écrit ou effacé que pour un run dont l'identité est celle du profil enregistré.

Les types qui portent un secret ont un `Debug` masqué et ne sont jamais journalisés.

### Clés d'hôte

- Lues et écrites dans `~/.ssh/known_hosts`, le fichier d'OpenSSH.
- Hôte inconnu : empreinte SHA256 affichée, choix « Faire confiance » ou « Annuler ».
- Clé changée : dialogue d'alerte avec l'ancienne et la nouvelle empreinte. Le bouton par défaut est Annuler ; le remplacement demande une action explicite.

### Agent

- macOS : `SSH_AUTH_SOCK`.
- Windows : `\\.\pipe\openssh-ssh-agent`, puis Pageant en repli.

### Import de `~/.ssh/config`

Liste des `Host` (hors motifs à caractères génériques) avec cases à cocher. Chaque hôte coché devient un profil reprenant `HostName`, `Port`, `User` et `IdentityFile`. C'est une copie, pas un lien vivant vers le fichier.

## 6. Interface

### Identité Amarre

Utilitaire natif et sobre, construit sur les conventions de la plateforme, avec l'identité Amarre décrite dans `2026-12-10-identite-visuelle-design.md`. Une seule audace : la lisibilité de l'état.

- **Inter** embarquée pour toute l'interface ; monospace système réservée aux valeurs techniques : hôte, chemins, port.
- **Thèmes Marine (clair) et Graphite (sombre)**, suivant l'OS (réglable). **Bleu d'action** (`primary`, `#2563EB`) pour les actions principales et la sélection ; le focus prend `ring`, le bleu du logo (`#3B82F6`) en clair, sa variante plus claire `#60A5FA` en sombre ; le chanvre de la corde est réservé au logo. `crates/app/assets/theme.json` porte les surcharges de la marque, les autres clés gardent les valeurs par défaut de `gpui-component` (par exemple `info`), sauf `warning` en clair, surchargé à `#A16207` pour tenir 4,5:1 sur `group_box` ; la teinte du tray Windows est dans `tray.rs`. Jamais de hex en dur dans les vues.
- **Fenêtre** : barre de titre transparente, barre latérale sous les boutons de fenêtre et translucide (`WindowBackgroundAppearance::Blurred` sur macOS ; Mica sur Windows 11 si GPUI le permet, opaque sinon).
- **Logo** toujours avec son carré : icône complète dans la barre de titre (16 px), sur l'écran vide (96 px) et dans le panneau « À propos » des Réglages (64 px, à côté du nom). Le tray montre la silhouette de la bitte avec l'œil de la corde.
- **Icônes Lucide** fournies par `gpui-component`, jamais d'emoji.

### Fenêtre principale

- **Barre latérale** :
  - champ de filtre (`⌘F`) en haut ;
  - liste des profils : tuile serveur avec la forme d'état en badge dans son coin, nom, sous-titre « hôte », ou « hôte · état court » sur une ligne quand le profil n’est pas démonté (« Échec » sans la cause, « Monté » sans la lecture seule ; l’hôte s’abrège, jamais l’état) ;
  - « Nouvelle connexion » en bas ;
  - réglages accessibles depuis la barre latérale : dialogue à rubriques (Général, Apparence, Connexions, Assistance, À propos), `↑` / `↓` dans la colonne des rubriques.
- **Détail** :
  - en-tête : nom, pastille d'état (forme, texte, durée), action Ouvrir et Démonter (ou Monter) ; dessous `user@host:path → point de montage` en monospace, et la cause d'un échec ;
  - formulaire du profil ;
  - « Tester » et « Enregistrer » en bas.

### Représentation de l'état (jamais par la seule couleur)

| État | Forme | Texte |
|---|---|---|
| Monté | ● plein, couleur succès | « Monté », ou « Monté · lecture seule (serveur sans fsync) » |
| Connexion / reconnexion | ◯ anneau qui tourne, couleur avertissement | « Connexion… », « Reconnexion 2/5 » |
| Démontage | ◯ anneau qui tourne, couleur avertissement | « Démontage… » (clé `status.unmounting`) |
| Échec | ▲, couleur erreur | « Échec · <cause courte> » |
| Démonté | ○ contour, couleur atténuée | « Démonté » |

L'anneau qui tourne est la **seule animation** de l'app ; il est statique quand l'OS demande de réduire les animations. Rien d'autre n'est animé : ni la navigation dans la liste, ni les actions clavier. Limite connue : l'entrée des toasts reste animée sous « réduire les animations » ; elle est codée dans `gpui-component`, sans test de `reduce_motion`, et le dépôt ne le forke pas.

### Barre des menus (surface principale au quotidien)

- Une entrée par profil (forme d'état + nom) : un clic monte ou démonte. `⌘1…⌘9` quand le menu est ouvert.
- « Tout démonter », « Ouvrir Amarre… », « Quitter » (démonte tout).
- Badge sur l'icône dès qu'un montage est en `Reconnecting` ou `Failed`.
- Fermer la fenêtre garde l'app dans la barre des menus. Sur macOS, l'icône du Dock n'est visible que quand la fenêtre est ouverte.

### Clavier

| Raccourci (Windows : Ctrl) | Action |
|---|---|
| `⌘F` | Filtrer |
| `↑` / `↓` | Naviguer dans la liste |
| `↩` | Monter / démonter le profil sélectionné |
| `⌘O` | Ouvrir dans le Finder ou l'Explorateur |
| `⌘S` | Enregistrer |
| `⌘N` | Nouvelle connexion |

### Comportements

- **Écran vide** : sans profil ni brouillon, dans la zone de détail (la barre latérale garde sa liste et son pied) : logo, « Amarrez votre premier dossier distant », une phrase par OS, « Nouvelle connexion » et « Importer N hôtes depuis ~/.ssh/config » (N détecté ; action masquée si N = 0).
- **Tester** : lance un worker `--test` ; résultat affiché en ligne sous le formulaire.
- **Validation en ligne**, à côté du champ concerné : port hors plage, point de montage occupé, fichier de clé introuvable. Chaque message dit ce qui s'est passé et quoi faire.
- **Enregistrement explicite** : `Enregistrer` reste désactivé tant que rien n'a changé. Si le profil est monté : « Appliqué au prochain montage ».
- **Confirmations, uniquement pour** :
  - supprimer un profil (qui est démonté d'abord) ;
  - forcer un démontage avec des fichiers ouverts ;
  - remplacer une clé d'hôte changée ;
  - quitter un profil modifié sans l'enregistrer (barre latérale, ⌘N, notification) : Annuler par défaut garde le brouillon.
- **Prompts du worker** (clé d'hôte, passphrase, mot de passe) : dialogues modaux avec une tuile d'icône teintée selon la gravité (spec de refonte §7). Pour les secrets, une case « Mémoriser dans le trousseau » (macOS) ou « Mémoriser dans le Gestionnaire d'identification » (Windows), décochée par défaut, est proposée seulement quand le coffre peut stocker le secret.
- **À propos** : dernière rubrique des Réglages, ouverte par l'action « À propos d'Amarre » du menu de l'app ; version, licence de l'app, lien vers le dépôt, mention WinFsp obligatoire (§10) et liste complète des licences tierces, en défilement. La vérification des mises à jour est dans la rubrique Assistance.

### Accessibilité

Navigation complète au clavier, focus visible partout, contraste ≥ 4.5:1 dans les deux thèmes, état jamais signalé par la seule couleur. **Limite connue** : GPUI n'expose pas d'API d'accessibilité aux lecteurs d'écran à la date de cette spec.

## 7. Supervisor (app)

- Runs indexés par `Key` (identifiant du profil et type de run) : au plus un `Mount` et un `Test` par profil. Chaque run garde son processus enfant et son stdin ; le statut affiché est tenu par profil.
- Lancement : `std::env::current_exe()` avec `--mount <id>` ou `--test <id>`, stdin/stdout pipés, stderr ignoré, puis envoi de `Start`.
- Un `std::thread` par worker lit son stdout en continu et transmet les événements par un canal non borné : il n'attend jamais l'UI, et le worker ne bloque jamais sur un pipe plein. L'UI draine ce canal : chaque événement met à jour une entité GPUI (`cx.notify()`) ; chaque `Prompt` ouvre un dialogue modal, et la réponse part en `PromptReply`.
- Au lancement de l'app : nettoyage des montages orphelins (§2), puis montage des profils `auto_mount`.
- « Quitter » : fermeture du stdin de chaque worker (le worker démonte proprement, et force après `UNMOUNT_GRACE`), attente bornée à `QUIT_GRACE` (`UNMOUNT_GRACE` + 5 s), puis kill des survivants.

## 8. Erreurs et journalisation

- `engine::Error` (`thiserror`) recense les causes : `AuthRejected`, `HostKeyUnknown`, `HostKeyChanged`, `Unreachable`, `RemotePathMissing`, `NotFound`, `PermissionDenied`, `AlreadyExists`, `NotEmpty`, `Unsupported`, `NoSpace` (superposition en mémoire pleine, §3), `DiskFull` (disque distant plein : écriture en échec `Io` alors que `statvfs@openssh.com` annonce moins de place libre que l'écriture demandait ; traduit en `NFS3ERR_NOSPC` et `STATUS_DISK_FULL` ; `statvfs` mesure la racine du montage, si bien qu'un quota, l'épuisement des inodes ou un autre système de fichiers sous la racine restent une erreur `Io`), `SessionLost`, `MountPointBusy`, `WinFspMissing`, `Io`. SFTP v3 renvoie `SSH_FX_FAILURE` pour « existe déjà » et « non vide » : `RemoteFs` les distingue par un `lstat` après l'échec.
- Chaque variante fournit une traduction NFS3 (`nfsstat3`), une traduction `NTSTATUS` et une clé i18n pour le message utilisateur. L'UI n'affiche jamais de chaîne d'erreur brute.
- `tracing` : un fichier tournant par profil (`tracing-appender`) dans le dossier de données de l'app ; journal de l'app à part. La rubrique Support des réglages a une rangée « Journaux » avec un bouton « Ouvrir le dossier ».

## 9. Tests

| Niveau | Contenu | Exécution |
|---|---|---|
| Unitaires | Table d'inodes (dont rename de sous-arbre), TTL et invalidation des caches, heuristique de read-ahead, sérialisation du protocole worker, import de ssh_config, traductions d'erreurs | `cargo test`, CI macOS/Windows/Linux |
| Intégration `RemoteFs` | Toutes les opérations contre un vrai OpenSSH (Docker), y compris coupure réseau et reconnexion. **Pannes pendant l'écriture** : disque plein (tmpfs de 64 MiB dans le conteneur), permission retirée entre deux écritures (visible une fois le handle en cache expiré), `sshd` tué au-delà de la fenêtre de 30 s. On vérifie que chaque écriture qui échoue renvoie une erreur, et qu'à l'inverse chaque plage déclarée réussie se retrouve octet pour octet sur le serveur. `fsync` refusé par le serveur → erreur | CI Linux |
| Contrat NFS sur le fil | Avec `nfs3_client` contre l'adaptateur servi en local : `WRITE` `UNSTABLE`, `DATA_SYNC` et `FILE_SYNC` renvoient un `committed` au moins aussi fort que demandé ; `COMMIT` réussit et garde le même verifier ; `fsync` refusé → `WRITE` stable et `COMMIT` en `NFS3ERR_IO` ; adaptateur en lecture seule → `NFS3ERR_ROFS` | CI Linux |
| E2E montage | Monter ; create/rename/remove ; `git clone` + `git status` ; copie de 1 GiB ; démontage ; kill du worker puis nettoyage au relancement. **Panne pendant l'écriture** (disque distant plein) : sur macOS, `write`/`close`/`fsync` renvoient une erreur ; sur Windows, `FlushFileBuffers` renvoie une erreur, et la notification de l'app apparaît pour un `WriteFile` + `CloseHandle` sans flush. Dans les deux cas, aucun contenu déclaré écrit ne manque sur le serveur | Runners macOS et Windows contre le sshd local. Si les runners ne le permettent pas (jalon 1) : checklist manuelle par release dans `docs/` |
| UI | Machine d'états du supervisor, validation du formulaire de profil | `gpui::TestAppContext` |
| Bench | Les 3 objectifs du §1 | `bench/Dockerfile` + `crates/app/tests/bench.rs` en local : Docker OpenSSH + `tc netem` 20 ms |

## 10. Distribution

- **Nom : Amarre.** Pré-vérification du 2026-12-01 : une recherche, pas un avis juridique.
  - Marques : recherche TMview « contient amarre », qui interroge l'INPI, l'EUIPO, l'USPTO et d'autres offices. Les 276 résultats ont été relus. Couverture limitée : offices absents de TMview (WIPO Madrid non désigné, Canada hors CIPO, etc.), marques figuratives, et noms phonétiquement proches sans la chaîne « amarre ». Résultats :
    - aucune marque verbale « AMARRE » active en classe 42 ; en classe 9, la seule est `Amarré` (FR 4744310), qui ne couvre que des étuis de téléphone et de tablette ;
    - deux marques voisines en classe 9 :
      - `AMARRESOLUTIONS` (UE 018153851 et UK00918153851, logiciel de calcul d'arrimage de chargements) ; la même société a déposé `AMARRE SOLUTIONS` en classe 42 en Espagne (M4402295, 2026-09-11) ;
      - `AMARREE` (FR 4678917, « équipements de traitement de données », secteur maritime).
    - Aucun dépôt de marque n'est prévu en v1. Avant tout dépôt en classe 9 dans l'UE, faire faire une recherche d'antériorité par un conseil en propriété industrielle : `AMARRESOLUTIONS` est le risque d'opposition identifié.
  - Domaines, interrogés par RDAP auprès des registres :
    - `amarre.dev` et `amarre.io` : aucun enregistrement. Cela ne garantit pas qu'ils soient enregistrables (nom réservé, premium, ou supprimé en attente de libération) : confirmer la disponibilité et le prix chez un registrar avant de compter dessus ;
    - `amarre.app` et `amarre.com` : enregistrés ;
    - `amarre.fr` : la page d'accueil annonce qu'il est en vente.
  - Dépôt `Greite/amarre`, binaire `amarre`, dossier de configuration `amarre`.
- **Licence : `MIT OR Apache-2.0`.**
  - Compatible avec GPUI (Apache-2.0).
  - Conforme à l'Open Source Definition, donc l'exception FLOSS de WinFsp s'applique : on peut lier WinFsp et redistribuer son installeur non modifié.
  - Obligations : afficher « WinFsp - Windows File System Proxy, Copyright (C) Bill Zissimopoulos » avec un lien vers le dépôt WinFsp dans l'UI (À propos) et dans la documentation ; ne jamais distribuer l'app avec du logiciel propriétaire.
  - Liaisons WinFsp : les crates Rust `winfsp` (0.13.2) et `winfsp-sys` (0.12.1) sont sous GPL-3.0 sans exception, ce qui imposerait la GPL à Amarre. Amarre écrit donc ses propres liaisons (`winfsp-ffi`, `MIT OR Apache-2.0`) à partir des en-têtes de WinFsp et charge `winfsp-x64.dll` à l'exécution. L'exception FLOSS de WinFsp (permission de se lier à la DLL de WinFsp) couvre cet usage.
  - Dépendances sous BSD-3-Clause (dont `nfs3_server`) : leur avis de copyright et leur licence figurent dans la liste des licences tierces.
  - La liste complète des licences tierces (`crates/app/assets/THIRD-PARTY-LICENSES.txt`) est générée par `cargo about` pour l'union des trois cibles de distribution, et affichée dans « À propos ». `deny.toml` fixe les licences acceptées (`cargo deny check licenses` en CI) : aucune GPL, LGPL ou AGPL, MPL-2.0 accepté sans modification des fichiers concernés. La CI vérifie que la liste est à jour.
- **macOS** :
  - `.app` et DMG via `cargo-packager`, pour arm64 et x86_64 ;
  - signature Developer ID avec hardened runtime, puis notarisation ;
  - pas de sandbox, donc pas de Mac App Store.
- **Windows** :
  - installeur NSIS via `cargo-packager` (x64), qui enchaîne le MSI officiel de WinFsp si WinFsp est absent ;
  - pas de signature Authenticode : SmartScreen avertit à la première installation ; l'installeur n'est signé (minisign) que pour l'updater, qui vérifie cette signature avant de l'exécuter.
- **Auto-update** :
  - `cargo-packager-updater` 0.2.3, derrière la feature `updater` du crate `amarre` (les builds de développement sans la feature ne vérifient jamais), avec un manifeste `latest.json` signé (minisign) publié sur les GitHub Releases ;
  - première vérification 60 s après le lancement, puis après chaque journée d'utilisation (le minuteur de GPUI s'arrête pendant la veille) : une requête HTTPS vers GitHub ; sous macOS, seulement depuis un `.app` sur un volume accessible en écriture (pas depuis le DMG ni une copie translocée par Gatekeeper, en lecture seule) ; un dossier où l'utilisateur ne peut pas écrire (`/Applications` d'un compte non administrateur) reste à jour, l'updater demandant alors un administrateur ;
  - une mise à jour disponible ajoute « Mettre à jour vers <version>… » dans la barre des menus, au-dessus de « Quitter » ;
  - l'installation, après confirmation, suit cet ordre : téléchargement et vérification de la signature, volumes encore montés (un échec ne démonte rien) ; puis démontage de tout, comme à la sortie de l'app, et attente de la sortie de tous les workers ; puis installation ;
  - macOS remplace le `.app` sur place, puis relance l'app une fois l'ancien processus terminé ; Windows lance l'installeur NSIS en mode passif (sans la chaîne WinFsp, donc sans UAC), qui relance l'app ;
  - un échec d'installation laisse l'app ouverte, sans volume monté.
  - Risque `cargo-packager` réévalué le 2026-12-08 : 0.11.8, dépôt actif.
- **CI GitHub Actions** :
  - tests sur macOS, Windows et Linux ;
  - sur un tag : build, signature, notarisation, publication de la release ;
  - certificats stockés dans les secrets du dépôt.
- **Git** :
  - branche permanente unique `main`, historique linéaire (branches `feature/*` rebasées puis fast-forward) ;
  - commits conventionnels ;
  - tags CalVer annotés.

## 11. Jalons

1. **Spikes de risque** :
   - `mount_nfs` sans root (sinon plan B NetFS) ;
   - cohabitation de `tray-icon` et GPUI sur macOS et Windows ;
   - « hello » WinFsp avec la crate `winfsp` (spike jetable ; le code livré passe par ses propres liaisons, §4) ;
   - sshd local utilisable sur les runners de CI.
2. **`engine`** : SSH (authentification, agent, known_hosts), `RemoteFs`, tests d'intégration contre OpenSSH en Docker.
3. **Adaptateurs NFS et WinFsp + worker `--mount`/`--test`** : adaptateur `nfs3_server` et contrat RFC 1813 testé sur le fil avec `nfs3_client`, premier montage réel sur les deux OS sans UI, tests de panne pendant l'écriture.
4. **App GPUI** : supervisor, profils, secrets, known_hosts, import de ssh_config, tray, auto-mount, lancement au login, i18n.
5. **Performance** : banc et réglages jusqu'aux objectifs du §1.
6. **Distribution** : packaging, signature, notarisation, updater, CI de release.

## 12. Évolutions envisagées (hors v1)

- Adaptateur FSKit natif sur macOS 26+, branché sur le même `RemoteFs`.
- Linux (FUSE via `fuser`), quand GPUI Linux sera ciblé.
- Fonctionnalités écartées de la v1 (§1, hors périmètre), à reprendre selon les retours.
