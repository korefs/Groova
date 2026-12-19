<p align="center">
  <img src="assets/icon/groova.svg" width="120" height="120" alt="Groova — a black cat wearing pink headphones">
</p>

<h1 align="center">Groova</h1>

<p align="center">
  A desktop player for YouTube Music. Listen together, share a queue, and take turns picking the next song.
</p>

<p align="center">
  <a href="https://groova.cc/" target="_blank">Download Groova</a> ·
  <a href="https://groova.cc/#video" target="_blank">Watch the demo</a> ·
  <a href="https://github.com/korefs/Groova/releases">Releases</a> ·
  <a href="server/README.md">Host a relay</a>
</p>

<p align="center">
  <a href="https://groova.cc/#video" target="_blank">
    <picture>
      <source media="(prefers-reduced-motion: reduce)" srcset="docs/readme/groova-still.webp">
      <img src="docs/readme/groova.webp" width="900" alt="Watch the 32-second Groova intro: start a room, listen in sync, and share a queue">
    </picture>
  </a>
</p>

## Listen together

1. Open **Listen together**, start a room, and share the invitation link or six-character code.
2. Friends open the invitation, choose **Open in Groova**, then click **Join**. Each listener streams from YouTube Music with their own account.
3. Guests can control playback, edit the shared queue, and add unlimited songs by default. You can change these permissions, set a per-guest limit, or hand the room to another listener without sharing your private queue.

The room queue is temporary. Replacing it with an album or playlist never changes a saved playlist. After 15 minutes without guests, the room closes and local playback continues.

Groova tries a direct WebRTC connection between the host and each guest. **Peers may see each other’s IP addresses.** A relay handles invitations, membership, and recovery. It also carries playback updates when a proxy is active or direct connections fail. Neither WebRTC nor the relay carries audio.

**Trouble joining?** Open the extracted app once so your browser can find it. You can also enter the code in **Listen together**. Invitations fill in the code without changing your server. Everyone needs to select the same server under **Settings → Advanced → Network**. The default is `jam.groova.cc`.

## Install

[Download the portable ZIP](https://groova.cc/) for Windows x64, macOS Apple Silicon, or macOS Intel. Extract it into a writable folder and open `Groova.exe` or `Groova.app`.

Starting with 0.2.0, Groova checks for updates on startup and every six hours. It downloads the matching ZIP from [Groova releases](https://github.com/korefs/Groova/releases), verifies its SHA-256, and installs it when you quit. You can also choose **Restart to update** or change **Automatic updates** in Settings. Closing a window to the tray doesn't quit the app.

Under **Settings → About → Updates → Update channel**, Stable receives releases promoted for everyone; Nightly also receives experimental prereleases. Switching back to Stable won't downgrade your installed version: it will receive the next newer stable release.

**Upgrading from 0.1.0?** That build cannot update itself. Quit it and replace `Groova.exe` or `Groova.app` once with the new one. Keep `portable.txt` and the `data` folder in place.

These builds have no Windows Authenticode signature or Apple Developer ID notarization. Apple Silicon uses an ad hoc signature. Compare your ZIP’s SHA-256 with `SHA256SUMS.txt` on the release page.

## Build from source

Install [Rust](https://rustup.rs/) and the native build tools for your platform (MSVC C++ Build Tools on Windows or Xcode Command Line Tools on macOS).

```sh
git clone https://github.com/korefs/Groova.git
cd Groova
cargo build --locked --release
```

Run `cargo run --locked --release` to start the player. For Linux dependencies, see the [test workflow](.github/workflows/tests.yml). To package a portable build, follow the [Windows and macOS build steps](.github/workflows/party.yml). Last.fm requires your own `YTM_LASTFM_API_KEY` and `YTM_LASTFM_API_SECRET` at build time.

See [Contributing](CONTRIBUTING.md) for checks and release instructions, or [the relay guide](server/README.md#develop-and-test) to test a room locally.

## License

Groova is distributed under the [GNU General Public License, version 3](LICENSE), without warranty. It is an independent client, not affiliated with YouTube or Google.

## Credits

Groova is based on [ytm-rs](https://github.com/grapedjuice/ytm-rs). Thanks to its authors and contributors for the native player and the original Jam feature.
