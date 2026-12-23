#!/bin/zsh
# Run this checkout's supervised, fixture-only planner. Consent is per session.
set -eu
cd "${0:A:h:h}"
export PATH="$HOME/.cargo/bin:/opt/homebrew/bin:/usr/local/bin:$PATH"
exec node scripts/driver-dev.mjs --planner
