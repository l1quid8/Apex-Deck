# ApexDriver in the dev build

`npm run desktop:dev` on a Mac shows the ApexDriver icon in the sidebar, where the installed Deck has it. It opens **ApexDriver Dev**: the real app, voice and models included, built from the checkout you started.

## Run it

1. In the dev checkout, run `npm run desktop:dev` and leave `APEX_DECK_DATA_DIR` unset.
2. Wait for `[ApexDriver Dev] Ready. Open it from the sidebar.` in the terminal. The first build takes a few minutes. Later starts reuse it.
3. Click the ApexDriver icon at the bottom of the sidebar. If Deck asks to restart the dev backend, the running one is older than your code. Agents working in the dev build stop when you agree.
4. Look for the ApexDriver icon with **Dev** beside it in the menu bar. The first time, choose **Turn On Preview**, **Allow model decisions** and **Allow supervised clicks…** in its menu, then pick a voice under **Voice**.
5. Pick your agent under **Driver** or **Model**. The list comes from the agents in the dev build, so add yours there first if it's missing, then run **Test a model…** once.

Building needs the `Developer ID Application` certificate in the login Keychain, the same as `npm run computer:dev:build`. macOS keeps permissions by that signature, so they survive rebuilds. `APEX_DECK_SIGN_IDENTITY` names another certificate of the same team.

## Permissions

macOS asks for these separately from the installed apps. Only the person at the Mac can grant them.

| App | Permission | For |
| --- | --- | --- |
| Unified Computer Use Dev | Accessibility | Reading windows, clicking and typing |
| Unified Computer Use Dev | Input Monitoring | Noticing when you take over, Esc Esc, ⌘↵ |
| Unified Computer Use Dev | Screen & System Audio Recording | Seeing the window it works in |
| ApexDriver Dev | Microphone, Speech Recognition | Voice, once you turn it on |
| ApexDriver Dev | Screen & System Audio Recording | **Live screen + mic** only |

If the helper already had these for computer use in the dev build, it keeps them.

## Saving code

- **Swift in `apex-driver/`:** the app is rebuilt and replaced. If it was running, it comes back in the menu bar and any session has ended.
- **Swift in `computer-helper/spike/`:** the dev helper is rebuilt and starts again with the next session.
- **Rust:** the backend is rebuilt but keeps running, so agents aren't cut off. The next click on the sidebar icon offers to switch to the new one.
- A build that fails leaves the last good version in place. The error is in the terminal, and the next save tries again.

## Beside the installed ApexDriver

| | Installed | Dev |
| --- | --- | --- |
| App | `/Applications/ApexDriver.app` | `<checkout>/target/driver-dev/ApexDriver Dev.app` |
| Bundle ID | `dev.apexdeck.driver` | `dev.apexdeck.driver.dev` |
| Backend | the protected daemon | `<checkout>/target/debug/apex-daemon-dev` |
| Data | `dev.apexdeck.app` | `Apex Deck Test Data/Dev-HMR` |
| Helper | Unified Computer Use | Unified Computer Use Dev |
| Default shortcut (off until you turn it on) | ⌥Space | ⌃⌥Space |

Settings, tested models and activity logs are separate. API keys come from the same Keychain items. Both apps can be open, but run one session at a time: each has its own helper, and neither knows the other is acting.

What needs your approval is the same code in both.

## What a release build trusts

The dev peers are compiled in, never chosen by a setting, an environment variable or a file:

- Cargo's `apexdriver-dev` swaps the daemon's peer check for the dev pair. `apex-provenance/build.rs` and `dev-hmr` stop any release build that asks for it.
- Swift's `APEX_DRIVER_DEV` swaps the app's peers. A build without `DEBUG` stops with an error.
- The helper's existing dev channel (`APEX_CHANNEL=dev`) now includes ApexDriver. Stable takes Stop only from the installed app, and Nightly has no ApexDriver.
- `desktop/driverDev.mjs` is left out of the packaged app.

`scripts/check-driver-release.sh` builds the release variants, searches them for the dev names and checks both refusals. The Mac checks run it.

The dev ends still require the Developer ID signature of the app and the helper. The dev daemon has none, because Cargo makes a new binary on every build, so the app knows it by its user and its exact path, and the helper by its path, as it already did for computer use in the dev build. Another program running as you could replace that file. That is why this trust exists only in builds made on your own Mac.
