# Desktop imports from ytm-rs

## December 16, 2026

Selected changes from [ec8a499…f374f04](https://github.com/grapedjuice/ytm-rs/compare/ec8a499...f374f04), under GPL-3.0-only. The links preserve the original authorship, co-authors and review history. This was a selective port, not a merge. Groova retains its own rooms, relay, branding, update and release workflows.

| Source | Author | Change |
| --- | --- | --- |
| [3b6e4c3](https://github.com/grapedjuice/ytm-rs/commit/3b6e4c306b7f2d318ebce97ee8ce5d0b90dd5f42) | Helbet Mathias | Lyrics: show romanized lines on their own |
| [986e9ee](https://github.com/grapedjuice/ytm-rs/commit/986e9ee4a9e85324304f8f12ccb2115169eccee7) | Carlos | Playlists: suggested songs at the bottom of your own playlists |
| [a561800](https://github.com/grapedjuice/ytm-rs/commit/a56180024ccdf33ad4140d7c51782704b91c523e) | ron boger | Scrolling: lock trackpad scroll gestures to their dominant axis on macOS |
| [60e4a7b](https://github.com/grapedjuice/ytm-rs/commit/60e4a7b0b3a310082480b5b9c10f91689766a9bd) | Helbet Mathias | Lyrics: skip translation for languages you understand |
| [b003f2a](https://github.com/grapedjuice/ytm-rs/commit/b003f2a624feefec6fa0718fedef267d03760297) | Suko | Playback: start yt-dlp streams as soon as YouTube lifts the ad hold |
| [116b130](https://github.com/grapedjuice/ytm-rs/commit/116b1308da6d2b39e585b66af2098ae022d1ad19) | Suko | Song lists: clip long play counts before the heart icon |
| [10abe0c](https://github.com/grapedjuice/ytm-rs/commit/10abe0c1afcf677a7cba2357c8132c1aab7e7164) | Suko | Playback: only use SponsorBlock while a music video is playing |
| [2752538](https://github.com/grapedjuice/ytm-rs/commit/2752538bda2064f3328ebd6814d03247b041eacd) | Suko | Now playing: show audio format and bitrate in Song info and Now playing |
| [3c3b7ad](https://github.com/grapedjuice/ytm-rs/commit/3c3b7ad26b98f06b8d0c9ca34dd0e6b0de4a7a03) | Suko | Lyrics: cap translation cache size and write entries atomically |
| [a1ed1e7](https://github.com/grapedjuice/ytm-rs/commit/a1ed1e780f8093cce407b2a16177233deb7dd53e) | Suko | Shortcuts: press N to toggle Now playing and 0-9 to seek |
| [43b6ab0](https://github.com/grapedjuice/ytm-rs/commit/43b6ab0cb7435a1277bdb6f3ce7e8ec3175be7bc) | Suko | Command palette: add actions for the playing song |
| [b4b6df4](https://github.com/grapedjuice/ytm-rs/commit/b4b6df41671183e47efba8fa1b932a56e6cbe1ad) | Suko | Storage: add opt-in size-limited cache for played songs |
| [cc169a8](https://github.com/grapedjuice/ytm-rs/commit/cc169a862306afb3462ebab824f4008cf33c92be) | Nguyễn Quốc Đoàn | Settings: the proxy password note wraps instead of widening the Network card |
| [013af8d](https://github.com/grapedjuice/ytm-rs/commit/013af8d1b0b622feb564b37696ace85d25050eb9) | Suko | Downloads: add opt-in MP3 conversion |
| [a944c69](https://github.com/grapedjuice/ytm-rs/commit/a944c6900fa9720340fbc47c42e7cc9d1a42c0da) | Twil3akine | Artist pages: build the queue only when starting playback |
| [d3b44e5](https://github.com/grapedjuice/ytm-rs/commit/d3b44e53b903acf6807c6df7bfa5053677fb8038) | Twil3akine | Comments: redraw long threads without copying every reply |
| [051dcfc](https://github.com/grapedjuice/ytm-rs/commit/051dcfcd01c23a353c15c0e80713475190c39f31) | Helbet Mathias | Romanian messages for the included settings and playlist features only |
| [ba01aa3](https://github.com/grapedjuice/ytm-rs/commit/ba01aa3c278ee53084dc2c88668ec927a1b94b60) | Helbet Mathias | Lyrics: find languages without typing accents |
| [c20420d](https://github.com/grapedjuice/ytm-rs/commit/c20420ddd992a6d458b45c0df4c67bc1fa2067f2) | Nguyễn Quốc Đoàn | Player bar: the song menu has the sleep timer too |
| [abd4c48](https://github.com/grapedjuice/ytm-rs/commit/abd4c48bd848eb4ca5a3be70d00981fe54477330) | anhtahaylove | Mini player: show a lyric line that wraps onto two rows whole in the pill. |
| [ffe1062](https://github.com/grapedjuice/ytm-rs/commit/ffe106297f7686886bf1f0e5de1c0a70c662bbd5) | Suko | Player bar: hold Alt over it to see YouTube's most replayed graph |
| [6a6d49b](https://github.com/grapedjuice/ytm-rs/commit/6a6d49b0f7efabe45fb0a4019b50e10b0b69786b) | Suko | Song lists: hold Alt over a song to hear its hook |
| [3731222](https://github.com/grapedjuice/ytm-rs/commit/3731222578def72695d6ad22347155c15a2c4e5b) | grapedjuice | Player bar: the most replayed dot only shows with its graph |
| [5d02a63](https://github.com/grapedjuice/ytm-rs/commit/5d02a63d6db277a72e6dda0eefc46bdd108c3814) | grapedjuice | Home: only the refresh button reloads it |
| [0e1b620](https://github.com/grapedjuice/ytm-rs/commit/0e1b62029ba4f31697163963632951666fe657bd) | Ridho Zahran | Home: Listen again appears when its history is videos only |
| [55be7a6](https://github.com/grapedjuice/ytm-rs/commit/55be7a6ccb55ae918e598741015ca7d26193c03a) | saad | Playback: picking a sound card on Linux no longer reopens it over and over without a sound (#1066) |
| [f374f04](https://github.com/grapedjuice/ytm-rs/commit/f374f0440b7210e226e4a116e43b8376c0422c90) | Jeferson YC | Search: suggestions show again |
| [0cf7894](https://github.com/grapedjuice/ytm-rs/commit/0cf7894c01c31b24c6ba9c5c4830cefc6a9f1578) | saad | Tests: pull requests and main are checked on macOS too |
| [ae05585](https://github.com/grapedjuice/ytm-rs/commit/ae05585d9e52fa6b5819d831957f8ac246787f1e) | saad | CI: update the packages the area label check uses |

The play-count test uses Groova’s existing column layout. The artist play button still defers to Groova’s room controls. The macOS test runner joins the existing Groova test matrix. New desktop messages also have Brazilian Portuguese translations.
