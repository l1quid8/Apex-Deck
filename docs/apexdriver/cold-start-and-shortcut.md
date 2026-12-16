# ApexDriver: cold start and the Option+Space shortcut

PR 0 investigation, read-only. Written for Wiseup2Riseup on 2026-12-16.
Nothing here was started, stopped, installed or changed. Every `path:line` below was read on branch
`feat/apexdriver-pr0-baseline`. Items marked **unverified** were not observed directly.

## Headline answers

- **Can the daemon run with no Deck window today?** Yes, on the installed (packaged) Mac app. The daemon is a
  per-user LaunchAgent (`dev.apexdeck.daemon`) with `RunAtLoad` and `KeepAlive`. It starts at login and keeps
  running after Deck quits. On this Mac it is running now as a child of launchd, not of Deck. What does **not**
  work without Deck today is computer use itself: the helper is only launched and admitted for a Deck thread turn.
- **Is Option+Space free on this Mac?** Probably, but not proven. No macOS shortcut uses it. No preference found
  on this Mac claims it. The installed ChatGPT app has no stored launcher shortcut, so its default is assumed,
  not confirmed. Claude desktop's Quick Entry shortcut is not stored either, so its default is also assumed.
  Only a live registration test (PR 1, V03) can prove it.

---

# Part A: cold start

## A1. Today's cold start, step by step

### Installed (packaged) app

1. **Login.** launchd loads `~/Library/LaunchAgents/dev.apexdeck.daemon.plist`. The plist Deck writes has
   `RunAtLoad` true and `KeepAlive { SuccessfulExit = false }`, `ThrottleInterval` 10
   (`desktop/launchAgent.mjs:48-83`). launchd restarts the daemon only when it exits with an error
   (`desktop/launchAgent.mjs:4`, `:69-73`). A clean exit (code 0) is not restarted.
2. **What it runs.** `apex-daemon serve` with no `--data-dir` (`desktop/launchAgent.mjs:49`). On this Mac the
   plist points at the protected copy under `/Library/Application Support/Apex Deck Provenance/TrustedUI/Apex
   Deck.app/Contents/Resources/bin/apex-daemon` (the `TRUSTED_APP` of `desktop/trustedInstall.mjs:23`, `:27`).
   The plist also carries `APEX_DAEMON_BUILD` (size and change time of the binary,
   `desktop/launchAgent.mjs:38-45`) so an updated app reloads the agent.
3. **Data folder and socket.** With no `--data-dir`, the daemon uses `~/Library/Application Support/<APP_ID>`
   (`crates/apex-daemon/src/paths.rs:32-50`, `:56-60`). Stable `APP_ID` is `dev.apexdeck.app`
   (`desktop/channels.json`, `stable.APP_ID`). The socket is `<data folder>/daemon.sock`
   (`crates/apex-daemon/src/ipc.rs:32-47`, `crates/apex-daemon/src/serve.rs:21`). It is created mode 0600
   (`ipc.rs:63-67`) and every accepted peer must have the same user id (`ipc.rs:72-84`).
4. **Deck opens.** `desktop/main.mjs:106-110` picks "agent mode" when `usesLaunchAgent` is true: Mac, packaged,
   and no `APEX_DECK_DATA_DIR` (`desktop/launchAgent.mjs:24`). `ensureLocal` (`desktop/main.mjs:195-211`) calls
   `startAgent` (`desktop/main.mjs:128-177`).
5. **Install or attach.** `startAgentDaemon` (`desktop/launchAgent.mjs:187-215`) checks launchd state. If a
   daemon that launchd did not start already answers, Deck attaches to it ("foreign"). Otherwise it writes the
   plist and bootstraps it (`installAgent`, `desktop/launchAgent.mjs:138-162`), then waits up to 15 s (120 s if
   launchd reports it still running) until the socket answers and `daemon.json` names launchd's pid. An agent
   that runs the protected daemon is never replaced by one that runs another daemon
   (`desktop/launchAgent.mjs:142`).
6. **Deck quits.** Only a daemon Deck itself owns is stopped; "a daemon it found, or the LaunchAgent, goes on"
   (`desktop/main.mjs:817-818`).
7. **Helper: not started at login.** `Unified Computer Use.app` has `LSUIElement` true
   (`computer-helper/spike/Resources/Info.plist:3`) and runs as an accessory app
   (`computer-helper/spike/Sources/SpikeApp/main.swift:6`). No login item or LaunchAgent for it exists in the
   code (searched for `SMAppService`, login items: none). It is started on demand by:
   - the daemon at the start of a computer-use turn: connect to the helper socket, and if that fails run
     `/usr/bin/open <helper bundle>` and poll for up to 8 s (`crates/apex-host/src/computer.rs:633-649`,
     `launch` at `:505-520`);
   - the daemon for Settings setup: `open ... --args --setup` (`computer.rs:858-867`);
   - the relay `SpikeMCP`, if it finds no helper socket, through `NSWorkspace.openApplication` with a 6 s wait
     (`computer-helper/spike/Sources/SpikeMCP/main.swift:10-19`).
8. **Which helper.** The daemon only uses the helper nested in its own app bundle,
   `Contents/Resources/Unified Computer Use.app`, with no environment override
   (`computer.rs:341-358`). It checks that bundle's signature (identifier and team) with `codesign --verify
   --strict --deep` before use, cached by a file fingerprint (`computer.rs:409-440`, requirement at `:418`).
9. **Helper socket.** `~/Library/Application Support/<helper folder>/control.sock`, folder 0700, socket 0600
   (`computer-helper/spike/Sources/SpikeCore/Core.swift:231-239`;
   `computer-helper/spike/Sources/SpikeApp/Server.swift:117-131`). Stable helper folder is
   `Apex Unified Computer Use` (`Core.swift:27-50`). The daemon computes the same path
   (`computer.rs:441-448`).
10. **How the helper authenticates the daemon.** On every accepted connection the helper calls
    `TurnRegistry.authenticatedDaemon` (`Server.swift:142`; `TurnRegistry.swift:244-269`). In release builds
    the peer must: be found by its audit token, pass a signing requirement for identifier `apex-daemon` with the
    Apex team (`TurnRegistry.swift:200-205`), be running `serve` and not `--stdio`, `--codex-hook` or `--attach`
    (`TurnRegistry.swift:237-243`), and have the same code hash as the `bin/apex-daemon` shipped in the same
    signed Deck bundle as the helper (`TurnRegistry.swift:209-235`; comment at `:216`: "Standalone helper copies
    have no control authority"). Only an authenticated daemon may `unified/register-turn`, `unified/setup`,
    `unified/set-app-prompts` and similar (`Server.swift:162-217`).
11. **Turn.** The daemon makes a random 32-byte turn token (`computer.rs:582-587`), registers it with
    thread id, participant id and access (`computer.rs:550-566`, `:662`), and gives the agent the relay path
    plus the token (`computer.rs:673-678`). The relay binds with `unified/bind-turn` from environment variables
    (`SpikeMCP/main.swift:26-32`). A turn only starts for a Work room or assistant conversation with UCU
    enabled (`computer.rs:617-626`).

On this Mac, now (read-only `launchctl print`, `ps`):

| Item | State |
| --- | --- |
| `dev.apexdeck.daemon` (Stable) | running, parent launchd, runs = 1, never exited |
| `dev.apexdeck.daemon.nightly` | running, parent launchd, runs = 1, never exited |
| Both plists | `RunAtLoad` true, `KeepAlive { SuccessfulExit = false }`, `ProgramArguments` = protected copy + `serve` |
| Helper (Stable, inside the protected Deck bundle) | running, parent launchd (started by `open`) |
| Deck renderer | running (so "no window open" was not observed directly, **unverified**) |
| `dev.apexdeck.desktop-hmr` | loaded, not running; it runs a preview HMR server under `~/Library/Application Support/ApexDeckPreviews`, not the daemon |
| `/Library/LaunchAgents/` | no Apex entries |

### Development build (`npm run desktop:dev`)

- `desktop/dev.mjs:25-49`: with `APEX_DECK_DATA_DIR` set (the AGENTS.md command sets it to the installed app's
  own data folder) the dev Electron attaches to that folder. Without it, dev uses a separate Dev-HMR store and
  the debug `apex-daemon-dev` binary (`dev.mjs:42-44`).
- Any `APEX_DECK_DATA_DIR` turns agent mode off (`desktop/launchAgent.mjs:24`), so dev never installs a
  LaunchAgent. It uses `localDaemon` (`desktop/sidecar.mjs:100-158`): attach if the socket answers, else spawn
  `apex-daemon serve` detached, so it also outlives the window (`sidecar.mjs:113-122`).
- A dev build refuses to start its own daemon on the installed app's data folder
  (`sidecar.mjs:105-111`). So with the AGENTS.md command, if the installed daemon is down, dev Deck fails with a
  message instead of starting one.
- Dev daemon binary is `target/debug/apex-daemon` unless `APEX_DAEMON_BIN` is set (`sidecar.mjs:13-18`).
- Helper in dev: only with the `dev-computer-use` feature, from
  `~/Library/Application Support/Apex Unified Computer Use Dev/Unified Computer Use Dev.app`
  (`computer.rs:359-368`). A Dev-HMR helper trusts a locally built daemon by path suffix
  `target/debug|release/apex-daemon(-dev)` instead of by signature (`TurnRegistry.swift:248-252`,
  `Core.swift` `DevDaemon`).

### What a client needs to connect to the daemon

- The socket path. Either run `apex-daemon endpoint` from the installed bundle (`sidecar.mjs:55-62`) or compute
  `~/Library/Application Support/dev.apexdeck.app/daemon.sock` (Nightly uses its own `APP_ID`).
- **No token** on the local socket. Trust is `Local`: "whoever can reach them is the user"
  (`crates/apex-daemon/src/protocol.rs:281-289`). The token is only for the WebSocket (`protocol.rs:1294-1299`).
- First frame `{"id":0,"cmd":"hello","args":{"protocol":1}}` (`protocol.rs:1283-1291`; `PROTOCOL` = 1 at
  `:36`). Optional `client_capabilities` is informational only (`protocol.rs:1302-1307`).
- The reply is `Welcome` (`protocol.rs:51-82`): `host_id`, `boot_id`, `protocol`, `version`, `build_commit`,
  `build_dirty`, `capabilities` (static list at `protocol.rs:44`, plus runtime extras at `:536-544`).
- `computer_status` is an open command (`crates/apex-host/src/command.rs:546`, `:1056`).

## A2. What ApexDriver.app needs

| Dependency | Exists today? | Gap |
| --- | --- | --- |
| Daemon running with Deck closed | Yes, packaged Mac: LaunchAgent with `RunAtLoad` and `KeepAlive` on failure | Not running if the person never opened an installed Deck (no plist yet), after a clean exit (code 0), or after Deck removed the agent on a failed start (`launchAgent.mjs:209`). ApexDriver must detect this and guide, not repair. |
| Way to find the socket | Yes: fixed path or `apex-daemon endpoint` | Stable vs Nightly vs dev data folders differ. ApexDriver must pick the channel that matches the helper it will use. |
| Client authentication to the daemon | Only same-user socket access (`ipc.rs:72-84`) | Spec §292 asks to authenticate the standalone app. Today any same-user process is "Local". PR 1 decides whether that is enough for v1 or the daemon checks ApexDriver's signature. |
| Helper start without Deck | Yes in code: the daemon `open`s it on demand (`computer.rs:637`) | Only reached from a thread turn or Settings setup. No path starts it for a thread-free session. |
| Helper admission without a thread | **No.** `TurnHook::start_diagnosed` returns nothing unless the turn belongs to a Work room or assistant conversation with UCU on (`computer.rs:617-626`); registration requires `threadId` and `participantId` (`computer.rs:557-558`) | PR 1 must add a separate, thread-free session purpose (spec Rev 02, §292 "Reservation"). Not designed here. |
| ApexDriver talking to the helper directly | **No, by design.** Only the daemon shipped beside the helper passes `authenticatedDaemon` (`TurnRegistry.swift:214-235`) | ApexDriver must go through the daemon for every control call. Do not weaken this. |
| No Deck renderer | Daemon and helper do not need it (both parented by launchd on this Mac) | The renderer-free path is inferred from code and process tree; a run with Deck fully quit is **unverified**. |
| Version information | Daemon reports `version` and `build_commit` in `Welcome` | Helper reports `CFBundleVersion` 1 / `1.0` always (`Resources/Info.plist:3`), so skew cannot be read from its version. |

## A3. What PR 1 must prove about cold start (V01, V03)

V01: start from menu, Dock and shortcut with no Deck UI; missing runtime gives recovery guidance.
V03: warm reveal and minimize under 150 ms; cold launch reported separately.

- [ ] **V01a** With Deck fully quit (no Electron process), ApexDriver opens the HUD and reaches the daemon
      `Welcome`. Record that no Deck process was running before and after.
- [ ] **V01b** No room, thread, participant or message is created in the daemon by opening the HUD.
- [ ] **V01c** Helper not running: the first action path starts it through the daemon (not by ApexDriver
      calling `open` itself) and the helper accepts only the daemon. Time this as part of cold, not warm.
- [ ] **V01d** Daemon absent (socket does not answer): the HUD shows recovery guidance in plain words (for example
      "Open Apex Deck once to start its background service"). ApexDriver does not write, bootstrap, kickstart
      or remove the LaunchAgent. Test on a throwaway machine or account only.
- [ ] **V01e** Helper missing or its signature fails: guidance matches the existing notice wording
      (`computer.rs:532-543`), no retry loop.
- [ ] **V01f** Wrong channel: a Nightly-only Mac, or a Stable daemon with a Nightly helper, is refused with
      guidance, never cross-wired.
- [ ] **V03a** Measure separately and label: (1) cold app launch to HUD visible; (2) cold daemon connect to
      `Welcome`; (3) cold helper start to first helper reply; (4) warm reveal; (5) warm minimize. Only (4) and
      (5) carry the 150 ms target.
- [ ] **V03b** Repeat (4) and (5) from "resident" (menu bar listener running) and from "quit" (shortcut not
      available; Dock or Deck launcher only, per spec line 380).
- [ ] **V03c** Cold numbers are reported once per boot state (after login, after Deck update), never averaged
      into warm numbers.

## A4. Risks

- **Service restart kills agents.** Agents run as children of the Mac `apex-daemon`. Anything ApexDriver does
  that reloads or restarts the LaunchAgent (for example an "auto repair") ends every running agent in Deck.
  ApexDriver must never touch the LaunchAgent.
- **Clean exit is not restarted.** `KeepAlive { SuccessfulExit = false }` only restarts on failure. A daemon
  that exits 0 stays down until the next login or the next Deck launch.
- **Deck may remove the agent.** On a failed start Deck removes a non-protected agent
  (`launchAgent.mjs:209`, `main.mjs:164-172`). After that, no daemon at login until Deck runs again.
- **Version skew, app vs daemon.** ApexDriver ships on its own schedule; the daemon updates with Deck. Gate on
  `Welcome.capabilities` names, not on version numbers (`protocol.rs:38-43`).
- **Version skew, daemon vs helper.** A helper that kept running across a Deck update re-reads the daemon hash
  (`TurnRegistry.swift:207-213`), but the existing notice still tells people to sign out and back in when
  registration fails after an update (`computer.rs:539`). ApexDriver inherits this.
- **Two channels at once.** Stable and Nightly daemons both run on this Mac, each with its own helper folder.
  Connecting to one daemon and expecting the other's helper fails closed; the HUD must say which one it uses.
- **Helper restart mid-turn.** The helper is not supervised (started by `open`, no KeepAlive). If it dies, the
  next call relaunches it, with cold latency and fresh grants state. **Unverified** for ApexDriver sessions.
- **Same-user trust.** The daemon socket admits any same-user process. A thread-free ApexDriver session purpose
  widens what such a process can ask for; PR 1 review should treat that as a permission change.
- **Dev data sharing.** The AGENTS.md dev command attaches dev Deck to the installed data folder. Tests of
  ApexDriver against "the daemon" in dev will touch real data unless a separate data folder is used.

---

# Part B: the Option+Space shortcut

## B1. Findings

Modifier values below are standard: Control 262144, Option 524288, Command 1048576; key code 49 is Space.

| Claimant | Shortcut | Enabled | Evidence | Confidence |
| --- | --- | --- | --- | --- |
| Apex Deck (Electron) | none | n/a | No `globalShortcut` under `desktop/` or `src/` | High |
| UCU helper | none (listen-only event tap, does not consume keys) | n/a | `computer-helper/spike/Sources/SpikeApp/Input.swift:98-99` (`.listenOnly`) | High |
| macOS: input sources, previous (60) | Control+Space | **Off** | `symbolichotkeys` 60: `enabled = 0`, params `(32, 49, 262144)` | High |
| macOS: input sources, next (61) | Control+Option+Space | **Off** | 61: `enabled = 0`, params `(32, 49, 786432)` | High |
| macOS: Spotlight (64) | Command+Space | On (system default) | 64 absent from the user's overrides, so the default applies. Default assumed, not confirmed | Medium |
| macOS: Finder search (65) | Command+Option+Space | On (system default) | 65 absent; default assumed, not confirmed | Medium |
| macOS: any entry with Option+Space | none | n/a | No user override uses Option alone with Space | High for overrides; system defaults not listed by `defaults` |
| ChatGPT app (installed, bundle id `com.openai.codex`) | Launcher shortcut: nothing stored | unknown | Its preference domain has no shortcut or launcher key. Older ChatGPT default was Option+Space. Default assumed, not confirmed | Low |
| Older ChatGPT helper prefs (`ChatGPTHelper`, last written Aug 2) | `toggleLauncher`, `toggleAttachedLauncher` | **Off** (both stored as false) | `KeyboardShortcuts_*` keys = false, meaning the shortcut was removed | Medium (left over from an older install) |
| OpenAI Skydive launcher (inside ChatGPT.app; helper running) | Control+Space | Set; listener state unknown | `com.openai.Tinysky` `skydive.launcherShortcut` = key Space, code 49, modifiers 262144 | High that it is set; **unverified** that it is registered right now |
| `com.openai.chat` (old ChatGPT domain) | n/a | n/a | Domain not present | High |
| Claude desktop (`/Applications/Claude.app`) | Quick Entry: nothing stored | unknown | No shortcut key in its preference plist or `config.json`; only a Quick Entry banner flag. Default assumed, not confirmed | Low |
| Raycast | not installed | n/a | No app, no `com.raycast.macos` domain | High |
| Alfred | not installed | n/a | No Alfred 4/5 app, no domain | High |

Not checked: every other running app. Carbon hotkey registrations of other processes cannot be listed from
preferences; only a live registration attempt shows them.

## B2. The conflict that matters on this Mac

- **Option+Space:** no confirmed claimant. The two candidates are ChatGPT's launcher and Claude desktop's Quick
  Entry, both with unknown defaults because neither stores a value. If either is active with Option+Space,
  whichever app registered first or last gets the key (see B3), and ApexDriver may silently never fire.
- **Control+Space:** claimed by OpenAI's Skydive launcher, while the macOS input-source shortcut is off. This
  is the natural real-world fixture for V03's "force a conflict" step.
- **Command+Space:** Spotlight (default). Never offer it.

## B3. How a conflict shows up technically

- **Carbon `RegisterEventHotKey`.** No permission prompt needed. Registration of a combo already held by
  another process with the exclusive option fails with `eventHotKeyExistsErr` (-9878). Without the exclusive
  option, registration can succeed while another app also holds the combo, and only one of them receives it.
  A combo held by a system symbolic hotkey (Spotlight) can register successfully and then never fire.
  These behaviours are from Apple's Carbon headers and common practice; **unverified** on macOS 27 on this Mac.
- **Event tap.** An active (not listen-only) session tap can see and swallow the key before others. It needs
  Accessibility or Input Monitoring permission and can be disabled by timeout. Do not use it for the shortcut:
  it would add a permission and could steal keys from other apps.
- **Nothing claims it.** On a US layout Option+Space types a non-breaking space (U+00A0) into the focused text
  field. So a failed or silent registration is visible as an invisible character in someone's document.
  Other layouts: **unverified**.
- **Takeover interplay.** The helper's listen-only tap sees the shortcut keypress as physical input. During
  active driving, the exact reserved shortcut must be classified as a HUD gesture, not takeover (spec §09).

## B4. Recommendation: first-run behaviour

1. Explain first: a global shortcut needs a small resident listener (spec line 380). Ask before turning it on.
2. Register Option+Space with the exclusive option. Treat any error as "taken".
3. Self-test without typing into other apps: after registration, ask the person to press it once while the
   HUD's own field is focused. If the handler does not fire within a few seconds, treat it as taken (catches
   the silent case where another app or the system wins).
4. If taken, say so plainly ("Option+Space is used by another app on this Mac") and offer two or three
   alternatives that were checked the same way (for example Control+Option+Space is off in macOS here, but
   must still pass the live check). Let the person record their own.
5. Never change system shortcuts or another app's settings, never suggest scripts that do, and never read
   other apps' preferences at run time.
6. Keep Dock, menu bar and the Deck launcher working whatever the shortcut state is.
7. Store the chosen shortcut in ApexDriver's own settings only, and re-check it at each launch.

## B5. Test list for V03 (shortcut part)

- [ ] Register Option+Space on a clean test account: fires, reveals the HUD, second press minimizes the same
      HUD, no duplicate session.
- [ ] Force a conflict with a fixture app that registers Option+Space first (exclusive): ApexDriver reports
      "taken", offers alternatives, changes nothing outside itself.
- [ ] Force a conflict with Control+Space (Skydive launcher on this Mac, or a fixture): same result after the
      person remaps to it.
- [ ] Silent-loss case: another app registers the combo without exclusive; the self-test detects no delivery.
- [ ] Remap to an alternative, quit and relaunch: the new shortcut is restored and the old one released
      (verify by registering the old one from a fixture).
- [ ] Release: turning the shortcut off unregisters it; Option+Space then types a non-breaking space in a
      fixture text field again.
- [ ] Repeat reveal and minimize from native, browser, full-screen and second-display fixtures; Deck window is
      never activated.
- [ ] From "quit": the shortcut does nothing and the HUD says to use Dock, menu bar or the Deck launcher.
- [ ] During active driving: the shortcut is a HUD gesture, not takeover; any other key is takeover.
- [ ] Before and after every run, system symbolic hotkeys are identical (compare a read-only dump).
