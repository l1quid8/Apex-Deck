# Android app and emulator

The phone app runs on Android through the same Capacitor shell as the iPhone
app. The web app (`src/phone`, built to `dist-phone/`) and the Rust connection
library (`crates/iroh-mobile`) are shared; only the native shell and the plugins
are per platform.

## What Android needs that iOS does not

- `android/` is the Capacitor Android project. `@capacitor/android` is a dev
dependency and `capacitor.config.json` is shared, so the app ID stays
`dev.apexdeck.phone`.
- `crates/iroh-mobile/src/android.rs` is the Android face of the bridge. It is a thin
shim over the same C functions iOS uses (`apex_remote_init`, `_call`, …) with
JNI names, and it forwards bridge events back onto the JVM. It builds only for
`target_os = "android"`, and only then is the `jni` crate pulled in.
- The plugins are Kotlin/Java rather than Swift, but keep the same call names and
event names: `ApexRemote`, `ApexScanner`, `ApexSsh`.

## Toolchain

The build needs JDK 21, the Android SDK with platform 36 and Build Tools 35.0.0,
the NDK, `cargo-ndk`, and the `aarch64-linux-android` + `x86_64-linux-android`
Rust targets. `scripts/android-preflight.mjs` reports which of those are missing.

`JAVA_HOME`, `ANDROID_HOME` and `ANDROID_NDK_HOME` have to be set. Gradle also
needs `android/local.properties` with `sdk.dir=…` (it is git-ignored).

## Build and run

```sh
npm run android:sync     # build the web app, build the .so files, cap sync
npm run android:run      # the above, then install and launch on a device
npm run android:open     # the above, then open Android Studio
```

To drive Gradle yourself:

```sh
sh scripts/build-iroh-mobile-android.sh          # both ABIs
sh scripts/build-iroh-mobile-android.sh --check  # verify both ABIs
sh android/gradlew -p android assembleDebug
```

The `.so` files land in `android/app/src/main/jniLibs/<abi>/` and are not
committed; the Gradle build does not build them for you, so run the script (or
`npm run android:sync`) after any change under `crates/iroh-mobile`.

## Emulator

```sh
emulator -avd medium_phone       # or: android emulator start medium_phone
adb wait-for-device && adb shell getprop sys.boot_completed   # wait for "1"
```

Right after the adb server starts it reports the emulator as `offline` for a few
seconds. Wait for `device` plus `sys.boot_completed=1` before installing.

## Platform notes

- Build against Android 36. This SDK installs platform 37 as `android-37.0`,
  which Gradle can't resolve as `android-37`.
- The current SDK's `sdkmanager` hands off to a new `android sdk` command that
  splits package names on `/`, not `;` (`android sdk install build-tools/35.0.0`).
- Keystore holds the endpoint key: it seals the key with AES-GCM and the Keystore
  picks the IV, so the IV is read back after encrypting rather than supplied.

## Parity and verification

See the [Android build specification](android-parity.md) for the release
criteria, platform gaps and test journeys, and the
[build order](android-build-order.md) for what is left. After npm ci, run:

```sh
node scripts/android-preflight.mjs --native
node --test tests/android-parity.test.mjs tests/android-preflight.test.mjs tests/android-smoke.test.mjs tests/android-verify-apk.test.mjs tests/ci-changes-android.test.mjs
```

`tests/android-parity.test.mjs` checks native declarations and registrations.
Plugin presence alone does not establish runtime support. For example, push
requires Firebase configuration and Android delivery on the host.

After assembling a debug APK, verify its package name, debuggable flag, minimum
SDK, bundled web entry (`assets/public/index.html`), both native ABI libraries
(`lib/arm64-v8a/libapex_remote.so` and `lib/x86_64/libapex_remote.so`),
`assets/capacitor.plugins.json`, and local plugin classes in `classes*.dex`:

```sh
node scripts/android-verify-apk.mjs android/app/build/outputs/apk/debug/app-debug.apk
```

On GitHub, `.github/workflows/android-build.yml` runs on relevant pull
requests, pushes to `main`, and manual runs using JDK 21, SDK 36, Build Tools
35.0.0, pinned NDK `28.1.13356709`, and pinned `cargo-ndk` `4.1.2`. It requires
no signing keys or secrets and uploads an unsigned debug APK artifact for
internal testing only.

Use [the emulator smoke test](android-smoke.md) for startup only.
