# Groova Android proof of concept

This isolated experiment starts an egui shell, can play a five-second test tone, and attempts to play public audio from a video ID without signing in. The full audio file is buffered in memory before playback and is size-limited; streams may fail or be cut short depending on the service and network. It does **not** yet sign in or support background playback, media controls, playlists, or the desktop player. It does not use or change the desktop profile. The host-side unit test checks translations; it is not an Android runtime test.

## Build and run

Install an Android SDK, NDK, JDK, the Rust Android target, and the `cargo-apk` version described in the [egui 0.37 Android example](https://github.com/emilk/egui/blob/0.37.0/examples/hello_android/README.md). Configure `ANDROID_HOME` and `ANDROID_NDK_ROOT` as described there. With an Android device or emulator connected:

```sh
rustup target add aarch64-linux-android
cargo apk run --manifest-path android-poc/Cargo.toml --lib
```

This targets 64-bit ARM on Android 8.0 (API 26) or newer, as required by the audio backend. An x86 emulator requires adding its Rust target and changing `build_targets` in the manifest. The Android package identity and signing are experimental; do not use this build for release or real accounts.

The separate **Android PoC APK** GitHub Actions workflow also builds a debug APK for pull requests changing the PoC, its translations, or the workflow. Download `groova-android-poc-arm64` from the workflow run's artifacts. After the workflow exists on the default branch, it can also be started manually. A debug signing key may differ between runs, so installing an update over a previous build may require uninstalling it first.

The next milestones are validating a permitted sign-in flow, robust stream handling, and testing playback and system media controls with the screen locked. The experimental public-stream path has not yet been verified on a device.
