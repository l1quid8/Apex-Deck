#!/bin/bash
# PR 0 baseline runner (cases B02/B03): builds a throwaway fixture app and runs
# BaselineBenchmarkTests against it. See computer-helper/bench/baseline/SCHEMA.md.
#
# It only ever targets its own temporary, ad-hoc-signed fixture window, never an
# existing app. It requests no permissions; if one is missing, trials report
# `blocked` instead of prompting.
#
# Usual commands (from computer-helper/spike):
#   scripts/benchmark-baseline.sh                          # b02, 10 trials, fixed seeds
#   scripts/benchmark-baseline.sh --arm b03_delay --trials 30 --out /tmp/baseline.jsonl
#   scripts/benchmark-baseline.sh --fixture-only           # signed-path run: print fixture path
#   APEX_BASELINE_ALLOW_FOREGROUND=1 scripts/benchmark-baseline.sh --foreground
set -euo pipefail

usage() {
  cat <<'USAGE'
Usage: scripts/benchmark-baseline.sh [options]
  --arm b02|b03_delay|b03_nochange|b03_blink   baseline arm (default b02)
  --trials N                                   trial count, 1 to 300 (default 10)
  --seeds fixed|random                         seeds 1..N or random (default fixed)
  --foreground                                 deliver in the foreground; moves the real
                                               pointer, needs APEX_BASELINE_ALLOW_FOREGROUND=1
  --out FILE                                   append result lines to FILE
  --fixture-only                               build the fixture, print its path, keep it, exit
  --help                                       show this help
USAGE
}

arm=b02
trials=10
seeds=fixed
foreground=0
out=""
fixture_only=0

need_value() {
  if [ $# -lt 2 ]; then
    echo "benchmark-baseline: $1 needs a value" >&2
    exit 2
  fi
}

while [ $# -gt 0 ]; do
  case "$1" in
    --arm) need_value "$@"; arm=$2; shift 2 ;;
    --trials) need_value "$@"; trials=$2; shift 2 ;;
    --seeds) need_value "$@"; seeds=$2; shift 2 ;;
    --foreground) foreground=1; shift ;;
    --out) need_value "$@"; out=$2; shift 2 ;;
    --fixture-only) fixture_only=1; shift ;;
    -h|--help) usage; exit 0 ;;
    *) echo "benchmark-baseline: unknown option $1" >&2; usage >&2; exit 2 ;;
  esac
done

case "$arm" in
  b02|b03_delay|b03_nochange|b03_blink) ;;
  *) echo "benchmark-baseline: --arm must be b02, b03_delay, b03_nochange or b03_blink" >&2; exit 2 ;;
esac
if ! [[ "$trials" =~ ^[0-9]+$ ]] || [ "$trials" -lt 1 ] || [ "$trials" -gt 300 ]; then
  echo "benchmark-baseline: --trials must be a whole number from 1 to 300" >&2
  exit 2
fi
case "$seeds" in
  fixed|random) ;;
  *) echo "benchmark-baseline: --seeds must be fixed or random" >&2; exit 2 ;;
esac
if [ "$foreground" = 1 ] && [ "${APEX_BASELINE_ALLOW_FOREGROUND:-}" != 1 ]; then
  echo "benchmark-baseline: --foreground moves your real pointer; set APEX_BASELINE_ALLOW_FOREGROUND=1 to allow it" >&2
  exit 2
fi

# Resolve --out against the caller's folder before moving to the package root.
if [ -n "$out" ] && [ "${out#/}" = "$out" ]; then
  out="$PWD/$out"
fi

cd "$(dirname "$0")/.."
work=$(mktemp -d)
trap 'if [ "$fixture_only" != 1 ]; then rm -rf "$work"; fi' EXIT

app="$work/BaselineFixture.app"
mkdir -p "$app/Contents/MacOS"
cat > "$app/Contents/Info.plist" <<PLIST
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>dev.apexdeck.baselinefixture.$(uuidgen)</string>
<key>CFBundleExecutable</key><string>BaselineFixture</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>LSUIElement</key><true/>
</dict></plist>
PLIST
swiftc -parse-as-library Benchmarks/BaselineFixture.swift Benchmarks/BaselineFixtureEvents.swift \
  -o "$app/Contents/MacOS/BaselineFixture"
codesign --force --sign - "$app"

if [ "$fixture_only" = 1 ]; then
  echo "$app"
  echo "Fixture kept. Remove it when done: rm -rf '$work'" >&2
  exit 0
fi

if [ "$foreground" = 1 ]; then mode=foreground; else mode=background; fi
echo "Baseline: arm=$arm trials=$trials seeds=$seeds delivery=$mode"

export APEX_BASELINE_FIXTURE="$app"
export APEX_BASELINE_ARM="$arm"
export APEX_BASELINE_TRIALS="$trials"
export APEX_BASELINE_SEEDS="$seeds"
if [ "$foreground" = 1 ]; then
  export APEX_BASELINE_FOREGROUND=1
else
  unset APEX_BASELINE_FOREGROUND
fi
if [ -n "$out" ]; then
  export APEX_BASELINE_OUT="$out"
else
  unset APEX_BASELINE_OUT
fi

status=0
swift test --filter BaselineBenchmarkTests || status=$?

if [ -n "$out" ]; then
  echo "Results: $out"
  echo "Summarize: node computer-helper/bench/baseline/summarize.mjs '$out'"
fi
exit "$status"
