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
