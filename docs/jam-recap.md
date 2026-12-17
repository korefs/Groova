# Jam Recap — proposal for validation

**Status: design only.** No new collection, storage or sharing until the scope is approved.

## What the listener would see

After leaving a jam or ending it as host, offer an optional summary with the time spent together, people present, songs heard, most requested tracks, contributions by listener and manual skips. Explore two separate actions: save a playlist to the listener’s own library, or preview and export a shareable card. Neither happens automatically.

## Decisions to validate

- Should the recap cover the time each person was present, or the whole room? A late joiner cannot infer earlier events from a playback snapshot.
- How long counts as a listen? Do repeated plays count separately? Count an accepted manual skip only once; never count a natural ending, buffering error or reconnect as a skip.
- Should “favorite” mean most hearts, most plays or a private choice? Confirm whether to show the top contributor and whether to omit skip rankings.
- Should a saved playlist keep repeats and play order? How should unavailable tracks be handled?
- Default to a private recap. Before sharing, let the listener remove names and avatars. Never include a room code, invite, status, account identifiers, private playlists, credentials or audio. Decide retention and consent before storing any session data.

## Proposed validation

1. Review mockups of an empty room, a short two-person jam and a longer session with a host transfer. Pick the metrics and export options first.
2. If approved, prototype local, in-memory totals keyed by queue occurrence and member ID. Do not derive totals from the bounded, translated activity feed. Preserve totals through reconnects without replaying checkpoint actions.
3. Test duplicate tracks, nickname changes, denied requests, direct/relay failover, leaving and rejoining, late arrivals and the last guest leaving. Review the export preview and privacy behavior before rollout.
