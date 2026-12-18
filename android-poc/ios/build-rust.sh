#!/bin/sh
set -eu
export PATH="${CARGO_HOME:-$HOME/.cargo}/bin:/opt/homebrew/bin:$PATH"
case "$PLATFORM_NAME" in
    iphoneos) target=aarch64-apple-ios ;;
    iphonesimulator) target=aarch64-apple-ios-sim ;;
    *) echo "Unsupported platform: $PLATFORM_NAME" >&2; exit 1 ;;
esac
cd "$SRCROOT/.."
export CARGO_TARGET_DIR="$PWD/target"
export CARGO_PROFILE_DEV_DEBUG=0
profile=debug
if [ "$CONFIGURATION" = Release ]; then
    profile=release
    set -- --release
fi
# Xcode sets SDKROOT for the app; host build scripts must use the macOS SDK.
unset SDKROOT
cargo rustc --locked --lib --crate-type staticlib --target "$target" "$@"
cp "$CARGO_TARGET_DIR/$target/$profile/libgroova_android_poc.a" "$BUILT_PRODUCTS_DIR/"
