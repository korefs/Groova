# Groova relay

Groova’s **Listen together** feature uses a Rust [Cloudflare Worker](https://github.com/cloudflare/workers-rs) for room membership, WebRTC signaling, and recovery. Each room has a SQLite-backed Durable Object. The host and guests exchange playback and queue updates directly when possible, with WebSocket fallback. **Audio never passes through the relay or between peers.** Each listener streams from YouTube Music independently.

| Service | Address | Purpose |
| --- | --- | --- |
| Primary relay | `wss://jam.groova.cc` | Default server, hosted on Cloudflare Workers |
| Secondary relay | `wss://jam-2.axurion.co` | Independent server running `workerd` on a VPS |
| Website | [groova.cc](https://groova.cc/) | Downloads and demo video, separate from room data |

## Invitations

An invitation such as `https://jam.groova.cc/join#ABC234` opens [the invitation page](join.html). The browser keeps the fragment local. **Open in Groova** passes the code and relay to the app, which asks for confirmation before connecting. Visiting the page neither creates a room nor joins one. Older app versions receive only the code.

The invitation page uses the browser’s language preferences. It includes English, Portuguese, Spanish and French. For other preferred languages it tries the browser’s on-device Translator API when the model is already available. Otherwise it keeps the first supported language in the browser list, or English. Only static labels are translated, never the invitation code.

Invitations use the host's relay for that room without changing the saved server preference. With older apps or a manually entered code, both listeners must select the same relay in **Settings → Advanced → Network**. The two relays do not share rooms.

## Party mode

Start a Jam in Groova Desktop, enable Party mode as the host, then share the usual `/join#ABC234` invitation. Guests choose browser participation instead of opening the app. Anyone with the invitation can request songs while the mode is enabled. Disable it to disconnect browser guests. The phone does not play audio.

Browser guests use a separate WebSocket on the same relay. They can see the current track and upcoming queue, search through the host, request a result and remove their own pending requests. Ownership is tied to the connection, not the nickname. Reloading the page starts a new session. Browser guests cannot take over hosting or control playback. Search terms and displayed queue metadata travel through the relay; artwork loads from YouTube's thumbnail service.

A relay advertising `party_v2` accepts one shared queue snapshot from the host, computes ownership separately for each browser, and acknowledges the sequence number. Position-only updates use `tick`. Personal requests are paginated separately from the next 99 songs. Legacy hosts still send targeted snapshots; legacy relays do not offer the new pagination protocol.

To test a paused host locally, add `YTM_JAM_SCRIPT=3:queue=on,4:party=on` to the disposable host command below. Open `http://127.0.0.1:8787/join#ABC234`, join by nickname and search without interacting with the desktop. Use the same relay for both desktop profiles.

Use a matching relay and desktop build. No new Cloudflare bindings or subscription are required. WebSocket traffic still counts toward the account's quotas. For local checks, run `node smoke/party.mjs` with Node 22.4+ against the local Worker on port 8787.

## Self-hosted relay (Coolify)

Run the same Worker in a single `workerd` process behind an HTTPS reverse proxy. The paths below match [the Compose service](compose.yaml). For a new host, substitute your own domain and keep the volume paths consistent with Compose.

From `server/`, build the JavaScript and WebAssembly locally:

```sh
rustup target add wasm32-unknown-unknown
cargo install worker-build --version 0.8.7 --locked
worker-build --release
```

- On the Linux x86-64 host, install `bin/workerd` from the official npm package
  `@cloudflare/workerd-linux-64@1.20261208.1` as `/opt/ytm-jam/workerd-1.20261208.1`
  (executable, read-only to the service). The Node image supplies system libraries
  and curl for the health check. No npm install or build runs at startup.
- Copy `relay.capnp`, `build/index.js` and `build/index_bg.wasm` to `/opt/ytm-jam/v7/`,
  retaining the `build/` subdirectory. `join.html` is embedded at compile time.
- In Coolify use `compose.yaml` as a Compose service and route `https://jam-2.axurion.co:8080`
  to `relay` (internal port 8080, public port 443). No host port is published.
- Before starting, create the private SQLite directory on the host:
  `install -d -o 1000 -g 1000 -m 0700 /opt/ytm-jam/state`. Run **one replica**.
  Keep this directory across deployments. Never mount it in two running relays.
  Stage builds in a new directory and change only the read-only code mount.
- `workerd` stores the room metadata, shared queue window, playback checkpoint and
  alarms in `/state/jam-room`; cumulative counts are separate in `/state/jam-stats`.
  Back up the entire state directory with the service stopped, not just individual
  SQLite files. Do not serve or commit these files. Socket connections are not durable.
- If no host is reserved, the first listener to rejoin an empty room takes over with
  the shared queue paused at the last saved position. A host who reconnects within
  the 15-second window keeps the full local queue. After five minutes empty, the relay
  deletes the room data, not the aggregate statistics. Explicitly ending a room
  deletes it immediately. SQLite may retain empty database headers.
- Check `https://jam-2.axurion.co/` for `Groova jam server`, then run
  `JAM_URL=wss://jam-2.axurion.co cargo run --locked --manifest-path smoke/Cargo.toml`.
  This creates temporary test rooms. Use local tests for exact statistics.

## Cloudflare Workers

**The `test` environment in [wrangler.jsonc](wrangler.jsonc) is production.** It serves `jam.groova.cc`. HTTP requests to `jam.axurion.co` get a temporary 307 redirect, but WebSocket connections still reach the same rooms. `jam-test.axurion.co` is a production alias, not a sandbox. Keep the existing `Room` and `Stats` SQLite namespaces when updating the Worker.

From `server/`, use `npx wrangler@4 deploy --env test --dry-run` to check the production build without publishing it. For a separate deployment, choose your own top-level Worker name, leave out `--env test`, and use your own Cloudflare account:

```sh
rustup target add wasm32-unknown-unknown
npx wrangler@4 login
npx wrangler@4 deploy
```

Wrangler prints the new Worker URL. Use the `wss://` form as the custom relay in Groova.

## Download page

The [website Worker](landing/wrangler.jsonc) handles `groova.cc/*` and has no access to room data. It serves the [demo video](https://groova.cc/en/#video) from the `ASSETS` binding with HTTP range support for seeking. The relay handles `/join`, `/jam/*`, and `/stats` on `jam.groova.cc`; its root redirects to `https://groova.cc/`.
The root chooses Brazilian Portuguese, Spanish, or US English from `Accept-Language`,
falling back to Portuguese. `/pt/`, `/es/`, and `/en/` override the browser preference.
From `server/landing/`, run `node --test *.test.mjs` and `npx wrangler@4 dev` locally. `npx wrangler@4 deploy` publishes the website to production.
The page selects the newest complete set of Windows x64, macOS Apple Silicon, and macOS Intel ZIPs from [Groova releases](https://github.com/korefs/Groova/releases), including prereleases. It refreshes after five minutes on
traffic and links back to Releases if GitHub is unavailable on a cold cache.

## Song links

The separate [music Worker](landing/music/wrangler.jsonc) serves `https://music.groova.cc/watch?v=JUra-NLMIjg` without room data or account access. On desktop it tries `groova://watch?v=JUra-NLMIjg` and falls back to YouTube Music after three seconds if the page stays active. Browsers may block the launch or ask for confirmation, so the page also offers both links. Mobile browsers go straight to YouTube Music. Only the video ID and optional start time in seconds (`&t=90`) are forwarded.

Run `node --test server/landing/*.test.mjs` from the repository root. From `server/landing/music/`, use `npx wrangler@4 dev` for local checks and `npx wrangler@4 deploy --dry-run` to verify packaging. Publish this Worker with `npx wrangler@4 deploy` **before** releasing a desktop version that copies Groova links. Neither the relay nor the download page needs redeployment.

## Develop and test

Install Rust, the `wasm32-unknown-unknown` target, and Node.js. From `server/`, run the unit tests and start a local Worker:

```sh
cargo test --locked
npx wrangler@4 dev --port 8787
```

In another terminal, also from `server/`, run the smoke test. It creates temporary rooms, so use the local address unless you intend to test a live deployment.

```sh
JAM_URL=ws://127.0.0.1:8787 cargo run --locked --manifest-path smoke/Cargo.toml
```

To try collaborative editing, point both desktop instances at this relay. Run these
commands from the repository root in separate terminals, starting the host first:

```sh
YTM_DATA_DIR="$PWD/target/jam-host" YTM_JAM_SERVER=ws://127.0.0.1:8787 YTM_JAM_HOST=ABC234 cargo run --locked
YTM_DATA_DIR="$PWD/target/jam-guest" YTM_JAM_SERVER=ws://127.0.0.1:8787 YTM_JAM_JOIN=ABC234 cargo run --locked
```

New desktop jams allow guest playback control and queue editing, with **Unlimited**
songs per guest. On the guest, open a playlist or album, choose **Set jam playlist**
and confirm. Only the resolved songs are shared; the source list is not modified.
If the host sets a per-guest limit, it applies to individual requests, not shared playlists.
Existing relays without `party` continue to offer the original controls.

## Metrics

The [primary relay](https://jam.groova.cc/stats) and [secondary relay](https://jam-2.axurion.co/stats) maintain separate statistics.
`GET /stats` returns aggregate JSON from a single `Stats` Durable Object: live rooms and
listeners (and the biggest room), totals (rooms created, joins, guest joins, rooms ended,
sessions and their average length), all-time peaks, and the last 30 days of rooms, joins
and peak listeners (UTC). It never includes room codes or names.

Rooms report on every join, leave and end, plus a heartbeat about every 10 minutes
with two or more listeners. Solo rooms need no periodic heartbeat. A room that stops reporting for 25 minutes drops out of the live counts (Stats sweeps every
5 minutes, so it can take up to 30), and `/stats` answers are reused for 20 seconds. Each
report is also logged without the room code (`{"jam": "create", "members": ...}`), so
Workers Logs can query it.

## Protocol (v1)

See the desktop [connection code](../src/jam.rs), [playback coordination](../src/ui/jam.rs), and [relay implementation](src/lib.rs).

- **Codes** are 6 characters from `ABCDEFGHJKMNPQRSTUVWXYZ23456789`. Input is case-insensitive.
  Anything else gets HTTP 400.
- **Connect** with `GET /jam/{CODE}?create=1|0&name=<name>&v=1` as a WebSocket.
  - `create=1` makes you host. If the room has members or a reserved host, you get `taken`.
  - `create=0` joins. If the room doesn't exist, you get `not_found`. If you join an
    emptied room during its 5-minute grace period, you become host unless the previous
    host's 15-second reconnection window is still open.
  - A room holds at most 16 members, after that you get `full`.
  - Names are trimmed and stripped of control characters, then cut to 32 chars.
    An empty name becomes "Guest".
- **Keepalive**: send the literal text `ping` and the runtime answers `pong` without waking
  the object.
- **Server to client** messages:
  - `welcome` holds `you`, `host`, `members`, the stored `state` and `tick`, server time
    `now`, and the `control`, `queue` and `edit` permissions. `party: true` means the relay
    supports the collaboration extension below, not that editing is enabled. Stay on `v=1`;
    treat missing `party` and `edit` as false when connecting to an older relay.
  - `members {host, members, edit}` goes out on every join, leave, host change and profile update.
  - When `welcome.profiles` is true, listeners may send `profile {name, cat, color, status}`
    for their own socket (cat 0–3, color 0–7, status up to 48 characters).
    Profiles are public in this room and resent after reconnect. The relay broadcasts
    `reaction {from, mood}` for a listener's `reaction {mood}` (happy, love or wow).
    No profile or reaction is added to the playback checkpoint.
  - `control {on, queue, edit}` tells everyone the effective guest permissions.
  - `state` and `tick` are stamped with `ts` and normally go to everyone except the sender.
    See the P2P-first routing exceptions below.
    Extra state fields, including a queue `revision`, pass through to late joiners too.
    The host can attach up to 16 accepted actions (member ID, action kind, optional
    song title) as `activity` to a live state. Clients ignore this delta on welcome
    or recovery. The last 30 activity lines are local to each listener's session.
  - `req {from, name, cmd}` reaches the host only.
  - `pong`, `error`, and `ended` round out the set.
- **Client to server**:
  - `ping {c}` is for clock sync.
  - Only the host can send `state`, `tick`, `control`, `reject`, `transfer` and `end`. Anyone else gets `denied`.
  - `control {on, queue?, edit?}` sets guest playback control, adding songs and queue editing.
    The relay initially allows only adding songs. On creation, the desktop host explicitly
    enables playback control and, if `party` is supported, editing. Reconnecting does not
    reset the host's choices. Omitting `queue` keeps its previous setting. Editing requires
    an explicit `edit: true` and both other permissions on. Turning either off, omitting
    `edit` or changing hosts (including after an empty room) clears it.
  - `req {cmd}` requests a change. `add` and `next` require `queue`; `toggle`, `skip`,
    `prev`, `seek` and `jump` require playback control. See below for additional commands.
  - `bye` leaves the room.
- **Errors** are `not_found`, `taken`, `full` and `bad`. These close the socket with
  4004, 4009, 4029 and 4000. `rate`, `denied`, and `bad` for a single bad frame keep the
  socket open.
- **Rules**:
  - When the host leaves without ending the room, the earliest-joined member becomes host after any reconnection grace period.
  - A host alone has 15 minutes from creation or the last guest's departure. Playback,
    pings and reconnects do not renew this deadline. Expiration sends `ended {reason:"solo"}`.
    No periodic alarm runs while alone, except for a pending host reservation.
  - When the room empties, the storage alarm wipes it after 5 minutes or at the existing
    solo deadline, whichever comes first. If a crash loses all sockets without a close
    event, the solo deadline still applies. Shared rooms use their next expected
    two-minute checkpoint as the latest possible start of the empty grace period.
  - Each socket is rate-limited to a burst of 20 messages, refilling at 5/s.
  - Frames are capped at 256 KB.

### Reconnection and host changes

- Clients can set `resume=1` on the handshake. Keep the private `welcome.resumeToken` in
  memory and send it as the `X-Jam-Resume` header on reconnect (`create=0`). Never put
  it in the invite link or logs. Use `wss://` outside local development. A successful
  resume keeps the member ID and join order, replaces any half-open socket and rotates
  the token. On `expired`, rejoin without credentials as a new member.
- If a resumable host drops without `bye` or `end`, reserve the host's spot for 15 seconds.
  During that time `host` is absent from `members`. A returning host keeps permissions.
  On timeout, the earliest remaining member takes over. Legacy hosts and explicit `bye`
  skip the wait. `end` still closes the room for everyone.
- If a restart drops all sockets without close events, the relay uses the same 15-second
  window, starting at the recovered empty-room timestamp. It checkpoints each resumable
  member's ID, original join position and a hash of the current token on membership changes.
  The first guest back does not take over while the host's spot is reserved. Repeated
  attempts do not extend the window or the room's existing expiration deadlines.
- The current host can send `{"t":"transfer","to":"<memberId>"}`. The new host owns
  the published queue window, not any unpublished tracks. Editing must be enabled again.
  `welcome` and `members` include a `generation` counter. It changes on transfer,
  promotion or host reconnection. Include it on messages to reject stale operations.

### Automatic direct links

The desktop client automatically requests direct connections (`p2p=1`) when creating
or joining a room, with no user toggle. This can expose IP addresses to the other peer
and STUN provider. With a proxy, the client only uses the relay (`p2p=0`). Set `YTM_JAM_STUN` to override `stun:stun.l.google.com:19302`
or to an empty string for local candidates only. There is no TURN dependency; if the
network blocks direct connectivity, WebSocket playback and queue controls still work.

- The relay advertises `p2p: true` and a per-socket `connection` number. The host offers
  one reliable ordered `jam-v1` WebRTC DataChannel per compatible guest. Send
  `signal {to, connection, generation, kind, sdp}` with `kind` `offer` (host) or `answer`
  (guest) and the recipient's `connection` number. The relay supplies `from`, replaces
  `connection` with the sender's number and forwards the SDP with gathered ICE candidates
  only to that peer. No audio, account credentials or playlist access tokens are sent.
- `welcome.p2pFirst` enables selective routing. Clients supporting playback acknowledgments
  advertise `first=1` alongside `p2p=1`; look for `p2pFirst` on the individual member too.
  Older relays and guests retain mirrored playback. Solo hosts skip routine ticks and
  send fresh state on a new guest's arrival. Full snapshots still reach SQLite for recovery.
- `direct` on a WebSocket state or tick lists the socket connection numbers already served
  directly, not member IDs. The relay omits those direct peers and strips routing hints.
  With all guests direct, normal ticks stay off the relay. Seeks and a checkpoint about
  every two minutes use `tick {checkpoint:true}` for storage without a broadcast.
  Mixed rooms keep regular WebSocket ticks for the remaining listeners.
- `serial` orders updates across transports; `base` identifies the snapshot a tick belongs
  to. Guests acknowledge accepted direct playback with `{played: serial}`. If the latest
  frame isn't acknowledged within 900 ms, the host sends fresh state and resumes relay
  delivery for that connection. A full outbound channel falls back immediately. Direct
  requests carry `host`, `generation`, `requestId` and `cmd`. The host acknowledges
  receipt with `{ack: requestId}` and deduplicates retries. If no ACK arrives in 900 ms,
  the guest retries over WebSocket. An ACK is not permission to change local playback:
  guests still follow the host's published state. Frames over 16 KiB use WebSocket only.

### Collaboration extension (v1)

Send `{"t":"req","cmd":...}` with one of these `cmd` objects:

| Command | Guest permissions |
| --- | --- |
| `{"k":"playing","on":true}` (or `false`) | Playback control |
| `{"k":"playnow","track":{"id":"aaaaaaaaaaa"}}` | Playback control and queue |
| `{"k":"edit","revision":"<uuid>","op":"append","tracks":[{"id":"aaaaaaaaaaa"}]}` | Playback control, queue and edit |
| `{"k":"edit","revision":"<uuid>","op":"move","from":0,"gap":2}` | Playback control, queue and edit |
| `{"k":"edit","revision":"<uuid>","op":"remove","rows":[0,1]}` | Playback control, queue and edit |
| `{"k":"edit","revision":"<uuid>","op":"clear"}` or `"op":"shuffle"` | Playback control, queue and edit |

- `append`, `replace` and `next` edits take 1–500 tracks, within one 256 KiB frame. The
  examples abbreviate tracks to their video IDs. Send the full `Track` shape to desktop
  clients, e.g. `{"id":"aaaaaaaaaaa","title":"Song","artists":[],"thumbs":[]}`.
  The relay checks `stands_for` if present and strips thumbnail URLs outside YouTube's
  HTTPS image hosts. The desktop app drops covers if needed to fit the frame.
- `from`, `gap` and each entry in `rows` are nonnegative integers, relative to the advertised
  window (up to 20 previous songs, the current song and 99 more). `rows` takes 1–120 entries.
  A gap is before the row at that index, or after the last row. `jump` can also include the
  snapshot `revision`. `clear` keeps only the current song; `shuffle` shuffles all upcoming
  songs once. Both operate on the whole queue, including songs outside this window.
- Use the UUID from the queue state being edited (36 characters, `8-4-4-4-12` hex digits).
  The relay checks its shape; the host checks the revision and queue bounds before applying edits.
  The host sends `occurrences` aligned with the queue, with distinct IDs even for repeated songs.
  These are independent of listener attribution. A reordered snapshot invalidates old row indices.
- The host can reply to the request's `from` ID with
  `{"t":"reject","to":"<memberId>","reason":"stale"}` or reason `"unavailable"`.
  Only that guest receives `{"t":"error","code":"stale"}` or `{"t":"error","code":"unavailable"}`.
  Neither error closes the socket.
