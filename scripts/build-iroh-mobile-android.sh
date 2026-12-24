#!/bin/sh
# Builds libapex_remote.so (arm64-v8a + x86_64) from crates/iroh-mobile into
# android/app/src/main/jniLibs with cargo-ndk. A stamp next to it records a
# hash of everything the library is built from; when the libraries exist and
# the stamp matches, nothing is rebuilt.
#
#   scripts/build-iroh-mobile-android.sh           build if missing or out of date
#   scripts/build-iroh-mobile-android.sh --force   always build
#   scripts/build-iroh-mobile-android.sh --check   build nothing; fail if missing
#                                                  or out of date (Gradle/CI)
#
# Needs the NDK (ANDROID_NDK_HOME, or ndk/<version> under ANDROID_HOME),
# cargo-ndk, and the Rust Android targets.
set -eu
cd "$(dirname "$0")/.."

PATH="${CARGO_HOME:-$HOME/.cargo}/bin:$PATH"
export PATH

mode=${1:-build}
case "$mode" in
    build|--force|--check) ;;
    *) echo "Usage: $0 [--force|--check]" >&2; exit 2 ;;
esac

# Android ABI and Rust target, in pairs. The minimum API matches the app.
ABIS="arm64-v8a:aarch64-linux-android x86_64:x86_64-linux-android"
API=26
out=android/app/src/main/jniLibs
stamp_file=$out/libapex_remote.stamp

if ! command -v cargo >/dev/null 2>&1 || ! command -v rustc >/dev/null 2>&1; then
    echo "Install Rust (rustup) to build the Android app" >&2
    exit 1
fi

if command -v sha256sum >/dev/null 2>&1; then
    sha() { sha256sum "$@"; }
else
    sha() { shasum -a 256 "$@"; }
fi

# The inputs: both crates' manifests and sources, the bridge's lockfile, this
# script and the Rust toolchain.
inputs() {
    for crate in crates/iroh-mobile crates/apex-pairing; do
        for f in "$crate/Cargo.toml" "$crate/Cargo.lock" "$crate/build.rs"; do
            if [ -f "$f" ]; then echo "$f"; fi
        done
        find "$crate/src" -type f
    done
    echo scripts/build-iroh-mobile-android.sh
}

if [ -z "${ANDROID_NDK_HOME:-}" ]; then
    sdk=${ANDROID_HOME:-${ANDROID_SDK_ROOT:-}}
    if [ -n "$sdk" ] && [ -d "$sdk/ndk" ]; then
        newest=$(ls "$sdk/ndk" | sort -V | tail -1)
        if [ -n "$newest" ]; then ANDROID_NDK_HOME="$sdk/ndk/$newest"; export ANDROID_NDK_HOME; fi
    fi
fi

ndk_revision() {
    if [ -n "${ANDROID_NDK_HOME:-}" ] && [ -f "$ANDROID_NDK_HOME/source.properties" ]; then
        sed -n 's/^Pkg\.Revision[[:space:]]*=[[:space:]]*//p' "$ANDROID_NDK_HOME/source.properties" | head -n 1
    else
        echo "unknown"
    fi
}

stamp() {
    {
        rustc -V
        cargo -V
        echo "api $API"
        echo "ndk $(ndk_revision)"
        # Hash contents only: names are listed separately, so the hash is the
        # same whatever path format sha256sum prints.
        inputs | LC_ALL=C sort | while IFS= read -r f; do
            echo "$f"
            sha < "$f" | cut -d ' ' -f 1
        done
    } | sha | cut -d ' ' -f 1
}

all_built() {
    for pair in $ABIS; do
        [ -f "$out/${pair%%:*}/libapex_remote.so" ] || return 1
    done
}

want=$(stamp)
have=$(cat "$stamp_file" 2>/dev/null || true)

if [ "$mode" != "--force" ] && all_built && [ "$want" = "$have" ]; then
    echo "libapex_remote.so is up to date."
    exit 0
fi

if [ "$mode" = "--check" ]; then
    if all_built; then
        echo "error: libapex_remote.so is out of date with crates/iroh-mobile. Run scripts/build-iroh-mobile-android.sh and build again." >&2
    else
        echo "error: libapex_remote.so is missing. Run scripts/build-iroh-mobile-android.sh and build again." >&2
    fi
    exit 1
fi

if [ -z "${ANDROID_NDK_HOME:-}" ] || [ ! -d "$ANDROID_NDK_HOME" ]; then
    echo "Install the Android NDK and set ANDROID_NDK_HOME (or ANDROID_HOME)" >&2
    exit 1
fi
if ! command -v cargo-ndk >/dev/null 2>&1; then
    echo "Install cargo-ndk: cargo install cargo-ndk" >&2
    exit 1
fi

set --
for pair in $ABIS; do
    target=${pair#*:}
    if ! rustup target list --installed 2>/dev/null | grep -qx "$target"; then
        rustup target add "$target"
    fi
    set -- "$@" -t "${pair%%:*}"
done

# Build into a temporary folder, then swap each ABI in; the stamp is written
# last so an interrupted build is redone next time.
rm -f "$stamp_file"
tmp=$(mktemp -d "${TMPDIR:-/tmp}/apex-remote-android.XXXXXX")
trap 'rm -rf "$tmp"' EXIT
cargo ndk --platform "$API" "$@" -o "$tmp" build --locked --release \
    --manifest-path crates/iroh-mobile/Cargo.toml
mkdir -p "$out"
for pair in $ABIS; do
    abi=${pair%%:*}
    if [ ! -f "$tmp/$abi/libapex_remote.so" ]; then
        echo "error: cargo-ndk produced no $abi/libapex_remote.so" >&2
        exit 1
    fi
    mkdir -p "$out/$abi"
    mv -f "$tmp/$abi/libapex_remote.so" "$out/$abi/libapex_remote.so"
done
echo "$want" > "$stamp_file"
echo "Built libapex_remote.so for: $(for p in $ABIS; do printf '%s ' "${p%%:*}"; done)"
