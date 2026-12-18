# Groova for Android

This experimental ARM64 build runs on Android 8.0 or later. It starts as a guest. It uses a temporary `visitorData` session for browsing and resolving streams. It does not need Google Play services, a Google Cloud project, or the YouTube Data API.

- Browse Home, or use Search to find songs, playlists, and albums. You can paste a public playlist link into Search.
- Tap a song to play it and queue the rest of the list. Use the list-plus button to append a song instead. Tap the player or Queue to jump to a track. The player supports pause, resume, seeking, previous, next, and automatic advance.
- Tap the heart to save a song, playlist, or album in Library. Hearts and imported lists are local to this installation. They don't change your account.

## Bring a list from your computer

1. Connect your phone and computer to the same trusted Wi-Fi. Both need a Groova build with phone transfers. No QR code, website, or relay is involved.
2. On Android, open **Library → Import from PC** and keep that screen open.
3. On the computer, open a fully loaded playlist or album and choose **Send to phone** from its menu. You can also send your liked or saved songs from Library.
4. Enter the eight-digit code on your own computer and choose **Send to phone**. If discovery is blocked or multiple phones are waiting, enter the phone's displayed IPv4 address as well. If a connection failed or the code expired, start a new import.

Only the selected list's name, song titles, artists, and video IDs are copied. The phone saves a snapshot, not an account session. Repeating an identical import does not duplicate it. An edited list imports as a separate snapshot. Use the × next to an imported list to remove it. The computer can disconnect after the transfer.

## Limitations

Playback requires internet access and a track available to guests. The phone does not sign in, sync account changes, download audio, or implement an ad player. Some tracks may require opening YouTube Music. Playback pauses when the app leaves the foreground. There is no background service or lock-screen player yet.

## Install and test

Download **groova-android-poc-arm64** from the separate **Android PoC APK** GitHub Actions run and extract `app-debug.apk`. Artifacts expire after seven days. The workflow does not publish releases. Different debug signing keys can require uninstalling an older build, which **deletes local favorites and imports**.

See [Build and test the APK](android/README.md) for local builds and device checks. To preview the interface on a computer without native playback, use a disposable profile:

```sh
YTM_DATA_DIR="$(mktemp -d)" cargo run --locked --manifest-path android-poc/Cargo.toml --example preview
```
