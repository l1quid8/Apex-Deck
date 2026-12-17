#!/bin/bash
# Build and run the fixture. Extra args pass through: --seed N, --delay MS.
set -euo pipefail
here="$(cd "$(dirname "$0")/.." && pwd)"
swift build --package-path "$here" >&2
exec "$(swift build --package-path "$here" --show-bin-path)/LiveFixture" "$@"
