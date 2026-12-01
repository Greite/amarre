#!/usr/bin/env bash
# Starts the runner's sshd with a throwaway key and probes ssh/sftp.
# Exports AMARRE_TEST_SSH and AMARRE_TEST_SSH_KEY to $GITHUB_ENV.
set -euo pipefail

key="$RUNNER_TEMP/amarre_test_ed25519"
ssh-keygen -t ed25519 -N '' -q -f "$key"
mkdir -p ~/.ssh && chmod 700 ~/.ssh
cat "$key.pub" >> ~/.ssh/authorized_keys
chmod 600 ~/.ssh/authorized_keys

sudo launchctl load -w /System/Library/LaunchDaemons/ssh.plist
for _ in $(seq 30); do
  ssh-keyscan -t ed25519 127.0.0.1 >> ~/.ssh/known_hosts 2>/dev/null && break
  sleep 1
done

target="$USER@127.0.0.1"
ssh -o BatchMode=yes -i "$key" "$target" 'echo ok'
echo 'ls' | sftp -b - -i "$key" "$target"
fsync_count=$(echo bye | sftp -vvv -b - -i "$key" "$target" 2>&1 | grep -c 'fsync@openssh.com' || true)
echo "fsync@openssh.com count: $fsync_count"

echo "AMARRE_TEST_SSH=$target:22" >> "$GITHUB_ENV"
echo "AMARRE_TEST_SSH_KEY=$key" >> "$GITHUB_ENV"
