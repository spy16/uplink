#!/bin/sh
set -eu
cd "$(dirname "$0")/.."

cargo build --release -p uplink-app -p uplink-cli
app=target/Uplink.app
rm -rf "$app"
mkdir -p "$app/Contents/MacOS"
# The CLI sits beside the app: agent hooks call it by that path.
cp target/release/uplink-app "$app/Contents/MacOS/Uplink"
cp target/release/uplink "$app/Contents/MacOS/uplink"
version=$(cargo pkgid -p uplink-app | sed 's/.*[#@]//')
cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>Uplink</string>
  <key>CFBundleIdentifier</key><string>dev.spy16x.uplink</string>
  <key>CFBundleExecutable</key><string>Uplink</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleVersion</key><string>$version</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>LSMinimumSystemVersion</key><string>14.0</string>
  <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
PLIST
codesign --force --sign - "$app"
echo "$app"
