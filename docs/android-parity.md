# Android parity build specification

Baseline [1a1bb486](https://github.com/l1quid8/Apex-Deck/tree/1a1bb486da31d5cd6946029945799aab75974806). This document describes acceptance criteria. No row has device evidence at this baseline.

The user should be able to pair an Android phone, chat, switch networks, close and reopen Deck, and continue the same work with the same controls and privacy protections as on iPhone.

## Measure the result

Use the 20 user journeys below as a fixed first scorecard. Each is worth five percentage points. Count a row once, only after all its cases pass against the candidate build. **90% requires 18/20 and every required row.** 100% requires 20/20. A hidden feature, a stub, a successful compile, an exception or an untested case earns no points. Report the numerator, outstanding rows and device coverage together. This is a measure of these journeys, not a count of every iOS screen. Audit the full iPhone inventory again before claiming complete parity.

All rows require a working shared phone UI, a real Deck test host with disposable data, and a comparison with the corresponding iPhone result where relevant. A required-row failure, loss of user data, permission bypass, cleartext credential exposure, crash on launch or iOS regression blocks release regardless of score.

| ID | Required | Journey and observable pass criteria |
| --- | --- | --- |
| 01 | Yes | Install and update. A fresh API 26 install and a current Android install launch with Deck branding, correct version and a usable home. Upgrade in place keeps machines and drafts. No Firebase configuration is needed to open chat. |
| 02 | Yes | Pair by paste or link. Cold and warm links open one machine preview, Android is named correctly on the machine, approval connects once. Reject malformed, denied, expired and replayed attempts without adding a machine. |
| 03 | Yes | Pair by camera. Verify real QR, cancel, no camera, denied permission, retry and simultaneous incoming link. Preview stops on exit. Paste still works. |
| 04 | Yes | Chat. Create and reopen a thread, send, stream, interrupt, retry and switch agents. Verify ordering, no duplicate sends and preserved unsent draft after navigation. |
| 05 | Yes | Recover. Background, kill, reopen, go offline, switch Wi-Fi to cellular and back. Resume the same conversation with the same device identity. Revocation prevents reconnect. |
| 06 | Yes | Navigate. Back dismisses keyboard, top sheet and detail in order, then backgrounds at root. Rotate with keyboard up. Composer, latest reply and send remain visible without a gap. |
| 07 | Yes | SSH setup. Check host fingerprint, reject changes, try password and key, handle wrong credentials and timeouts, install or attach to the correct channel and finish pairing. Exercise API 26 and 36. |
| 08 | Yes | Saved sign-in. Authenticate before reading each saved secret. Cancellation, background, unavailable lock, key invalidation and stale callbacks disclose nothing. Forget removes access. Manual sign-in remains usable. |
| 09 | Yes | Lock. Enable, cold launch, leave, inspect Recents, follow a link while locked, cancel, unlock and disable. No private frame, action or card before successful authentication. |
| 10 | Yes | Notifications. Opt in, decline, revoke, refresh token, receive with app foreground/background/closed and open the right assistant after unlock. Verify private payloads and no delivery after unpair. Retest iPhone APNs. |
| 11 | Yes | Machine access. Switch hosts, check disconnected and incompatible hosts, reconnect after host restart and remove a machine. Never route a command or draft to the wrong machine. |
| 12 | Yes | Approvals. Ask, allow and deny a test operation. Reconnect with an outstanding question. A refusal or stale approval cannot execute a command. Host permissions remain authoritative. |
| 13 | No | Voice calls. Start from a thread and an assistant, deny then grant mic, mute, interrupt and hang up. Verify headset routing, background and incoming call interruption, release of capture and screen wake. |
| 14 | No | Dictate and read aloud. Partial and final speech, silence, stop, unsupported locale, offline and cancel preserve the draft. Playback can be interrupted. Verify the promised on-device behavior. |
| 15 | No | Attachments. Pick, preview, cancel and send an image or file. Verify rotation, size errors, revoked URI grants and cleanup. Other private files stay inaccessible. |
| 16 | No | Finance. Use a sandbox bank flow, dismiss, resume and complete. Reject spoofed returns. Only the daemon confirms success. Verify redaction and lock on return. |
| 17 | No | Cards. Exercise built-in cards plus generated cards, scroll, resize, overlay a sheet, discuss, switch threads and dispose. Untrusted content cannot touch native APIs, storage or network. |
| 18 | No | Work tools. Open a test project, inspect changes, run a harmless terminal command, switch threads and reopen. Verify paths, output, status and permission prompts match iPhone. |
| 19 | No | Appearance and accessibility. Check light/dark, contrast, reduced motion, large text, TalkBack, cutouts, edge-to-edge, media embeds and landscape. No inaccessible primary control. |
| 20 | No | Channels. Install Stable and Nightly side by side. Icons, package, link routing, saved machines, secrets, push identity and SSH bootstrap stay separate across updates. |

## Architecture and ownership

Reuse the React app in `src/phone`, existing Capacitor contracts and the Rust transport in `crates/iroh-mobile`. Keep domain rules and message formats shared. Android owns lifecycle, platform permissions, storage, intents and hardware. Preserve iPhone and browser fallbacks. Never infer capability from a registered placeholder. Match method names, result shapes, event names and cancellation semantics, with one terminal result per call and no callbacks into destroyed activities.

Use the existing shared screens. These sketches describe the changes visible on Android.

```text
Add a machine                  Chat with keyboard open       Settings
[ Scan code ] [ Paste link ]   [ Thread             Back ]   [ App lock           Off ]
[ Connect over SSH ]           [ Latest reply            ]   [ Notifications          ] *
                               [ +  Write a message  Send ]
SSH sign-in                    [ System keyboard         ]   Locked
[ Use saved sign-in ]                                        [ Unlock Apex Deck ]
[ Enter manually    ]          * Only with working push      [ Unlock ]
```

A system authentication prompt follows Use saved sign-in or Unlock. Dismissal returns to the prior safe state. Keep existing localized labels where available. No Android screen promises Face ID. Request camera, microphone and notification access at the action that needs it. Explain a denial and leave an alternative or a route to settings.

### How to maintain the inventory

Run `node --test tests/android-parity.test.mjs` after `npm ci`. The existing Linux unit job discovers it. [The plugin inventory](android-plugins.json) records local Swift declarations and scopes each missing Android plugin to its exact method set. Update both implementations when adding a method. To defer a whole bridge, supply an owner, reason, safe fallback and target journey ID. Remove the exception when registering the Android plugin. New methods on a deferred bridge still require explicit review.

The test reads the project's Swift, Java and Capacitor package conventions. It compares registration names, declared methods and dependency lists. Changes to those conventions, new source roots or a move to Kotlin need corresponding updates. Review behavior separately. In particular, Android Keyboard declares `setAccessoryBarVisible`, `setStyle`, `setResizeMode`, `getResizeMode` and `setScroll` but reports them as unimplemented. Assignment 2 must avoid the iOS-only accessory call on Android (06). PushNotifications is installed on both platforms but Android delivery still needs configuration and host support (10).

### Four parallel first assignments

Each owner starts on current main in an isolated task worktree. Review the plan and any screen sketch before coding. Keep each PR independently buildable. Include the matching iPhone source, contract tests, failures still open and exact evidence. No merge, release, account setup or device reset is part of an assignment.

1. **Build and regression checks** (01, all rows). Own Android workflow, parity inventory/checker, script tests and build guide. Reuse preflight and smoke. Build both ABIs on Linux for relevant PRs, main and manual runs. Check APK contents, package, debug flag, bundled web entry and native libraries. Extend the inventory guard with build-time verification of the packaged plugins. Do not require signing keys or secrets on PRs.
2. **Pairing and navigation** (02–06, 11–12). Own pairing UI, `PhoneApp.tsx`, `main.tsx`, pairing intent filter and scanner. Use `pairing.ts` and `incomingLinks.ts` as the single validation and deduplication path. Preserve host approval. Handle Android resize and Back without changing iOS. Test both pairing entry points, duplicate delivery, error recovery and keyboard behavior.
3. **Identity and SSH** (07–09). Own `MainActivity.java`, `ApexAppInfo`, SSH, device authentication helper, Keystore code, Android app dependencies and SSH-specific UI. First deliver verified package identity and safe SSH execution with authenticated storage. Follow with native lock using the same prompt coordinator. Keep unrelated native plugin registrations out. Coordinate any manifest permission addition with assignment 2.
4. **Push and voice availability** (10, 13–14). Own `src/usePersonalAssistants.ts`, feature availability helpers, voice/speech entry points and tests. First ensure unconfigured Android never calls push registration or offers unusable actions. Preserve APNs and supported browser paths. Inventory all permission and registration call sites. Follow with real audio and FCM in separate reviewed changes. Send any shared-screen edits to the integrator.

The integrator owns this scorecard, shared-file conflict resolution, combined tests and later sequencing. Keep Gradle, activity and manifest changes in the owning assignment or a small coordinated follow-up. Avoid copying an older local scaffold wholesale. Review existing work for reusable pieces, including unmerged work, without modifying its checkout.

## Build and behavior contracts

### Build, identity and packaging

- Use JDK 21, SDK 36, minimum API 26, Build Tools 35.0.0, a pinned compatible NDK, cargo-ndk and the two Android Rust targets. Run `npm ci`, `npx tsc --noEmit`, `node scripts/android-preflight.mjs`, `npm run android:sync`, `sh scripts/build-iroh-mobile-android.sh --check`, then Gradle debug tests, lint and assembly. Use `cd android && sh gradlew testDebugUnitTest lintDebug assembleDebug` on Linux because the wrapper is checked in without the executable bit. An ABI-only flag is unsupported at baseline.
- Keep the existing debug task usable until all callers support flavors. Derive display version from the project version, use increasing Android build numbers and preserve the Stable package. Verify both library entries under `lib/{arm64-v8a,x86_64}/libapex_remote.so`. Reject stale or missing ABI outputs. Test setup on a clean checkout and invalidate caches on Rust, lockfile, target, NDK or toolchain changes.
- Replace template icon, splash and sample tests with project assets and behavior tests. Audit unused resources, merged permissions, backup exclusions and FileProvider callers. Grant only necessary URI access in dedicated share directories. Validate capture and attachment flows before narrowing paths.
- Mirror `iphone/App/App/SceneDelegate.swift` and `src/phone/appChannel.ts`. Derive `ApexAppInfo.getInfo()` from the installed application ID. Only `dev.apexdeck.phone` and `dev.apexdeck.phone.nightly` establish Stable and Nightly respectively. Reject contradictory or unknown identities before SSH, with retry. Never default an unknown native identity to Stable.
- CI should check new iOS-only entry points, including inline and auto-registered plugins. Each exception needs an iPhone reference, reason, owner, fallback, target milestone and test. Fail stale exceptions and missing mappings. Human review covers behavior added inside an existing method or shared UI. Keep dev-only trust exceptions out of production.

### Pairing, shell and storage

- Match `iphone/ApexRemote/Sources/ApexRemote/` and the TypeScript remote bridge. Limit incoming intents to the installed channel's pair scheme and host. Treat every URL as untrusted. Keep approval and native verification. Never log links, key material or tokens. Test cold start, resume, concurrent scan, denial and activity destruction.
- Keep secure iroh and TLS paths. Reproduce any direct WebSocket issue before changing policy. Do not allow global cleartext, mixed content, certificate bypass or broad origin trust. Offer a secure alternative and a clear explanation when an address is unsupported.
- Coordinate OS insets with the actual resized WebView. Preserve iOS manual keyboard sizing. Unsubscribe listeners on teardown. Restore draft and scroll position after rotation. Do not let Back skip an approval, lock or active confirmation.
- Keep endpoint keys and saved SSH credentials in distinct Keystore scopes. Share sealing helpers only where policies match. Preserve installed endpoint identity. Test migration, interrupted writes, restore to another phone and loss of a key. Never silently erase a pairing or downgrade a protected credential.

### SSH and app lock

- Follow `ApexSshPlugin.swift`, `src/phone/sshNative.ts`, `sshRun.ts` and `shared/ssh-bootstrap`. Validate first-use fingerprint and changed host key before sending credentials. Exercise password, encrypted key, streamed setup and disconnect. Check actual library support on supported Android versions.
- Use API 26-compatible calls. Bound execution and output, drain stdout and stderr concurrently, close streams on cancellation and release handles on teardown. Timeout, disconnect and missing exit status cannot mean success. Preserve real nonzero exit results and emit a single stream end. Test a stalled peer, large stderr and races around disconnect.
- Use system biometric or device credential authentication with Keystore policy appropriate for the OS. Bind success to the active request and credential. Reject unavailable, cancelled, expired or superseded prompts. If equivalent protection is unavailable, disable saving and reuse, keep manual entry and allow forgetting. Existing unprotected entries must never be read without authentication. No plaintext preferences or JS persistence.
- Match `iphone/App/App/AppLock.swift` and `src/phone/appLock.ts` for `ApexLock`. Cover before WebView content appears, on background and across process recreation. Protect Recents and native overlays. Persist enabled state, authenticate to disable, defer incoming routes, prevent prompt loops and fail closed on errors. App lock never grants host command permissions.

### Audio, delivery and later native work

- Match `SpeechPlugin.swift`, `CallScreenPlugin.swift`, `src/personalSpeech.ts`, `src/phone/callScreen.ts` and `src/voice`. Distinguish dictation from calls carrying audio. Honor local-only speech promises, disable unsupported recognition and avoid silent cloud fallback. Grant microphone access only to the trusted app requesting audio after consent. Deny unrelated WebView resources and origins. Stop capture, release focus and clear keep-awake on every exit.
- At baseline `src/usePersonalAssistants.ts` looks up the push plugin by presence and the host sends APNs. Until configured, skip Android listener setup, permission requests, registration, token upload and misleading controls. Then add an explicit provider and channel to registration, persist old entries as APNs and validate FCM separately. Keep admission and wiring in Host. Isolate provider delivery and state alongside `crates/apex-host/src/personal_worker/push.rs`. Test old clients, wrong channel, token replacement, invalid token removal, bounded retries, unpair and duplicate taps with fake providers.
- FCM needs the user's Firebase project for live delivery. Keep server credentials off the phone and out of source, artifacts and logs. Use opaque references for private content, resolve against the paired host after unlock and reject stale routes. Keep an unconfigured build usable. Never mark row 10 passed from a mock.
- Match `BankSignInPlugin.swift` and `src/phone/bankSignIn.ts`. Use a trusted browser session, require HTTPS Plaid hosts without userinfo, and accept only the expected `apexdeck-bank://link-complete` return during one active flow. Do not pass callback data into web code. Treat completion as a request to recheck with the daemon. Test cancellation, busy, stale returns and process death. Use sandbox data only.
- Match `GeneratedCardsPlugin.swift` and `src/phone/generatedCards.ts`. Use a separate restricted renderer without the Capacitor bridge, downloads, file access, external navigation or persistent data. Validate event type, size, run and ownership. Clip to the chat, withdraw under overlays or lock, dispose on navigation and use the safe fallback on failure. Test malicious content as well as normal cards.
- Compare `ApexAppearance` and `ApexMediaEmbeds` in SceneDelegate with Android platform behavior. Document any equivalent OS behavior and test it. Keep `ApexDevTrust` development-only. Finish channel-specific branding, deep links and upgrade tests after Stable works.

## Integration and evidence

1. Land build checks first when approved. Run the other three assignments in parallel and validate the combined candidate after reconciling shared files. Rebuild the native libraries when transport inputs change. Do not reuse an old APK as evidence.
2. First device run on a current x86_64 emulator with a disposable host: paste and approve, send and receive, force-stop, reopen, reconnect, then QR and SSH. Check the denial paths too. Run the existing smoke script on a dedicated emulator after checking what it resets. A launch check alone proves no journey.
3. Cover API 26 and 36, an intermediate permission boundary, and a physical arm64 phone. Use real hardware for camera, biometric enrollment changes, audio routing, cellular handoff, background push and battery restrictions. Compare shared changes on iPhone. Record unavailable hardware and accounts as blocked.
4. Finish lock, speech and calling, then live push, finance, generated cards and Nightly. Keep each sensitive change independently reviewable. Use fake services until sandbox or account access is available. Never exercise production financial or destructive operations.
5. For each candidate attach one result per case using the format below. Include sanitized recordings or test output. Redact invitations, identifiers, chats, tokens, credentials and account data. Recheck fixes on the new build. A reviewer other than the author checks architecture, platform differences, security and test evidence before merge. User release clearance applies only to the tested build.

| Build / APK digest | Source SHA / host SHA | Device / API / ABI | Row and case | Expected / observed | Pass, fail or blocked | Evidence / owner |
| --- | --- | --- | --- | --- | --- | --- |
| Pending | Pending | Pending | 02 cold link | One preview / untested | Blocked | Awaiting candidate and device |

See [Android build instructions](android.md) and [smoke checks](android-smoke.md). Run the existing Android, pairing, incoming link, SSH, push, voice, lock and phone tests affected by each change. CI artifacts are for internal testing only. A rollback restores the last compatible build and preserves stored data. Never silently remove a lock or expose a saved credential to make an older build work.
