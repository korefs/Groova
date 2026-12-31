<p align="center">
  <img src="assets/icon/groova.svg" width="88" height="88" alt="Groova’s black cat wearing pink headphones">
</p>

<h1 align="center">Groova</h1>

<p align="center">
  <strong>A native YouTube Music player for your desktop.</strong><br>
  Share a queue with friends, follow the lyrics, and bring your Spotify playlists along.
</p>

<p align="center">
  <strong><a href="https://groova.cc/">Download for Windows or macOS</a></strong> ·
  <a href="https://groova.cc/#video">Watch the 32-second demo</a> ·
  <a href="https://github.com/korefs/Groova/releases">Releases</a> ·
  <a href="#build-from-source">Build from source</a>
</p>

![Groova showing the Falling In Reverse artist page, synced lyrics for God Is A Weapon, and the mini player](docs/readme/current/hero.png)

## Listen together

Open **Listen together**, start a room, and send a friend the invitation link or six-character code. Friends can enter the code manually or choose **Open in Groova** on the invitation page to fill it in. Only **Join** connects them. Everyone listens in sync through their own YouTube Music account.

<p align="center">
  <a href="https://groova.cc/#video">
    <picture>
      <source media="(prefers-reduced-motion: reduce)" srcset="docs/readme/groova-still.webp">
      <img src="docs/readme/groova.webp" width="500" alt="Watch the 32-second demo of starting a room and sharing a queue">
    </picture>
  </a>
</p>

### Everyone gets a turn

Ana queues three songs before Ben and Jo add one each. Switch to **By listener** and both friends get a turn before Ana’s second pick.

| Queue order | 1 | 2 | 3 | 4 | 5 |
| --- | --- | --- | --- | --- | --- |
| As added | Ana ① | Ana ② | Ana ③ | Ben ① | Jo ① |
| By listener | Ana ① | Ben ① | Jo ① | Ana ② | Ana ③ |

**Live version or studio cut?** Put on headphones and hold **Listen privately** for 1.5 seconds to preview up to 30 seconds of a track. The room keeps playing. Let go and you’re back at the same point as everyone else. This [experimental feature](docs/private-jam-preview.md) requires local audio output.

<details>
<summary>Guest permissions, host changes, and help joining</summary>

By default, guests can control playback, edit the queue, and add unlimited songs. For requests only, turn off editing and playback control, leave song requests on, and set a limit per guest. Queue editors can share entire lists and bypass that limit.

Room edits leave saved playlists intact. You can hand the shared queue to a new host without sharing the rest of your queue. After 15 minutes without guests, the room closes and local playback continues.

If the link won’t open, launch the extracted app once or type the code in **Listen together**. Invitations use the host’s relay for that room without changing your saved preference. For manual codes, match the host’s server under **Settings → Advanced → Network**. The default is `jam.groova.cc`.

</details>

## More ways to listen

| Feature | What you can do |
| --- | --- |
| **Song recognition** | Hear something in another app? Use **Recognize song** to find it on YouTube Music. This experimental feature sends Shazam an audio fingerprint. The recording stays on your computer. |
| **Spotify sync** | Paste a public playlist link or sign in for private playlists and Liked Songs. Review uncertain matches and choose whether to sync future playlist additions to YouTube Music. |
| **Synced lyrics** | Loop a section and slow it down without changing pitch. Follow individual words or syllables when timing is available, with a translation or romanization alongside the original. |
| **Audio controls** | Play live sets without gaps, crossfade with **Bass swap**, or tune the 10-band equalizer. Your EQ settings stay local during a jam. |
| **Downloads** | Download albums and playlists with cover art. Turn on **Keep downloaded** to pick up new additions while signed in. |
| **Speakers and TVs** | Choose a compatible AirPlay or Chromecast speaker. On supported DLNA TVs, send audio alone or show the cover and synced lyrics without sharing your desktop. |

DLNA support landed in source after [0.12.0](CHANGELOG.md). Check the [release notes](https://github.com/korefs/Groova/releases) for availability in your build.

## Make it yours

The Groova theme pairs lime green controls with colors from the album cover. Let the background pulse with the beat, or pin just the lyrics above your other windows.

![The Groova theme on the Listen together screen, 10-band equalizer, standard mini player, and pill mini player](docs/readme/current/player-styles.png)

The mini player can open automatically when you switch apps. The experimental **Pill mini player** reveals its controls on hover and requires OpenGL.

## Privacy and connections

Groova runs natively in **Rust** with **egui**. It requires no separate Groova account and sends no app analytics, telemetry, or crash reports.

Each listener streams directly from YouTube Music. **Room connections never carry audio or YouTube credentials.** Direct peers may see each other’s IP addresses.

<details>
<summary>How rooms stay in sync</summary>

The [host](src/ui/jam.rs) checks permissions, orders requests, and publishes playback state. The [relay](server/README.md) handles invitations, membership, and recovery. It receives room activity and shared track details, including any songs you choose to share from a private playlist.

Groova [tries WebRTC automatically](src/jam.rs) between the host and each guest. When a proxy is active or a direct connection fails, the relay carries playback updates over WebSocket.

[Host your own relay](server/README.md#self-hosted-relay-coolify) · [Test a room locally](server/README.md#develop-and-test)

</details>

[See which services each feature contacts](PRIVACY.md) · [Report a security issue](SECURITY.md)

## Install

- **Windows x64:** get Groova from the [Microsoft Store](https://apps.microsoft.com/detail/9PB4CKN8M5WF), which signs the app and keeps it up to date. Prefer a portable copy? [Download the ZIP](https://groova.cc/), extract it to a writable folder, and open `Groova.exe`.
- **macOS:** [download the ZIP](https://groova.cc/) for Apple Silicon or Intel, extract it to a writable folder, and open `Groova.app`.
- **Linux:** [build from source](#build-from-source).

Windows ZIP builds lack an Authenticode signature. macOS builds aren’t notarized, and Apple Silicon builds use an ad hoc signature. Your system may warn you the first time you open one.

<details>
<summary>Windows or macOS blocks Groova from opening</summary>

Continue only if you downloaded the ZIP from [groova.cc](https://groova.cc/) or [Groova releases](https://github.com/korefs/Groova/releases).

**Windows:** if SmartScreen warns you about an unrecognized app, click **More info**, check that the file is `Groova.exe`, then click **Run anyway**.

**macOS:**

1. Dismiss the warning without moving Groova to the Trash.
2. Open **System Settings → Privacy & Security** and scroll down to **Security**.
3. Click **Open Anyway** next to the warning about Groova, then confirm with Touch ID or your password if prompted.

</details>

<details>
<summary>Verify your download with SHA-256</summary>

Run the command for your system in the folder with the ZIP.

Windows (PowerShell):

```powershell
Get-FileHash Groova-*-windows-x64.zip -Algorithm SHA256 | Format-List
```

macOS (Terminal):

```sh
shasum -a 256 Groova-*-macos-*.zip
```

The result must match the line for your ZIP in `SHA256SUMS.txt` on the [matching release](https://github.com/korefs/Groova/releases). Uppercase and lowercase letters are equivalent. If the values differ, delete the ZIP and download it again.

</details>

<details>
<summary>Automatic updates, Stable and Nightly, and upgrading from 0.1.0</summary>

Starting with 0.2.0, portable builds check for updates on startup and every six hours by default. Groova downloads the matching ZIP, verifies its SHA-256, and installs it when you quit. Closing to the tray keeps Groova running. Choose **Restart to update** to install immediately.

Under **Settings → About → Updates**, you can disable **Automatic updates** or choose an **Update channel**. **Nightly** includes experimental prereleases. Switching back to **Stable** keeps your installed version until a newer stable release is available.

On 0.1.0, quit Groova and replace `Groova.exe` or `Groova.app` manually once. Keep `portable.txt` and the `data` folder in place.

</details>

## Build from source

<details>
<summary>Prerequisites and commands for Windows, macOS, and Linux</summary>

Install [Rust](https://rustup.rs/) and your platform’s build tools. Use MSVC C++ Build Tools on Windows, Xcode Command Line Tools on macOS, or the [Linux dependencies in CI](.github/workflows/tests.yml).

```sh
git clone https://github.com/korefs/Groova.git
cd Groova
cargo build --locked --release
cargo run --locked --release
```

Last.fm requires your own `YTM_LASTFM_API_KEY` and `YTM_LASTFM_API_SECRET` at build time. See [Contributing](CONTRIBUTING.md) for key handling and the [packaging workflow](.github/workflows/party.yml) for portable builds.

</details>

## Contribute

[Report a bug or suggest a feature](https://github.com/korefs/Groova/issues/new/choose) · [Help translate Groova](TRANSLATING.md) · [Read the contribution guide](CONTRIBUTING.md)

## License

Groova is an independent client with no affiliation with YouTube or Google. It’s distributed under the [GNU General Public License, version 3](LICENSE), without warranty.

## Credits

Groova builds on [ytm-rs](https://github.com/grapedjuice/ytm-rs). Thanks to its authors and contributors for the native player and the original Jam feature.
