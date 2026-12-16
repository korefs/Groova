# Android Gradle packaging and Google authorization bridge

This experimental Gradle build packages the NativeActivity Rust library with Google Play services. The app requests read-only authorization and uses its in-memory OAuth token with the YouTube Data API to list the first 50 owned playlists and first 50 videos in a selected playlist. It does not collect cookies. The token does not authorize the desktop's undocumented YouTube Music endpoints. This flow has not been tested on a device.

## Prerequisites and build

Install JDK 17, Gradle 8.9, Android SDK Platform 35, an Android NDK, the Rust `aarch64-linux-android` target, and `cargo-ndk`. Set `ANDROID_HOME` and `ANDROID_NDK_ROOT` to the SDK and NDK paths. From the repository root:

```sh
rustup target add aarch64-linux-android
cargo ndk -t arm64-v8a -o android-poc/android/app/src/main/jniLibs build --manifest-path android-poc/Cargo.toml --lib --locked
cd android-poc/android
gradle assembleDebug
```

The debug APK is `app/build/outputs/apk/debug/app-debug.apk`. The packaging task does not build Rust automatically; rebuild the shared library after Rust changes. Only arm64 is configured. Do not commit the generated native library, SDK paths, debug keystore, or tokens. This project intentionally does not include a Gradle wrapper; use the stated Gradle version.

## OAuth setup

Configure a Google Cloud project, enable YouTube Data API v3, configure its OAuth consent screen and test users as needed, and create an **Android** OAuth client for package `cc.groova.android.poc` and the SHA-1 fingerprint of the certificate actually signing the APK. For a standard debug build, obtain the fingerprint from your local debug keystore or Gradle's `signingReport`; a release key or another machine has a different fingerprint. The device needs Google Play services and an eligible Google account. No client secret, web client ID, or `google-services.json` is required for this client-side access-token flow. Authorization and API access remain subject to Google's consent and verification requirements.

## JNI contract

The manifest launches `GroovaActivity`, a subclass of `NativeActivity`, preserving the existing `android_main` entry point. From Rust, call the activity instance's `requestYoutubeAuthorization()Z` only after a user action. A `false` return means a request is pending or its result was not consumed. Poll `takeYoutubeAuthorizationResult()Ljava/lang/String;` on the activity: `null` means no result yet; a returned `ok:` prefix is followed by the sensitive access token, while `error:` is followed by a fixed error code. Taking a result clears the Java reference. The native side must never log or persist the token and should discard it when no longer needed. Reauthorization is needed when access expires; this flow has no refresh token. State is process-local, not persisted across process death. The token can only be used with APIs and scopes that accept it; authorization is not proof that any particular endpoint will work.

Neither this Gradle path nor the bridge has been device-verified. Existing `cargo apk` builds use their own manifest and do not package this activity or dependency.
