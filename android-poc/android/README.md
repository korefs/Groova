# Build and test the Groova APK

The Gradle project packages the Rust library and `GroovaActivity`. Rust owns browsing, local storage, the queue, and HTTPS range requests. Android handles text input, audio focus, decoding with `MediaPlayer`, and local service announcements. `GroovaSource` passes the decoder one 256 KiB block at a time and prefetches the next block. It does not expose signed URLs to the system HTTP player. Use this Gradle project, not the standalone Rust library, to test on a device.

## Build

Use JDK 17, Gradle 8.9, Android SDK Platform 35, the Android SDK build tools, and NDK 29.0.14206865. Set `ANDROID_HOME` to the SDK and `ANDROID_NDK_ROOT` and `ANDROID_NDK_HOME` to the NDK. There is no Gradle wrapper. From the repository root:

```sh
rustup target add aarch64-linux-android
cargo install --locked cargo-ndk --version 3.5.4
cd android-poc
CARGO_PROFILE_DEV_DEBUG=0 cargo ndk --platform 26 -t arm64-v8a -o android/app/src/main/jniLibs build --lib --locked
cd android
gradle assembleDebug
```

The debug APK is `app/build/outputs/apk/debug/app-debug.apk`. Gradle does not rebuild Rust: rerun the native build after changing Rust, fonts, or translations. Do not commit generated libraries, SDK paths, debug keystores, or APKs.

## Verify

From the repository root, run:

```sh
cargo test --locked --manifest-path android-poc/Cargo.toml
cargo clippy --locked --manifest-path android-poc/Cargo.toml --all-targets -- -D warnings
cargo test --locked --manifest-path android-poc/Cargo.toml public_catalog_and_audio -- --ignored --nocapture
```

The last test uses the live service and reads a short audio range. It does **not** exercise Android decoding. On a disposable ARM64 device or emulator, install the APK, search using the keyboard, open a playlist and an album, play and seek, and confirm the next song starts. Check Back, background pause, and that favorites survive a restart. Do not share logs containing signed media URLs or pairing codes.

## Local transfers

Use the [transfer instructions](../README.md#bring-a-list-from-your-computer) on a trusted network. The phone listens on its private IPv4 address, TCP port 26542, while importing. A generic `_groova-link._tcp` service helps the desktop find the phone. Discovery is optional and is not authentication. Guest Wi-Fi isolation, VPNs, or firewalls can block local connections.

The code is valid for one connection and expires after two minutes. Both endpoints confirm a fresh SPAKE2 exchange before sending ChaCha20-Poly1305 encrypted metadata. No credentials, account tokens, stream URLs, or audio are part of the transfer. The app accepts at most 6 MiB and 20,000 tracks per list. The desktop waits for confirmation after the phone saves the list. Check a wrong code, cancellation, and a new code after a failed connection. This is an experimental protocol, not an independently audited security boundary.
