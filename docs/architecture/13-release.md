# 13. Build, release and update

- **Identity.** App id `com.owncord.native` everywhere (binary
  `owncord-native`, AppUserModelID, desktop id and Wayland `app_id`, keychain
  service, single-instance names, autostart). Display name "OwnCord (Native)"
  during the transition. Deep-link scheme `owncord-next://`; taking over
  `owncord://` is an explicit, reversible user action at cutover.
- **CI.** One Linux job for clippy then tests, two Windows jobs side by side
  (D-400); one shared setup, and a build cache saved only from `main` for the
  jobs a PR waits for (D-551); each job that needs libwebrtc downloads it and
  checks its SHA-256. The nightly run has the property tests with 10,000 cases,
  2,000 new walks (`settles.rs`), the real-server scenarios at the pinned commit
  and at OwnCord's `dev` head, advisories against an unlocked lockfile, fuzzing
  and the measurements. Voice
  interop is its own workflow (`interop.yml`); packaging and the update
  rehearsal are `packages.yml` (weekly and on PRs that touch them), and the file
  for the iPhone is `ios.yml` (the same, D-716). A red run on
  main or on a schedule opens an issue.
- **Supply chain.** Actions pinned by SHA with `permissions: {}`; tools through
  `taiki-e/install-action`, `go install` and `cargo install`; Dependabot weekly
  with a cooldown, grouped, without major versions (GPUI, gpui-kit and LiveKit
  bumped by hand; D-551); `cargo auditable` builds; CycloneDX SBOM plus a
  notice for the C/C++ inside libwebrtc; build provenance attestations.
- **Packaging (D-364).** Our own scripts in `packaging/`: a per-user NSIS
  installer on Windows; `.deb` and AppImage on Linux built on the oldest
  supported distribution; the AppImage bundles no Wayland, Mesa, Vulkan or GL
  libraries. Flatpak, a signed apt repository and update mirror hosts are
  phase 5 work.
- **Updater (UPD-1..6, D-362).** Our own updater on `minisign-verify`:
  - signed `update-manifest.json` per channel with `version`, `sequence`,
    `expires`, `min_supported_version`, `protocol_epoch`, the release `notes`
    (D-712), per-target URL, size, SHA-256; each artifact signed with version and target bound;
  - checks in order: manifest signature (compiled-in key list, a key distinct
    from all other OwnCord keys), channel, expiry, strictly newer version and
    non-decreasing sequence (from `update_state.json`), size, hash and artifact
    signature, then handoff (NSIS passive; atomic AppImage replace; deb per
    O-13);
  - **epoch warning**: an update of another epoch is offered with the names of
    the saved servers whose `last_known_epoch` (from `server-info`, with its
    date) is not that one (UI-192); an unknown epoch counts as "not there yet";
  - background checks are a setting with a first-run disclosure, because they
    contact GitHub (O-12);
  - an update can be offered to a percentage of installs
    (`offer-update.yml`).
- **Signing.** Build and sign are separate jobs; the build job has no secrets;
  secrets only in a `release` environment restricted to `v*` tags with a
  required reviewer. Authenticode per O-11; minisign on every package the app
  installs by itself; signed
  tags.
