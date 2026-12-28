# Listen privately in a jam — experimental

Hold Alt (Option on Mac) over a song to preview up to 30 seconds. A quick tap plays two seconds from the start of the audio. After that, release the key to return to the room immediately. The card shows the song, artist, progress and a reminder that only you hear it.

You can also hold **Listen privately** with the pointer, Space or Enter for 1.5 seconds. Releasing the button before then cancels the request. Once playing, release the button or move away to hear the room again.

Hosts and guests can preview songs without changing room permissions. Use headphones to keep people nearby from hearing your preview. Your computer can still route or record the local audio.

## What changes locally

- A guard belongs to one gesture, not the current playback generation. Dropping the guard, replacing it, or changing the output invalidates pending and queued work. A track change in the jam is not a request to resume the old song. Automatic queue scrolling waits until release so a host skip doesn't move a different row under the pointer and restart the preview.
- The backend looks for a download, then an enabled cache entry, then resolves a separate stream. It uses a known hook or a time-based guess. It doesn't request lyrics or a replay graph for this gesture. It gives the playing stream priority and stops waiting after about 12 seconds. Some formats need much or all of a file to seek. Decoding the excerpt before playing it costs latency and temporary memory (about 11 MiB of PCM for 30 seconds of stereo at 48 kHz, plus conversion and decoder buffers).
- The room mixer keeps pulling samples through effects and transitions. Only the local device's final frames are replaced, starting with the first ready preview frame. The preview follows the current volume, uses normalization at decode time, and bypasses room effects. Stopping reveals the room's **current** output, including silence if paused. Device buffering still applies. The normal device-loss policy can pause playback independently of preview.
- A network speaker never gets this input. The experiment is unavailable when a remote destination is selected. Operating-system virtual devices that identify themselves as local are not distinguishable from physical devices.

## Privacy and traffic

No new relay messages, peer messages, presence, listening history, watch-time reports or shared queue entries are created for the preview. The room continues sending its usual state and clock updates. A song already in the room queue is already visible there. Outside a jam the existing pause-and-resume preview remains separate.

This isn't anonymous playback. Resolving a stream can contact YouTube/YouTube Music, media hosts and configured fallback providers, potentially with the account or proxy already configured. These services can see requests and associate them with the listener. Existing cache reads can update access times; provider and diagnostic logs may include track IDs. The preview doesn't save a new played-song cache entry. Requests already sent can't be recalled.

## Local review

Follow [the relay guide](../server/README.md#develop-and-test) with two disposable profiles and `YTM_JAM_SERVER=ws://127.0.0.1:8787`. Never use the Wrangler environment named `test`: it serves production.

1. Start a four-song queue. Compare the host and guest clocks, queue, permission toggles and now-playing metadata before, during and after a preview of another song.
2. Repeat as host, as guest without controls or queue permissions and with controls and editing enabled. Try fast clicks, double-click and drag on the row and art, including releasing Alt first. Check ordinary shortcuts outside that gesture.
3. While holding, pause or skip on the other client. Release and check that the listener hears the current song or stays paused. Try a missing stream, changing focus, changing device, leaving, and releasing while loading.
4. Check both device outputs, not just the UI. The other profile must never hear the excerpt. Check the relay for unexpected requests, queue changes or seeks. Do not retain raw WebSocket headers or credentials.

## Intermittent Option report

The Mac trigger is unknown. In a Linux egui harness with simulated Mac events, 100 normal cycles alternating left/right Option, focus changes, target changes, expiry and the button did not reproduce a lockout. Two injected sequences did:

- A Command key-down without its matching physical key-up left a stale key in `keys_down` even when the modifier flags showed only Option. The button still worked. Changing the target and waiting did not help. A delayed key-up followed by a fresh hold restored hover. Modifier flags now determine whether Command, Control or Shift is active; ordinary held keys and quick shortcuts still block the gesture.
- Releasing and pressing Option again in one input batch could leave the shortcut or reconnect lock in place. Observe the release in event order, not just the final flags. A held key alone on return must not restart a canceled preview.

These are regression cases, not a diagnosis of the reported Mac session. On a Mac, repeat the steps across pages and through focus changes, with and without Command, and after the 30-second limit. If hover stops, note the last gesture, elapsed time, whether the button works, and what restores hover. An automated macOS build does not verify physical keyboard events.

## Prototype observations

Linux/X11, signed out, two disposable profiles, local `workerd` relay. A loopback-only proxy denied other destinations and kept the clients on the relay path. We used synthetic AAC cache entries and recorded each virtual ALSA output separately at 48 kHz. We checked the tones in 200 ms windows and inspected outgoing message types, queue order and clock updates.

| Gesture or event | Local output | Other output |
| --- | --- | --- |
| Host, Alt on a row | 330 → 880 → 330 Hz | 330 Hz |
| Guest without controls or queue rights, Alt or holding the menu button | 330 → 880 → 330 Hz | 330 Hz |
| Guest with editing enabled, Alt on artwork, clicks and drag | 330 → 880 → 330 Hz | 330 Hz |
| Host skips while guest previews | 330 → 880 → 440 Hz | 330 → 440 Hz |
| Host pauses while guest previews | 330 → 880 Hz → silence | 330 Hz → silence |
| Missing excerpt, network denied | 330 Hz, unavailable message | 330 Hz |

The four IDs stayed in order. The guest sent no queue or transport request. Host clock updates continued while playing. Virtual playback can lag under load and the guest still makes normal sync corrections. This checks isolation, not latency or sound quality. We did not test physical outputs, actual network speakers, live provider accounts, direct peer connections or external presence services. The remote mixer handoff is covered by a local audio test.
