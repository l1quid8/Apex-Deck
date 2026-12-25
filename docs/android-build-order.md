# Android build order

Status on 2026-12-24. The [Android parity specification](android-parity.md)
holds the pass criteria and the 20 scored journeys, and wins where the two
differ. This page records what has merged, what is left and the order to build
it in.

The goal is an Android app that matches 90 to 100% of the iPhone app: at least
18 of the 20 journeys, including every required one.

## Merged

| Pull request | What it added |
| --- | --- |
| #339, #340 | The connection layer, and an app shell that shares the iPhone's screens |
| #382 | The parity specification and the native plugin check |
| #390 | The Android build and APK check on GitHub |
| #391 | Pairing links, QR scanner lifecycle, Back, keyboard resizing and device naming |
| #392 | App identity, SSH that works from Android 8, and sign-ins protected by the phone's lock |
| #393 | Push and voice kept hidden until they are set up |

None of this has a recorded pass on an emulator or a phone yet, so the score is
still 0 of 20.

## What is left, in order

1. **First device test.** Rebuild the APK from current `main`, then on an
   emulator: pair, chat, close and reopen, reconnect, Back, then QR and SSH.
   Do this before any release.
2. **App lock** (journey 09, required). Reuse `DeviceAuthHelper`, so the lock
   and saved sign-ins share one prompt.
3. **Voice calls and dictation** (13, 14). Request the microphone when the
   person starts a call or dictation.
4. **Push** (10, required). Needs a Firebase project, and a host change because
   Deck only delivers Apple push notifications today.
5. **Bank sign-in and generated cards** (16, 17).
6. **Nightly beside Stable** (20), with real version numbers. The app still
   reports 1.0, build 1.
7. **Real phone test** of every journey, including camera, audio, cellular
   handoff and background push.

A signed release build and a way to deliver updates are also still missing.
GitHub only produces a debug APK for internal testing.
