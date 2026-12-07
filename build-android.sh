#!/usr/bin/env bash
# Build the confirmed Android source snapshot using its bundled dependencies and signing key.
set -euo pipefail
lemon_android_root="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
cd "$lemon_android_root"

export PATH="${HOME}/.cargo/bin:${PATH}"
export ANDROID_HOME="${ANDROID_HOME:-${ANDROID_SDK_ROOT:-/opt/android-sdk}}"
export ANDROID_NDK_HOME="${ANDROID_NDK_HOME:-${ANDROID_HOME}/ndk/27.2.12479018}"
# Dependencies are included. Set CARGO_NET_OFFLINE=false when intentionally updating them.
export CARGO_NET_OFFLINE="${CARGO_NET_OFFLINE:-true}"

if [[ -z "${CARGO_APK_ANDROID_KEYSTORE:-}" ]]; then
    export CARGO_APK_ANDROID_KEYSTORE="$lemon_android_root/signing/debug.keystore"
    export CARGO_APK_ANDROID_KEYSTORE_PASSWORD=android
    if [[ ! -f "$CARGO_APK_ANDROID_KEYSTORE" ]]; then
        echo 'Missing signing/debug.keystore. Restore the included key, or provide CARGO_APK_ANDROID_KEYSTORE and its password.' >&2
        exit 1
    fi
fi

exec ./scripts/build-android.sh "$@"
