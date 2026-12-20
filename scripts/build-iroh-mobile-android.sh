#!/bin/sh
# Builds crates/iroh-mobile for Android into android/app/src/main/jniLibs, one
# libapex_remote.so per ABI. Needs cargo-ndk and ANDROID_NDK_HOME (or ANDROID_HOME
# with an ndk/ folder under it).
#
#   scripts/build-iroh-mobile-android.sh                 build both ABIs
#   scripts/build-iroh-mobile-android.sh --abi x86_64    build one ABI (emulator)
#   scripts/build-iroh-mobile-android.sh --abi arm64-v8a build one ABI (phone)
#
# The .so files are built output and are not committed, so the app build has to
# run this first (npm run android:sync does).
set -eu
cd "$(dirname "$0")/.."

# A GUI-launched shell (or a Gradle task) doesn't load the user's profile.
PATH="${CARGO_HOME:-$HOME/.cargo}/bin:$PATH"
export PATH

abis="arm64-v8a x86_64"
case "${1:-}" in
    "") ;;
    --abi)
        abis=${2:?--abi needs a value: arm64-v8a or x86_64}
        ;;
    *)
        echo "Usage: $0 [--abi arm64-v8a|x86_64]" >&2
        exit 2
        ;;
esac
for abi in $abis; do
    case "$abi" in
        arm64-v8a|x86_64) ;;
        *)
            echo "Unsupported ABI: $abi (use arm64-v8a or x86_64)" >&2
            exit 2
            ;;
    esac
done

if ! command -v cargo >/dev/null 2>&1; then
    echo "Install Rust (rustup) to build the Android app" >&2
    exit 1
fi
if ! cargo ndk --version >/dev/null 2>&1; then
    echo "Install cargo-ndk (cargo install cargo-ndk) to build the Android app" >&2
    exit 1
fi
if [ -z "${ANDROID_NDK_HOME:-}" ] && [ -z "${ANDROID_NDK_ROOT:-}" ] && [ -z "${ANDROID_HOME:-}" ]; then
    echo "Set ANDROID_NDK_HOME (or ANDROID_HOME) so cargo-ndk can find the NDK" >&2
    exit 1
fi

# The Rust target has to be installed; rustup knows how to add it.
for abi in $abis; do
    case "$abi" in
        arm64-v8a) target=aarch64-linux-android ;;
        x86_64) target=x86_64-linux-android ;;
    esac
    if ! rustup target list --installed 2>/dev/null | grep -qx "$target"; then
        rustup target add "$target"
    fi
done

set --
for abi in $abis; do
    set -- "$@" -t "$abi"
done
# --locked is skipped on purpose: adding the Android-only `jni` dependency means
# the lock file gains entries the first time this runs.
cargo ndk "$@" -o android/app/src/main/jniLibs build --release \
    --manifest-path crates/iroh-mobile/Cargo.toml
