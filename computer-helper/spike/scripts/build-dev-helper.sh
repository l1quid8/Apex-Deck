#!/bin/bash
set -euo pipefail
dir="$(cd "$(dirname "$0")" && pwd)"
dest_root="${HOME}/Library/Application Support/Apex Unified Computer Use Dev"
dest="${dest_root}/Unified Computer Use Dev.app"
staging="$(mktemp -d "${TMPDIR:-/tmp}/apex-ucu-dev.XXXXXX")"
trap 'rm -rf "$staging"' EXIT

APEX_CHANNEL=dev "${dir}/build-spike.sh" "${staging}/Unified Computer Use Dev.app"

mkdir -p "$dest_root"
# Stop any running Dev helper so the freshly signed copy takes over on next connect.
pkill -f "${dest}/Contents/MacOS/SpikeApp" 2>/dev/null || true
rm -rf "${dest}.old"
if [[ -e "$dest" ]]; then
  mv "$dest" "${dest}.old"
fi
mv "${staging}/Unified Computer Use Dev.app" "$dest"
rm -rf "${dest}.old"
echo "Installed Dev helper: $dest"
