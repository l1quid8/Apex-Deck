# LiveFixture

Standalone AppKit app used as the ground-truth target for ApexDriver Live checks (E01–E08, V04 bench). No network, no file writes; the only output is one JSON line per change on stdout.

Run: `scripts/run.sh [--seed N] [--delay MS]` (wraps the binary in an ad-hoc-signed `.build/LiveFixture.app`, bundle ID `test.apexdriver.livefixture`, because Live only binds windows whose owner has a bundle ID outside `dev.apexdeck.`)

- `--seed N` shuffles the order of the two inventory rows ("Blue adapter" / "Blue cable") deterministically.
- `--delay MS` delays the effect of the "Apply" button (counter increments after MS ms).

Window "Live Fixture" contains: inventory table (2 rows), outer scroll view holding a nested 50-item list, "Note" field (disabled until a row is selected), disabled "Archive" button next to a ~3 %-of-window region blinking at 2 Hz, "Warmth" slider 0…1, "Size" numeric field (clamped 8…72, AXMin/MaxValue published), "Apply" delayed button, and a status label mirroring the JSON.

Stdout line keys: `event, note, selected_row, size, warmth, delayed_count, row_order`.
