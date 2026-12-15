# Working on Groova

Read [CONTRIBUTING.md](CONTRIBUTING.md) before making changes or opening a pull request.

## Project conventions

- Use **Groova** in the UI, documentation, and packages. The project lives at [korefs/Groova](https://github.com/korefs/Groova). Check `git remote -v` before pushing: `origin` may point to the upstream project.
- Keep existing data paths, credential keys, Cargo target names, and deployment identifiers compatible. Don't rename them as part of a branding change. Keep the GPL-3.0 license and the upstream credit at the end of the README.
- Write desktop UI text in American English through `tr!` and `locales/en-US/`. Keep the website's Brazilian Portuguese, Spanish, and US English versions in sync in `server/landing/`.
- Preserve saved preferences. The Groova theme and Classic cat icon are defaults for new profiles, not overrides for existing users.

## Listen together

- See [the relay guide](server/README.md) before changing rooms, invitations, or deployment. `src/jam.rs` handles connections, `src/ui/jam.rs` handles playback coordination, and `server/` contains the relay.
- Use `https://jam.groova.cc/join#ABC234` for primary relay invitations and `groova://jam/ABC234` to open the app. Keep legacy invitations readable. Opening an invitation fills in the code; only **Join** connects.
- Keep direct connections automatic, with WebSocket fallback. Never send audio, account credentials, or private playlists to peers or the relay. Keep resume tokens out of URLs and logs.
- Use a local relay and separate `YTM_DATA_DIR` profiles for tests. The Wrangler environment named `test` serves **production**. Don't deploy or change SQLite namespaces as a side effect of testing.

## Verification and releases

- Run `cargo clippy --locked --all-targets -- -D warnings` and `cargo test --locked` before opening a PR. Run the app and report what you tried. A build alone isn't a check.
- For relay changes, run `cargo test --locked --manifest-path server/Cargo.toml` and the [local smoke test](server/README.md#develop-and-test). For website changes, run `node --test server/landing/*.test.mjs` and check all three languages in a browser.
- One change per PR. Use Conventional Commits and the [PR template](.github/pull_request_template.md). Keep at most two PRs open per person.
- Release Please manages versions, the changelog, and `groova-X.Y.Z` tags. Don't bump versions or create release tags by hand. Keep the [packaging workflow](.github/workflows/party.yml), desktop updater, and website aligned on ZIP names and platforms. Test updates in a disposable copy, never against a personal profile.
