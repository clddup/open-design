#!/bin/bash
# Local test bundle only. Distribution signing and notarization are separate release gates.
set -euo pipefail
cd "$(dirname "$0")/.."
[[ "$(uname -s)" == Darwin ]] || { echo "macOS required" >&2; exit 1; }
cargo build --workspace --locked --release
out="${OD_PACKAGE_DIR:-$PWD/target/packaging}"
mkdir -p "$out"
stage=$(mktemp -d "$out/build.XXXXXX")
trap 'rm -rf "$stage"' EXIT
bundle="$stage/OpenDesign.app"
bin="$bundle/Contents/MacOS"
mkdir -p "$bin" "$bundle/Contents/Resources"
icons="$stage/OpenDesign.iconset"
mkdir "$icons"
sips -s format png assets/OpenDesign.svg --out "$icons/icon_512x512@2x.png" >/dev/null
for size in 16 32 128 256 512; do
  for scale in 1 2; do
    pixels=$((size * scale))
    if [[ $pixels == 1024 ]]; then continue; fi
    suffix=""
    if [[ $scale == 2 ]]; then suffix="@2x"; fi
    sips -z "$pixels" "$pixels" "$icons/icon_512x512@2x.png" \
      --out "$icons/icon_${size}x${size}${suffix}.png" >/dev/null
  done
done
iconutil -c icns "$icons" -o "$bundle/Contents/Resources/OpenDesign.icns"
rm -r "$icons"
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
<key>CFBundleIconFile</key><string>OpenDesign.icns</string>
<key>CFBundleIdentifier</key><string>dev.opendesign.desktop</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>$version</string>
<key>CFBundleVersion</key><string>$version</string>
<key>NSHighResolutionCapable</key><true/>
<key>CFBundleDocumentTypes</key><array><dict>
  <key>CFBundleTypeName</key><string>OpenDesign Work</string>
  <key>CFBundleTypeRole</key><string>Viewer</string>
  <key>LSHandlerRank</key><string>Owner</string>
  <key>LSItemContentTypes</key><array><string>dev.opendesign.work</string></array>
</dict></array>
<key>UTExportedTypeDeclarations</key><array><dict>
  <key>UTTypeIdentifier</key><string>dev.opendesign.work</string>
  <key>UTTypeDescription</key><string>OpenDesign Work</string>
  <key>UTTypeConformsTo</key><array><string>public.json</string></array>
  <key>UTTypeTagSpecification</key><dict>
    <key>public.filename-extension</key><array><string>opendesign</string></array>
  </dict>
</dict></array>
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
