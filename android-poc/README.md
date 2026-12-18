# Groova Mobile

Groova Mobile is experimental. Android and iOS share a Rust app, catalog, playback queue, library, lyrics, and egui interface. The original `android-poc` directory, Cargo target, and Android package name are kept for compatibility. Neither build needs Google Play services, a Google Cloud project, or the YouTube Data API.

## Listen and save

- Browse **Home** or use **Search** for songs, artists, albums, and playlists. Paste a public YouTube or YouTube Music link into Search to find a song or open a playlist, album, or artist. Only the ID is looked up, not the full URL. A song link doesn't start playback until you tap the result. If the title lookup fails, you can still open the player using the video ID. Retry after reconnecting to fill in missing titles in Search, Queue, favorites and history without restarting playback. Tap a heart to save an item in **Library**.
- Use **Find in this list** inside an album or playlist to narrow the loaded rows by title and artist. Matching ignores case and accents and stays on the device. Recommendations and other versions are separate from the track list, so they don't appear in matches or editable copies. Tap × to clear the filter. Playing a match starts at that occurrence in the original list, including repeats.
- Tap a song to play it and queue the rest of the list. Use the list-plus button to append a song instead. Tap the player or **Queue** to see the list. Seek, pause, skip, or let the next song start automatically. Use × to remove a track, cycle through repeat modes, or shuffle the upcoming songs without interrupting the current song. Playback runs independently of the visible screen.
- **Queue → Save queue** makes a named playlist of the songs currently loaded, in order, including repeats. Find it under **Library → My playlists**. It doesn't change your online account. Hold a song in a list to play it next, create a playlist, or add it to an existing one. Hold a track in a personal playlist to remove that occurrence. To remove the last track, delete the playlist from Library. Removing a playlist doesn't delete any files.
- Open a personal playlist to **Rename** it. Hold a song and choose **Move up** or **Move down** to change the order. Clear any filter first to see the neighboring tracks. Edits don’t change the active queue. For a list from your PC or a fully loaded album or playlist, use **Make editable copy** to create a personal playlist. Future PC updates won’t change your edits.
- **Queue → Lyrics → Find lyrics** requests lyrics for a catalog song. With a known duration, Groova sends the title and artist to LRCLIB, preferring timed lyrics within three seconds of that duration. If needed, it checks YouTube Music. Tap a timed line to seek. Local filenames aren't sent to lyrics services.
- **Library → Add M4A file** copies a file you select (up to 256 MiB) into private app storage for offline playback. Use × to delete the copy, not the original. This also removes the track from local lists and clears the active queue if it contains that track. Groova doesn't download audio from the catalog.
- **Home → Settings** lets you change the language and accent color and pause or clear local history. Groova follows the first supported device language by default (English, Brazilian Portuguese or Spanish). Selecting another language updates the interface and refreshes the catalog without interrupting playback. History keeps the last 100 distinct songs that started playing. Favorites, copies, playlists, history, and preferences belong to this installation.

## Bring a list from your computer

1. Connect your phone and computer to the same trusted Wi-Fi. Both need a Groova build with phone transfers. No QR code, website, or relay is involved.
2. On the phone, open **Library → Import from PC** and keep that screen open. Allow local network access if prompted.
3. On the computer, open a fully loaded playlist or album and choose **Send to phone** from its menu. You can also send your liked or saved songs from Library.
4. Enter the eight-digit code on your own computer and choose **Send to phone**. If discovery is blocked or multiple phones are waiting, enter the phone's displayed IPv4 address as well. If a connection failed or the code expired, start a new import.

Library shows each list's song count and marks PC lists as **Saved copy** or **Linked to PC**. With **Send once**, the phone saves a snapshot, not an account session. Repeating an identical import does not duplicate it. An edited list imports as a separate snapshot. Use × next to an imported list to remove it. The computer can disconnect after the transfer.

### Update a list without another code

1. Instead of a one-time import, choose **Library → Pair this PC** on the phone and **Send to phone → Pair and send** on the computer. Enter the phone’s eight-digit code on the computer and send your first list. Both ends must choose pairing.
2. Next time, open **Library → Receive update** on the phone. On the same computer, choose **Send to phone → Update paired phone** on the list you want to send. No code is needed. A new list is added, or the matching copy is updated in place, including its name, order, repeats and removals. Personal playlists and one-time imports are separate.
3. To stop updates, use **Home → Settings → Forget PC** on the phone or **Settings → Account → Forget phone** on the computer. Imported songs stay on the phone. Forget on both devices before pairing again, including if the last confirmation was lost.

A phone remembers one PC and a desktop profile remembers one phone for the original sign-in and channel (or guest profile). This isn't Google sign-in or automatic background sync. The phone accepts a single connection for up to two minutes while that screen is open. Only selected list metadata is shared, never account credentials or audio. See [protocol and limits](android/README.md#local-transfers).

## Bring a playlist file

In **Library → Import CSV or JSON**, choose a Groova desktop playlist export or an extracted Google Takeout **music library songs** or **playlist videos** CSV. Select a single file, not a ZIP or the index of playlists. Files must be UTF-8, up to 6 MiB and 20,000 songs. A local playlist is added under **My playlists**. Groova reads video IDs, titles and artist names; it ignores links and doesn't upload the file.

Some playlist CSVs contain only IDs. Tap **Find song titles** to send up to 50 distinct missing IDs to YouTube Music at a time. Unavailable entries keep their IDs. Playing a song or loading online artwork also makes requests to the service.

## Guest access

Browsing and native streaming use a temporary `visitorData` session. **Groova** is the default player and requires an available direct AAC stream for online songs. A search result doesn't guarantee guest playback. If a song fails or requires verification, choose **YouTube player** to try it inside Groova, or **Open in YouTube Music** for the official site or app. Both actions are also available by holding an online song.

**Home → Settings → Playback → YouTube player** opens the official embedded player directly when you tap an online song. Tap Play in the player. YouTube controls playback, ads and availability. Some songs may still require sign-in or disallow embedding. Closing the player or leaving Groova stops the video. Your queue stays available, but Groova doesn't control the web player, advance it, or add its plays to local history. Local M4A files still use the native player. Switch back to **Groova** to use background playback and automatic advance for online songs.

If the player page can’t load, reconnect and tap the retry message. The embedded player receives the video ID and app identifier, not the native stream URL or the desktop session. Groova doesn't read WebView cookies or sign you in. There's no Google account login or cloud sync.

## Install and test

- **Android 8.0+ (ARM64):** download **groova-android-poc-arm64** from the **Groova Mobile Android APK** GitHub Actions run and extract `app-debug.apk`. Different debug signing keys can require uninstalling an older build, which **deletes local data including imported audio**. See [build and device tests](android/README.md).
- **iOS 16+ (ARM64):** see [build and simulator checks](ios/README.md). **Groova Mobile iOS** targets an Apple Silicon simulator and checks unsigned device linking. The simulator artifact isn't an installable iPhone IPA.

These workflows are separate from desktop releases. Artifacts expire after seven days. To preview the shared interface on a computer without native playback or document picking, use a disposable profile:

```sh
YTM_DATA_DIR="$(mktemp -d)" cargo run --locked --manifest-path android-poc/Cargo.toml --example preview
```
