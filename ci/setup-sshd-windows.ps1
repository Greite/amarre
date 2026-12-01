# Starts the runner's OpenSSH server with a throwaway key and probes ssh/sftp.
# Exports AMARRE_TEST_SSH and AMARRE_TEST_SSH_KEY to $env:GITHUB_ENV.
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true

Add-WindowsCapability -Online -Name OpenSSH.Server~~~~0.0.1.0 | Out-Null
Start-Service sshd

$key = Join-Path $env:RUNNER_TEMP 'amarre_test_ed25519'
ssh-keygen -t ed25519 -N '""' -q -f $key
# Windows OpenSSH ignores ~/.ssh/authorized_keys for administrators.
$auth = 'C:\ProgramData\ssh\administrators_authorized_keys'
Get-Content "$key.pub" | Set-Content -Encoding ascii $auth
icacls $auth /inheritance:r /grant 'Administrators:F' /grant 'SYSTEM:F' | Out-Null
# The private key must be readable by the current user only.
icacls $key /inheritance:r /grant "${env:USERNAME}:F" | Out-Null

$sshDir = Join-Path $HOME '.ssh'
New-Item -ItemType Directory -Force $sshDir | Out-Null
ssh-keyscan -t ed25519 127.0.0.1 2>$null | Add-Content -Encoding ascii (Join-Path $sshDir 'known_hosts')

$target = "$env:USERNAME@127.0.0.1"
ssh -o BatchMode=yes -i $key $target 'echo ok'
'ls' | sftp -b - -i $key $target
$PSNativeCommandUseErrorActionPreference = $false
$fsyncCount = @('bye' | sftp -vvv -b - -i $key $target 2>&1 | Select-String -SimpleMatch 'fsync@openssh.com').Count
$PSNativeCommandUseErrorActionPreference = $true
Write-Output "fsync@openssh.com count: $fsyncCount"

"AMARRE_TEST_SSH=${target}:22" | Add-Content -Encoding utf8 $env:GITHUB_ENV
"AMARRE_TEST_SSH_KEY=$key" | Add-Content -Encoding utf8 $env:GITHUB_ENV
