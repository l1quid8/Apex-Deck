#!/bin/bash
# Build the fixture, wrap it in a minimal .app bundle, and run it. Extra args pass through: --seed N, --delay MS.
# ApexDriver binds a window only when its owner has a bundle ID, and the bare SwiftPM binary has none.
# The bundle ID is outside `dev.apexdeck.`, which Live refuses as a target. Stdout still carries the JSON truth lines.
set -euo pipefail
here="$(cd "$(dirname "$0")/.." && pwd)"
swift build --package-path "$here" >&2
bin="$(swift build --package-path "$here" --show-bin-path)/LiveFixture"
app="$here/.build/LiveFixture.app"
bundle=test.apexdriver.livefixture
if [[ "${1:-}" == --check || "${1:-}" == --check-note ]]; then
  work="$(mktemp -d "${TMPDIR:-/tmp}/live-fixture.XXXXXX")"
  trap 'rm -rf "$work"' EXIT
  app="$work/LiveFixture.app"
  bundle="$bundle.$(uuidgen)"
fi
rm -rf "$app"
mkdir -p "$app/Contents/MacOS"
cp "$bin" "$app/Contents/MacOS/LiveFixture"
cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>$bundle</string>
<key>CFBundleName</key><string>Live Fixture</string>
<key>CFBundleExecutable</key><string>LiveFixture</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleVersion</key><string>1</string>
<key>LSMinimumSystemVersion</key><string>13.0</string>
</dict></plist>
PLIST
codesign --force --sign - "$app" >&2
if [[ "${1:-}" == --check || "${1:-}" == --check-note ]]; then
  filter=LiveFixtureTests
  if [[ "$1" == --check-note ]]; then filter=LiveFixtureTests.testNoteField; fi
  if [[ -n "${APEX_DRIVER_TEST_FILTER:-}" ]]; then filter="$APEX_DRIVER_TEST_FILTER"; fi
  APEX_DRIVER_TEST_FIXTURE="$app" swift test --package-path "$here/../../spike" \
    -Xswiftc -DAPEXDRIVER_PREVIEW --filter "$filter"
  exit
fi
exec "$app/Contents/MacOS/LiveFixture" "$@"
