#!/bin/bash
# Run only against a temporary signed test window, never an existing app.
set -euo pipefail
cd "$(dirname "$0")/.."
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
app="$work/TypingFixture.app"
mkdir -p "$app/Contents/MacOS"
cat > "$app/Contents/Info.plist" <<PLIST
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>dev.apexdeck.typingfixture.$(uuidgen)</string>
<key>CFBundleExecutable</key><string>TypingFixture</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>LSUIElement</key><true/>
</dict></plist>
PLIST
swiftc Benchmarks/TypingFixture.swift -o "$app/Contents/MacOS/TypingFixture"
codesign --force --sign - "$app"
APEX_TYPING_FIXTURE="$app" swift test --filter TypingBenchmarkTests
