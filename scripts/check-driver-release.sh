#!/bin/bash
# What a shipped build trusts must not change because `npm run desktop:dev` exists.
# Builds the release variants on a Mac and proves that:
#   1. none of them holds the dev app's, dev backend's or Dev-HMR's names, and
#   2. asking a release build for the dev trust stops the build.
# The dev variants are the control: the same search does find the names there.
set -euo pipefail
cd "$(dirname "$0")/.."
base="${SWIFT_SCRATCH_BASE:-$(mktemp -d)}/driver-release"
mkdir -p "$base"
fail() { echo "FAIL: $*" >&2; exit 1; }
has() { LC_ALL=C grep -aqF -- "$2" "$1"; }

build() { # package, product, scratch name, flags...
  local package="$1" product="$2" scratch="$base/$3"; shift 3
  swift build -c release --package-path "$package" --scratch-path "$scratch" --product "$product" "$@" >"$scratch.log" 2>&1 ||
    { tail -40 "$scratch.log" >&2; return 1; }
}
preview=(-Xswiftc -DAPEXDRIVER_PREVIEW)
build apex-driver ApexDriverApp app "${preview[@]}" & app=$!
build computer-helper/spike SpikeApp helper "${preview[@]}" & helper=$!
build computer-helper/spike SpikeApp helper-dev "${preview[@]}" -Xswiftc -DAPEX_DEV_HMR & helper_dev=$!
wait $app || fail 'the release app did not build'
wait $helper || fail 'the release helper did not build'
wait $helper_dev || fail 'the dev helper did not build'

for name in dev.apexdeck.driver.dev apex-daemon-dev Dev-HMR 'Unified Computer Use Dev' 'ApexDriver Dev'; do
  if has "$base/app/release/ApexDriverApp" "$name"; then fail "the release app names $name"; fi
done
has "$base/app/release/ApexDriverApp" 'Unified Computer Use.app' || fail "the search can't find the release app's own helper"
for name in dev.apexdeck.driver.dev driver-dev; do
  if has "$base/helper/release/SpikeApp" "$name"; then fail "the release helper names $name"; fi
  has "$base/helper-dev/release/SpikeApp" "$name" || fail "the search can't find $name in the dev helper"
done

peer() { xcrun clang -c -fobjc-arc -DAPEXDRIVER_PREVIEW="$1" -DAPEXDRIVER_DEV="$2" crates/apex-provenance/native/peer.m -o "$3"; }
peer 0 0 "$base/peer-stable.o"
peer 1 0 "$base/peer-preview.o"
peer 1 1 "$base/peer-dev.o"
for object in stable preview; do
  if has "$base/peer-$object.o" '.dev"'; then fail "the $object daemon's peer check names a dev identity"; fi
done
has "$base/peer-dev.o" '.dev"' || fail "the search can't find the dev identities in the dev peer check"

if build apex-driver ApexDriverApp app-refused "${preview[@]}" -Xswiftc -DAPEX_DRIVER_DEV 2>/dev/null; then
  fail 'a release app accepted APEX_DRIVER_DEV'
fi
grep -q 'must never be built for release' "$base/app-refused.log" || fail "the release app failed for another reason: $(tail -5 "$base/app-refused.log")"
if cargo check --locked --release -p apex-provenance --features apexdriver-dev >"$base/cargo.log" 2>&1; then
  fail 'a release build accepted apexdriver-dev'
fi
grep -q 'must never be in a release build' "$base/cargo.log" || fail "the release build failed for another reason: $(tail -5 "$base/cargo.log")"
echo 'PASS: release builds hold none of the dev trust, and refuse it.'
