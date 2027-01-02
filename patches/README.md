# Patched upstream crates

Decision D-70 in `docs/decisions/`. We ship a few upstream crates with
small changes until upstream has them. Each one is listed in
[`patches.toml`](patches.toml) and vendored here as the released crate plus
our change:

| Crate | Version | Licence | Change |
| --- | --- | --- | --- |
| `gpui` | 0.3.0 | Apache-2.0 | `Window::set_content_zoom` for the Zoom level setting (D-224): the scale factor, the viewport, input positions and what the input method and window manager are told. A `list` keeps its row heights as estimates when its width changes, so a wheel over rows not yet redrawn does not land on the first one. A `.hover()` style on an element without an id redraws its view, which a cached view needs (G-784). A press ends the wait for a tooltip (G-841). A part of a line that has no colour, such as a closed spoiler, draws no colour glyphs (emoji) either, and in a right-to-left line each part keeps its own look. `App::quit_mode` and `App::alive_entities`, for tests (G-769, D-555). The panic over an entity that is already being updated names the line that asked for it (G-341). `NativeView::from_web_view` on Windows, and scrolling over it reaches what is behind it (D-455). A `TimedTransformation` may start later, rest at the end of each period and move by whole pixels of the screen (D-586). `App::read_offered_image`: a picture on the clipboard that is read beside the UI thread (D-588). A key that is held repeats without turning the hover styles off, which draws the whole window. Touch: two fingers pinch, a tap first moves the pointer, a pan that goes sideways stays with the innermost element that scrolls sideways, a listener that prevents the default of a pan ends its fling, and a swipe back finds what is under it after a key too. `TestAppContext::simulate_window_insets_change`, for tests of a keyboard that comes in |
| `gpui_platform_linux` | 0.3.0 | Apache-2.0 | IME on X11 and Wayland: the caret inside a composition, Escape under IBus 1.5.29, the candidate popup after a window move, the text-input-v3 caret (G-240 to G-243). A window is activated with the token the desktop gave for a click elsewhere (D-235). The installed fonts are read on a thread of their own at the start (D-581). The programs that open links and files get no output stream of ours and no start-up id, and a dragged link is not logged. Files copied in a file manager are read from the clipboard in the formats those programs write (G-570). The clipboard gives copied files or text at once and a picture through `read_offered_image`; on X11 text goes before a picture (D-588). A picture that is copied is offered to other programs: on X11 in pieces when it is larger than one request, on Wayland through a pipe that does not block the window (D-690) |
| `gpui-base` | 1.0.0 | Apache-2.0 | Draws the caret where the input method put it inside the marked text (G-244). `revealed`: Tab scrolls to a focusable element that is no control of the kit (G-896). A scroll bar that is always there no longer draws its window once more a second after each scroll (UI-176) |
| `gpui-component` | 1.0.0 | Apache-2.0 | A context menu on an element with an id stays open when that element moves away from the place that was pressed, such as a message that a new one pushes up (G-575). The system menu of text fields on Windows is dark or light by the theme's background, not by its mode, which we leave at light (G-897). The default mono font is looked for after the current update, as the UI font is, so an app that names its own at the start looks for none (D-581). A checked menu entry that has an icon shows its check at the right end. A press on the thumb of a slider gives the slider the focus. A spinner turns with a `TimedTransformation`, without a draw for each step (D-586). The window buttons of a title bar are 46 px wide, as Windows draws them. An iPhone has none, as macOS has none (D-716). A long press opens a context menu over text too. `PopupMenu::row_height` gives the rows of a menu a least height |
| `gpui_renderer_d3d11` | 0.3.0 | Apache-2.0 | `prefer_adapter`: the graphics card the windows are drawn with, and `preferred_adapter_failed` (D-284). Erases what lies over a native view, and presents to the window's topmost composition target (D-455) |
| `gpui_platform_windows` | 0.3.0 | Apache-2.0 | Native views, which upstream has on macOS only: a WebView2 composition controller shows beneath the window's content and gets the mouse where nothing covers it (D-455). Explorer opens links and files, so what starts is no child of ours (G-866). A link or path that does not open is not logged. The clipboard gives a picture only when it has no text and no file. A timer shorter than a step of the Windows clock (15.6 ms) makes the clock tick each millisecond until it has run (D-584). The frame clock looks for a window every 50 ms, not at each refresh, once none has been on screen for a second. An emoji is drawn in the emoji font of Windows, also when the font of the text or a symbol font has a sign for it (D-583) |
| `livekit` | 0.13.0 | Apache-2.0 | Stereo sound for shared music and screens (D-291): `TrackPublishOptions::stereo` asks the server for it, the answer for received tracks says `stereo=1` with two peer connections too, and `LocalParticipant::renegotiate_publisher` asks for another negotiation. `LocalVideoTrack::change_sending` changes a published video's rates in place (D-293). No offer lists a new video before its codec is set, and the codecs a video could also have follow the chosen one (G-658). No data packet is taken from the room, as OwnCord sends none (D-501). With E2EE options every local track gets a frame cryptor, `E2eeManager::set_send_key_index` moves all of them to a key slot, all cryptors of a room go by one name so that a new key is derived once, and `sent_encrypted` says which publish of a track is encrypted. A received track gets its cryptor on the signalling thread as it arrives, before the answer that lets its packets in, and brings it along to the room (made for a key shared by all, `KeyProvider::with_shared_key`); a running section that an offer gives another ssrc is answered as inactive first, on this side only, so that it comes back the same way; no packet trailers are read from it, and its encryption type is the one it was published with. Of the servers named for finding the way only relays are taken (D-507). A message of the server with an id, a track or a description that cannot be read is left out, with a line in the log. The lines about an event that takes long name its kind only (`event_name`) |
| `image-webp` | 0.2.5 | MIT OR Apache-2.0 | A lossless image has no more groups of Huffman codes than blocks, and at most 4,096, which is about 90 MB of tables; libwebp makes at most 2,600 blocks (IMG-3). The second chunk of an animation's first frame is read where it starts, not inside the first one |
| `gpui_renderer_wgpu` | 0.3.0 | Apache-2.0 | OpenGL is loaded only when Vulkan has no graphics card that can show the first window (D-582). The windows on one card share their pipelines (D-589). A font of the app replaces an installed one of the same family (D-583) |
| `cosmic-text` | 0.19.0 | MIT or Apache-2.0 | Fonts are read when they are needed: the weight range only of the family that is asked for, and for a character no fallback list covers only a font that has it. A word of more than 256 characters is shaped in parts (D-581). An emoji is looked for in the emoji font first (D-583) |
| `cpal` | 0.18.2 | Apache-2.0 | PulseAudio: every output stream has a sync id of its own, so that a second one opens while the first plays (G-920), and the buffer of a recording has no upper limit of 10 ms, over which the server drops the sound (G-921; upstream has this one after 0.18.2). iOS: an output takes 48 kHz on hardware of another rate, a piece of sound may be as long as with a locked screen, and a change of the sound session ends a stream only when the stream cannot go on (G-1072) |
| `gpui_platform_ios` | 0.3.0 | Apache-2.0 | New files `src/ios/pickers.rs` and `src/ios/pasteboard.rs`, over Apple's PhotosUI and UniformTypeIdentifiers (`objc2-photos-ui`, `objc2-uniform-type-identifiers`). `prompt_for_paths` offers the photo library and the files of the phone and copies what is chosen. `prompt_for_new_path` gives a free name in the app's Documents folder, `reveal_path` opens that folder in the Files app and `open_with_system` shows the file (D-716). The clipboard takes and gives pictures |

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
  `cargo test -p cosmic-text --lib`, and on Windows those of
  `gpui_platform_windows` that its step names).
  The published `gpui-base` test suite does not build (its test helpers are
  not in the package), so its change is checked by the app's tests and the
  IME runs. The zoom change in `gpui` is covered by
  `the_keys_zoom_the_window_and_clicks_still_land`, its hover redraw by the
  shell tests (G-784), the wave of a `TimedTransformation` by the test of the
  typing dots, what a line paints by `text_painting` in `owncord-ui`, the line of a panic by `owncord-app`'s `log_file` test,
  and the touch changes by `fingers` in `owncord-ui` and `shell/fingers.rs` in `feat-chat`.
  The changes in `image-webp` are covered by the `webp` tests of `owncord-client`, those in `cpal` by `pulseaudio_linux.rs` of `owncord-voice`. The card choice in `gpui_renderer_d3d11` needs a
  real graphics card and is checked by hand. The unit tests in `livekit` need
  its dev-dependencies, which cargo takes only for a member of a workspace:
  copy the crate and `Cargo.lock` out of the repository, take the `[[test]]`
  and `[[example]]` tables out of its `Cargo.toml` and run `cargo test --lib`.
  Those in `lifecycle_tests.rs` also need a media server: add
  `--features __lk-e2e-test` and set `LIVEKIT_URL`, for example to that of a
  `livekit-server --dev`.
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
