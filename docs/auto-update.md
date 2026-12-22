# Automatic updates (Mac)

Deck checks for a newer version shortly after it opens and every six hours,
downloads it in the background, and offers **Restart to update**. Restarting
installs it and reopens Deck by itself. After a one-time administrator install,
no password or Installer window is needed again.

## How one update goes

```
Deck (you)                      broker (root, already running)     update job (root, on demand)
──────────                      ──────────────────────────────     ────────────────────────────
read apex-deck-update.json
download Apex-Deck-X-arm64.pkg
  check size + SHA-256
  unpack, check the app is
  signed by this app's team
  and is version X
"X is ready"  [Restart] [Later]
Restart ─► update_install ────► only the pinned trusted UI may ask
                                writes one request file into
                                Apex Deck Upgrade/queue ──────────► launchd starts the job
quit                                                               copy + hash the package
                                                                   unpack (no package scripts run)
                                                                   app signed by the installed
                                                                     copy's team, newer, this CPU
                                                                   wait for Deck to close
                                                                   the same transaction a .pkg runs
                                                                   write last-update.json
reopened ◄───────────────────────────────────────────────────────── reopen Deck as you
"Updated to X" (or why not)
```

- **Feed**: `https://github.com/l1quid8/apex-deck/releases/latest/download/apex-deck-update.json`.
  It only decides what to download; the URL of the package is always this
  repository's `releases/download/v<version>/<name>`.
- **Trust**: root installs only an app signed by the Developer ID team that
  signed the protected copy already installed, with Apex Deck's identifier, a
  higher version, the right CPU and a supported macOS. The CDHashes it pins are
  read from that app, not from the feed or the package.
- **One transaction**: `scripts/upgrade.py` is both the `.pkg` postinstall and
  the update job, so backups, authority preservation, broker restart and
  rollback are the same code either way.
- **The broker runs nothing**: it checks the request's shape and the caller's
  pinned signature, then moves one file into a root-only queue. launchd's
  `QueueDirectories` starts `dev.apexdeck.update`. The request stays queued
  until the job finishes, which is how the broker refuses a second one.

Updates are off in development builds, smoke runs, a separate data folder
(`APEX_DECK_DATA_DIR`), ad hoc builds, and any copy other than the protected one.

## Where things are

| What | Where |
| --- | --- |
| Downloads | `~/Library/Caches/dev.apexdeck.desktop/updates/downloads/<version>/` |
| Last request | `~/Library/Application Support/dev.apexdeck.desktop/updates.json` |
| Queue, jobs, backups (root only) | `/Library/Application Support/Apex Deck Upgrade/{queue,jobs,backup-<id>}` |
| Result (readable by you) | `/Library/Application Support/Apex Deck Updates/last-update.json` |
| Job log | `/var/log/apex-deck-update.log` |
| Service | `/Library/LaunchDaemons/dev.apexdeck.update.plist` |

The job keeps the two newest backups it made and the five newest job folders.
Backups from administrator-run packages are never removed by it.

## When something goes wrong

- Refused before installing (wrong team, not newer, checksum, Deck didn't close
  within two minutes, Deck still open in another signed-in account): nothing
  changes, Deck reopens and says why. Another account's copy is not waited on,
  since it isn't quitting for this update.
- Other signed-in accounts with Deck closed: their background service is
  stopped for the install like yours, then started again on whichever copy is
  in place afterwards, since nobody there will reopen Deck to start it. Agents
  left running in that account stop. Each account's service is started on its
  own; one that won't start is named in the notice after reopening, which says
  it stays off until Deck is opened in that account. A background service that
  isn't one of these, such as a development build's, can't be stopped by the
  update, so it refuses until that is quit. An account that signs out while
  the update starts is skipped; one whose service won't stop refuses the
  update and is named.
- Failed during the transaction: it rolls back as a `.pkg` would, Deck reopens
  and says so.
- Rollback itself failed, or the Mac lost power mid-install:
  `install.lock` stays, Deck says the update "needs checking", and no further
  update installs until the retained evidence in `backup-<id>` is inspected.
  Other accounts' background services stay off too, and the notice names them.

## Turning it on: the one manual install

Copies from before this change can't update themselves: their broker doesn't
know the request and nothing set up the queue. Install the first version that
has this code once with its package (`release/Apex-Deck-upgrade.pkg`, admin
password in Installer). Its transaction installs the update service. Every
later version can then arrive through **Restart to update**.

## Publishing a version

1. Bump the version, refresh the phone bridge's own lockfile with
   `cargo metadata --format-version 1 --manifest-path crates/iroh-mobile/Cargo.toml > /dev/null`
   (it pins the workspace crates too, and CI tests it with `--locked`), commit,
   wait for the `daemon` workflow to pass, and build in the main folder:
   `npm run desktop:dmg` (Developer ID signed; the script refuses ad hoc).
2. `node scripts/release-update-manifest.mjs --notes "One line on what changed"`
   writes `release/v<version>-assets/Apex-Deck-<version>-arm64.pkg` and
   `apex-deck-update.json`, after checking the app inside matches the package.
3. Run the steps it prints, in order: create a **draft** release, upload both
   files, download them back and compare the checksums, then publish. Installed
   copies only see the feed once the release is published as latest.

## Windows

Windows reads its own feed, `apex-deck-update-windows.json`, because a shipped
Mac copy rejects its whole feed at the first entry that isn't a `.pkg`. Run
`node scripts/windows-update-manifest.mjs` after the signed build, then add the
versioned installer and the feed to the same draft release as the Mac files.

Deck downloads the installer, checks its size and checksum, then asks Windows
for its signature. It must be valid, come from the same publisher as the running
app, and carry the promised version. **Restart to update** checks that again and
starts the installer silently through a small script that outlives Deck. Windows
shows its usual permission prompt once; declining leaves everything as it was.
Accepting quits Deck, replaces it, and opens the new version. The script records
how the installer ended for the next launch, and reopens Deck if it failed.

A program running under the same account can swap the verified installer in the
moment before it starts, for example for an older signed one. Closing that gap
needs an update job with system rights, as on the Mac.

There is no privileged update job on Windows, so no new code runs with system
rights, and an update needs someone there to answer the prompt. The first version
with this updater is installed by hand.

## Not covered yet

- Silent updates on Windows. Linux VPS updates use the separate
  [systemd source-release updater](daemon-ubuntu.md#automatic-published-release-updates).
- Automatic resume after a power cut mid-install (it stops and asks for a
  look instead).
- `/usr/bin/python3` must be present, as it already must for the `.pkg`.

## Windows Nightly installer identity

The Windows packager must stamp the signed Nightly installer with
`ProductName = Apex Deck Nightly` and the manifest's semantic version as
`ProductVersion`. Encode the manifest's positive safe-integer `buildNumber`
in the numeric PE `FileVersion`, most significant 16-bit word first. For
example, build 42 is `0.0.0.42` and build 65578 is `0.0.1.42`. The updater
compares all four numeric parts after download and again before launch.

## Windows Nightly publishing

`.github/workflows/nightly-windows.yml` publishes Windows Nightly on its own,
through `scripts/nightly-windows-release.mjs`. It never touches Stable, the
macOS release, or the Linux release.

- **Commit.** It takes the newest full `daemon.yml` run on `main` whose shared and
  Windows jobs all passed, or a `sha` given by hand. Linux and macOS results
  don't count. The commit must be newer than the one on the Windows feed, so a
  higher build number never carries older code. To undo a bad Nightly, revert on
  `main`.
- **Build number.** It is the published Windows feed's `buildNumber` plus 1. If
  a `nightly-windows-*` release exists but the feed is missing, planning stops
  rather than restart at 1.
- **Where the installer lives.** The signed
  `Apex-Deck-Nightly_<YYYYMMDD>_<sha7>_x64-Setup.exe` goes on its own immutable
  prerelease, `nightly-windows-YYYYMMDD-<sha7>`. The Windows feed names that
  release as `assetTag`. Installed Windows Nightly downloads only from there
  and rejects a feed without it. The feed's `tag` is still the shared source
  tag `nightly-YYYYMMDD-<sha7>`.
- **Feed.** `apex-deck-nightly-update-windows.json` on the rolling `nightly`
  prerelease moves last. It moves only after the installer has been checked
  locally and again after downloading it back.
- **Signing.** Only the `sign` job can reach Azure. It runs in the
  `windows-nightly-signing` environment, which accepts deployments from `main`
  only. It checks the final Setup.exe's ProductName, ProductVersion,
  FileVersion build number and Tyler Caldwell signature, then runs the
  updater's own verifier before the feed is written.
- **Dry run.** `dry_run` plans, builds, signs and verifies, then prints the
  publish commands without running them.

## macOS Nightly publishing

`.github/workflows/nightly-macos.yml` publishes macOS Nightly on its own,
through `scripts/nightly-release.mjs`. It writes only
`apex-deck-nightly-update.json` on the rolling `nightly` prerelease and its own
`nightly-YYYYMMDD-<sha7>` release.

- **Runs only from `main`.** The plan job refuses any other ref.
- **Build number.** It is the published Mac feed's `buildNumber` plus 1, and
  never below 128. The Mac feed restarted at build 1 on 2026-12-11, while the
  hand-built Nightly already installed was build 127. The updater only offers a
  higher number, so the plan step passes `--min-build-number 128`. After the
  feed passes 128 the floor has no effect.
- **Signing.** Only `build-macos` can read the signing keys. It runs in the
  `macos-nightly-signing` environment, which accepts deployments from `main`
  only. That environment holds five secrets:
  - `MACOS_CERT_P12_BASE64`: the Developer ID Application certificate and its
    private key, exported from Keychain Access as a `.p12`, then base64.
  - `MACOS_CERT_PASSWORD`: the password chosen when exporting the `.p12`.
  - `APPLE_API_KEY_BASE64`: the App Store Connect API key (`AuthKey_*.p8`),
    base64.
  - `APPLE_API_KEY_ID` and `APPLE_API_ISSUER`: that key's ID and issuer ID.
- **Known gap.** Unlike Windows, the Mac build and signing share one job:
  electron-builder signs while it packages. Dependencies are installed before the
  keys are imported, but the Rust and Electron build steps after that run with
  the unlocked signing keychain and the notary key on disk. The environment limits
  *which commits* reach the keys, not what those commits' build code can do.
- **The update package.** The Mac updater checks the app inside the `.pkg`
  (team, app ID, version, build number), not the package's own signature, so
  the CI package is not installer-signed.
- **Dry run.** With no secrets, `dry_run` still plans and builds an unsigned,
  unnotarized copy and prints the publish commands without running them.
