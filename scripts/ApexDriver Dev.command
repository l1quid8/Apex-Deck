#!/bin/zsh
# Start just the native companion from this checkout, including alongside an open Deck.
set -eu
cd "${0:A:h:h}"
export PATH="$HOME/.cargo/bin:/opt/homebrew/bin:/usr/local/bin:$PATH"
exec node scripts/driver-dev.mjs
