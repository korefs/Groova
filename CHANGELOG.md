# Changelog

## [0.18.0](https://github.com/korefs/Groova/compare/groova-0.17.0...groova-0.18.0) (2027-01-02)


### Features

* **jam:** remember the last Twitch DJ channel ([937f42f](https://github.com/korefs/Groova/commit/937f42fb990c2f22e539579041e99bda0635e7e9))


### Bug Fixes

* **artist:** wrap actions that exceed the available width ([52166bb](https://github.com/korefs/Groova/commit/52166bbf00a015a2281b6ec5c83292ba086a2eb2))
* **artist:** wrap actions that exceed the available width ([#169](https://github.com/korefs/Groova/issues/169)) ([19c2f84](https://github.com/korefs/Groova/commit/19c2f84df281085ad1afe7618b94d6122089b467))
* **queue:** suspend selection controls while settings cover the queue ([aa920c1](https://github.com/korefs/Groova/commit/aa920c1e4542bf2a0dc201732bcbe75f617bf719))
* **queue:** suspend selection controls while settings cover the queue ([#167](https://github.com/korefs/Groova/issues/167)) ([104b157](https://github.com/korefs/Groova/commit/104b1570df73881f7df9aef30c3c9bea4cb97ca7))
* **shader:** discard stale video frames before queuing new cover art ([3cd7188](https://github.com/korefs/Groova/commit/3cd718829412ac5b93f6d782253bfcf98a29ff4f))
* **shader:** discard stale video frames before queuing new cover art ([#168](https://github.com/korefs/Groova/issues/168)) ([757f7ea](https://github.com/korefs/Groova/commit/757f7ea7a01146e5ff82e06a579fc03ccf782224))

## [0.17.0](https://github.com/korefs/Groova/compare/groova-0.16.0...groova-0.17.0) (2027-01-02)


### Features

* **jam:** let party guests request songs from a browser without audio playback ([67b3fdf](https://github.com/korefs/Groova/commit/67b3fdf2f6d1daf426462a99b596d2310db2707b))

## [0.16.0](https://github.com/korefs/Groova/compare/groova-0.15.0...groova-0.16.0) (2027-01-02)


### Features

* **jam:** let hosts accept song requests from Twitch chat ([cbd9ac8](https://github.com/korefs/Groova/commit/cbd9ac8d5145728efa14a475d88b34b18f9a7ac9))
* **jam:** let hosts accept song requests from Twitch chat ([3f14dc6](https://github.com/korefs/Groova/commit/3f14dc6557d844a8418b5760d612bd89adb8d6c3))


### Bug Fixes

* **lyrics:** center overlapping voices within the visible mini card band ([#158](https://github.com/korefs/Groova/issues/158)) ([d587237](https://github.com/korefs/Groova/commit/d587237c3048b5a8f94addf94edc37422796d703))
* **lyrics:** center the latest overlapping voice in short mini cards ([949371a](https://github.com/korefs/Groova/commit/949371a2d146f3d01eb16dc8f126aa38bba6f9c7))
* **lyrics:** check overlapping voices against the visible card band ([689a67c](https://github.com/korefs/Groova/commit/689a67cbddb318d133304b3724c37806af31ec84))
* **lyrics:** keep Telugu graphemes together in karaoke ([#161](https://github.com/korefs/Groova/issues/161)) ([27ad55f](https://github.com/korefs/Groova/commit/27ad55f5b297d4679904d16b777e3e8c6237a066))
* **lyrics:** preserve hour stamps and repeated vocal parts in LRC ([da17285](https://github.com/korefs/Groova/commit/da17285a6086f86c21888392d2aec1d175b8bcb7))
* **lyrics:** preserve LRC timestamps and vocal parts ([#160](https://github.com/korefs/Groova/issues/160)) ([af26e7f](https://github.com/korefs/Groova/commit/af26e7fca455a71cbb7b34653bf7ac526a412a18))
* **lyrics:** retain the separator before a background singer label ([1258d01](https://github.com/korefs/Groova/commit/1258d013e2be26f128644b3288716e7a89a5ad66))
* **lyrics:** wrap karaoke at grapheme boundaries and sweep Telugu words together ([9b98f3c](https://github.com/korefs/Groova/commit/9b98f3c9a0d2b7dbb9d57159a8d3ca371fad93db))
* **playback:** keep a paused queue waiting across late end events ([0ce7a14](https://github.com/korefs/Groova/commit/0ce7a14a490a8719e8d9e0d7b5e312cf03d91c68))
* **playback:** preserve pause while the queue loads ([#162](https://github.com/korefs/Groova/issues/162)) ([c025df8](https://github.com/korefs/Groova/commit/c025df8add433dd1148215e77af4424ea5256ff9))
* **playback:** preserve paused seek position across late end events ([d6cd0aa](https://github.com/korefs/Groova/commit/d6cd0aa8338fb50af4b012c9b7f0860908abed26))
* **playback:** respect pause while waiting for the queue to grow ([8f2da14](https://github.com/korefs/Groova/commit/8f2da14d16d3ea1a6d2b95adfd2f424f5015a4a4))
* **ytm:** reject overflowing and incomplete durations ([dafe926](https://github.com/korefs/Groova/commit/dafe92613fe61c1bcd4a428b51d3ce3bfb133392))
* **ytm:** reject overflowing and incomplete durations ([#157](https://github.com/korefs/Groova/issues/157)) ([91e40c1](https://github.com/korefs/Groova/commit/91e40c1422894caa2da7c9991ed7b110b7af712a))

## [0.15.0](https://github.com/korefs/Groova/compare/groova-0.14.0...groova-0.15.0) (2026-12-30)


### Features

* **lyrics:** match language exceptions by native and English names ([e4d1749](https://github.com/korefs/Groova/commit/e4d174901bede68609b5c97a8ae2677282dfe799))
* **lyrics:** match language exceptions by native and English names ([#148](https://github.com/korefs/Groova/issues/148)) ([43c8c82](https://github.com/korefs/Groova/commit/43c8c825f7704658b2f2325af5ddb59c2a612437))
* **mini:** optionally snap the pill after a drag ([b155b7b](https://github.com/korefs/Groova/commit/b155b7b587b1e3aa6edcb460617f06f9c13208fb))
* **mini:** optionally snap the pill after a drag ([#137](https://github.com/korefs/Groova/issues/137)) ([3dd2348](https://github.com/korefs/Groova/commit/3dd2348f6fc809595767535925ee270d6df3dcba))
* **settings:** filter song info languages and countries locally ([07295c2](https://github.com/korefs/Groova/commit/07295c2678f18dcf1b6a3718c8231ecad009eebc))
* **settings:** filter song info languages and countries locally ([#149](https://github.com/korefs/Groova/issues/149)) ([c4dcfe8](https://github.com/korefs/Groova/commit/c4dcfe876eeb6bddf5210bf877469aec01f1c38a))


### Bug Fixes

* **i18n:** fill missing scrollbar settings in 21 locales ([46e0019](https://github.com/korefs/Groova/commit/46e0019ea6eadd4bf26ca8b04f1f1175c00c2249))
* **i18n:** fill missing scrollbar settings in 21 locales ([#151](https://github.com/korefs/Groova/issues/151)) ([f399701](https://github.com/korefs/Groova/commit/f3997019ec11b555d309237920dddceb203e5c29))
* **i18n:** fill missing translations without replacing existing messages ([#107](https://github.com/korefs/Groova/issues/107)) ([b77f8af](https://github.com/korefs/Groova/commit/b77f8afa1f691c4c516db80d42d7a30c1e4327c9))
* **i18n:** preserve Russian and Ukrainian counts ending in one ([ab404b3](https://github.com/korefs/Groova/commit/ab404b3451c5d3b518e331afb4446c5e29b1d4bc))
* **i18n:** preserve Russian and Ukrainian counts ending in one ([#138](https://github.com/korefs/Groova/issues/138)) ([2217065](https://github.com/korefs/Groova/commit/22170652ce9346d28d86406ad1781ae726727003))
* **linux:** update zbus and zvariant for RustSec 2026-0740 and 0741 ([4e765af](https://github.com/korefs/Groova/commit/4e765af45dfa6707a67256e11a18460a055cf9ef))
* **linux:** update zbus and zvariant for RustSec 2026-0740 and 0741 ([#155](https://github.com/korefs/Groova/issues/155)) ([04566fc](https://github.com/korefs/Groova/commit/04566fc84746530aca7d6f5141a6952ff4b446b2))
* **lyrics:** expand repeated LRC timestamps in stable order ([dc610dc](https://github.com/korefs/Groova/commit/dc610dc2a5589abe5826e1aebb9c1f9b80b1c9e3))
* **lyrics:** expand repeated LRC timestamps in stable order ([#139](https://github.com/korefs/Groova/issues/139)) ([fec0e65](https://github.com/korefs/Groova/commit/fec0e65703d329318a61073cce62e8db2c0abd61))
* **media:** refresh macOS progress on repeated starts ([038c37e](https://github.com/korefs/Groova/commit/038c37ec2d7193b35d0fe8695cb302cc26888d11))
* **media:** refresh macOS progress on repeated starts ([#140](https://github.com/korefs/Groova/issues/140)) ([755924a](https://github.com/korefs/Groova/commit/755924a39c8c0dfbf4413be6c97f5d863d0ff518))
* **mini:** clip lyrics clear of hover and keyboard controls ([4d4c6ee](https://github.com/korefs/Groova/commit/4d4c6eeb02245cc2351ef2a4931a9820fcf925b8))
* **mini:** clip lyrics clear of hover and keyboard controls ([#145](https://github.com/korefs/Groova/issues/145)) ([efb9b2a](https://github.com/korefs/Groova/commit/efb9b2a24ada0fa94d20a0d990134f8650196a22))
* **mini:** contain cover art within the card radius ([3a1065d](https://github.com/korefs/Groova/commit/3a1065d99eeb70a19ee2bcbf222230d98394a99a))
* **mini:** contain cover art within the card radius ([#150](https://github.com/korefs/Groova/issues/150)) ([1508688](https://github.com/korefs/Groova/commit/15086888465081ce5b6bf26de38286a286c1e7f1))
* **mini:** fade the previous lyric row only when the voice changes rows ([fdf36ef](https://github.com/korefs/Groova/commit/fdf36efc81275b524ec395d31819584e3b8b44bb))
* **mini:** follow timed backing vocals in the lyrics pill ([207a6da](https://github.com/korefs/Groova/commit/207a6dac1e447b98a83a2718703b8163251c944c))
* **mini:** follow timed backing vocals in the lyrics pill ([#143](https://github.com/korefs/Groova/issues/143)) ([cad301d](https://github.com/korefs/Groova/commit/cad301dce6e01286c5970bd650967a3c8b573ccf))
* **mini:** keep adjacent lyric lines outside the resting pill ([1c540bd](https://github.com/korefs/Groova/commit/1c540bdf3d1e6fa69d03eaf77706521b99586e33))
* **mini:** keep adjacent lyric lines outside the resting pill ([#144](https://github.com/korefs/Groova/issues/144)) ([8cfaf86](https://github.com/korefs/Groova/commit/8cfaf86634b685772f5ab222909144c80fe29939))
* **mini:** match remote cover corners to the card ([493d0d7](https://github.com/korefs/Groova/commit/493d0d7eb00a766bb4aac1808c8b364dc93b09e0))
* **pip:** start quick video drags at the background press ([6e2aea6](https://github.com/korefs/Groova/commit/6e2aea649b49aa913e32e932d8c247e4ba7aa90f))
* **pip:** start quick video drags at the background press ([#141](https://github.com/korefs/Groova/issues/141)) ([dc80ea4](https://github.com/korefs/Groova/commit/dc80ea4e841acad543788c20ffd3ba49045b9e51))
* **player:** center the song and video switch on measured labels ([e716c78](https://github.com/korefs/Groova/commit/e716c789e4945199a58882d7d006eac5a3da3c3c))
* **player:** center the song and video switch on measured labels ([#154](https://github.com/korefs/Groova/issues/154)) ([225d3f7](https://github.com/korefs/Groova/commit/225d3f76c5acec6f831b9af96720b8c646993636))
* **queue:** keep the playing track locked for Jam guests ([401a6e7](https://github.com/korefs/Groova/commit/401a6e73a997e6a9610204047a49f5a64117cfea))
* **queue:** let the playing row move without scrolling on drop ([1aefe9b](https://github.com/korefs/Groova/commit/1aefe9b55e5f461b60051e70b8aaf22ec05df52f))
* **queue:** let the playing row move without scrolling on drop ([#146](https://github.com/korefs/Groova/issues/146)) ([f822dcd](https://github.com/korefs/Groova/commit/f822dcd6136b54e2fd360328570015ac178c9d67))
* **rows:** keep the hand cursor until a drag starts ([787c513](https://github.com/korefs/Groova/commit/787c5134f394a05d63b2243b1bce3c9f96af0b6a))
* **rows:** keep the hand cursor until a drag starts ([#147](https://github.com/korefs/Groova/issues/147)) ([27f55d3](https://github.com/korefs/Groova/commit/27f55d35d744c06e1a29a0ad51b9a7d7c5cbbc20))
* **settings:** include localized button labels in search ([48cc631](https://github.com/korefs/Groova/commit/48cc631f4fe92946fe09b1fb0cf05a2c1b4613c5))
* **settings:** include localized button labels in search ([#153](https://github.com/korefs/Groova/issues/153)) ([4251ada](https://github.com/korefs/Groova/commit/4251adac723d07a13c50ace5dee5e8ad3a57f0cc))
* **window:** refresh minimum size on initial scale changes ([#156](https://github.com/korefs/Groova/issues/156)) ([b62145e](https://github.com/korefs/Groova/commit/b62145e9c1417ff40f15b2af6f57dd4da8518d2a))
* **window:** refresh size limits before the first mini player switch ([da2f4e0](https://github.com/korefs/Groova/commit/da2f4e0002bc6f7ceebb5c92e22cd1a829da5d8b))


### Performance Improvements

* **settings:** reuse saved window preferences across repaints ([c05c150](https://github.com/korefs/Groova/commit/c05c1501c78cc4fa748da16e6e16f368330bfdf3))
* **settings:** reuse saved window preferences across repaints ([#142](https://github.com/korefs/Groova/issues/142)) ([e4598d7](https://github.com/korefs/Groova/commit/e4598d7e25dde0895c777ee62f8404cc6cc831cc))

## [0.14.0](https://github.com/korefs/Groova/compare/groova-0.13.0...groova-0.14.0) (2026-12-26)


### Features

* **ytdlp:** mirror verified releases for offline previews ([#128](https://github.com/korefs/Groova/issues/128)) ([989570c](https://github.com/korefs/Groova/commit/989570c4f48e0592d56901c809d3ab1ee2564af5))


### Bug Fixes

* **discord:** pace presence updates and send the latest state ([43ab102](https://github.com/korefs/Groova/commit/43ab10208d62860e7446a0d344d7020fa2bedef0))
* **discord:** pace presence updates and send the latest state ([#129](https://github.com/korefs/Groova/issues/129)) ([b4c7368](https://github.com/korefs/Groova/commit/b4c73686266057b6a744d4ef5bc0ff46e6a75759))
* **lyrics:** keep manual search above seek bar overlays ([9949081](https://github.com/korefs/Groova/commit/99490817c8ef6ee7f90a01db9120160c16b2d8f4))
* **lyrics:** keep manual search above seek bar overlays ([#130](https://github.com/korefs/Groova/issues/130)) ([be9779a](https://github.com/korefs/Groova/commit/be9779a70f3582ea04d2330fc18beaa3abc71d84))
* **mini:** start quick drags from the strip or pill background ([d905880](https://github.com/korefs/Groova/commit/d905880ca2d63266829bb800c35f5712b1716c2c))
* **mini:** start quick drags from the strip or pill background ([#133](https://github.com/korefs/Groova/issues/133)) ([3854826](https://github.com/korefs/Groova/commit/3854826196d8a407810f90cd62b083f89d988aae))
* **queue:** cancel pending additions on clear and preserve play next ([9db3ae1](https://github.com/korefs/Groova/commit/9db3ae109cd5e94e73eeae4d73df1cd1280fcc0e))
* **queue:** cancel pending additions on clear and preserve play next ([#131](https://github.com/korefs/Groova/issues/131)) ([47bab11](https://github.com/korefs/Groova/commit/47bab11bba4d8568129fb6e2d3a0b53adf86d0cb))

## [0.13.0](https://github.com/korefs/Groova/compare/groova-0.12.0...groova-0.13.0) (2026-12-25)


### Features

* **auth:** reuse signed-in browser sessions ([9336adb](https://github.com/korefs/Groova/commit/9336adb4ddc8c6c399abaf72d4dac2bc822ac511))
* **auth:** reuse signed-in browser sessions ([45aa9ca](https://github.com/korefs/Groova/commit/45aa9ca7ae45024bae3df4c2811461f6d1ea507e))
* **charts:** choose a country without changing the app region ([4e94158](https://github.com/korefs/Groova/commit/4e941582cf5838e9a0755815bdf779e4a5e4156d))
* **charts:** choose a country without changing the app region ([#108](https://github.com/korefs/Groova/issues/108)) ([38decb3](https://github.com/korefs/Groova/commit/38decb357d9328bffc26d24274b69d52d51c0032))
* **tv:** add DLNA audio and lyrics casting ([8e3b062](https://github.com/korefs/Groova/commit/8e3b0628f4157ac7d7fb9a2363ee3a199357eb9f))
* **tv:** add DLNA audio and lyrics casting ([3871d73](https://github.com/korefs/Groova/commit/3871d7315058cefb76d11691a8ec68123b85d0bd))


### Bug Fixes

* **ci:** classify browser cookies under integrations ([fcf14d9](https://github.com/korefs/Groova/commit/fcf14d9ed55b605f14466c2b30868a46e791de2d))
* **ci:** classify browser cookies under integrations ([3337901](https://github.com/korefs/Groova/commit/3337901cb42b43bfd85a25aa28f3eee7f4481343))
* **ci:** compile home_dir only on platforms that use it ([e2846e3](https://github.com/korefs/Groova/commit/e2846e373447f9281d2a8499ec84d5a83b54583c))
* **covers:** show saved artwork while the network stalls ([e1e5b60](https://github.com/korefs/Groova/commit/e1e5b6067c06f5d9e4a214dc906443fad6265f68))
* **covers:** show saved artwork while the network stalls ([#125](https://github.com/korefs/Groova/issues/125)) ([aaf6c27](https://github.com/korefs/Groova/commit/aaf6c2714a7f70f9befcc282c878b17eb111871c))
* **downloads:** allow retry after an explicit playlist download fails offline ([f42a7af](https://github.com/korefs/Groova/commit/f42a7af4d86900fda99312d41545fa8737961cf2))
* **downloads:** silence offline errors from background browsing ([4bd5b4b](https://github.com/korefs/Groova/commit/4bd5b4b47a56ffe75d33d0f9ca8d86169fb1e0c0))
* **downloads:** silence offline errors from background browsing ([#124](https://github.com/korefs/Groova/issues/124)) ([26edcbd](https://github.com/korefs/Groova/commit/26edcbd6f88285154e2a5de5f6ffc794b27982fd))
* **i18n:** fill missing chart country and player likes labels ([c4040fd](https://github.com/korefs/Groova/commit/c4040fd6c1b6cb10b4a8253de1f6d17b0a7866ed))
* **i18n:** fill missing chart country and player likes labels ([#126](https://github.com/korefs/Groova/issues/126)) ([35e8356](https://github.com/korefs/Groova/commit/35e83564a58b4adc9ed75dc74d3dba1e1ec84c61))
* **i18n:** update lyrics source and classic title bar help ([1548339](https://github.com/korefs/Groova/commit/15483394854c1600e136848f77dcfc63da0b9d4d))
* **i18n:** update lyrics source and classic title bar help ([#113](https://github.com/korefs/Groova/issues/113)) ([db99508](https://github.com/korefs/Groova/commit/db99508cc4bc72cd85822480342c7605a1cc6057))
* **i18n:** use Turkish capitals in uppercase headings ([0f8ce5e](https://github.com/korefs/Groova/commit/0f8ce5ef776393a2fc806ea37625cee82b24c280))
* **i18n:** use Turkish capitals in uppercase headings ([#123](https://github.com/korefs/Groova/issues/123)) ([8437f9b](https://github.com/korefs/Groova/commit/8437f9bf13e4adc5596c1e88814cd9553fd6ae09))
* **labels:** classify DLNA and TV streaming files under playback ([7954a4e](https://github.com/korefs/Groova/commit/7954a4e56de25ed82b1d69e89f62a192d8d90b00))
* **labels:** merge DLNA playback area coverage ([#118](https://github.com/korefs/Groova/issues/118)) ([c0f9cdd](https://github.com/korefs/Groova/commit/c0f9cddce6811a6a8a152abe2c0035297b060b0b))
* **library:** read saved playlists and pagination from wrapped grids ([871b778](https://github.com/korefs/Groova/commit/871b7787f3909cf647234ec3633e7dcc98fcb53d))
* **library:** read saved playlists and pagination from wrapped grids ([#127](https://github.com/korefs/Groova/issues/127)) ([4feb4bb](https://github.com/korefs/Groova/commit/4feb4bb27c0f2583d019a65c32c86e0ed64d437f))
* **lyrics:** read whole LRC offsets as milliseconds ([323873d](https://github.com/korefs/Groova/commit/323873d7b554d1f62892e5d8a47f559290b9ea8a))
* **lyrics:** read whole LRC offsets as milliseconds ([#112](https://github.com/korefs/Groova/issues/112)) ([4e44382](https://github.com/korefs/Groova/commit/4e44382c0b6a245f959006b85cfd44a89dc32eab))
* **mini:** keep solo lyrics aligned in the pill ([#116](https://github.com/korefs/Groova/issues/116)) ([503187f](https://github.com/korefs/Groova/commit/503187fab3ae890b0dd930a2ef70f05d23170280))
* **mini:** keep solo lyrics on the reading edge in the pill ([a75ceaa](https://github.com/korefs/Groova/commit/a75ceaa486462c9d834773054bb1dceb64271986))
* **mini:** use the destination display scale on macOS ([6f8995d](https://github.com/korefs/Groova/commit/6f8995d6325181a83bba6412f352619d48dde3e2))
* **mini:** use the destination display scale on macOS ([#110](https://github.com/korefs/Groova/issues/110)) ([c29de06](https://github.com/korefs/Groova/commit/c29de068b5e7ad480aef20c0b0f5f51f63c7e629))
* **playlists:** keep minutes in durations of a day or more ([7de39d5](https://github.com/korefs/Groova/commit/7de39d54d0060fbc56e721ea20ee6c8f3b55fe9c))
* **playlists:** keep minutes in durations of a day or more ([#111](https://github.com/korefs/Groova/issues/111)) ([8e58d1e](https://github.com/korefs/Groova/commit/8e58d1ee71945dac74a8c0ad5bdc9c43304c1a65))
* **playlists:** preserve existing duration translations below a day ([a86349a](https://github.com/korefs/Groova/commit/a86349a29baa7dadcf73b1abd932049ff8d0c6d9))
* **playlists:** show the count once and wait for a known duration ([945a294](https://github.com/korefs/Groova/commit/945a294d5d356fce64f04d58213d4035ed513604))
* **playlists:** show the count once and wait for a known duration ([#115](https://github.com/korefs/Groova/issues/115)) ([d711ea0](https://github.com/korefs/Groova/commit/d711ea08cf601b4628848715e8b63780c667e65c))
* **queue:** keep scrolling within the last row on track changes and resize ([#109](https://github.com/korefs/Groova/issues/109)) ([5941c07](https://github.com/korefs/Groova/commit/5941c07f2e1c15156d5602cdb60876ca061407fa))
* **queue:** keep Up next within the last row on track changes and resize ([76cd0a7](https://github.com/korefs/Groova/commit/76cd0a72db9e54cbb616d8223a082a8e0f3f2756))
* **search:** keep context menus above suggestions on reopen ([acfe063](https://github.com/korefs/Groova/commit/acfe063b50d6385f96535562b5a2bf2d9f40f5af))
* **search:** keep context menus above suggestions on reopen ([#122](https://github.com/korefs/Groova/issues/122)) ([00ee843](https://github.com/korefs/Groova/commit/00ee84322cf79fd6e5f15bcca5a85d3de1d3ee49))
* **shell:** keep sign-in and song titles visible in small windows ([247ac60](https://github.com/korefs/Groova/commit/247ac605be5e59a5628ce130aec4eb6c7d062af8))
* **shell:** keep sign-in and song titles visible in small windows ([#114](https://github.com/korefs/Groova/issues/114)) ([eeedc28](https://github.com/korefs/Groova/commit/eeedc2812475ab5c3a61061129e4635a9e051b09))
* **windows:** prevent title bar flashes on fullscreen refocus ([efe31d4](https://github.com/korefs/Groova/commit/efe31d4f46ed1d12f827a2a535a9935853c38f3f))
* **windows:** prevent title bar flashes on fullscreen refocus ([#105](https://github.com/korefs/Groova/issues/105)) ([b8dc99d](https://github.com/korefs/Groova/commit/b8dc99d133854547ee30686cf7cfef28ce6e3d25))

## [0.12.0](https://github.com/korefs/Groova/compare/groova-0.11.0...groova-0.12.0) (2026-12-22)


### Features

* **player:** show public likes in the heart tooltip ([#98](https://github.com/korefs/Groova/issues/98)) ([436ba38](https://github.com/korefs/Groova/commit/436ba38c3f9ffb3a99a8a8846085f974daba3b55))


### Bug Fixes

* **airplay:** hold audio across seeks and pauses during feedback ([78cfcef](https://github.com/korefs/Groova/commit/78cfcef7b16e6d595f99a686e2a456916b0838df))
* **airplay:** keep buffered sessions alive during playback and pause ([6bdd4e6](https://github.com/korefs/Groova/commit/6bdd4e6acd51efaa2e958a62714e82bc8454f1c9))
* **airplay:** keep buffered sessions alive during playback and pause ([1120ffd](https://github.com/korefs/Groova/commit/1120ffd14c679ca16664d58d3015c989d751c83c))
* **airplay:** keep streaming while feedback is pending ([7ac437d](https://github.com/korefs/Groova/commit/7ac437d10eac88a76f3431c942e0cce1f104fec3))
* **lyrics:** blur upcoming instrumental dots with their line ([94e992c](https://github.com/korefs/Groova/commit/94e992c8766b6624677642e2a0327769e8a59c92))
* **mini:** restore the macOS title bar before sizing the full window ([a4f3b59](https://github.com/korefs/Groova/commit/a4f3b595a22188c96a972d74b776c88db9b2b9d4))
* **mini:** restore the macOS title bar before sizing the full window ([1dea2fb](https://github.com/korefs/Groova/commit/1dea2fb52246a4e6b1fbc4df66316b94dd6e2a59))
* **opus:** account for encoder pre-skip when seeking ([#96](https://github.com/korefs/Groova/issues/96)) ([53b31cb](https://github.com/korefs/Groova/commit/53b31cbad2c5115d3d22404e294746c57323ab37))
* **player:** keep Up next in sync with the queue drawer ([#97](https://github.com/korefs/Groova/issues/97)) ([85d9bf8](https://github.com/korefs/Groova/commit/85d9bf82e9f9a45e99c06152c919280025830154))


### Performance Improvements

* **lyrics:** avoid slicing blurred instrumental dots every frame ([1e03952](https://github.com/korefs/Groova/commit/1e039529dfb43dce1db9631bde7bcaf3fcd615f9))

## [0.11.0](https://github.com/korefs/Groova/compare/groova-0.10.0...groova-0.11.0) (2026-12-21)


### Features

* **appearance:** allow scrollbars on themes that hide them ([77ab35a](https://github.com/korefs/Groova/commit/77ab35a8a252540f3f9857b493a039b614a1ef62))
* **appearance:** allow scrollbars on themes that hide them ([5b253a8](https://github.com/korefs/Groova/commit/5b253a83c0c2aef8e09d843cd4a46c357ac2d229))
* **audio:** filter confirmed disconnected HDMI outputs ([b355358](https://github.com/korefs/Groova/commit/b3553582de33769149c78746593a246a43d7fc8a))
* **audio:** filter confirmed disconnected HDMI outputs ([a0cbfc1](https://github.com/korefs/Groova/commit/a0cbfc136051aefd17cd80e91e6d7a96e8f46bff))
* **jam:** confirm ending sessions and streamline quick start ([3761504](https://github.com/korefs/Groova/commit/376150422148f17a3b104dfe8cbba7a5e720a741))
* **jam:** confirm ending sessions and streamline quick start ([21134e8](https://github.com/korefs/Groova/commit/21134e8cd6510c2830c953bb1561493ce3f43ab7))
* **playback:** opt in to video across tracks ([9337294](https://github.com/korefs/Groova/commit/9337294cab94aa027da4b72de50115e5f5f1b8d0))
* **playback:** opt in to video across tracks ([1b6f226](https://github.com/korefs/Groova/commit/1b6f22634e12f5155e1f9a8ce641cda3eeae3d82))
* **queue:** optionally keep manually queued tracks ([aa59f15](https://github.com/korefs/Groova/commit/aa59f15b04c689cdb92d8b9d5dbe924ee4857ed9))
* **queue:** optionally keep manually queued tracks ([4558545](https://github.com/korefs/Groova/commit/45585457d155a0feeab5fd93dda29c4816164c43))
* **sidebar:** make the settings shortcut optional ([1a62a67](https://github.com/korefs/Groova/commit/1a62a678e1f81a598ab5d1b3c8eea695ab101cd5))
* **sidebar:** make the settings shortcut optional ([751b79f](https://github.com/korefs/Groova/commit/751b79f833271e1a4c8e898ca42fb33c28fde7c8))


### Bug Fixes

* **collections:** compact header actions when space runs out ([d422057](https://github.com/korefs/Groova/commit/d422057b363773a3ad858e3f51170877e03fddd2))
* **collections:** compact header actions when space runs out ([2ac94b7](https://github.com/korefs/Groova/commit/2ac94b7f5a5b465595ed9742398826825ccccd99))
* **lyrics:** localize sync labels in source settings ([4a8bf07](https://github.com/korefs/Groova/commit/4a8bf07334e6443526d129f8bfeb0c523ce0578d))
* **lyrics:** localize sync labels in source settings ([ce5de05](https://github.com/korefs/Groova/commit/ce5de05f45642e5ce76bf4a7124ec3d98201ebf8))
* **mini:** give titles more room when controls appear ([4d21fd1](https://github.com/korefs/Groova/commit/4d21fd1f635b23481c78230f10087bd92a2c9202))
* **mini:** give titles more room when controls appear ([b1d1366](https://github.com/korefs/Groova/commit/b1d136641d94e0781f61fac2acd9bdb55f2d8a28))
* **mini:** keep the last known position across window changes ([e7f2dc4](https://github.com/korefs/Groova/commit/e7f2dc411ebdc24383d1b29944669bc84f334e97))
* **mini:** keep the last known position across window changes ([1556b65](https://github.com/korefs/Groova/commit/1556b65a66202f5e8249d2a5180ce74c8cf9e7c6))
* **mini:** mark the active lyrics button on the pill ([a756048](https://github.com/korefs/Groova/commit/a7560487b390633614dd0fe801f9f727757b45c1))
* **mini:** mark the active lyrics button on the pill ([9256d3b](https://github.com/korefs/Groova/commit/9256d3b05564961c9e73bec0103c8d9bbc31080a))
* **output:** keep the switch thumb visible on pale accents ([c579f14](https://github.com/korefs/Groova/commit/c579f14af5891abfb99038367845a7b2f078700e))
* **output:** keep the switch thumb visible on pale accents ([145d2ed](https://github.com/korefs/Groova/commit/145d2ed3d1aa08a358968077001657d856527fe1))
* **player:** keep the video switch clear of hover actions ([921160a](https://github.com/korefs/Groova/commit/921160a1e205d39bf182d758c2944b3882d12dc2))
* **player:** keep the video switch clear of hover actions ([3e48f14](https://github.com/korefs/Groova/commit/3e48f142e0f36d1e12f298f1b4663b8be1549142))
* **queue:** fill missing durations from local tracks ([66d3818](https://github.com/korefs/Groova/commit/66d3818415a77f845a2834fb7346d44e601d3701))
* **queue:** fill missing durations from local tracks ([9e8a958](https://github.com/korefs/Groova/commit/9e8a9580837a9d496318c632943e805ba954d9ab))
* **queue:** keep carried duplicates out of playlist shuffle slots ([e52b96b](https://github.com/korefs/Groova/commit/e52b96b97107dfcbc0e24bebf2624260adccd7b7))
* **queue:** keep play next ahead of transferred requests during shuffle ([afcd3a8](https://github.com/korefs/Groova/commit/afcd3a894fee7f0ead93b19927255d91245e546d))

## [0.10.0](https://github.com/korefs/Groova/compare/groova-0.9.0...groova-0.10.0) (2026-12-20)


### Features

* **player:** browse songs similar to the current track ([98c226b](https://github.com/korefs/Groova/commit/98c226b84836d64fb023b823c38bd5a6c1b22e84))
* **player:** browse songs similar to the current track ([1079793](https://github.com/korefs/Groova/commit/1079793252d385b7b380ee3f717f7a4aeacf4147))
* **search:** add jam search results to the queue ([bf0562d](https://github.com/korefs/Groova/commit/bf0562dc24224092759abf3683b5e9feab4bc513))
* **search:** add jam search results to the queue ([36d2111](https://github.com/korefs/Groova/commit/36d21111a8b6b66858209aa4e7c27b9ff4246264))
* **sharing:** share songs through Groova music links ([83b88c7](https://github.com/korefs/Groova/commit/83b88c78a82ff2d76722f1282c32f87644af4d99))
* **sharing:** share songs through Groova music links ([2f7803b](https://github.com/korefs/Groova/commit/2f7803b448e50c5cb21ca47515ab8d224b049c1d))
* **tray:** show or hide the window once per click gesture ([40b8695](https://github.com/korefs/Groova/commit/40b8695d9ba3adc57cb10af724001560af62f85e))
* **tray:** show or hide the window once per click gesture ([6d396a1](https://github.com/korefs/Groova/commit/6d396a1b4e91e980dffe55f9423f552428824e92))
* **update:** add stable and nightly channels for Groova releases ([8805b68](https://github.com/korefs/Groova/commit/8805b68e912ac0b8085daecccc7a4f7b5a88c394))
* **update:** add stable and nightly channels for Groova releases ([0641f34](https://github.com/korefs/Groova/commit/0641f34e6e7ba53dd1d9ef00f1153e33be4a606b))


### Bug Fixes

* **artists:** open complete Wikipedia and license credits ([95b3105](https://github.com/korefs/Groova/commit/95b3105b299bc3ab94a83b8a40f3753ee3a8d72d))
* **artists:** open complete Wikipedia and license credits ([fdef520](https://github.com/korefs/Groova/commit/fdef5203500cdc3a3adc2ee0c761a10bb836181c))
* **home:** read Listen again from the grid without duplicating the carousel ([6a8f133](https://github.com/korefs/Groova/commit/6a8f13366aaa36d4deb68d593fb9a437a326fd32))
* **home:** read Listen again from the grid without duplicating the carousel ([8bea81d](https://github.com/korefs/Groova/commit/8bea81db53f93d5dd6da3b5f4ee8a3192cfc03ac))
* **i18n:** fill missing Japanese messages for playback, settings and playlists ([f49b083](https://github.com/korefs/Groova/commit/f49b08382b7d70e48dd0cf30a0700af28968930f))
* **i18n:** fill missing Japanese messages for playback, settings and playlists ([465888f](https://github.com/korefs/Groova/commit/465888faa4c4ac23fe13ca0c1ebafc9b97be93e3))
* **i18n:** fill missing Romanian playback and audio messages ([9ccb2e2](https://github.com/korefs/Groova/commit/9ccb2e23d6f6404313008196be32df7d87b980a0))
* **i18n:** fill missing Romanian playback and audio messages ([484ab5f](https://github.com/korefs/Groova/commit/484ab5f3b5673e6066eeb0ccdcc8ce00e81af824))
* **i18n:** remove obsolete audio tooltip from Japanese and Romanian ([d517a42](https://github.com/korefs/Groova/commit/d517a424e8c729701693a171d347d32f5c5e46d3))
* **i18n:** remove obsolete audio tooltip from Japanese and Romanian ([97958b2](https://github.com/korefs/Groova/commit/97958b24a5b38abff4539f53cf437be3c0e92a3d))
* **jam:** show elapsed hours and local time for older room activity ([47815c3](https://github.com/korefs/Groova/commit/47815c3308299bb41d9be335535fc0d289503825))
* **jam:** show elapsed hours and local time for older room activity ([c759d00](https://github.com/korefs/Groova/commit/c759d001870b357b26e1a385d653fe0cd1d54a2d))
* **lastfm:** omit likely Japanese readings from reported titles ([166409a](https://github.com/korefs/Groova/commit/166409ae774dfe37e585314ad217564f643209cf))
* **lastfm:** omit likely Japanese readings from reported titles ([#50](https://github.com/korefs/Groova/issues/50)) ([d2e2881](https://github.com/korefs/Groova/commit/d2e2881216f3b21132ffb9d1cf1266759d218694))
* **lastfm:** preserve reissues and record sides in both requests ([e53379b](https://github.com/korefs/Groova/commit/e53379b3c51cb35d6848d9909edc4970cd5ff1ec))
* **playback:** explain unavailable uploads for confirmed free accounts ([#48](https://github.com/korefs/Groova/issues/48)) ([dbcff49](https://github.com/korefs/Groova/commit/dbcff4944dd8db9a485283e1d100ae4ffaa155f5))
* **playback:** restore play and seeking when the queue runs out ([5d7aefc](https://github.com/korefs/Groova/commit/5d7aefca95115791dc8fe743677f303c663e3cce))
* **playback:** restore play and seeking when the queue runs out ([#47](https://github.com/korefs/Groova/issues/47)) ([0e62400](https://github.com/korefs/Groova/commit/0e62400947dc40fb8e80405dcdfb0bcc40b21233))
* **playback:** select the player variant supported by each yt-dlp build ([fd78d22](https://github.com/korefs/Groova/commit/fd78d226a04bd7951b88d17075a3e07adf6ffa29))
* **playback:** select the supported yt-dlp player variant ([#57](https://github.com/korefs/Groova/issues/57)) ([febcfbc](https://github.com/korefs/Groova/commit/febcfbc1ddddd3dcfc38ee273341af8722add772))
* **player:** keep downloaded covers visible offline ([77338e8](https://github.com/korefs/Groova/commit/77338e8bef31fbf16655bc9271bece625e61e5a2))
* **player:** keep downloaded covers visible offline ([#49](https://github.com/korefs/Groova/issues/49)) ([e64895a](https://github.com/korefs/Groova/commit/e64895adc311383115866b54dd4fc5d89d16e9ea))
* **player:** keep the start of Jade’s seek bar clickable in narrow windows ([d4e12b0](https://github.com/korefs/Groova/commit/d4e12b0db765933b5f62e661b4738705eb3a359a))
* **player:** keep the start of Jade’s seek bar clickable in narrow windows ([935a26e](https://github.com/korefs/Groova/commit/935a26e88b9b665ab2ca21aa64a716a13bf4eff6))
* **player:** remove the audio quality pill from now playing ([5ecd753](https://github.com/korefs/Groova/commit/5ecd753d05c387865a4fb06867c9654548a72272))
* **themes:** center Jade’s search bar independently of inline themes ([ae8bbe2](https://github.com/korefs/Groova/commit/ae8bbe2c9424ca97c2d983716c525d04ba94604f))
* **themes:** center the search bar by default when switching to Jade ([21f088a](https://github.com/korefs/Groova/commit/21f088abf8179895fd6c9fcfdb6fb2f0d587b91e))
* **tray:** carry restored visibility through queued clicks ([702302f](https://github.com/korefs/Groova/commit/702302fc8d941c12e9ce029791c11200eddfecc4))
* **windows:** fall back to software rendering when graphics fail ([6e348b8](https://github.com/korefs/Groova/commit/6e348b826dc767bb0e37978d1b48ebaa43ee5e38))
* **windows:** fall back to software rendering when graphics fail ([1f4a276](https://github.com/korefs/Groova/commit/1f4a276f2bc1072f178e91aa1cb026003fd92278))


### Performance Improvements

* prioritize foreground work and instrument app performance ([986d913](https://github.com/korefs/Groova/commit/986d913078e24a6a49cbec805c40d24680b69251))
* prioritize foreground work and instrument app performance ([bad676a](https://github.com/korefs/Groova/commit/bad676a92ec4acff996daab4c2b96b8952e65530))

## [0.9.0](https://github.com/korefs/Groova/compare/groova-0.8.0...groova-0.9.0) (2026-12-17)


### Features

* **audio:** isolate jam previews on the local output ([aa31924](https://github.com/korefs/Groova/commit/aa319242de02da95cb53ba8de11953919b0844bc))
* **jam:** listen privately with Alt or a hold button ([41d39bb](https://github.com/korefs/Groova/commit/41d39bb046d616f6f4f9bfc360c6615ca3a4c037))
* **jam:** preview a song privately while the room keeps playing ([ce22f09](https://github.com/korefs/Groova/commit/ce22f094f75ad0c1b79e0070da3bf4a0532f2de8))
* **themes:** add a dark pane layout with compact Home shortcuts ([4ce3873](https://github.com/korefs/Groova/commit/4ce38733d37ac22d342af7bf02ab71d4864dd053))
* **ui:** show hours on timestamps from one hour onward ([e9f7892](https://github.com/korefs/Groova/commit/e9f7892b03c3b3a83ee9c008253370699ddb34ec))


### Bug Fixes

* **home:** keep recommended songs marked as videos ([7c5744e](https://github.com/korefs/Groova/commit/7c5744e994f6dbd7a7fd38053bccc42785268512))
* **home:** keep recommended songs marked as videos ([3858494](https://github.com/korefs/Groova/commit/385849428875a4c0034815871ca6d83cbb3ab7b1))
* **jam:** defer automatic queue scrolling during private previews ([d9d9163](https://github.com/korefs/Groova/commit/d9d916305095253d5abccb58269c71bd2969ac5d))
* **jam:** recover fresh Option gestures and require a 1.5-second button hold ([3495232](https://github.com/korefs/Groova/commit/34952320cb38eb1199a61e6c2302629e83c9fb0c))
* **landing:** publish downloads and guides to the Worker serving groova.cc ([53a2650](https://github.com/korefs/Groova/commit/53a2650c0faeb7f8e70311255834948b5e46d4f0))
* **landing:** target the production Worker and exclude Finder metadata ([a78b328](https://github.com/korefs/Groova/commit/a78b3284c20d3772534eb483fb3c069fb7d5fef7))
* **network:** distinguish short page diagnostics without exposing URLs ([c3e6f12](https://github.com/korefs/Groova/commit/c3e6f125cc76fa5c3df1d2172a3e66968e95566f))
* **network:** distinguish short page diagnostics without exposing URLs ([74410fd](https://github.com/korefs/Groova/commit/74410fd8128dc264009558379ecec79f4cdad4cc))
* **playlists:** follow bundled continuations on vote-sorted lists ([3bfda9f](https://github.com/korefs/Groova/commit/3bfda9f591481732ba18e199ca0dd7c86a0bcf53))
* **playlists:** follow bundled continuations on vote-sorted lists ([#36](https://github.com/korefs/Groova/issues/36)) ([5bb28fa](https://github.com/korefs/Groova/commit/5bb28faff8a356d33ba5ef6652c7adb6dc9f31d0))
* **queue:** play the cover once and exit implicit selection when cleared ([4703dff](https://github.com/korefs/Groova/commit/4703dffd8cd2e7bfd3572a43410917a34c92e454))
* **queue:** play the cover once and exit implicit selection when cleared ([4cb781c](https://github.com/korefs/Groova/commit/4cb781c9d7f8d6b95d7da35b1058282574ff314c))
* **settings:** match search words without accents ([a1ad186](https://github.com/korefs/Groova/commit/a1ad186ab676bee6da7bd065da64ecb61ddc37da))
* **settings:** match search words without accents ([6c07ee5](https://github.com/korefs/Groova/commit/6c07ee5c440e598a1c9459208667ff6ec08eff6f))
* **themes:** rename the dark green preset to Jade ([e2a55f7](https://github.com/korefs/Groova/commit/e2a55f7722132c78712ab24be8adab284c540da2))
* **themes:** rename the Spotify theme to Jade ([3127402](https://github.com/korefs/Groova/commit/31274020edf4bfedb87134c5695d68882b50c630))


### Performance Improvements

* **lists:** skip metadata folding for empty queries ([33898cb](https://github.com/korefs/Groova/commit/33898cb003fa8096f055a7f6d5fed4174adc282a))
* **lists:** skip metadata folding for empty queries ([5cc6d40](https://github.com/korefs/Groova/commit/5cc6d40b79addc6093505f6351049fd90013351f))

## [0.8.0](https://github.com/korefs/Groova/compare/groova-0.7.1...groova-0.8.0) (2026-12-17)


### Features

* **jam:** keep a dismissible room shortcut in the top bar ([c288199](https://github.com/korefs/Groova/commit/c2881997d1f6d575f2c8c32b485d201e3a236f86))
* **jam:** personalize listeners with headphone cats, nicknames and reactions ([4ec161c](https://github.com/korefs/Groova/commit/4ec161c8640b63e9b7371bd50ba6bd48a66f8ef2))
* **jam:** put the shared song, listeners and upcoming queue first ([050361b](https://github.com/korefs/Groova/commit/050361bab296ee934f42d75828d6a8d8a0ea995b))
* **jam:** randomize the initial cat, color and status for new listeners ([aa2b1a4](https://github.com/korefs/Groova/commit/aa2b1a4b93391768c7863c860189b327755674b1))
* **jam:** retain the latest 30 room interactions ([39ba367](https://github.com/korefs/Groova/commit/39ba367579f4ed6a1f8c803a793cdb75f7150164))
* **jam:** show live room activity and credit playback and queue actions ([74cd9ef](https://github.com/korefs/Groova/commit/74cd9ef2b54e3eafef253fef0a2cc21ee801bb74))
* **jam:** show who changed playback, personalize listeners and add a mini jam ([71cc06c](https://github.com/korefs/Groova/commit/71cc06cbc9764fb7834bae45a427436ea515cc89))
* **jam:** toggle the mini jam beside room settings ([c87ee8a](https://github.com/korefs/Groova/commit/c87ee8a8c5ef570dce140b1cc803dfcc6f5d6291))
* **landing:** add Microsoft Store download link ([1c6d863](https://github.com/korefs/Groova/commit/1c6d863d5a5cc40782bc9d5d470b1d166baac6d2))
* **landing:** add Microsoft Store download link ([27a12a0](https://github.com/korefs/Groova/commit/27a12a0a31562da55f8c9ff782760b758d8c3c3d))
* **landing:** show interactive installation guides for macOS and Windows ZIPs ([74b6118](https://github.com/korefs/Groova/commit/74b6118848a9a0741f70073945168e8a42ceaa89))
* **landing:** show interactive installation guides for macOS and Windows ZIPs ([84930e7](https://github.com/korefs/Groova/commit/84930e7ed2a4d3db19a384adc16ae67c74f22e84))
* **release:** package Store MSIX with builds ([ff140fe](https://github.com/korefs/Groova/commit/ff140fe16f2593edf7dd5b54c331ea63f290a646))
* **release:** package Store MSIX with builds ([15f15d9](https://github.com/korefs/Groova/commit/15f15d9a7e2981885b2c9e3d44b2637e2b688507))


### Bug Fixes

* **jam:** keep only the latest twenty room interactions ([2f1f7f0](https://github.com/korefs/Groova/commit/2f1f7f0f741b3b86afb9811834108f6de0f972fd))
* **jam:** keep the gear highlighted while room settings are open ([e4cf1b8](https://github.com/korefs/Groova/commit/e4cf1b8ea8ad9a4a351f88e242c2fcf5800bde60))

## [0.7.1](https://github.com/korefs/Groova/compare/groova-0.7.0...groova-0.7.1) (2026-12-17)


### Bug Fixes

* **playback:** check cached audio before waiting for Premium status ([4c911d2](https://github.com/korefs/Groova/commit/4c911d25b0283abbf7f57325726cfc953d68f8a4))

## [0.7.0](https://github.com/korefs/Groova/compare/groova-0.6.0...groova-0.7.0) (2026-12-17)


### Features

* **desktop:** add song previews, offline caching and MP3 downloads ([f853b41](https://github.com/korefs/Groova/commit/f853b4181635f80b111b1dbaf31bd1ab2907fc1d))
* **desktop:** add song previews, offline caching and MP3 downloads ([ef33329](https://github.com/korefs/Groova/commit/ef33329d49c460b611493b31667299d378976b7f))
* **jam:** enable guest controls and unlimited songs in new rooms ([a44081e](https://github.com/korefs/Groova/commit/a44081e52d1a5b9cec8c91324ce9480a272b4fdc))
* **ui:** show per-song download progress and highlight sidebar sign-in ([3b849c4](https://github.com/korefs/Groova/commit/3b849c4b101ef55e177c2306f2aad0a45ad06c95))


### Bug Fixes

* **jam:** preserve the host and join order across relay restarts ([7fd29fd](https://github.com/korefs/Groova/commit/7fd29fdbcc73cdf3d14908c0174c6e8974ca4e20))
* **jam:** preserve the host on reconnect and enable guest controls in new rooms ([ffdea0b](https://github.com/korefs/Groova/commit/ffdea0b9e0866d952b7350209ee7d79c15324dfa))

## [0.6.0](https://github.com/korefs/Groova/compare/groova-0.5.0...groova-0.6.0) (2026-12-16)


### Features

* improve desktop defaults and close options ([b770fb6](https://github.com/korefs/Groova/commit/b770fb602f30f3e5b8ae3382441f5aced9d65517))
* improve desktop defaults and close options ([2e94b71](https://github.com/korefs/Groova/commit/2e94b71f7ef1684ed4560d51cb14ae537792e7e4))

## [0.5.0](https://github.com/korefs/Groova/compare/groova-0.4.1...groova-0.5.0) (2026-12-16)


### Features

* improve listen together invitations ([a221190](https://github.com/korefs/Groova/commit/a22119003f6162bf8a1fa05aee32aaaf3adfc1ff))
* improve listen together invitations ([cd6242a](https://github.com/korefs/Groova/commit/cd6242ad44e2b8714cfc61a7ac4c6b202673e67c))


### Bug Fixes

* remove obsolete invitation translations ([bfc02f2](https://github.com/korefs/Groova/commit/bfc02f20c5167342859432b039b4e277f5afa997))

## [0.4.1](https://github.com/korefs/Groova/compare/groova-0.4.0...groova-0.4.1) (2026-12-16)


### Bug Fixes

* **jam:** remove obsolete invitation protocol ([0a96b86](https://github.com/korefs/Groova/commit/0a96b868be0cae6428cc68526addee8cd304509d))
* **jam:** remove obsolete invitation protocol ([3121163](https://github.com/korefs/Groova/commit/3121163313360032ed7dc7a3d9e55b331e3a4e86))
* **windows:** simplify protocol registration ([bfb6041](https://github.com/korefs/Groova/commit/bfb6041298eef13cb0bde868506fd48cc619e830))

## [0.4.0](https://github.com/korefs/Groova/compare/groova-0.3.0...groova-0.4.0) (2026-12-16)


### Features

* **rooms:** localize and brand the invitation page ([7145d54](https://github.com/korefs/Groova/commit/7145d54cc77ecdad70fc87fe91d9a2f0e77d47d8))
* **theme:** use album colors in the Groova preset ([3e8c7eb](https://github.com/korefs/Groova/commit/3e8c7eb7f1d918342c50d2dfd492d0c4c0dedf11))
* **website:** add localized social sharing metadata ([d32787c](https://github.com/korefs/Groova/commit/d32787c057d0e55353125bc005086937c2dcb245))

## [0.3.0](https://github.com/korefs/Groova/compare/groova-0.2.0...groova-0.3.0) (2026-12-16)


### Features

* **windows:** prepare Microsoft Store MSIX package ([04eaad2](https://github.com/korefs/Groova/commit/04eaad2756d81c189cd37a440e20cb4667c4f3c7))
* **windows:** prepare Microsoft Store MSIX package ([4204919](https://github.com/korefs/Groova/commit/4204919736dc48966de7319133532f59874f8c47))

## [0.2.0](https://github.com/korefs/Groova/compare/groova-0.1.0...groova-0.2.0) (2026-12-15)


### Features

* **desktop:** start with Groova and keep existing theme choices and profiles ([1764891](https://github.com/korefs/Groova/commit/17648915d2e48ab85b1846f895e611faedab8ca4))
* **jam:** open groova:// invitations on desktop and keep legacy links working ([52d79d0](https://github.com/korefs/Groova/commit/52d79d0bf39c8e30f774332d2964ca6d99e26053))
* **site:** embed the Groova demo with native playback controls ([44c20d7](https://github.com/korefs/Groova/commit/44c20d715e52960916cef7ba92bc7cdcbdae81f3))
* **site:** localize Groova in Spanish and US English and animate the vinyl ([11ed408](https://github.com/korefs/Groova/commit/11ed408d82ffd208a3699a0eaa2f349dd30fe9d5))
* **updates:** install verified Groova portable releases on quit ([2d54400](https://github.com/korefs/Groova/commit/2d5440070d1a0c63ef69a4973a101cc5540070fc))


### Bug Fixes

* **cards:** keep titles, subtitles and menus inside the card frame ([3e45e40](https://github.com/korefs/Groova/commit/3e45e40e690f406715c8d54070d92e3c8549d639))
* **updates:** fetch release notes using Groova tags ([c7ca853](https://github.com/korefs/Groova/commit/c7ca853676be21dbcaab72298d5c7a2716975e65))
