#!/usr/bin/env bash
# Development bundle for macOS: GPUI only posts system notifications from an .app bundle.
# Builds amarre, wraps it in target/<profile>/Amarre.app and signs it ad hoc.
# Not distributed nor notarized: packaging comes with plan 3.
# Usage: scripts/macos-dev-bundle.sh [--release]
set -euo pipefail
cd "$(dirname "$0")/.."

profile=debug
release=
if [[ "${1:-}" == "--release" ]]; then
    profile=release
    release=--release
fi

# Unquoted on purpose: empty in debug (bash 3.2 rejects an empty array under `set -u`).
cargo build -p amarre $release
version=$(cargo pkgid -p amarre | sed 's/.*[#@]//')

app="target/$profile/Amarre.app"
rm -rf "$app"
mkdir -p "$app/Contents/MacOS"
cp "target/$profile/amarre" "$app/Contents/MacOS/amarre"
cat > "$app/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleIdentifier</key>
    <string>io.github.greite.amarre</string>
    <key>CFBundleName</key>
    <string>Amarre</string>
    <key>CFBundleExecutable</key>
    <string>amarre</string>
    <key>CFBundlePackageType</key>
    <string>APPL</string>
    <key>CFBundleShortVersionString</key>
    <string>$version</string>
</dict>
</plist>
EOF
codesign --force --sign - "$app"
echo "$app"
