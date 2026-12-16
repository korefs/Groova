# Groova Android proof of concept

This experimental app searches public songs and attempts audio playback. It also has an unverified Google authorization flow for reading the first page of the user's own YouTube playlists and their videos through the official YouTube Data API. This is not the full YouTube Music library. Playback buffers the full audio file in memory and has a size limit; login and playback have not been tested on Android. Background playback and system media controls are not implemented. This app does not use or change the desktop profile.

## Build and Google authorization

See [Android Gradle packaging](android/README.md) for build and OAuth configuration. The app requires Android 8.0 or later, ARM64 and Google Play services for authorization. The Google Cloud project must have the YouTube Data API enabled, and an Android OAuth client must match this app's package and its signing certificate. A debug signing key can differ between machines or CI runs. Do not use a real account until this experimental flow has been reviewed and tested.

The separate **Android PoC APK** GitHub Actions workflow produces a debug APK as `groova-android-poc-arm64`. It does not publish releases. Signing changes may require uninstalling an earlier build. A successful build alone does not validate authorization or playback.
