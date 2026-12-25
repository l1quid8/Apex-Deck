#!/bin/bash
# Scratch only: the real broker, run as root, asked by an 80 MB signed stand-in for the daemon.
set -euo pipefail
export BENCH_PAD="$RUNNER_TEMP/pad"; [ -f "$BENCH_PAD" ] || head -c 80000000 /dev/urandom > "$BENCH_PAD"
perl -0pi -e 's/anchor apple generic and \{identity\}/{identity}/; s/if macos_service::startup\(\)\? \{/if false {/' crates/apex-provenance/src/main_unix.rs
grep -n '{identity}cdhash' crates/apex-provenance/src/main_unix.rs
cargo build --release --locked -p apex-provenance --bin apex-provenance --example bench_client
ROOT="/Library/Application Support/Apex Deck Provenance"
sudo pkill -f 'Provenance/apex-provenance' || true
sudo rm -rf "$ROOT"; sudo mkdir -p "$ROOT/bin"; ls -ld /Library "/Library/Application Support" "$ROOT"
sudo chmod go-w /Library "/Library/Application Support"
sudo cp target/release/apex-provenance "$ROOT/apex-provenance"
sudo cp target/release/examples/bench_client "$ROOT/bin/apex-daemon"
sudo codesign --force --sign - --options runtime "$ROOT/bin/apex-daemon"
HASH=$(sudo codesign -d --verbose=4 "$ROOT/bin/apex-daemon" 2>&1 | awk -F= '/^CDHash=/{print $2; exit}')
D=$(printf 'd%.0s' {1..40})
echo "{\"uiCdhash\":\"$D\",\"daemonCdhash\":\"$HASH\",\"cliCdhash\":\"$D\",\"cliStandaloneCdhash\":\"$D\",\"daemonStandaloneCdhash\":\"$D\"}" | sudo tee "$ROOT/config.json" >/dev/null
sudo chown -R root:wheel "$ROOT"; sudo chmod -R go-w "$ROOT"
sudo "$ROOT/apex-provenance" & sleep 3
PID=$(pgrep -f 'Provenance/apex-provenance' | while read p; do [ "$(ps -o comm= -p $p)" = sudo ] || echo $p; done | tail -1)
ls -l "$ROOT/bin/apex-daemon"; ps -o pid,comm -p "$PID"
"$ROOT/bin/apex-daemon" "$PID"
if [ "${1:-}" = tamper ]; then
  sudo cp "$ROOT/bin/apex-daemon" "$RUNNER_TEMP/copy"
  "$ROOT/bin/apex-daemon" "$PID" & C=$!; sleep 4
  echo "BENCH swapping the daemon file while it runs"
  sudo rm "$ROOT/bin/apex-daemon"; sudo cp /bin/ls "$ROOT/bin/apex-daemon"
  wait $C 2>&1 && echo "BENCH NOT REFUSED" || echo "BENCH refused after the swap"
fi
sudo kill "$PID"; sleep 1
git checkout -- crates/apex-provenance/src/main_unix.rs
