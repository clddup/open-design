#!/bin/bash
# Local test bundle only. Distribution signing and notarization are separate release gates.
set -euo pipefail
cd "$(dirname "$0")/.."
[[ "$(uname -s)" == Darwin ]] || { echo "macOS required" >&2; exit 1; }
cargo build --workspace --locked --release
out="$PWD/target/packaging"
mkdir -p "$out"
stage=$(mktemp -d "$out/build.XXXXXX")
trap 'rm -rf "$stage"' EXIT
bundle="$stage/OpenDesign.app"
bin="$bundle/Contents/MacOS"
mkdir -p "$bin" "$bundle/Contents/Resources"
python3 packaging/licenses.py "$bundle/Contents/Resources/ThirdPartyNotices.txt" release
for name in od-desktop od-agent od-mcp; do
  install -m 755 "target/release/$name" "$bin/$name"
  codesign --force --sign - "$bin/$name"
done
version=$(awk -F '"' '/^version = / {print $2;exit}' Cargo.toml)
cat > "$bundle/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
<key>CFBundleName</key><string>OpenDesign</string>
<key>CFBundleExecutable</key><string>od-desktop</string>
<key>CFBundleIdentifier</key><string>dev.opendesign.desktop</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>$version</string>
<key>CFBundleVersion</key><string>$version</string>
<key>NSHighResolutionCapable</key><true/>
</dict></plist>
PLIST
plutil -lint "$bundle/Contents/Info.plist"
codesign --force --sign - "$bundle"
codesign --verify --deep --strict "$bundle"
ln -s /Applications "$stage/Applications"
image="$out/OpenDesign-$(uname -m).dmg"
hdiutil create -ov -volname OpenDesign -srcfolder "$stage" -format UDZO "$image"
hdiutil verify "$image"
echo "Local test package: $image"
