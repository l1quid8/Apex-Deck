#!/bin/zsh
# Launch the isolated, Developer ID signed, full-access ApexDriver Dev-HMR trio.
# Rebuilds and restarts idle whenever native source files are saved.
set -eu
cd "${0:A:h:h}"
export PATH="$HOME/.cargo/bin:/opt/homebrew/bin:/usr/local/bin:$PATH"
exec node scripts/driver-full-dev.mjs
