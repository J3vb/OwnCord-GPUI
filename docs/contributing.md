# Contributing

Changes go through a pull request to `main`. The rules for them are in
[CLAUDE.md](../CLAUDE.md); they hold for people too.

## Developer setup

- **Toolchain:** `rustup` reads `rust-toolchain.toml`. Windows: MSVC build tools
  and the Windows SDK (`fxc.exe` for GPUI shaders); enable long paths. Linux:
  the GPUI packages (xkbcommon, wayland, vulkan loader, xcb, fontconfig,
  freetype, dbus, glib), the GStreamer headers (`libgstreamer1.0-dev`,
  `libgstreamer-plugins-base1.0-dev`), which `owncord-platform` and everything
  above it need (D-282), and `libsecret`/a running Secret Service for keychain
  tests.
- **Voice builds:** `scripts/webrtc-toolchain.sh` fetches the pinned prebuilt
  libwebrtc, verifying its SHA-256, installs clang 21 and the glib, ALSA and
  GStreamer headers on Linux, and prints the environment (`LK_CUSTOM_WEBRTC`,
  compiler variables); Windows uses the `+crt-static` rustflags in
  `.cargo/config.toml`. `owncord-voice`, `owncord-app` and `tests/interop` need
  it.
- **Local server:** `scripts/realserver.sh build` builds the OwnCord server at
  the pinned commit and `scripts/realserver.sh test` runs the scenarios against
  it, one fresh server and LiveKit per test (D-32).
- **Looks against the current client:** `scripts/side-by-side/run.py` writes
  pictures of both clients, scene by scene (its
  [README](../scripts/side-by-side/README.md), D-597).
- **No plain HTTP for local work:** a local server is reached over HTTPS like
  any other (NET-2); the app asks about its own certificate once.
- **Checks** before a push: `cargo fmt --all -- --check`, `cargo clippy
  --workspace --all-targets -- -D warnings`, `cargo nextest run --workspace` (or
  `cargo test`), `cargo xtask`, `scripts/check-rules.sh` (Node) and
  `scripts/check-copies.sh` (Node and jq, which Git for Windows lacks). And when
  you changed
  - dependencies: `cargo deny --all-features --locked check` and `cargo shear
    --deny-warnings`;
  - a workflow or a script: `actionlint`, `zizmor .github/workflows/
    .github/actions/` and `shellcheck`;
  - a patched crate: `bash patches/verify.sh`;
  - a link in a comment: `cargo doc` with the flags of `ci.yml`.

  CI runs all of these, and gitleaks.
- **Logs:** `OWNCORD_LOG=debug` raises our targets; LiveKit and libwebrtc stay
  capped at `warn` unless `OWNCORD_LOG_MEDIA=1` is also set on a development
  build.

## Pull requests

Work on a branch of your own and open a draft pull request against `main`,
filled in after the [template](../.github/pull_request_template.md). Drafts,
commit subjects, the pre-flight and the files a PR adds are described under
[workflow](../CLAUDE.md#workflow); the formats of those files are in
[decisions/README.md](decisions/README.md).

## Definition of done

A change is done when: pre-flight posted (affected files, state mutations, exactly
two edge cases) and those cases tested; unit, property (parsers), contract,
integration, UI interaction and layout tests as applicable; budgets respected
with numbers for hot paths; input limits stated and tested; a gotchas entry
for every surprise; a decision entry for design choices; the new `docs/parity.md` texts
in the PR; no new untracked `#[allow]`/TODO; review findings fixed.
