# Build and test the Groova APK

The Gradle project packages the shared Groova Mobile Rust library with `GroovaActivity` and `PlaybackService`. Rust owns browsing, local storage, the queue, and HTTPS range requests. Android handles text input, document selection, local service announcements, audio focus, and decoding. Use this project, not the standalone Rust library, to test on a device.

## Background playback

When you choose a track for native playback, Groova starts a private `mediaPlayback` foreground service before Rust resolves the stream. Home and screen lock leave the queue running. The media notification, lock screen, and headset buttons send commands back to the Rust queue worker through `GroovaActivity.control`. Disconnecting headphones or losing audio focus pauses playback. Removing the task, destroying the activity, canceling playback, a playback error, or reaching the end of the queue releases the session. Groova doesn't restore playback after process death.

The local binding passes the decoder a `GroovaSource`, never a URL in an intent. It reads one 256 KiB block at a time and prefetches the next block. Signed URLs don't reach the system HTTP player, notification, or media session. Only track metadata and playback state are shown to the system.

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

The last test uses the live service and checks consecutive audio blocks, a middle seek, and the final bytes of a track. It does **not** exercise Android decoding. To check timed lyrics as well, run both live tests with `cargo test --locked --manifest-path android-poc/Cargo.toml -- --ignored`. Guest verification, network restrictions or catalog changes can prevent a live test from passing.

On a disposable ARM64 device or emulator, install the APK, search using the keyboard, open an artist, playlist and album, and check Back. Try an M4A you own, longer than 1 MiB. Append a second song, save the queue, seek, and leave the app with Home. Check that the notification controls work, the next song starts with the screen off, and clearing the queue releases the media session. Check audio focus and headphone unplugging on a real device. Restart and check the saved playlist, favorites, history and theme. Remove the M4A copy and verify the original remains. Do not share logs containing signed media URLs or pairing codes.

Hold an online song and open **YouTube player**. Verify that native playback and the foreground service stop, the video starts only on a tap, and Back, Close and Home stop it without losing the queue. Select **YouTube player** in Settings, restart, and try an online song and a local file. Only the online one should open the embed. With networking disabled, open the player from a public link, reconnect and tap the retry message. Check **Open in YouTube Music** on a song that doesn't allow embedding.

## Local transfers

Use the [transfer instructions](../README.md#bring-a-list-from-your-computer) on a trusted network. The phone listens on its private IPv4 address, TCP port 26542, while importing. A generic `_groova-link._tcp` service helps the desktop find the phone. Discovery is optional and is not authentication. Guest Wi-Fi isolation, VPNs, or firewalls can block local connections.

The code is valid for one connection and expires after two minutes. Both endpoints confirm a fresh SPAKE2 exchange before sending ChaCha20-Poly1305 encrypted metadata. No credentials, account tokens, stream URLs, or audio are part of the transfer. The app accepts at most 6 MiB and 20,000 tracks per list. The desktop waits for confirmation after the phone saves the list. Check a wrong code, cancellation, and a new code after a failed connection. This is an experimental protocol, not an independently audited security boundary.

Optional pairing uses a separate exchange from one-time import. Both sides derive an installation key and a distinct traffic key with HKDF-SHA256. For subsequent transfers a fresh exchange authenticates the saved key, not another short code. The PC identifies the list with a key-derived identifier. The phone returns ordered SHA-256 hashes of that list's prior song metadata inside the encrypted channel. The PC sends the new order as single-use references plus new or changed song metadata. No other lists are requested. Forgetting the PC turns linked copies into ordinary snapshots.

Android encrypts the pairing key with an Android Keystore AES-GCM key and stores the ciphertext outside backups. iOS uses a device-only Keychain item. Desktop uses Groova’s credential vault (including its private file fallback if the system store is unavailable). Authorization also requires the matching fingerprint in the local profile. Test restart, list rename, removal of a duplicate, a different desktop channel, and forgetting the pairing on either end.
