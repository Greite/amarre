# Spikes

## Runners CI

Run de référence : https://github.com/Greite/amarre/actions/runs/46679645695 (3 jobs verts, 2026-12-01).

| OS | Image | sshd | `ssh … 'echo ok'` | listing `sftp` | `fsync@openssh.com` |
|---|---|---|---|---|---|
| Linux | `ubuntu-latest` | non sondé (les tests d'intégration utilisent OpenSSH en Docker) | — | — | — |
| macOS | `macos-26-arm64` | déjà actif sur le runner | `ok` | OK (dossier personnel du runner) | **1** |
| Windows | `windows-2025-vs2026` | `Add-WindowsCapability` + `Start-Service sshd` | `ok` | OK (profil de `runneradmin`) | **1** |

- macOS : `sudo launchctl load -w /System/Library/LaunchDaemons/ssh.plist` affiche `Load failed: 5: Input/output error` mais sort en 0 : sshd tourne déjà sur l'image. Sans conséquence, la sonde passe.
- Windows : le compte du runner est administrateur, la clé va donc dans `C:\ProgramData\ssh\administrators_authorized_keys` (ACL : Administrators et SYSTEM). Piège rencontré : sous `pwsh`, `ssh-keygen -N '""'` pose la phrase de passe littérale `""` et l'authentification échoue (`Permission denied (publickey,…)`) ; il faut `-N ''`.
- macOS : l'allocation d'un runner arm64 peut échouer (« The job was not acquired by Runner of type hosted even after multiple attempts », contrainte de capacité). Relancer le job suffit.
- Les deux `sftp-server` annoncent `fsync@openssh.com` : les montages macOS et Windows peuvent être en écriture.
- Variables exportées pour les E2E : `AMARRE_TEST_SSH=<user>@127.0.0.1:22`, `AMARRE_TEST_SSH_KEY=$RUNNER_TEMP/amarre_test_ed25519`.

## Montage NFS macOS

Spike du 2026-12-01 sur macOS 27.2.1 (build 26B131, arm64), sans `sudo`. Serveur : exemple `mirrorfs` de `nfs3_server` 0.11.1 (tag `nfs3_server-v0.11.1`, commit `8179e9d` de github.com/Vaiz/nfs3), qui exporte `/tmp/nfs-src`.

```bash
cargo build --release -p nfs3_server --example mirrorfs --features fs_util
./target/release/examples/mirrorfs /tmp/nfs-src 127.0.0.1 11111   # <dossier> [ip] [port]
mkdir -p ~/Mounts/spike
mount_nfs -o vers=3,tcp,port=11111,mountport=11111,$locks,soft,intr,timeo=400,retrans=2,rsize=1048576,wsize=1048576,acregmax=5,acdirmax=5 localhost:/ ~/Mounts/spike
umount ~/Mounts/spike
```

| `$locks` | `mount_nfs` | lecture / écriture | option effective (`nfsstat -m`) | `flock` exclusif | `lockf` (`fcntl`) | `umount` |
|---|---|---|---|---|---|---|
| `nolocks,locallocks` | 0 | `hello` / `b.txt` créé côté source | **`nolocks`** | `ENOTSUP` (errno 45) | `ENOTSUP` | 0 |
| `locallocks` | 0 | `hello` / `b.txt` créé côté source | `locallocks` | OK, un 2e processus est exclu (`EAGAIN`) | OK, exclusion idem | 0 |
| `nolocks` | 0 | non testé | `nolocks` | `ENOTSUP` | `ENOTSUP` | 0 |
| `locallocks,nolocks` | 0 | non testé | **`nolocks`** | non mesuré | `ENOTSUP` | 0 |

- **Porte : franchie.** `mount_nfs` monte et `umount` démonte en utilisateur normal (`mount` affiche `mounted by <user>`, options `nodev, nosuid`). Le plan B NetFS n'a pas été nécessaire.
- **Options de verrou retenues : `locallocks`.** `nolocks` et `locallocks` ne se cumulent pas : `nolocks` l'emporte quel que soit l'ordre, et tout verrou renvoie alors `ENOTSUP`. La chaîne d'options de la spec (§4) doit donc porter `locallocks` seul.
- Les verrous se testent avec `/usr/bin/perl` ou Python (`fcntl.flock`/`fcntl.lockf`), qui appellent bien `flock(2)`/`fcntl(2)`. Piège : le `perl` intégré au shell de l'agent de code n'en est pas un vrai, son `flock` ne fait rien et renvoie vrai (`flock ok` même sous `nolocks`). Les résultats ci-dessus viennent de Python, avec un fork qui tente le même verrou et un témoin sur APFS (exclusion attendue).
- `rsize`/`wsize=1048576`, `acregmax=5`, `acdirmax=5` sont appliqués tels quels ; `dsize` reste à 32768.
- Point de montage absent : échec, `mount_nfs: realpath <chemin>: No such file or directory`, code 2, que ce soit le parent (`~/Mounts`) ou le dossier final qui manque. Il faut créer tout le chemin avant (`create_dir_all`).
- Point de montage avec une espace (`~/Mounts/spike dir`) : OK. `127.0.0.1:/` marche comme `localhost:/`.
- `umount` réussit même quand un processus a son dossier courant dans le montage.
- Le montage apparaît dans `ls` et comme disque `spike` dans le Finder ; `df` affiche 1,0 Ti (valeurs fournies par le serveur).
- macOS écrit des fichiers AppleDouble `._<nom>` côté serveur (NFSv3 n'a pas d'attributs étendus) dès qu'un fichier porte un xattr, par exemple `com.apple.provenance`. Le Finder et Spotlight sondent aussi `.DS_Store`, `._.`, `.metadata_never_index` et `DCIM` (réponses `NFS3ERR_NOENT`).
- Non testé : arrêt du serveur pendant le montage ; `diskutil unmount force` sans root ; `umount` avec un fichier ouvert (texte de l'erreur `EBUSY`) ; export d'un chemin autre que `/`.

## WinFsp

Spike du 2026-12-01 sur le runner `windows-latest` (aucune machine Windows en local), ancien job `spike-winfsp` de la CI. Crate `winfsp` `=0.13.2` (WinFsp 2.1), WinFsp installé par `choco install winfsp -y`. Le spike `spikes/winfsp-hello` montait sur `X:` un volume en lecture seule à un seul fichier, `hello.txt` (`hello`), via `FileSystemHost::new_async`, avec `case_sensitive_search(true)`, `file_info_timeout(T)` et `flush_and_purge_on_cleanup(true)`. Le spike et son job sont retirés après validation des vrais montages E2E ([run 46783965226](https://github.com/Greite/amarre/actions/runs/46783965226)).

Run de référence : https://github.com/Greite/amarre/actions/runs/46711788491 (job `spike-winfsp` vert ; mesures ci-dessous).

**Porte : franchie.** Le montage marche pour les deux `T` : `Get-Content X:\hello.txt` renvoie `hello`, `dir X:\` liste `.`, `..` et `hello.txt` (5 octets), le binaire démonte et sort en 0 après 30 s. La racine du spike renvoie `.` et `..`, ce que ne fait pas la racine d'un vrai volume : à ne pas reprendre dans la Task 19.

Mesure : `read_async` écrit une ligne `read_async #N offset=… len=…` sur stdout avant de répondre. La CI compte ces lignes avant et après chaque passe : un `FileStream` ouvert une seule fois sans tampon .NET (`bufferSize = 1`) juste après `Get-Content` (lecture complète, `Seek(0)`, relecture, fermeture), puis, 5 s après cette fermeture, une nouvelle ouverture avec lecture complète. La mesure est directe, pas déduite du total. Le fichier ne change jamais côté serveur.

| `T` (`file_info_timeout`) | `Get-Content` | 1re passe `FileStream` | relecture | réouverture après 5 s | total `read_async` | Cache Manager |
|---|---|---|---|---|---|---|
| `5000` | 6 appels (offset 0 len 4096, puis 5 lectures en fin de fichier) | +2 (offset 0 puis 5, len 64) | +2 | +2 | 12 | **inactif** |
| `4294967295` (`u32::MAX`) | 1 appel (offset 0 len 4096) | +0 | +0 | +1 (offset 0 len 4096) | 2 | **actif** |

- À `T = 5000`, chaque `Read` .NET arrive dans `read_async` avec la longueur demandée par l'appelant (64) : le Cache Manager de Windows ne garde pas les données, et chaque relecture atteint le callback du système de fichiers. Ce que fait ce callback n'est pas mesuré ici : dans Amarre, il passe par le read-ahead et les caches du moteur, et n'atteint donc pas forcément SFTP. Le spike est en lecture seule : il ne dit rien de la remontée des erreurs d'écriture (vérifiée par le test de panne de la Task 22).
- À `T = u32::MAX`, la seule lecture du début est celle de `Get-Content` (4096 octets, remplissage du cache). Le `FileStream` rouvert moins de 20 ms après la fermeture de `Get-Content` (horodatages du log CI, `dir X:\` compris) est servi par le cache (+0). Rouvert 5 s après la dernière fermeture, il recharge le cache (+1, 4096 octets) : les données en cache ne survivent pas à la dernière fermeture une fois celle-ci traitée. Ce qui se passe entre 20 ms et 5 s n'est pas mesuré.
- Hypothèse, non vérifiée : avec `flush_and_purge_on_cleanup(true)`, le pilote WinFsp 2.1 purge la section de cache au dernier cleanup, mais ce démontage est différé et une ouverture immédiate réutilise le nœud encore vivant. Pour l'engine, avec `u32::MAX`, une modification distante resterait alors invisible tant qu'un handle est ouvert sur le fichier, ou pendant ce court délai après la dernière fermeture.

Points de friction de la crate :

- **Build Windows avec WinFsp installé.** Avec la feature `system`, le build script de `winfsp-sys` lit `InstallDir` dans `HKLM\SOFTWARE\WOW6432Node\WinFsp` et génère ses liaisons (bindgen) sur les `inc`/`lib` de l'installation ; il panique si WinFsp n'est pas installé sur la machine de build, et sur tout hôte non Windows. Sur macOS, `cargo check --target x86_64-pc-windows-msvc` échoue donc (sans `system`, sur `'windows.h' file not found`). Sur `windows-latest`, après `choco install winfsp`, bindgen trouve libclang sans réglage.
- **`delayload`.** `winfsp` en `[build-dependencies]` avec `default-features = false, features = ["delayload"]`, et un `build.rs` qui appelle `winfsp::build::winfsp_link_delayload()`. `winfsp-sys` émet lui aussi `delayimp` et `/DELAYLOAD:winfsp-x64.dll`.
- **Feature `system` obligatoire.** Sans elle, `winfsp_init()` ne cherche `winfsp-x64.dll` que dans le chemin de recherche des DLL et échoue avec `WIN32(1285)` (`ERROR_DELAY_LOAD_FAILED`) ; `system` lit le dossier d'installation dans le registre (`HKLM\SOFTWARE\WOW6432Node\WinFsp`). Dépendance retenue : `default-features = false, features = ["async-io", "system"]`.
- **Paramètre de garde à nommer.** `FileSystemHost<T, S = FineGuard>` : sans annotation, `FileSystemHost::new_async(…)` laisse `S` libre et `start()` est ambigu (`E0034`). Il faut écrire `let host: FileSystemHost<Hello> = …`.
- **Signatures nécessaires.** `FileSystemContext` : `get_security_by_name`, `open`, `close` (obligatoires), plus `get_file_info`, `get_volume_info` et `read_directory`. `AsyncFileSystemContext` : `read_async` et `spawn_task`, ce dernier sans exécuteur fourni par la crate (le spike lance un thread par requête). Contraintes : `Self: Sync + 'static`, `FileContext: Sync`. `read_directory_async` par défaut appelle `read_directory` synchrone, qui suffit ; le marqueur est le dernier nom déjà rendu.
- `get_security_by_name` peut renvoyer un descripteur de taille 0 : WinFsp accorde alors l'accès demandé, sans ACL à fabriquer.
- Les types de `winfsp-sys` (`FILE_ACCESS_RIGHTS`) ne sont pas réexportés ; ce sont des alias de `u32`. Les erreurs s'écrivent `FspError::NTSTATUS(…)`, sans dépendre de la crate `windows`.
- Dates à 0 : `dir` affiche `01/01/1601`. Sans importance pour le spike.
- **Licence.** `winfsp` 0.13.2 et `winfsp-sys` 0.12.1 sont publiés sous `license = "GPL-3.0"` ; le README de winfsp-rs annonce la GPLv3, sans exception. WinFsp lui-même est sous GPLv3 avec exception FLOSS.

## Sémantique des écritures

Mesures E2E du 2026-12-02, avec OpenSSH local et une image disque jetable de 64 MiB (APFS sur macOS, NTFS sur Windows). Chaque écriture positive, même courte, est comptabilisée et hachée ; le SHA-256 du préfixe est vérifié directement côté serveur après démontage.

| Run CI | Mode | Octets acceptés par l'application | Octets côté serveur | Erreur d'écriture | `fsync` / `sync_all` | `close` | Préfixe accepté identique |
|---|---|---:|---:|---|---|---|---|
| [46780789458](https://github.com/Greite/amarre/actions/runs/46780789458) | macOS NFS, buffered | 65 142 784 | 65 142 784 | EIO (5) | OK | OK | Non (SHA-256 différent) |
| [46781912655](https://github.com/Greite/amarre/actions/runs/46781912655) | macOS NFS, buffered | 66 191 360 | 65 011 712 | EIO (5) | EIO (5) | OK | Non (1 179 648 octets manquants) |
| [46782599033](https://github.com/Greite/amarre/actions/runs/46782599033) | macOS NFS, buffered | 65 273 856 | 65 273 856 | EIO (5) | OK | OK | Non (780 235 octets différents, tous à zéro ; premier à l'offset 64 224 256) |
| [46782599033](https://github.com/Greite/amarre/actions/runs/46782599033) | macOS NFS, fichier `O_SYNC` | 64 356 352 | 64 356 352 | EIO (5) | EIO (5) | OK | **Oui** |
| [46782599033](https://github.com/Greite/amarre/actions/runs/46782599033) | Windows WinFsp, `FileInfoTimeout=5000` | 53 608 448 | 53 608 448 | Win32 1117 (`ERROR_IO_DEVICE`) | OK | — | **Oui** |
| [46783965226](https://github.com/Greite/amarre/actions/runs/46783965226) | macOS NFS, buffered, `fsync` par lots de 8 MiB | 66 322 432 | 65 011 712 | EIO (5) | EIO (5) | OK | Préfixe synchronisé de 58 720 256 octets **identique** ; 1 310 720 octets buffered manquants |
| [46783965226](https://github.com/Greite/amarre/actions/runs/46783965226) | macOS NFS, fichier `O_SYNC` | 64 356 352 | 64 356 352 | EIO (5) | EIO (5) | OK | **Oui** |
| [46783965226](https://github.com/Greite/amarre/actions/runs/46783965226) | Windows WinFsp, `FileInfoTimeout=5000` | 53 608 448 | 53 608 448 | Win32 1117 (`ERROR_IO_DEVICE`) | OK | — | **Oui** |

- **macOS :** l'erreur de disque plein a été remontée à `write()` dans les essais ci-dessus, et parfois aussi à `fsync()` ; `close()` a réussi dans tous ces essais. Le client NFS de XNU peut accepter des écritures POSIX dans son cache avant que le RPC ne réussisse. Une erreur de writeback (`NWRITEERR`) est consommée par un appel ultérieur, qui peut être `write`, `fsync` ou `close` ; le `fsync` suivant peut donc réussir sans reconstituer les données perdues. Ce comportement est cohérent avec le code source Apple ([`nfs_vnops.c`](https://github.com/apple-oss-distributions/NFS/blob/main/kext/nfs_vnops.c), [`nfs_bio.c`](https://github.com/apple-oss-distributions/NFS/blob/main/kext/nfs_bio.c)). La stricte correspondance de tous les octets acquittés est observée avec `O_SYNC`, qui emprunte le chemin `IO_SYNC` / NFS `FILE_SYNC`. Le montage par défaut reste buffered ; le test vérifie la remontée de l'erreur, l'événement `Log` de niveau Error et le préfixe explicitement synchronisé avec succès avant la première erreur. Les octets seulement acceptés dans le cache sont mesurés séparément. Sur le dernier run, le test du préfixe synchronisé et celui de `O_SYNC` sont tous les deux verts.
- **Windows :** le résultat attendu du spike en lecture seule est confirmé pour l'écriture : l'appel `WriteFile` lui-même échoue, le worker émet un `Log` de niveau Error et tous les octets déclarés écrits sont identiques côté serveur. Le `FlushFileBuffers` qui suit réussit : l'écriture refusée a déjà été signalée, le `fsync` peut rendre durables les données qui ont réellement été acquittées. On ne demande pas que la même erreur soit artificiellement répétée par le flush. Aucun lazy writer n'a masqué l'erreur dans cet essai à `FileInfoTimeout = 5000`. Le Cache Manager (`u32::MAX`) reste reporté au plan 3.

Le run 46783965226 valide les deux jobs complets : 8 E2E macOS et 6 E2E Windows verts, y compris la copie de 1 GiB et le clone de 2 000 fichiers sur chacun des montages.

Pour exécuter ces tests localement, `AMARRE_TEST_SSH=<user>@127.0.0.1:22` et `AMARRE_TEST_SSH_KEY=<clé privée autorisée>` doivent désigner un sshd déjà configuré de la machine locale. `AMARRE_TEST_SMALL_VOLUME` doit désigner la racine d'une image jetable de 64 MiB montée en écriture (`/Volumes/amarre-small` ou `S:\` dans la CI), jamais un disque réel. Lancer `cargo test -p amarre --test e2e_mount -- --include-ignored --test-threads=1 --nocapture`, puis détacher uniquement cette image.

## Limites du moteur

- macOS : le serveur NFS est limité à loopback et vérifie l'UID AUTH_SYS. Cette identité n'est pas authentifiée de manière forte ; le nom d'export est visible dans la table des montages, pas secret. Ce montage ne convient pas aux machines avec des comptes locaux non fiables.
- `nfs3_server` 0.11.1 : `nfs_handlers.rs` traite `MKDIR` en appelant `vfs.mkdir(&dirid, &name)` sans transmettre `args.attributes`. Le mode demandé (y compris 0700) n'est donc pas honoré : création en 0755 moins l'umask distant. Faire un `chmod` ensuite si nécessaire ; il reste une fenêtre pendant laquelle le dossier peut être accessible. Signalé en amont : https://github.com/Vaiz/nfs3/issues/214. Corrigé dans `nfs3_server` 0.12 (`mkdir` reçoit les `sattr3` demandés), adopté le 2026-12-16 : test `nfs_wire::mkdir_keeps_the_requested_mode`.
- Sans `posix-rename@openssh.com`, l'écrasement par renommage est non atomique : la suppression de la cible précède le renommage, qui peut échouer.
- Après une reconnexion, l'erreur de continuité des écritures non stabilisées est signalée une seule fois par fichier lors de la première synchronisation concernée.

## GPUI + tray

Spike du 2026-12-01 : `spikes/gpui-tray`, une fenêtre GPUI (`Label` avec un compteur, `Input`, `Button` de gpui-component, barre de titre transparente, thème clair/sombre suivant l'OS) et une icône de tray avec un menu à deux entrées, « Incrémenter » (compteur + 1, rouvre la fenêtre si elle a été fermée) et « Quitter ». Fermer la fenêtre laisse l'app vivante dans le tray.

Le spike et son job CI sont retirés à la fin du plan 2 (Task 18), au profit du build de l'app `amarre` et de l'artefact `amarre-windows`.

| Crate | Version | Licence | Rôle |
|---|---|---|---|
| `gpui-kit` | `=0.12.0` | Apache-2.0 | façade : GPUI + `gpui-base` + `gpui-component` + icônes, features par défaut |
| `gpui-component` | 0.12.0 (via `gpui-kit`) | Apache-2.0 | composants stylés |
| `gpui-base` | 0.12.0 (via `gpui-kit`) | Apache-2.0 | comportements, `Root` |
| `gpui-pre` | `=0.3.15` (via `gpui-kit`) | Apache-2.0 | instantané publié de GPUI (Zed) |
| `tray-icon` | `=0.27.0` | MIT OR Apache-2.0 | icône de tray ; menu via `muda` 0.22.0 (Apache-2.0 OR MIT) |
| `futures` | 0.3.34 | MIT OR Apache-2.0 | canal `mpsc` entre le handler de menu et GPUI |

- **Combinaison retenue.** `gpui-component` 0.12.0 ne dépend pas de `gpui` 0.2.2 mais de `gpui-pre =0.3.15` (feature par défaut `gpui-pre`) ou de `gpui-fast` 0.1.20 (feature `gpui-fast`). Le README de `gpui-component` 0.12.0 documente la dépendance unique `gpui-kit`, qui épingle le GPUI assorti et réexporte tout (`use gpui_kit::*` pour GPUI, `gpui_kit::component::…`, `gpui_kit::application()`, `gpui_kit::init`, `gpui_kit::open_window`). Retenu : `gpui-kit = "=0.12.0"` avec ses features par défaut, donc le backend `gpui-pre` ; `gpui-fast` n'est pas compilé.
- **Toolchain : Rust 1.100 minimum.** Sur 1.97 (et 1.99.1), `gpui-pre-macros` 0.3.15 ne compile pas : `error[E0658]: use of unstable library feature 'trim_prefix_suffix'` (`derive_inspector_reflection.rs:169`, appel à `str::trim_prefix`) ; `gpui-fast-macros` 0.1.20 contient le même code. `str::trim_prefix` est stabilisé dans Rust 1.100.0 (2026-11-12). Le spike épingle donc `channel = "1.100"` dans son propre `rust-toolchain.toml` (stable, testé avec 1.100.1) ; le `rust-toolchain.toml` racine reste à 1.97. **Le plan 2 passe la toolchain du dépôt à ≥ 1.100.**
- **Licences transitives.** Aucune dépendance GPL/LGPL/AGPL imposée. Hors MIT/Apache/BSD/ISC/Zlib, l'arbre contient : MPL-2.0 (`dwrote` 0.11.5 via `zed-font-kit` ; `option-ext` 0.2.0 via `dirs` 5.0.1 → `dirs-sys` 0.4.1, portés par `zed-font-kit` ; l'engine tire aussi `option-ext` par `dirs` 7.0.0 → `dirs-sys` 0.5.0, dépendance de `ssh2-config` (Task 7) ; `cbindgen` 0.28.0 en build-dependency de `gpui-pre-apple`), Unicode-3.0 (crates `icu_*`, `zerovec`…), CC0-1.0 (`notify` 9.0.0, `tiny-keccak`), BSL-1.0, et des doubles licences où une branche permissive existe (`self_cell` Apache-2.0 OR GPL-2.0-only, `r-efi` MIT OR Apache-2.0 OR LGPL-2.1-or-later). Le MPL-2.0 est un copyleft par fichier : sans conséquence tant qu'on ne modifie pas ces crates, à mentionner dans les avis tiers.

### Tray et GPUI sur le thread principal

- GPUI possède la boucle d'événements du thread principal : `Application::run` lance `[NSApp run]` sur macOS et une boucle `GetMessageW` / `TranslateMessage` / `DispatchMessageW` (tous messages, toutes fenêtres du thread) sur Windows. Sur macOS, le callback de `run` est appelé une fois la boucle lancée (`applicationDidFinishLaunching:`) ; sur Windows, `run` l'appelle juste avant d'entrer dans la boucle `GetMessageW`, et les messages postés entre-temps attendent dans la file du thread.
- L'icône est créée **dans ce callback**, donc sur le thread principal (et, sur macOS, après le démarrage de la boucle, comme l'exige `tray-icon`). Ses événements natifs (`NSStatusItem` et son `NSMenu` sur macOS, fenêtre cachée + `Shell_NotifyIconW` sur Windows) sont pompés par la boucle de GPUI : aucun thread ni boucle supplémentaire.
- Les clics de menu arrivent par `MenuEvent::set_event_handler` (handler `Fn + Send + Sync`, appelé depuis la boucle native), qui pousse l'événement dans un `futures::channel::mpsc::unbounded`. Une tâche `cx.spawn` sur l'exécuteur de premier plan de GPUI lit le canal et modifie l'état avec `cx.update`. L'envoi réveille la tâche, que GPUI replanifie sur le thread principal (`DispatchQueue::main()` sur macOS, `PostMessageW(WM_GPUI_TASK_DISPATCHED_ON_MAIN_THREAD)` sur Windows) : pas de sondage de `MenuEvent::receiver()`.
- Le `TrayIcon` doit vivre aussi longtemps que l'app : le spike le déplace dans la tâche et le libère juste avant `cx.quit()`, ce qui retire l'icône.
- **Survivre à la fermeture de la fenêtre** : `QuitMode::Default` vaut `Explicit` sur macOS mais `LastWindowClosed` ailleurs. Il faut `application().with_quit_mode(QuitMode::Explicit)`, puis quitter par `cx.quit()`. La fenêtre rouverte depuis le tray est mise au premier plan par `cx.activate(true)`. Sur Windows, `#![windows_subsystem = "windows"]` évite la console, dont la fermeture tuerait l'app.
- **Thème** : `gpui_component::init` force le thème clair. Suivre l'OS demande `Theme::sync_system_appearance(Some(window), cx)` à l'ouverture et dans `cx.observe_window_appearance(window, …)`.
- **Barre de titre transparente** : `TitleBar::window_options()` (`appears_transparent: true`, feux tricolores à (9, 9), `app_owns_titlebar_drag: true`), et l'app doit rendre `TitleBar::new()` en tête de sa vue. Il faut aussi `application().with_assets(gpui_kit::assets::Assets)` : sans les icônes, les boutons de légende que `TitleBar` dessine lui-même sur Windows (réduire, agrandir, fermer) sont vides.
- Écarts d'API par rapport aux exemples courants : `WindowBounds::centered(display: Option<DisplayId>, size, cx)` prend l'écran en premier argument ; `TrayIconBuilder::with_icon_as_template` est déprécié au profit de `with_icon_templated(icon)`, qui n'existe que sur macOS (`#[cfg(target_os = "macos")]`).

### Limites (Mica, flou)

- Le fond de fenêtre se règle par `WindowOptions::window_background` / `Window::set_background_appearance` : `Opaque` (défaut), `Transparent`, `Blurred`, `MicaBackdrop`, `MicaAltBackdrop`. Le spike garde `Opaque`, ces variantes ne sont pas testées.
- macOS : `Blurred` insère un `NSVisualEffectView` ; `MicaBackdrop`/`MicaAltBackdrop` n'y donnent qu'une fenêtre transparente sans flou.
- Windows : `Blurred` passe par `SetWindowCompositionAttribute` (API non documentée) ; Mica et Mica Alt par `DwmSetWindowAttribute(DWMWA_SYSTEMBACKDROP_TYPE)`, **ignorés silencieusement avant le build 22621** (Windows 11 22H2). Pas de Mica sur Windows 10.
- Pour que Mica ou le flou se voient, le thème doit peindre un fond translucide ; le thème par défaut de gpui-component est opaque.

### Fond flouté et contraste

- Mesuré le 2026-12-05 (Task 11, macOS 27.2) : gpui retire la teinte et la saturation du `NSVisualEffectView` (`remove_layer_background`), le fond flouté est donc la fenêtre ou le bureau derrière, brut. La barre latérale peignait alors `sidebar` à 85 % (valeur de la Task 9) par-dessus ; sur fond blanc, la capture donne 250 en clair et 46 en sombre, conforme au calcul (0,85 × barre + 0,15 × fond).
- Pire cas en clair, fond noir derrière (un terminal sombre) : barre à 212, ligne d'état en `muted_foreground` (`#737373`) à **3,2:1**, sous le seuil de 4,5:1. En sombre, le pire fond (blanc) donne 46 contre `#a3a3a3` : 5,4:1. Valeurs du thème par défaut, antérieures au plan 4.
- Décision de l'utilisateur : garder le flou macOS et régler le contraste. La barre passe à 92 % (`SIDEBAR_OPACITY`) et la ligne d'état prend `muted_foreground` rapproché de 15 % de `foreground` (`secondary_text`, plus sombre en clair, plus clair en sombre).
- Calcul (fond composé = 0,92 × barre + 0,08 × fond derrière, contraste WCAG) : (lignes non sélectionnées : chiffres antérieurs à la palette Marine/Graphite du plan 4)
  - clair sur fond noir : barre à 230, ligne d'état à 99 → **4,8:1** ; nom (`sidebar_foreground`) 14,4:1 ;
  - sombre sur fond blanc : barre à 30, ligne d'état à 176 → **7,7:1** ; nom 15,4:1 ;
  - ligne sélectionnée (plan 4) : aplat `primary` opaque `#2563EB`, indépendant du fond ; ligne d'état en blanc à 92 % → **4,63:1**, nom en blanc 5,17:1.
  - Avec `muted_foreground` seul, il faudrait une barre à 99 % en clair ; aucune opacité n'est donc imposée par la ligne d'état réglée, 92 % est la valeur choisie par l'utilisateur.
- Limite : le texte indicatif du filtre (« Filtrer ») vient de l'`Input` de gpui-component, qui lit `muted_foreground` dans le thème global, sans réglage par élément : **4,06:1** en clair sur fond noir (5,21:1 en sombre, palette du plan 4). Le champ porte aussi l'icône de recherche.
- Captures (fond d'écran derrière la fenêtre) : ligne d'état mesurée à 99 en clair et 176 en sombre, conforme au calcul.

### Vérifications

- **macOS 27.2 arm64, thème système sombre (implémenteur)** : build et `clippy -D warnings` propres avec 1.100.1 ; le processus reste vivant ; la fenêtre de 420 × 241 points s'affiche centrée, en thème sombre, barre de titre transparente avec feux tricolores, `Input` et `Button` rendus ; l'icône (carré bleu) est présente dans la barre des menus. Non vérifié par l'implémenteur (agent sans droit d'accessibilité pour cliquer) : réponse du menu du tray, compteur, survie à la fermeture de la fenêtre, « Quitter », bascule clair/sombre à chaud.
- **macOS, vérification manuelle (2026-12-02)** : toutes les étapes réussies : compteur par le bouton « +1 » et par « Incrémenter » du tray, saisie dans l'`Input`, survie à la fermeture de la fenêtre, réouverture au premier plan depuis le tray, bascule clair/sombre à chaud, « Quitter » retire l'icône et termine le processus. **Porte macOS franchie.**
- **Windows 11 x64, vérification manuelle (2026-12-02)** : binaire du job CI `spike-gpui-windows` (run 46732114947). Toutes les étapes réussies : compteur par le bouton « +1 » et par « Incrémenter » du tray, saisie dans l'`Input`, survie à la fermeture de la fenêtre, réouverture au premier plan depuis le tray, bascule clair/sombre à chaud, « Quitter » retire l'icône. Le binaire est compilé avec `windows_subsystem = "windows"` : la console rend la main au lancement, la survie se juge à l'icône du tray. **Porte Windows franchie.**

### Notifications système (Task 17)

- **macOS : seulement depuis un bundle `.app`.** `UserNotifications` fait avorter un processus hors bundle ; gpui-pre-macos 0.3.15 vérifie donc `NSBundle::mainBundle().bundleIdentifier()` et, sans identifiant, désactive les notifications système sans erreur (log `system notifications disabled: not running from an app bundle`). `cargo run` n'en montre aucune ; le toast dans la fenêtre reste affiché. Décision de l'utilisateur : les vérifier dès le plan 2, avec un bundle de développement, `target/<profil>/Amarre.app` (`CFBundleIdentifier` `io.github.greite.amarre`, signature ad hoc). Depuis le plan 3, ce bundle sort de `cargo packager` dans `dist/Amarre.app`, signé ad hoc en local (voir CONTRIBUTING.md). La première notification déclenche la demande d'autorisation de macOS. La checklist lance l'app par `open dist/Amarre.app` ; le worker part de `current_exe()`, donc du binaire du bundle.
- **Windows : vérifiable sans installeur.** `set_app_identity` fixe seulement l'AUMID du processus (`SetCurrentProcessExplicitAppUserModelID`) ; la première notification enregistre ensuite l'AUMID à la volée (`HKCU\Software\Classes\AppUserModelId\io.github.greite.amarre`, `DisplayName` `Amarre`, dans `notifier()` de gpui-pre-windows) : un exécutable non empaqueté affiche ses notifications.
- **Remplacement par `tag`.** Le `tag` d'une notification est l'id du profil : une nouvelle notification du même profil remplace la précédente, dans la fenêtre (`Notification::id1`) comme dans le centre de notifications, d'où l'absence de rafale pendant un disque plein.
- **Gestionnaire de clic.** GPUI n'a qu'un gestionnaire `on_system_notification_response` ; `gpui_component::init` y pose le sien, qui ne sert que les toasts `delivery(System)` de gpui-component. L'app ne s'en sert pas et le remplace par le sien (sélection du profil, puis ouverture de la fenêtre).
- **Vérifié par l'implémenteur (macOS 27.2, 2026-12-05)** : bundle construit, `plutil -lint` et `codesign --verify` OK ; lancé avec un `config.toml` illisible (dossier personnel jetable), la demande d'autorisation « Notifications « Amarre » » apparaît et la fenêtre montre le toast. Non vérifié par l'implémenteur : la notification elle-même (autorisation non accordée, aucun clic possible), le clic, Windows.

## Audit des licences du plan 2

Audit du 2026-12-05 : `cargo metadata --format-version 1` filtré par `jq` sur `.packages[]` (nom, version, licence), puis intersection par couple nom/version avec `cargo tree -p amarre -e normal --target <cible> --prefix none` pour les trois cibles de distribution (macOS arm64, macOS x86_64, Windows x64). Le worker est le même binaire ; ses dépendances (`engine`, `winfsp-ffi` sous Windows) sont incluses. Un second passage avec `-e normal,build` inclut les dépendances de compilation ; les dépendances de test et les cibles non utilisées ne sont pas comptées.

| Graphe (paquets distincts, workspace inclus) | macOS arm64 | macOS x86_64 | Windows x64 | Union |
|---|---:|---:|---:|---:|
| Dépendances normales | 512 | 516 | 483 | 544 |
| Normales + build | 528 | 532 | 496 | 560 |

- **Aucune GPL, LGPL ou AGPL** dans les trois graphes ; aucun champ `license` manquant. Les 988 paquets de la résolution globale ne constituent pas le graphe effectivement compilé pour ces cibles.
- **MPL-2.0** : `option-ext` 0.2.0 (les trois cibles) et `cbindgen` 0.28.0 (build macOS). macOS x86_64 ajoute quatre paquets à arm64, tous MIT/Apache-2.0 : `curve25519-dalek-derive`, `multiversion`, `multiversion-macros`, `target-features`. Acceptés sans modification. `dwrote`, `self_cell` et `r-efi`, relevés dans la résolution globale, sont hors du graphe audité.
- Autres licences relevées : MIT, Apache-2.0 (dont l'exception LLVM), 0BSD, BSD-2-Clause, BSD-3-Clause, BSL-1.0, ISC, CC0-1.0, MIT-0, Unicode-3.0, Unlicense et Zlib, seules ou en combinaison. Les avis BSD-3-Clause sont déjà présents dans « À propos » ; la liste complète des licences tierces est prévue au plan 3, avec le packaging.

## Banc

Banc OpenSSH des tests d'intégration du moteur : `crates/engine/tests/fixtures/sshd` (image `alpine:3.22`, construite par `tests/support`). Mesuré le 2026-12-01 :

```console
$ docker run --rm amarre-test-sshd /usr/sbin/sshd -V
OpenSSH_10.0p2, OpenSSL 3.5.9 29 Sep 2026
```

- OpenSSH ≥ 9.8 : chaque session authentifiée tourne dans un processus `sshd-session: test@…`, ce qui permet de couper une session côté serveur avec `pkill -f 'sshd-session: test@'`.
- La clé d'hôte est choisie sur la ligne de commande (`sshd -h`), pas dans `sshd_config` : `start_with_alt_host_key` lance le même conteneur avec la clé alternative.
- `learn_known_hosts_path` de russh commence un fichier `known_hosts` neuf par une ligne vide. La numérotation `KeyChanged { line }` ignore les lignes de commentaire `#` ; `known_hosts::replace` suit la même règle.
- russh est compilé avec `ring` au lieu d'`aws-lc-rs` (défaut) : pas de cmake ni de nasm à installer sur le runner Windows.

## Banc (jalon 5)

Banc du §1 : `bench/Dockerfile` (fixture sshd + `tc netem delay 20ms` sur `eth0`) et `crates/app/tests/bench.rs`. Mesure de référence du 2026-12-08, avant toute optimisation, sur Apple M3 Pro, macOS 27.2.1, Docker Desktop 29.10.1, commit parent `892f204` (le banc lui-même est dans le commit qui ajoute cette section). Médiane de 3 passes :

```console
$ cargo test --release -p amarre --test bench -- --ignored --nocapture
```

RTT 20 ms.

| Mesure | Valeur | Seuil | Résultat |
|---|---|---|---|
| git status (à chaud, 10 000 fichiers) | 30 045 ms | < 2 000 ms | KO |
| scp de `big` | 56,2 Mio/s | - | - |
| lecture séquentielle de `big` | 84,6 Mio/s (1,50 × scp) | ≥ 0,8 × scp | OK |
| stat, au repos (référence) | médiane 26,0 ms, p95 50,6 ms, max 50,6 ms | - | - |
| stat pendant une copie de `big` | médiane 27,1 ms, p95 42,5 ms, max 74,5 ms | médiane < 30 ms (1,5 × RTT) | OK |

- `git status` à chaud est le seul seuil manqué, d'un facteur 15 (environ 3 ms par fichier) ; la cause reste à établir.
- La lecture dépasse `scp`. La marge sur `stat` pendant une copie est faible (27,1 ms pour 30 ms).
- Durée totale du banc : environ 17 min, dont la préparation des données (1 Gio d'`urandom`, 10 000 fichiers commités).

### Réglages (Task 2 du plan 3)

Diagnostic du `git status` à chaud (instrumentation temporaire, non commitée : compteur `RemoteFs::request_count()` du worker, `nfsstat -c`, `GIT_TRACE_PERFORMANCE`) : chaque passe à chaud envoyait environ 10 800 requêtes SFTP, un `lstat` par fichier (`preload index` 12,8 s) puis 103 listings en série (environ 16 s). Les entrées du cache de `RemoteFs` (TTL 5 s) avaient toutes expiré, puisque la passe à froid dure 9 à 13 min et chaque passe à chaud 30 s : le « à chaud » était froid pour les métadonnées. Avec un TTL de diagnostic de 600 s, les passes à chaud tombent à 0,65–1,38 s pour 31 à 58 requêtes SFTP, même avec `acregmax=5` : ni l'adaptateur NFS, ni `nfs3_server`, ni le client NFS du noyau ne sont le goulot. Aucun réglage de lecture tenté : lecture et `stat` étaient OK.

Réglage retenu (décision R6 de l'utilisateur, changement de spec §3/§4) : `CACHE_TTL` = 60 s (attributs, listings, cache négatif) ; le noyau reste à 5 s (`KERNEL_ATTR_TTL` : `acregmax=5,acdirmax=5`, WinFsp `FileInfoTimeout = 5000`), un changement côté serveur est visible après au plus 65 s ; les blocs de read-ahead restent jetés après 5 s (`READAHEAD_TTL`). Le banc fait désormais, après la passe à froid, une passe à chaud non chronométrée avant les 3 passes chronométrées (la passe à froid dure plus que le TTL). Deux runs complets du banc, même machine, le 2026-12-08 :

| Mesure | Avant (5 s) | Run 1 (60 s) | Run 2 (60 s) | Seuil | Résultat |
|---|---|---|---|---|---|
| git status (à chaud, 10 000 fichiers) | 30 045 ms | 752 ms | 756 ms | < 2 000 ms | OK |
| scp de `big` | 56,2 Mio/s | 64,4 Mio/s | 62,8 Mio/s | - | - |
| lecture séquentielle de `big` | 84,6 Mio/s (1,50 × scp) | 89,6 Mio/s (1,39 × scp) | 89,9 Mio/s (1,43 × scp) | ≥ 0,8 × scp | OK |
| stat, au repos (référence) | médiane 26,0 ms, p95 50,6, max 50,6 | médiane 23,7 ms, p95 53,1, max 53,1 | médiane 24,9 ms, p95 51,0, max 51,0 | - | - |
| stat pendant une copie de `big` | médiane 27,1 ms, p95 42,5, max 74,5 | médiane 29,7 ms, p95 41,4, max 64,4 | médiane 29,0 ms, p95 552,0, max 1 417,3 | médiane < 30 ms | OK |

- Gardé : `git status` à chaud passe de 30 s à 0,75 s (facteur 40). Les trois seuils sont atteints : arrêt des réglages.
- Règle des 5 % : la médiane de `stat` pendant une copie monte de 7 à 10 % et le rapport lecture/scp baisse de 5 à 7 % (le débit de lecture absolu monte de 6 %, c'est `scp` qui monte de 12 à 15 %). Le TTL ne touche ni la lecture ni ces `stat` (chaque nom `stat/f*` n'est interrogé qu'une fois, donc toujours absent du cache) : écarts attribués au bruit du banc, non démontré. La marge de `stat` pendant une copie reste faible (29,0–29,7 ms pour 30 ms) et le run 2 a une traîne forte (p95 552 ms, max 1,4 s).
- Durée du banc : environ 15 min.

### Banc Windows (Task 3 du plan 3)

Méthode : conteneur du banc (`netem delay 20ms` vérifié) sur un Raspberry Pi 4 relié en filaire au LAN, publié sur sa boucle locale, puis tunnel SSH inverse vers une VM Windows 11 ; `AMARRE_BENCH_RTT_MS` = 20 + médiane de `ping` VM → Pi (0,6 ms), soit 21 ms. Binaire du banc construit par la CI pour `x86_64-pc-windows-msvc`. Pourquoi pas le Wi-Fi : un premier run depuis un Mac en Wi-Fi (RTT 44 ms, p95 du ping au-delà de 100 ms) donnait un `git status` de 3,9 s, une lecture à 0,50 × scp et un `stat` gonflé, pollués par le lien. Pourquoi pas l'hyperviseur hôte de la VM : son noyau n'a pas `sch_netem`.

| Mesure | Filaire, `READ_INFLIGHT` = 4 (run 1) | Filaire, 4 (run 2) | Filaire, 8 | Filaire, 16 | Seuil | macOS boucle locale, 8 | macOS, 4 (Task 2, runs 1/2) |
|---|---|---|---|---|---|---|---|
| git status (à chaud) | 1 684 ms | 1 634 ms | 1 609 ms | 1 618 ms | < 2 000 ms | 717 ms | 752 / 756 ms |
| scp de `big` | 38,0 Mio/s | 39,8 Mio/s | 38,9 Mio/s | 39,7 Mio/s | - | 59,0 Mio/s | 64,4 / 62,8 Mio/s |
| lecture séquentielle | 25,2 Mio/s (0,66 ×) KO | 25,6 Mio/s (0,64 ×) KO | 32,4 Mio/s (0,83 ×) OK | 32,7 Mio/s (0,82 ×) OK | ≥ 0,8 × scp | 69,9 Mio/s (1,18 ×) | 1,39 / 1,43 × |
| stat pendant une copie (médiane) | 27,9 ms | 29,6 ms | 31,3 ms | 35,3 ms KO | < 31,5 ms (Windows), < 30 ms (macOS) | 29,5 ms | 29,7 / 29,0 ms |

- Diagnostic CPU (`top` sur le Pi, échantillons de 2 s ; le `scp` d'OpenSSH passe par SFTP, les deux phases font tourner `sftp-server`) : pendant le `scp`, le `ssh` du tunnel prend 96 à 99 % d'un cœur (scp est plafonné par le Pi) ; pendant la lecture d'Amarre, environ 43 % pour le tunnel, 43 % pour `sshd`, 16 % pour `sftp-server`, 55 à 68 % d'inactivité. Le Pi n'est pas le goulot de la lecture : le rapport 0,64 vient d'Amarre et de WinFsp (et il est sous-estimé, `scp` étant lui-même plafonné).
- Cause : sans le Cache Manager, WinFsp remet au worker une lecture synchrone à la fois (le client NFS de macOS en envoie plusieurs en parallèle). Les octets en vol par RTT sont donc bornés par `READ_INFLIGHT` × `read_len` (environ 255 Kio avec OpenSSH), soit 1 Mio à 4 ; `scp`/`sftp` en garde 2 Mio (64 × 32 Kio).
- Décision (R15) : `READ_INFLIGHT` = 8 sous Windows, 4 ailleurs. À 8, les trois seuils sont atteints (marge de `stat` faible : 31,3 ms pour 31,5) ; 16 n'apporte rien (plafond côté serveur) et fait échouer `stat` ; sous macOS, 8 fait baisser la lecture de 1,39–1,43 à 1,18 × scp, d'où la constante par plateforme. Cache Manager non retenu (il exigerait une invalidation non spécifiée) ; chemin asynchrone de WinFsp non nécessaire (`git status` à 1,6 s avec les 16 threads du dispatcher).
