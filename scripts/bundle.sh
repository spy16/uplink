#!/bin/sh
set -eu
cd "$(dirname "$0")/.."

cargo build --release -p uplink-app -p uplink-cli
app=target/Uplink.app
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
set=target/Uplink.iconset
rm -rf "$set" && mkdir "$set"
for n in 16 32 128 256 512; do
  sips -s format png -z $n $n crates/ui/assets/icon/app.svg --out "$set/icon_${n}x$n.png" >/dev/null
  sips -s format png -z $((n * 2)) $((n * 2)) crates/ui/assets/icon/app.svg --out "$set/icon_${n}x$n@2x.png" >/dev/null
done
iconutil -c icns "$set" -o "$app/Contents/Resources/Uplink.icns"
# The CLI sits beside the app: agent hooks call it by that path. The two
# names must differ by more than case, which the default APFS ignores.
cp target/release/uplink-app "$app/Contents/MacOS/uplink-app"
cp target/release/uplink "$app/Contents/MacOS/uplink"
version=$(cargo pkgid -p uplink-app | sed 's/.*[#@]//')
cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>Uplink</string>
  <key>CFBundleIdentifier</key><string>dev.spy16.uplink</string>
  <key>CFBundleExecutable</key><string>uplink-app</string>
  <key>CFBundleIconFile</key><string>Uplink</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleVersion</key><string>$version</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>LSMinimumSystemVersion</key><string>14.0</string>
  <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
PLIST
# macOS keeps permissions only across builds signed by the same certificate.
id=${UPLINK_SIGN:-uplink-dev}
security find-identity -p codesigning | grep -q "\"$id\"" || id=-
codesign --force --sign "$id" --identifier dev.spy16.uplink.cli "$app/Contents/MacOS/uplink"
codesign --force --sign "$id" "$app"
echo "$app"
