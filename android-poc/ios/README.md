# Build Groova Mobile for iOS

This experimental target uses the shared Rust app with eframe and Metal. Swift supplies the native keyboard, Files picker, Bonjour, AVPlayer and system playback controls. The app starts in `main.swift`, which calls Rust. winit starts UIKit; don't add another application delegate entry point.

## Apple Silicon simulator

Use a Mac with full Xcode, an installed iOS simulator runtime, XcodeGen, and stable Rust. Command Line Tools alone aren't enough to build or launch the app. From the repository root:

```sh
rustup target add aarch64-apple-ios-sim aarch64-apple-ios
cd android-poc/ios
xcodegen generate
open Groova.xcodeproj
```

Select the **Groova** scheme and an iPhone simulator (iOS 16 or newer). Run the scheme. Regenerate after changing `project.yml` or the source list; the generated project is ignored. The build phase runs `build-rust.sh`, which compiles the Cargo target as a static library for the selected SDK. For a physical device select your own development team and a bundle identifier you can sign in your local project. No signing material belongs in the repository.

The **Groova Mobile iOS** workflow builds the simulator app, launches it, captures `home.png`, and checks the first UI frame marker in `launch.log` and the live process. A Vision text check on the screenshot looks for the Groova header below the status bar and at least two of the bottom tab labels, even if the catalog is unavailable. The workflow then runs **GroovaUITests** on the same simulator. It taps Search, submits a query, checks the text after reopening the native dialog, cancels and visits Library and Queue. Vision checks the tab titles on the captured screens. A second test enters a public song link, opens and closes the official player without starting playback, and checks the search dialog still responds. Neither test requires successful network requests. To repeat it locally, use **Product → Test** on a fresh English-language iPhone simulator with Xcode 16.3 or later. CI also checks device linking without signing, even if the simulator launch fails. The `groova-ios-simulator-arm64` artifact is for the simulator, **not** TestFlight or an iPhone installer.

## Manual checks

- Inspect the top bar and bottom tabs in both orientations, including on an iPhone with a camera cutout. Check the keyboard and cancellation in Search and Save queue.
- Import a local M4A in Library, append another track and test seeking, repeated skips, and automatic advance. Check the original file after removing Groova's copy.
- Hold an online song and open **YouTube player**. Check that AVPlayer stops, the video requires a tap and closing or backgrounding the player stops it. Check the same behavior after selecting the YouTube player in Settings. Local files must still use AVPlayer. With networking disabled, open the player from a public link, reconnect and tap the retry message.
- On a signed device, check Control Center, locked-screen playback, headphone disconnection, phone-call interruptions, and resuming after backgrounding. Verify that clearing the queue releases the audio session.
- Check [desktop import](../README.md#bring-a-list-from-your-computer) over trusted Wi-Fi. Test granting and denying Local Network access. Backgrounding must cancel an import even while audio keeps playing. Pair with a disposable PC profile, restart and receive an update without a code, then forget the PC. The pairing key is stored in the device-only Keychain, not in the library.

`cargo clippy --locked --manifest-path android-poc/Cargo.toml --target aarch64-apple-ios-sim --lib -- -D warnings` checks Rust only. It doesn't type-check Swift, link an app, or exercise UIKit or AVFoundation.
