<p align="center">
  <img src="assets/icon/groova.svg" width="120" height="120" alt="Groova — a black cat wearing pink headphones">
</p>

<h1 align="center">Groova</h1>

<p align="center">
  A desktop player for YouTube Music. Listen together, share a queue, and take turns picking the next song.
</p>

<p align="center">
  <a href="https://groova.cc/">Download Groova</a> ·
  <a href="https://github.com/korefs/Groova/releases">Releases</a> ·
  <a href="server/README.md">Host a relay</a>
</p>

<p align="center">
  <a href="https://groova.cc/music/groova.mp4">
    <picture>
      <source media="(prefers-reduced-motion: reduce)" srcset="docs/readme/groova-still.webp">
      <img src="docs/readme/groova.webp" width="900" alt="Watch the 32-second Groova intro: start a room, listen in sync, and share a queue">
    </picture>
  </a>
</p>

## Listen together

1. Open **Listen together**, start a room, and share the invitation link or six-character code.
2. Friends join using the same server. Each person plays music from YouTube Music with their own account.
3. Choose who can add songs, edit the shared queue, or control playback. You can hand the room to another listener without sharing your private queue.

The room queue is temporary. Replacing it with an album or playlist never changes a saved playlist. After 15 minutes without guests, the room closes and local playback continues.

Groova tries a direct WebRTC connection between the host and each guest. **Peers may see each other’s IP addresses.** A relay handles invitations, membership, and recovery. It also carries playback updates when a proxy is active or direct connections fail. Neither WebRTC nor the relay carries audio.

The default relay is `jam.groova.cc`. Change it under **Settings → Advanced → Network**. Room codes are specific to each server.

Open an invite and click **Open in Groova**. The `groova://jam/` link fills in the code; click **Join** to connect. Open the extracted app once before using links. If your browser can't find Groova, enter the code under **Listen together**. Older `ytm-rs://jam/` invites still work.

## Make it yours

Groova starts with charcoal backgrounds, lime controls, and a pink progress bar. You can switch to **ytm-rs** or another theme in **Themes**. Changing your theme keeps your app icon, which defaults to the **Classic** Groova cat.

## Install

[Download the portable ZIP](https://groova.cc/) for Windows x64, macOS Apple Silicon, or macOS Intel. Extract it into a writable folder and open `Groova.exe` or `Groova.app`.

Starting with 0.2.0, Groova checks for updates on startup and every six hours. It downloads the matching ZIP from [Groova releases](https://github.com/korefs/Groova/releases), verifies its SHA-256, and installs it when you quit. You can also choose **Restart to update** or change **Automatic updates** in Settings. Closing a window to the tray doesn't quit the app.

**Upgrading from 0.1.0?** That build cannot update itself. Quit it and replace `Groova.exe` or `Groova.app` once with the new one. Keep `portable.txt` and the `data` folder in place.

These builds have no Windows Authenticode signature or Apple Developer ID notarization. Apple Silicon uses an ad hoc signature. Compare your ZIP’s SHA-256 with `SHA256SUMS.txt` on the release page.

## Build from source

Install [Rust](https://rustup.rs/) and the native build tools for your platform (MSVC C++ Build Tools on Windows or Xcode Command Line Tools on macOS).

```sh
git clone https://github.com/korefs/Groova.git
cd Groova
cargo build --locked --release
```

The internal Cargo target is `ytm-rs` for compatibility. On macOS, run `sh macos/bundle.sh target/release/ytm-rs "$(grep -m1 '^version' Cargo.toml | cut -d'"' -f2)" target/release party` to package `Groova.app`. For Linux dependencies and platform packaging, see the [build workflows](.github/workflows/). Last.fm requires your own `YTM_LASTFM_API_KEY` and `YTM_LASTFM_API_SECRET` at build time.

## License

Groova is distributed under the [GNU General Public License, version 3](LICENSE), without warranty. It is an independent client, not affiliated with YouTube or Google.

## Credits

Groova is based on [ytm-rs](https://github.com/grapedjuice/ytm-rs). Thanks to its authors and contributors for the native player and the original Jam feature. Groova adds collaborative queues, P2P-first synchronization, room recovery, and a new visual identity (December 2026).
