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

- **Porte : franchie.** `mount_nfs` monte et `umount` démonte en utilisateur normal (`mount` affiche `mounted by <user>`, options `nodev, nosuid`). Le plan B NetFS n'a pas été nécessaire.
- **Options de verrou retenues : `locallocks`.** `nolocks` et `locallocks` ne se cumulent pas : `nolocks` l'emporte quel que soit l'ordre, et tout verrou renvoie alors `ENOTSUP`. La chaîne d'options de la spec (§4) doit donc porter `locallocks` seul.
- Le test de verrou en Perl (`flock` de Perl) affiche `flock ok` même sous `nolocks` et n'exclut pas un 2e processus sous `locallocks` : il ne mesure rien. Les résultats ci-dessus viennent de `fcntl.flock`/`fcntl.lockf` en Python, avec un témoin sur APFS (exclusion attendue).
- `rsize`/`wsize=1048576`, `acregmax=5`, `acdirmax=5` sont appliqués tels quels ; `dsize` reste à 32768.
- Point de montage absent : échec, `mount_nfs: realpath <chemin>: No such file or directory`, code 2. Il faut créer le dossier avant.
- Point de montage avec une espace (`~/Mounts/spike dir`) : OK. `127.0.0.1:/` marche comme `localhost:/`.
- `umount` réussit même quand un processus a son dossier courant dans le montage.
- Le montage apparaît dans `ls` et comme disque `spike` dans le Finder ; `df` affiche 1,0 Ti (valeurs fournies par le serveur).
- macOS écrit des fichiers AppleDouble `._<nom>` côté serveur (NFSv3 n'a pas d'attributs étendus) dès qu'un fichier porte un xattr, par exemple `com.apple.provenance`. Le Finder et Spotlight sondent aussi `.DS_Store`, `._.`, `.metadata_never_index` et `DCIM` (réponses `NFS3ERR_NOENT`).
