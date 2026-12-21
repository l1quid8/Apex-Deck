#!/bin/bash
# Local development bundle only. Never install or start a service from here.
set -euo pipefail
cd "$(dirname "$0")/.."
identity="${APEX_DECK_SIGN_IDENTITY:-Developer ID Application: Tyler Caldwell (75N5HW62JH)}"
swift build --product ApexDriverApp -Xswiftc -DAPEXDRIVER_PREVIEW
bin="$(swift build --show-bin-path)"
out="$(mktemp -d "$PWD/.build/preview.XXXXXXXX")/ApexDriver.app"
mkdir -p "$out/Contents/MacOS" "$out/Contents/Resources"
cp "$bin/ApexDriverApp" "$out/Contents/MacOS/"
cp "../branding/apexdriver/macOS/ApexDriver.icns" "$out/Contents/Resources/ApexDriver.icns"
cp "../branding/apexdriver/menu/ApexDriverTemplate.png" "$out/Contents/Resources/ApexDriverTemplate.png"
cp "../branding/apexdriver/menu/ApexDriverTemplate@2x.png" "$out/Contents/Resources/ApexDriverTemplate@2x.png"
cat > "$out/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>ApexDriverPreview</key><string>1</string>
  <key>CFBundleIdentifier</key><string>dev.apexdeck.driver</string>
  <key>CFBundleName</key><string>ApexDriver</string>
  <key>CFBundleExecutable</key><string>ApexDriverApp</string>
  <key>CFBundleIconFile</key><string>ApexDriver</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>0.1.0</string>
  <key>CFBundleVersion</key><string>1</string>
  <key>LSMinimumSystemVersion</key><string>14.0</string>
  <key>NSMicrophoneUsageDescription</key><string>ApexDriver listens only while a session is running and you have turned the mic on.</string>
  <key>NSSpeechRecognitionUsageDescription</key><string>ApexDriver turns your speech into text on this Mac.</string>
  <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
PLIST
plutil -lint "$out/Contents/Info.plist"
codesign --force --options runtime --entitlements Resources/ApexDriver.entitlements --timestamp=none --sign "$identity" "$out"
codesign --verify --strict --verbose=2 -R='anchor apple generic and identifier "dev.apexdeck.driver" and certificate leaf[subject.OU] = "75N5HW62JH" and certificate leaf[field.1.2.840.113635.100.6.1.13] exists' "$out"
printf '%s\n' "$out"
