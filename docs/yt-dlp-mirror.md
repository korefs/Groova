# yt-dlp fallback

Groova checks for yt-dlp on demand. For seven days after installation or a successful check, the local copy needs no network request. The next check downloads the [official checksums and signature](https://github.com/yt-dlp/yt-dlp#release-files) directly from GitHub Releases. An unchanged binary stays in place.

When GitHub is unavailable, an installed copy stays in use and Groova waits a day before trying again. Only an installation without a local copy can contact `cdn.groova.cc`. If GitHub already supplied the signed checksum, Groova asks for that exact object. Otherwise it requests `/yt-dlp/latest.json` first. Concurrent requests share the same check. After a failed first installation, Groova waits five minutes, including across restarts.

Both sources require a valid upstream signature and matching SHA-256 before atomic installation. An invalid signature or checksum aborts installation. The [pinned key](../src/ytdlp/yt-dlp.asc) and [test fixture](../src/ytdlp/manifest-test.json) come from [2026.12.12](https://github.com/yt-dlp/yt-dlp/releases/tag/2026.12.12). Verify any signing key rotation independently before updating the key, timestamp floor and tests. QuickJS and app updates are separate.

## Production

The dedicated bucket is `groova-yt-dlp`. Its [public index](https://cdn.groova.cc/yt-dlp/latest.json) contains signed checksums, a path to the corresponding source archive and licensing links. The custom domain requires TLS 1.2 or newer. The development domain is disabled.

To verify the production fallback, run `cargo test --locked install_from_production_mirror_after_github_rate_limit -- --ignored`. A local server simulates GitHub returning HTTP 429. The test downloads and verifies the platform binary from the live CDN in a temporary directory and checks offline reuse. It never runs the binary.

## Publishing setup

1. Create a dedicated R2 bucket. Connect the custom domain `cdn.groova.cc` and leave public development access off. Scope the publishing token to object read and write on this bucket only.
2. Set a [Cloudflare Cache Rule](https://developers.cloudflare.com/cache/how-to/cache-rules/) matching this host and paths starting with `/yt-dlp/`. Mark them eligible for cache, respect the origin Cache-Control header for both browser and edge TTLs, and avoid caching errors. Use a one-hour lifetime for the index and a year for content-addressed files. Do not apply an age-based bucket expiry to the active release.
3. In GitHub Actions set repository variables `YTDLP_R2_ACCOUNT_ID` and `YTDLP_R2_BUCKET` and secrets `YTDLP_R2_ACCESS_KEY_ID` and `YTDLP_R2_SECRET_ACCESS_KEY`. Set the bucket variable last to enable the workflow.
4. Run [Mirror yt-dlp](../.github/workflows/yt-dlp-mirror.yml) on main. Confirm the index and the referenced files are available over HTTPS. Check repeated responses at the same edge for cache hits. The index includes a path to the corresponding upstream source archive. Review [upstream distribution notices](https://github.com/yt-dlp/yt-dlp#licensing) before public redistribution.

The daily job checks GitHub at 05:17 UTC. The Actions cache stores a receipt keyed by account, bucket and checksum list. A hit skips all R2 operations. On a miss or a manual forced check, the job verifies the signature, checks existing objects and uploads missing binaries and source before updating the index. A failed run can resume at the next check. Cleanup only considers digest-named files under `yt-dlp/` older than 30 days and preserves the active and previous releases on rotation.

## Local validation

Run `python3 -B -m unittest discover -s .github/scripts` for simulated publication and `cargo test --locked ytdlp::mirror` for desktop behavior. The optional `cargo test --locked install_from_github_and_recover_from_a_local_mirror -- --ignored` downloads an official binary and tests recovery on loopback without executing the file or contacting R2.
