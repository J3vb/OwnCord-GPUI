# Patched upstream crates

Decision D-70 in `docs/architecture.md`. We ship a few upstream crates with
small changes until upstream has them. Each one is listed in
[`patches.toml`](patches.toml) and vendored here as the released crate plus
our change:

| Crate | Version | Licence | Change |
| --- | --- | --- | --- |
| `gpui` | 0.3.0 | Apache-2.0 | `Window::set_content_zoom` for the Zoom level setting (D-224): the scale factor, the viewport, input positions and what the input method and window manager are told. A `list` keeps its row heights as estimates when its width changes, so a wheel over rows not yet redrawn does not land on the first one. A `.hover()` style on an element without an id redraws its view, which a cached view needs (G-784). A press ends the wait for a tooltip (G-841). `App::quit_mode` and `App::alive_entities`, for tests (G-769, D-555). `NativeView::from_web_view` on Windows, and scrolling over it reaches what is behind it (D-455) |
| `gpui_platform_linux` | 0.3.0 | Apache-2.0 | IME on X11 and Wayland: the caret inside a composition, Escape under IBus 1.5.29, the candidate popup after a window move, the text-input-v3 caret (G-240 to G-243). A window is activated with the token the desktop gave for a click elsewhere (D-235). The installed fonts are read on a thread of their own at the start (D-581) |
| `gpui-base` | 1.0.0 | Apache-2.0 | Draws the caret where the input method put it inside the marked text (G-244). `revealed`: Tab scrolls to a focusable element that is no control of the kit (G-896). A scroll bar that is always there no longer draws its window once more a second after each scroll (UI-176) |
| `gpui-component` | 1.0.0 | Apache-2.0 | A context menu on an element with an id stays open when that element moves away from the place that was pressed, such as a message that a new one pushes up (G-575). The system menu of text fields on Windows is dark or light by the theme's background, not by its mode, which we leave at light (G-897) |
| `gpui_renderer_d3d11` | 0.3.0 | Apache-2.0 | `prefer_adapter`: the graphics card the windows are drawn with, and `preferred_adapter_failed` (D-284). Erases what lies over a native view, and presents to the window's topmost composition target (D-455) |
| `gpui_platform_windows` | 0.3.0 | Apache-2.0 | Native views, which upstream has on macOS only: a WebView2 composition controller shows beneath the window's content and gets the mouse where nothing covers it (D-455) |
| `livekit` | 0.13.0 | Apache-2.0 | Stereo sound for shared music and screens (D-291): `TrackPublishOptions::stereo` asks the server for it, the answer for received tracks says `stereo=1` with two peer connections too, and `LocalParticipant::renegotiate_publisher` asks for another negotiation. `LocalVideoTrack::change_sending` changes a published video's rates in place (D-293). No offer lists a new video before its codec is set, and the codecs a video could also have follow the chosen one (G-658) |
| `gpui_renderer_wgpu` | 0.3.0 | Apache-2.0 | OpenGL is loaded only when Vulkan has no graphics card that can show the first window (D-582) |
| `cosmic-text` | 0.19.0 | MIT or Apache-2.0 | Fonts are read when they are needed: the weight range only of the family that is asked for, and for a character no fallback list covers only a font that has it (D-581) |

`<name>-<version>/` is the crate as published on crates.io, without the
`.cargo-ok`, `.cargo_vcs_info.json` and `Cargo.lock` files cargo adds when it
unpacks it and without what `omit` in `patches.toml` names, plus our change. `<name>-<version>.patch` is the whole change as a
unified diff. Every modified source file starts with a `// Modified for
OwnCord-GPUI` notice (Apache-2.0 section 4(b)); the crates keep their own
licence files.

The root `Cargo.toml` uses them through `[patch.crates-io]`. The directory is
excluded from the workspace, so our clippy and test settings do not apply to
upstream code.

## Checks

- `cargo xtask check-patches` (offline, in `cargo xtask all`): every crate in
  `patches.toml` is in `[patch.crates-io]` at its directory, `Cargo.lock`
  resolves it from that path and has no `[[patch.unused]]` entry (cargo
  silently drops a patch whose version no longer matches), the licence
  matches, and every patched `.rs` file has the notice.
- `bash patches/verify.sh` (CI, needs network): downloads each `.crate` from
  crates.io, checks its SHA-256 against `patches.toml`, applies the `.patch`
  and compares the result with the vendored directory.
- CI runs the unit tests we added (`cargo test -p gpui_platform_linux --lib`,
  `cargo test -p cosmic-text --lib`).
  The published `gpui-base` test suite does not build (its test helpers are
  not in the package), so its change is checked by the app's tests and the
  IME runs. The zoom change in `gpui` is covered by
  `the_keys_zoom_the_window_and_clicks_still_land`, its hover redraw by the
  shell tests (G-784). The card choice in `gpui_renderer_d3d11` needs a real
  graphics card and is checked by hand.
- cargo-deny matches advisories against crates.io packages, so it does not
  see these path crates. The nightly advisory job puts the published versions
  back in the runner and checks those; apply the fix of a listed advisory
  here too.

## Changing a patched crate

1. Edit the files under `<name>-<version>/` (keep the notice at the top).
2. Run `bash patches/verify.sh --write` to regenerate the `.patch` files,
   then `bash patches/verify.sh` and `cargo xtask check-patches`.

## Moving to a new upstream version

1. Check whether the release fixes the problem; if so, delete the directory,
   its `.patch`, its `patches.toml` entry and its `[patch.crates-io]` line.
2. Otherwise unpack the new `.crate`, drop the three cargo files, apply the
   old `.patch` (`patch -p2` inside the new directory), fix any rejects,
   rename the directory, update `patches.toml` (version, SHA-256) and
   `[patch.crates-io]`, and run the checks above.
