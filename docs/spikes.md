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

Spike du 2026-12-01 sur le runner `windows-latest` (aucune machine Windows en local), job `spike-winfsp` de la CI. Crate `winfsp` `=0.13.2` (WinFsp 2.1), WinFsp installé par `choco install winfsp -y`. Le spike `spikes/winfsp-hello` monte sur `X:` un volume en lecture seule à un seul fichier, `hello.txt` (`hello`), via `FileSystemHost::new_async`, avec `case_sensitive_search(true)`, `file_info_timeout(T)` et `flush_and_purge_on_cleanup(true)`.

Run de référence : https://github.com/Greite/amarre/actions/runs/46711788491 (job `spike-winfsp` vert ; mesures ci-dessous).

**Porte : franchie.** Le montage marche pour les deux `T` : `Get-Content X:\hello.txt` renvoie `hello`, `dir X:\` liste `.`, `..` et `hello.txt` (5 octets), le binaire démonte et sort en 0 après 30 s. La racine du spike renvoie `.` et `..`, ce que ne fait pas la racine d'un vrai volume : à ne pas reprendre dans la Task 19.

Mesure : `read_async` écrit une ligne `read_async #N offset=… len=…` sur stdout avant de répondre. La CI compte ces lignes avant et après chaque passe : un `FileStream` ouvert une seule fois sans tampon .NET (`bufferSize = 1`) juste après `Get-Content` (lecture complète, `Seek(0)`, relecture, fermeture), puis, 5 s après cette fermeture, une nouvelle ouverture avec lecture complète. La mesure est directe, pas déduite du total. Le fichier ne change jamais côté serveur.

| `T` (`file_info_timeout`) | `Get-Content` | 1re passe `FileStream` | relecture | réouverture après 5 s | total `read_async` | Cache Manager |
|---|---|---|---|---|---|---|
| `5000` | 6 appels (offset 0 len 4096, puis 5 lectures en fin de fichier) | +2 (offset 0 puis 5, len 64) | +2 | +2 | 12 | **inactif** |
| `4294967295` (`u32::MAX`) | 1 appel (offset 0 len 4096) | +0 | +0 | +1 (offset 0 len 4096) | 2 | **actif** |

- À `T = 5000`, chaque `Read` .NET arrive dans `read_async` avec la longueur demandée par l'appelant (64) : pas de cache de données, une relecture refait l'aller-retour.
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
