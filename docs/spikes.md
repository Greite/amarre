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
