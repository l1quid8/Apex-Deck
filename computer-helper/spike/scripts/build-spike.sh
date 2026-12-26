#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."
if [[ $# -ne 1 || "$1" != /* || "$1" != *.app ]]; then
  echo 'Usage: build-spike.sh /absolute/output/Unified Computer Use.app' >&2
  exit 2
fi
bundle="$1"
channel="${APEX_CHANNEL:-stable}"
case "$channel" in
  stable)
    helper_id="dev.apexdeck.unified-computer-use"
    helper_name="Unified Computer Use"
    scratch_path=".build"
    swift_flags=()
    if [[ "${APEXDRIVER_PREVIEW:-0}" == 1 ]]; then
      swift_flags=(-Xswiftc -DAPEXDRIVER_PREVIEW)
    fi
    ;;
  nightly)
    helper_id="dev.apexdeck.unified-computer-use.nightly"
    helper_name="Unified Computer Use Nightly"
    scratch_path=".build-nightly"
    swift_flags=(-Xswiftc -DAPEX_NIGHTLY)
    ;;
  dev)
    helper_id="dev.apexdeck.unified-computer-use.dev"
    helper_name="Unified Computer Use Dev"
    scratch_path=".build-dev"
    # The dev helper always serves ApexDriver Dev (desktop/driverDev.mjs). Its identity,
    # folder and peers are the dev ones, so it never answers the installed ApexDriver.
    swift_flags=(-Xswiftc -DAPEX_DEV_HMR -Xswiftc -DAPEXDRIVER_PREVIEW)
    ;;
  *)
    echo "Invalid APEX_CHANNEL: $channel (expected stable, nightly, or dev)" >&2
    exit 1
    ;;
esac
identity="${APEX_DECK_SIGN_IDENTITY:-Developer ID Application: Tyler Caldwell (75N5HW62JH)}"
# Never installs, launches, replaces, or changes permissions on an existing app.
if [[ -e "$bundle" ]]; then echo 'Output already exists; choose a fresh build directory' >&2; exit 1; fi
swift build -c release --scratch-path "$scratch_path" ${swift_flags[@]+"${swift_flags[@]}"} --product SpikeApp
swift build -c release --scratch-path "$scratch_path" ${swift_flags[@]+"${swift_flags[@]}"} --product SpikeMCP
mkdir -p "$bundle/Contents/MacOS" "$bundle/Contents/Helpers" "$bundle/Contents/Resources"
if [[ "$channel" == "stable" ]]; then
  cp Resources/Info.plist "$bundle/Contents/Info.plist"
else
  cat > "$bundle/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict><key>CFBundleIdentifier</key><string>${helper_id}</string><key>CFBundleExecutable</key><string>SpikeApp</string><key>CFBundleName</key><string>${helper_name}</string><key>CFBundleDisplayName</key><string>${helper_name}</string><key>CFBundleVersion</key><string>1</string><key>CFBundleShortVersionString</key><string>1.0</string><key>LSUIElement</key><true/><key>NSHighResolutionCapable</key><true/></dict></plist>
PLIST
fi
cp ../../branding/macos/Assets.xcassets/ApexDeckMenuBar.imageset/ApexDeckMenuBar@1x.png "$bundle/Contents/Resources/MenuBarTemplate.png"
cp ../../branding/macos/Assets.xcassets/ApexDeckMenuBar.imageset/ApexDeckMenuBar@2x.png "$bundle/Contents/Resources/MenuBarTemplate@2x.png"
git rev-parse HEAD > "$bundle/Contents/Resources/source-commit.txt"
# What desktop:dev compares, to rebuild the dev helper only when its sources change.
if [[ "$channel" == "dev" && -n "${APEX_SOURCE_DIGEST:-}" ]]; then
  printf '%s\n' "$APEX_SOURCE_DIGEST" > "$bundle/Contents/Resources/source-digest.txt"
fi
cp "${scratch_path}/release/SpikeApp" "$bundle/Contents/MacOS/SpikeApp"
cp "${scratch_path}/release/SpikeMCP" "$bundle/Contents/Helpers/SpikeMCP"
sign_opts=(--force --options runtime)
if [[ "$identity" != "-" ]]; then
  sign_opts+=(--timestamp)
fi
codesign "${sign_opts[@]}" --identifier "${helper_id}.mcp" --sign "$identity" "$bundle/Contents/Helpers/SpikeMCP"
codesign "${sign_opts[@]}" --sign "$identity" "$bundle"
codesign --verify --deep --strict --verbose=2 "$bundle"
echo "$bundle"
