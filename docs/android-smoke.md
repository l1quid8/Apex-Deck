# Test a debug APK on Android

Use a disposable Android 16 emulator with a test profile and no personal data.
Start one emulator, unlock it and wait for the home screen. Set ANDROID_HOME
to the SDK containing platform-tools and Build Tools 35.0.0.

    node scripts/android-preflight.mjs --native --device
    node scripts/android-smoke.mjs android/app/build/outputs/apk/debug/app-debug.apk

The first command checks the Apex Deck build tools and connected devices.
The second works independently with any trusted, standalone debug APK with
a standard launcher activity. Replace the path to test a different app.

The smoke test updates the emulator installation in place, force-stops the
target app, starts its launcher activity and samples the foreground package
three times at one-second intervals. It leaves the app installed and running.
It refuses multiple emulators and ignores attached physical phones. A prompt
that opens another activity may cause a failure. A pass only checks startup.
Test sign-in, pairing, rendering and input separately.

Run the fixture tests without the SDK or emulator with
    node --test scripts/test-android-preflight.mjs scripts/test-android-smoke.mjs
