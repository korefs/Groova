# Groova desktop performance tests

[The runner](../tools/performance.py) launches the desktop app, drives it with test data, and records one JSON object per process. Use it alongside the [regular checks](../CONTRIBUTING.md#building-and-checking), not instead of them. A passing run means the scenario worked and met its explicit checks, not that every metric improved.

## Run locally

Use a graphical desktop session with an audio output, Python 3, and a [release build](../README.md#build-from-source). The app runs muted and off-screen, not headless. Home and Library still need network access. Local media tests need `ffmpeg` on `PATH` with `libmp3lame` and, for video, `libx264`. The runner reads process statistics with `ps` on macOS and Linux and needs the Python package `psutil` on Windows. Use `groova.exe` on Windows.

From the repository root:

```sh
cargo build --locked --release
python3 tools/performance.py target/release/groova --output target/quick.jsonl
```

The default cases are `startup index selection short large seek idle`. Each gets a disposable `YTM_DATA_DIR`, except that the two `startup` launches share one profile. The runner clears inherited `YTM_*` variables, generates the media once per invocation, and removes temporary profiles, fixtures, and logs on exit. Output is **appended**: choose a new output file for each build and experiment. Don't commit profiles or raw app logs.

### Compare two builds

Use the same hardware, renderer, toolchain, build settings and power mode. Save the reference executable separately before building the candidate. For a reference from before `YTM_PERF` was added, run:

```sh
python3 tools/performance.py /path/to/groova-before --legacy \
  --cases startup index thumbs short large idle --repeat 3 --output target/before.jsonl
python3 tools/performance.py target/release/groova \
  --cases startup index thumbs short large idle --repeat 3 --output target/after.jsonl
```

For two instrumented builds, omit `--legacy` and use the same cases on both sides. Legacy mode supports only the six cases above. It looks for the first memory log, a usable index (no `.bad` file), and a playback start for audio cases. It stops the old process externally after sampling; the instrumented build must quit normally, including flushing pending saves. Don't compare exit times or treat missing legacy counters as zeros.

Group rows by `case`, check `ok` and `cached`, and compare medians of the same fields. `startup` produces `cold` and `warm`, so the commands above each produce 21 rows. Report the first launch and the spread as well: a new profile doesn't clear OS caches, and the first launch of a binary can be much slower. Alternate build order and repeat more often before drawing conclusions from small differences. Record any build overrides; for example, on a memory-constrained machine the following must be applied to **both** builds, and isn't the shipping profile:

```sh
CARGO_INCREMENTAL=0 CARGO_PROFILE_RELEASE_LTO=off CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16 \
  cargo build --locked --release -j 3
```

### Playback, video, and long sessions

```sh
python3 tools/performance.py target/release/groova \
  --cases selection seek gapless crossfade 720p 1080p minimized tray switch \
  --output target/playback.jsonl
python3 tools/performance.py target/release/groova --cases soak --output target/soak.jsonl
```

Keep the machine awake for the two-hour run. The audio fixtures are a 30-second, 320 kbps MP3 and a roughly 30-minute loop of it. Different track IDs share the same real file. This exercises the player and prefetch, not a cold disk for every song. A loopback-only server supplies 30 fps fragmented H.264 to the normal video playback path. No video account is required.

### Memory and energy

```sh
python3 tools/performance.py target/release/groova --mac-energy \
  --cases idle idle-draw 720p 1080p --output target/energy.jsonl
python3 tools/performance.py target/release/groova --mac-energy \
  --cases tray minimized --hidden-seconds 90 --output target/hidden.jsonl
python3 -B -m unittest discover -s tools
```

`--hidden-seconds` works on all platforms. It changes only `tray` and `minimized` (12 seconds by default, up to 1,790). Runs of 30 seconds or more use the longer MP3 to avoid a handoff. Run well past 60 seconds to include the hidden-window cache cleanup. Compare equal durations with the same audio device. `idle-draw` asks for the first-launch window size and draws even if the off-screen window is covered. `idle` uses the larger test window and respects occlusion. Compare each case only against itself: display scaling, window size and the number of compositor buffers can change memory use substantially.

`--mac-energy` is optional and macOS-only. It samples the app with `proc_pid_rusage` and reads the system battery before and after the process runs. No extra collection runs in the app. Keep the display, power source, power mode and other workloads steady, alternate builds and avoid profiling during comparisons. Short trials can measure very different power at similar CPU usage. For battery life, use long repeated unplugged sessions with an idle control and the same workload; the readings below alone cannot establish extra hours of playback.

### Optional cases

- `room`: start a [local relay](../server/README.md#develop-and-test) first. Do not deploy or use the production `test` environment. The runner starts two isolated profiles, uses a fresh room code, points both at `ws://127.0.0.1:8787` (`--port` overrides the port), and disables external STUN. Each profile has its own synthetic library. Both `host` and `guest` must pass.
- `account`: **only** use a dedicated test account and a separate, already signed-in test profile. Opt in by placing an empty `.groova-benchmark` file in that directory. The profile is used in place, not copied or deleted. Normal startup may change its settings, refresh its session, and sync downloads. Never use a personal profile. This checks sign-in and Library loading, not Premium media access or an upload to a live account.

```sh
python3 tools/performance.py target/release/groova --cases room --output target/room.jsonl
python3 tools/performance.py target/release/groova --cases account \
  --test-account /path/to/dedicated-test-profile --output target/account.jsonl
```

## What the runner checks

The runner exits nonzero if any case fails. All instrumented processes must exit normally, have process samples, load the downloads index and log no errors or panics. A logged output device glitch or error also fails the run, even if playback continues. `audio_warnings` counts log lines, not every glitch: the app rate-limits these warnings. Playback cases also require a first decoded sample and a playing position of at least 500 ms.

| Case | Additional check |
| --- | --- |
| `startup` | First UI and usable Home in a new profile, then again with an existing Home cache. |
| `thumbs` | First UI and usable Home with 10,000 synthetic 1 KiB thumbnail files. Tests directory maintenance, not decoding 10,000 pictures. |
| `index` | First UI and usable Home with 10,000 download records pointing to absent files. Tests index loading, not the Downloads view. |
| `selection` | Open Downloads, select 10,000 playable entries, see at least 10 UI passes and a deferred Home request. |
| `idle`, `idle-draw` | First UI and usable Home, 20 seconds without playback or extra playback probes. `idle-draw` requests a 1200×780 window and bypasses occlusion. |
| `short`, `large` | Prefetch the next fixture; sampled audio blocks total more than zero and at most 20 MiB. |
| `seek` | Seek to 900 seconds, pass 800 seconds, then return to a position from 2 to under 20 seconds. |
| `gapless`, `crossfade` | Observe the corresponding handoff near the end of the short track. |
| `switch` | At least 101 playback starts (100 skips) in a 125-second scenario. |
| `minimized`, `tray` | Every probe from 5 seconds on shows playback active in the requested state. While hidden, the position advances by at least `duration_s - 5` seconds and reaches at least `duration_s - 3` seconds. |
| `720p`, `1080p` | Requested height, at least 200 frames submitted in 11 seconds, and a nonempty ready queue peaking at no more than 48 MiB. |
| `soak` | At least two hours, 6,800 playing probes and four starts including gapless handoffs. Inspect the RSS series separately for growth. |
| `room` | Both connected players jump from below 8 seconds to at least 14.5 seconds on adjacent playing probes after the host seeks. This is not a precise synchronization measurement. |
| `account` | Signed in and Library loaded in the same probe. |

## Read the measurements

Detailed timings are off by default. The runner enables `YTM_PERF=1` and `YTM_MEM=1`. For a manual run, set `YTM_PERF=1` and point `YTM_DATA_DIR` at an isolated profile. `perf:` and `mem:` lines are local diagnostics. Instrumentation and extra repaints add overhead.

- `ui_wall_ms` is measured outside the app from launch until the first `mem:` line. `home_write_ms` is the first observed change to `home.json`. These are cross-version proxies, **not** screen presentation or Home readiness.
- `stages_ms` contains timestamps relative to entry into `main`. `graphics_start` and `graphics_ready` bracket graphics setup. `first_ui` marks the first completed UI pass. `first_render_bound` uses the next distinct frame as an estimated upper bound, not a monitor timestamp. `home_ready` requires Home with nonempty shelves and no Now Playing or mini player covering it. A cached Home can be usable well before the refresh finishes.
- `downloads_ready` marks publication of the index and reverse lookup, before the file scan finishes. `downloads_list` marks delivery to the Downloads view; `playlists_ready` marks the offline snapshot merge. `deferred_home` marks the request, not the response.
- `decoder_ms` is the elapsed time reported by the first playback request when its decoder is ready. `stages_ms.first_sample` is the first decoded sample pulled by the mixer, relative to `main`, not audible output latency. `ui_p95_ms` is the 95th percentile of UI pass durations, not GPU time or the interval between frames.
- `samples` contains `[elapsed_seconds, resident_MiB, cumulative_CPU_seconds]` for the app process, about every 100 ms initially, 250 ms after 3 seconds, and 5 seconds after 1 minute. `peak_mib` is the largest RSS sample, not the OS high-water mark. `steady_mib` is the median RSS of samples from 5 seconds up to the requested `duration_s`, excluding shutdown. For longer runs, the first minute has many more samples per second. Inspect the later samples separately to see what happened after cleanup.
- `cpu_pct` needs two samples in that same window; 100% is one CPU core. Short sessions and coarse process timers can round to zero. `elapsed_s` includes startup and shutdown.
- With `--mac-energy`, `footprint_mib` is the median physical footprint in the same window, **not** RSS. `peak_footprint_mib` is the largest lifetime peak reported by the OS through the last reading, including startup. `instructions_s` and `interrupt_wakeups_s` are rates over the window.
- `cpu_energy_j` is the change in the process's `ri_energy_nj` counter in joules. `cpu_mw` is the average CPU power over `energy_window_s` (first to last eligible reading). These measurements don't include the whole display, GPU or system. Missing counters or nonpositive deltas are omitted, not savings.
- `system_battery_start` and `system_battery_end` contain available power source, capacity, voltage, current and update time readings for the **whole machine**. Check `ExternalConnected` and `UpdateTime`: the OS may report the same reading twice. No battery data is recorded unless both snapshots are available.
- `buffers` and `audio_mib` are sampled maxima for live streams and their compressed blocks. `queued_mib` counts ready video pixels, not decoder, pool, texture, or GPU memory. `presented` counts frames handed to the UI for texture updates. None of these counters represents total process memory or proves uninterrupted, artifact-free playback.

Use the startup targets (median under 500 ms cached and 1 second uncached), Home peak RSS under 130 MiB, and idle CPU under 1% as comparison goals on matched hardware, not portable pass conditions. Report UI and Home timings separately. For long sessions, inspect multiple steady-state windows: paging and working-set trimming can change RSS without changes in live allocations. Check real devices, slow disks, signed-in playback, and visual and audio quality separately before release.
