#!/usr/bin/env bash
# Build and sign the native Android application. No WebView or desktop binary is packaged.
set -euo pipefail
cd "$(dirname "$0")/.."

export ANDROID_HOME="${ANDROID_HOME:-${ANDROID_SDK_ROOT:-}}"
if [[ -z "$ANDROID_HOME" || ! -d "$ANDROID_HOME/platforms/android-35" ]]; then
    echo 'Set ANDROID_HOME to an Android SDK containing platforms;android-35.' >&2
    exit 1
fi
if [[ -z "${ANDROID_NDK_HOME:-}" ]]; then
    export ANDROID_NDK_HOME="$ANDROID_HOME/ndk/27.2.12479018"
fi
if [[ ! -d "$ANDROID_NDK_HOME/toolchains/llvm" ]]; then
    echo 'Install ndk;27.2.12479018 or set ANDROID_NDK_HOME.' >&2
    exit 1
fi
if ! cargo apk --help >/dev/null 2>&1; then
    echo 'Install the packager with: cargo install cargo-apk --version 0.10.0 --locked' >&2
    exit 1
fi

lemon_target="${1:-aarch64-linux-android}"
case "$lemon_target" in
    aarch64-linux-android|x86_64-linux-android) ;;
    *) echo 'Supported targets: aarch64-linux-android, x86_64-linux-android' >&2; exit 1 ;;
esac
rustup target add "$lemon_target"

# Native libraries must also work on Android devices using 16 KB memory pages.
export RUSTFLAGS="${RUSTFLAGS:-} -C link-arg=-Wl,-z,max-page-size=16384"

mkdir -p crates/lemonstudio-android/assets/legal
cp LICENSE THIRD-PARTY-NOTICES.txt crates/lemonstudio-android/assets/legal/
mkdir -p crates/lemonstudio-android/assets/vendor/plugins
cp vendor/android-plugins/catalog.json crates/lemonstudio-android/assets/vendor/plugins/catalog.json

# A developer APK is signed locally. A distributor supplies their own signing key via these variables.
if [[ -z "${CARGO_APK_ANDROID_KEYSTORE:-}" ]]; then
    lemon_key_dir="${XDG_CACHE_HOME:-$HOME/.cache}/lemonstudio-android"
    mkdir -p "$lemon_key_dir"
    export CARGO_APK_ANDROID_KEYSTORE="$lemon_key_dir/debug.keystore"
    export CARGO_APK_ANDROID_KEYSTORE_PASSWORD=android
    if [[ ! -f "$CARGO_APK_ANDROID_KEYSTORE" ]]; then
        keytool -genkeypair -keystore "$CARGO_APK_ANDROID_KEYSTORE" -storepass android \
            -keypass android -alias androiddebugkey -dname 'CN=Android Debug,O=Android,C=US' \
            -keyalg RSA -keysize 2048 -validity 10000 -noprompt
    fi
    echo 'Signing developer APK with the local debug key.'
fi
cargo apk build -p lemonstudio-android --lib --profile android --target "$lemon_target"
lemon_abi=arm64-v8a
[[ "$lemon_target" != x86_64-linux-android ]] || lemon_abi=x86_64
mkdir -p dist/android
cp "${CARGO_TARGET_DIR:-target}/android/apk/lemonstudio.apk" "dist/android/lemonstudio-$lemon_abi.apk"
python3 scripts/verify-android-plugins.py "dist/android/lemonstudio-$lemon_abi.apk" "$lemon_abi"
echo "APK: dist/android/lemonstudio-$lemon_abi.apk"
