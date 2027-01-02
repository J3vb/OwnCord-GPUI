# Measurements

Each block names the machine, OS and build it was measured with. Newest first.

## B5: the same build on 14 runners (2026-12-29)

**Environment.** 14 jobs at the same time on GitHub's `ubuntu-24.04`, 4 vCPU,
Mesa lavapipe under Xvfb, 10,000 messages and 2,000 members.

**Build.** One release build of `app/owncord-app/examples/scroll.rs` on
`f999d72`, run twice by each job. The fixed scene of D-594 was drawn before and
after the flings; the ratio is the p99 of the flings over its median draw.

| | Lowest | Middle | Highest |
| --- | ---: | ---: | ---: |
| Draw p99, better of the two runs | 4.0 ms | 5.3 ms | 7.0 ms |
| Fixed scene, median draw | 3.0 ms | 3.7 ms | 5.2 ms |
| Ratio, better of the two runs | 1.25 | 1.34 | 1.72 |
| Ratio, every run | 1.25 | 1.37 | 1.84 |

## All budgets, before the first release (2026-12-23)

The table of `docs/architecture/01-goals.md` section 1, measured one by one. No
machine here has a graphics card, so everything is drawn by the processor;
the numbers of a reference PC with one are still to come.

**Machines.** *Windows* and *Linux runner*: GitHub's `windows-2025` and
`ubuntu-24.04`, 4 vCPU, the nightly run 51467535333 on `f9adaa6`, built like
the packages (D-368), with `scripts/measure.ps1`, `scripts/measure.sh` and
`scripts/measure-b3.sh`.
*Container*: Ubuntu 24.04.5, 4 vCPU (Intel Xeon @ 2.30 GHz), Mesa lavapipe
(software Vulkan), Xvfb 1920x1080 with openbox, the plain release build. gpui
0.3.0 everywhere.

| ID | Target | Measured | Where | |
| --- | --- | --- | --- | --- |
| B1 Start to channel list | 500 ms | 136 ms; 224 ms | Windows; Linux runner | met |
| B1c First frame | 150 ms | 103 ms; 143 ms | Windows; Linux runner | met |
| B2 Idle, 1 server, 10 min | 150 MB | 45 MB; 222 MB | Windows; Linux runner | met on Windows, over the limit on Linux, see below |
| B3 Idle, 5 servers | 260 MB, 20 MB each | 65 MB, 3 MB each; 244 MB, 3 MB each | Windows; Linux runner | met |
| B4 1,000 pictures | +120 MB, then +40 MB | +159 MB, then +12 MB | Container | over the target, under the limit of 250 MB |
| B5 Scrolling, p99 | 12 ms | 4.6 ms | Container, 2026-12-17; gated in `Perf` | met |
| B6 Key to glyph, p99 | 25 ms | 25.2 ms (p50 16.7 ms) | Container | on the target |
| B7 Idle, frames drawn | 0 | 0; 0 | Windows; Linux runner | met |
| B8 Added voice latency | 60 ms | not measured | | needs two PCs with sound |
| B9 Video frame to the graphics card | 2 ms | not measured | | needs a graphics card |
| B10 Nine moving tiles | 25% of a core | 14% | Container | met, see below |
| B11 Back after a 5 s drop | 3 s | 24 ms with a signal, else p50 3.3 s and at most 7.0 s | Container | see below |
| B12 Installed size | 110 MB, was 40 MB | 105 MB; 86 MB; 106 MB | Windows x64; ARM; Linux | met since it was set again (D-368) |
| B13 100 changes at once | 1 ms | p99 0.51 ms (new), 0.74 ms (edited) | Container | met |

**How, for the new ones.** `app/owncord-app/examples/budgets.rs`, with
`BUDGET=pictures`, `typing`, `reconnect` or `batch`: the real app shell with a
server in the same process. B10 is `measure.rs` with `MEASURE_VIDEO=nine`:
five cameras and four shared screens of 1280x720.

**Reading.**

- *Linux memory (B2).* This is over the limit there. 72 MB of the 222 MB is the
  app's own memory; the rest is files mapped into it, for the most part probably
  Mesa's software renderer, which a PC with a graphics card does not use. Only
  such a PC can tell.
- *Linux start (B1).* The slower of the second and third start. The first one
  on a fresh runner takes 4.7 s, while lavapipe compiles.
- *B4.* It was +259 MB at most and +224 to +259 MB after leaving. Two causes,
  both fixed: the pictures of a channel stayed until others took their place
  (D-367), and on Linux freed pictures stayed in the process (G-722). The
  159 MB are the picture cache (96 MB) and textures, which are in this
  process's memory only because the processor draws.
- *B6.* From the key event to the end of the frame that shows the letter, 500
  letters. Drawing takes 2.6 ms (p99 4.2 ms); the rest is waiting for the next
  frame at 60 Hz. Without a window manager the window counts as inactive and
  GPUI draws it less often, which gives 33 and 57 ms: use one.
- *B10.* The time on the UI thread. Decoding and scaling run on other threads
  and the pictures are made by the test, so they are not in it.
- *B11.* The wait between two tries grows from 1 to 30 seconds with chance in
  it, so that a server that comes back is not hit by everyone at once. That
  wait is the whole 3.3 s. Retry now, or the user coming back to the PC, ends
  it: then the app is usable, with what was written meanwhile, in 24 ms (at
  most 34 ms). Ten drops each, 61 s apart, no network in between.
- *B13.* The new messages come in a channel that is read at its end, which
  holds 500 messages.

## B5: the call view with moving pictures (2026-12-22)

### Linux, headless (2026-12-22)

**Environment.** Agent cloud container: Ubuntu 24.04.5, kernel 6.18, 4 vCPU
(Intel Xeon @ 2.30 GHz), no GPU. Rendering through Mesa lavapipe (software
Vulkan; G-040). Xvfb, no window manager. Window 1280x800.

**Build.** `app/owncord-app/examples/measure.rs`, **release** build with
`--features bench`; gpui 0.3.0 with its `profiler` feature.

**How.** `MEASURE_MODE=fixture MEASURE_CALL=1 MEASURE_VIDEO=stage|grid`: the
real app shell in a call of five people with four moving 1280x720 test
pictures. Frame time is GPUI's own per-frame draw time (layout, prepaint and
paint; no GPU submit), as in the scroll measurement. Decoding and scaling run
on other threads and are not in it.

| Call view | p50 | p99 |
| --- | --- | --- |
| No call view, for comparison | 4.4 ms | 9.8 ms |
| Stage | 4.4 ms | 6.7 ms |
| Grid | 4.1 ms | 7.2 ms |

All are under the 12 ms that B5 allows at p99.

## B5: scroll with a large server (2026-12-22)

Agent container: Intel Xeon 2.30 GHz, 4 cores, Ubuntu 24.04, Xvfb with Mesa
lavapipe, release build. The scroll run at 1280x800 over 10,000 messages,
`SCROLL_FRAMES=300`, with `SCROLL_MEMBERS` and `SCROLL_CHANNELS`. Draw time
per frame in ms, before and after the member list builds only its rows in view.

| Members | Extra channels | Before p50 / p99 | After p50 / p99 |
| ---: | ---: | --- | --- |
| 5 | 0 | 6.1 / 11.3 | 5.5 / 12.2 |
| 200 | 100 | 15.7 / 24.0 | 10.6 / 17.3 |
| 2,000 | 100 | 80.1 / 111.9 | 11.6 / 19.5 |
| 2,000 | 0 | not run | 6.8 / 12.1 |

A batch of 100 presence changes among 2,000 members went from 4.3 ms to
0.08 ms in the view model (release build, best of 20).

## B5: what a small change costs to draw (2026-12-24)

**Environment.** The container of "B1: Linux start with many fonts", a window
of 1280x800, 2,000 members, 100 channels, 500 messages open.

**Build.** Release build of `app/owncord-app/examples/ticks.rs`, before and
after D-565, D-570 and D-571. Draw time per frame in ms and the share of one
core that the UI thread used meanwhile.

| One step of | Before p50 / p99 | After p50 / p99 | Core before | after |
| --- | --- | --- | ---: | ---: |
| nothing (the window draws again) | 3.9 / 4.2 | 3.5 / 4.0 | 1.7% | 1.6% |
| a key in the message box | 4.2 / 15.0 | 4.0 / 13.3 | 12.0% | 12.0% |
| the pointer over the channels | 9.7 / 14.4 | 4.8 / 7.0 | 7.9% | 4.6% |
| the pointer over the members | 5.2 / 6.8 | 4.2 / 5.5 | 3.9% | 3.6% |
| somebody types here | 10.5 / 19.3 | 3.1 / 6.0 | 32.6% | 12.5% |
| somebody types in another channel | 11.5 / 17.9 | 3.3 / 5.0 | 28.0% | 9.6% |
| a presence change | 11.8 / 21.2 | 4.2 / 7.8 | 29.1% | 12.1% |
| an unread message elsewhere | 11.8 / 19.8 | 4.6 / 6.9 | 26.6% | 11.9% |
| a new message here | 5.1 / 7.2 | 5.1 / 7.0 | 21.3% | 12.8% |
| somebody types, 200 channels | 14.3 / 28.6 | 3.3 / 5.3 | 38.7% | 13.5% |
| somebody speaks, in a call of 20 | 11.4 / 19.6 | 4.8 / 7.6 | 30.2% | 3.6% |

A new message is handled in 0.2 ms before it is drawn; that was 5.9 ms.

The same steps before and after D-585 and D-586, and some that change nothing on
screen. 60 changes each, one in 50 ms, but the first row: that is 3 s of
somebody who types.

| One step of | Frames before | after | Core before | after |
| --- | ---: | ---: | ---: | ---: |
| the typing dots, for as long as they move | 38 | 8 | 6.4% | 2.4% |
| somebody types in another channel | 66 | 6 | 10.7% | 1.6% |
| an unread message elsewhere, at the most that is counted | 60 | 1 | 9.8% | 0.8% |
| somebody types on another server | 60 | 0 | 9.8% | 0.7% |
| an unread message on another server | 60 | 1 | 9.6% | 0.8% |
| a reply in a thread of another server | 60 | 0 | 9.8% | 0.5% |
| a reply in a thread of another channel | 60 | 60 | 14.6% | 9.4% |
| the pointer while it selects text | 60 | 60 | 18.4% | 13.3% |

A reply in a thread of another channel draws in 3.5 ms instead of 6.1, and the
pointer that selects text in 5.2 ms instead of 8.0 (p50).

## Memory over a long session (2026-12-24)

The same container, `app/owncord-app/examples/soak.rs`: the same round of
things again and again. Own memory in MB after the first and the last round.

| Each round | Rounds | First | Last |
| --- | ---: | ---: | ---: |
| everything below, with typing, search and pickers | 30 | 114 | 146 |
| 40 channels opened | 40 | 106 | 111 |
| every settings page | 60 | 106 | 114 |
| to the tray and back | 60 | 104 | 116 |
| the emoji picker, search and the DM popup | 60 | 102 | 106 |

Each part on its own stays flat after the first rounds; all of them together
level off at about 145 MB.

## B1: Linux start with many fonts (2026-12-24)

**Environment.** Container: Ubuntu 24.04.5, 4 vCPU (Intel Xeon @ 2.30 GHz), no
graphics card, Mesa lavapipe, Xvfb 1920x1080 with openbox, files in the cache.
With `fonts-noto-core` and `fonts-noto-extra`, so 2,036 font faces, about what
a Linux desktop has (G-880).

**Build.** Release build of `app/owncord-app/examples/measure.rs`, before and
after D-581 and D-582, eight starts of each in turns.

| | Before | After |
| --- | --- | --- |
| B1 Start to channel list, median | 354 ms | 294 ms |
| B1c First frame, median | 228 ms | 226 ms |
| Memory, all and own | 241 MB, 73 MB | 242 MB, 73 MB |

The text system alone, 1,957 faces, `cosmic-text` in a program of its own:

| | Before | After |
| --- | --- | --- |
| First text of a weight or style | 27 to 34 ms | 0.3 ms |
| First character no fallback list covers | 53 ms, +16 MB mapped | 53 ms, +2 MB mapped |
| First character no font has | 280 ms, +20 MB own, +193 MB mapped | 0.2 ms |
| The same one again | 16 ms | 0.1 ms |

The fonts picked are the same in 673,000 texts (every script, with marks, two
weights) with five sets of installed fonts.

**Later that day**, the same start before and after D-563, D-581 (the window
does not wait for the fonts) and D-589, four starts of each in turns, median:

| | Before | After |
| --- | --- | --- |
| B1 Start to channel list | 303 ms | 257 ms |
| B1c First frame | 233 ms | 179 ms |
| Memory, all and own | 253 MB, 73 MB | 232 MB, 66 MB |

`MEASURE_MODE=start`, a start with saved lists and one server that signs in by
itself. The lists showed only when the server was connected; now they do not
wait for it. Three starts each:

| The server's first byte takes | Channel list | Connected |
| --- | --- | --- |
| 100 ms | 180 to 238 ms | 174 to 230 ms |
| 1 s | 276 to 293 ms | 1,057 to 1,075 ms |

**OpenGL beside Vulkan**, in a program that only lists the graphics cards: 12
MB own and 13 MB mapped memory, 12 to 17 ms. The container has no graphics card,
so the start above still loads both; a PC with one saves this.

---

## B5: scroll with the columns cached (2026-12-22)

Same PC, OS and build as the section above; `SCROLL_FRAMES=300`, draw time per frame in ms, two runs each, before and after the sidebar, member list and message list became cached views (D-440).

| Members / extra channels | Before p50 | Before p99 | After p50 | After p99 |
| --- | --- | --- | --- | --- |
| 5 / 0 | 5.7, 6.0 | 9.8, 10.4 | 5.8, 4.9 | 11.0, 10.1 |
| 200 / 100 | 12.3, 10.0 | 17.8, 20.5 | 5.1, 4.9 | 10.7, 11.3 |
| 2,000 / 100 | 10.3, 7.3 | 17.0, 14.2 | 5.0, 4.9 | 9.3, 10.3 |
| 2,000 / 0 | 6.4, 4.7 | 13.2, 10.3 | 4.5, 5.4 | 8.9, 9.5 |

Scrolling now draws the message list alone, so the number of channels and members no longer shows in the frame time.

## B5: scroll frame time, 10,000 messages (2026-12-17)

### Linux, headless (2026-12-17)

**Environment.** Agent cloud container: Ubuntu 24.04.5, kernel 6.18, 4 vCPU
(Intel Xeon @ 2.30 GHz), no GPU. Rendering through Mesa lavapipe (software
Vulkan; G-040). Xvfb 1920x1080x24, no window manager. Window 1280x800.

**Build.** `app/owncord-app/examples/scroll.rs`, **release** build
(`cargo build --release -p owncord-app --features bench --example scroll`,
`CARGO_PROFILE_RELEASE_DEBUG=0`). gpui 0.3.0 with its `profiler` feature.

**How.** The real app shell with the sample session (no client session)
opens `general` with 10,000 rows of the `owncord-bench` mix: 42% short lines,
18% two sentences, 10% paragraphs of 60 to 140 words, and mentions, code
blocks, quotes, lists, links, spoilers and headings, all as parsed rich text.
After the first frames, the run injects one wheel event every 16 ms:
trackpad-style flings of 40 events starting at 600 px and slowing by 8% per
event, 3,000 events up (about 542,000 px) and 3,000 down. Frame
time is GPUI's own per-frame draw time (layout, prepaint and paint; no GPU
submit), the CPU-side number the spike plan gates on lavapipe.

| Run | Frames | p50 | p95 | p99 | Max | > 16 ms | > 33 ms |
| --- | --- | --- | --- | --- | --- | --- | --- |
| 1 | 5,999 | 2.20 ms | 3.68 ms | 4.63 ms | 15.85 ms | 0 | 0 |
| 2 | 5,996 | 2.24 ms | 3.72 ms | 4.85 ms | 9.58 ms | 0 | 0 |
| 3 | 5,997 | 2.26 ms | 3.59 ms | 4.54 ms | 9.59 ms | 0 | 0 |

Mean per phase: layout 0.6 ms, prepaint 1.1 ms, paint 0.6 ms.

The `Perf` workflow's first run on a GitHub `ubuntu-24.04` runner (same
build and script, lavapipe, Xvfb 1920x1080) gave 5,997 frames, p50 1.76 ms,
p95 2.30 ms, p99 2.64 ms, max 10.00 ms, none over 16 ms.

**Reading.** CPU-side p99 is about 4.6 ms against the 6 ms lavapipe gate and
the 12 ms B5 target, with no frame over 16 ms. Rows are laid out again on
every frame they are visible (no cache of laid-out rows); B5 does not need
one yet. GPU time is not in these numbers and needs a reference machine.

**Not measured here.** Windows; a real GPU; rows with images (B4/B5 with
1,000 images waits for the image store).

## Voice interop test, real client stack (2026-12-17)

`tests/interop` (D-58, `docs/architecture/voice.md` "Interop test"):
the real `owncord-client` session and voice orchestrator, `LiveKitEngine` and
the pinned LiveKit signalling, on a synthetic audio device, against the
current web client (Chrome for Testing 158.0.8127.88 through Playwright) on
the OwnCord server and `livekit-server` built at the pinned commit.

**Local run, Linux.** A cloud container VM (4 vCPU, Linux 6.18), Node 26.15.0,
Go 1.24.7 with the toolchain the server needs fetched on demand, a debug
build of `interop_peer`, OwnCord at `c3477503efaf` (from `git archive`),
`harness/run.sh`'s steps run by hand.

| Case | Result (3 full runs) |
| --- | --- |
| Web holds the key, our client joins | pass; web decodes 440 Hz, we decode 660 Hz at a power share above 0.999 |
| Our client holds the key, web joins | pass, same figures |
| Call moves web to ours | pass; the moved web client leaves, bob and we decode each other |
| Call moves ours to web | pass; `Disconnected(MovedToOtherDevice)`, no rejoin in 6 s |
| Two of our clients, pinned TLS | pass |

The first full run failed both move cases on the web client's new-device
notice (G-361), fixed in the test; the three full runs after that were green.
Follow-up (review of the first commit, full analysis windows, encrypted-track
checks): of 4 full runs 3 were 5 of 5; one failed case 3 on the voice widget
(G-367), and case 3 alone then failed 2 of 10 times before the check was
changed to the web client's own leave line. The first GitHub Linux run failed
case 5 on a 480-sample analysis window (G-365), fixed by judging full windows
only. The first windows-2025 run failed all cases with the peer stuck in
`Connecting`; its log showed STUN pings to the loopback media address failing, fixed in the harness (G-368; Windows CI to confirm). Linux with the machine's own address as the media address: 5 of 5.

**Not yet measured.** The Windows run (`windows-2025`) and the GitHub Linux
runner: they run in `.github/workflows/interop.yml`.

## B1, B2, B7: first numbers (2026-12-16)

### Linux, headless (2026-12-16)

**Environment.** Agent cloud container: Ubuntu 24.04.5, kernel 6.18, 4 vCPU,
no GPU. Rendering through Mesa lavapipe (LLVM 20.1.2, software Vulkan; G-080).
Xvfb 1920x1080x24 with **no window manager and no compositor** (so gpui draws
server-side decorations and no window buttons). Other builds ran on the same
machine at the same time.

**Build.** `app/owncord-app/examples/measure.rs` at `f613723`, **debug** build
(`cargo build --example measure`, `CARGO_INCREMENTAL=0`; the release build did
not fit the disk). gpui 0.3.0, gpui-kit 1.0.0. Window 1280x800.

**How.** The example runs the real app wiring (`owncord_app::run`, client,
session pump, view models, option-D shell) against the in-process fake server
(`owncord-testserver`, `MemConnector`: no TLS, no network, a stored token
instead of the sign-in form) with one server and 40 messages.
B1 is process start to the first frame that draws the channel list, B1c to
the first frame. B7 counts frames drawn while focused and idle, after the
composer caret has stopped blinking. B2 reads `VmRSS` and `VmHWM` from
`/proc/<pid>/status` 30 s and 600 s after start.

| Budget | Target / fail | Result | Notes |
| --- | --- | --- | --- |
| B1 | <= 500 ms / > 800 ms | 370, 365, 348, 375, 356 ms (median 365) | 5 runs; the sample session without a client session: 347 ms |
| B1c | <= 150 ms / > 300 ms | 294, 293, 276, 300, 283 ms (median 293) | Not profiled yet |
| B2 | <= 150 MB / > 220 MB | 236 MB RSS at 30 s and at 600 s (peak 237 MB) | Flat over 10 min; debug build with software Vulkan, not comparable to the target yet |
| B7 | 0 frames | 0 frames in 60 s | `tests/idle_frames.rs` checks the same in CI: frames only while the caret blinks, none after |

**Reading.** Debug code and software rendering make B1c and B2 pessimistic;
both need a release build on a reference machine with a GPU before they mean
anything against the budgets (spike plan). B2 did not grow over the 10
minutes, and B7 shows no redraw loop. B1 includes the client connect and
the server's ready over the in-memory connector, but no TLS or network round
trip.

**Not measured here.** Windows; a release build; a real server over the
network; Wayland.

### Release build, CI runners (2026-12-17)

**Environment.** GitHub-hosted runners, no GPU. Linux: `ubuntu-24.04`
(image 20261129.29, 4 vCPU), Xvfb 1920x1080x24 with no window manager, Mesa
lavapipe (software Vulkan). Windows: `windows-2025` (image
win25-vs2026 20261213.340), display adapter "Microsoft Hyper-V Video", no
GPU. Other jobs ran on other runners at the same time.

**Build.** `measure` example, **release** build (`cargo build --release -p
owncord-app --example measure`) at `19a2885`, which is `main` at `2744b5d`
plus the nightly workflow. Same run as step 1: real app wiring, in-process
fake server, one server, 40 messages, window 1280x800. Measured by
`scripts/measure.sh` (Linux: `VmRSS`, `VmHWM`) and `scripts/measure.ps1`
(Windows: working set, peak working set, private bytes), 600 s each, from
the first run of the `Nightly` workflow.

| Budget | Target / fail | Linux (lavapipe) | Windows (no GPU) |
| --- | --- | --- | --- |
| B1 | <= 500 ms / > 800 ms | 7,176 ms | 176 ms |
| B1c | <= 150 ms / > 300 ms | 6,819 ms | 105 ms |
| B2 | <= 150 MB / > 220 MB | 173 MB RSS at 30 s and 600 s (peak 173 MB) | 32 MB private bytes; working set 62 MB at 30 s, 16 MB at 600 s (peak 65 MB) |
| B7 | 0 frames | 0 | 0 |

Second run, same day, at `4fe0d79` (`main` at `b056831`, after the LiveKit
voice engine landed, so the binary now links libwebrtc):

| Budget | Linux (lavapipe) | Windows (no GPU) |
| --- | --- | --- |
| B1 | 6,541 ms | 180 ms |
| B1c | 6,295 ms | 106 ms |
| B2 | 194 MB RSS at 30 s and 600 s (peak 194 MB) | 46 MB private bytes at 600 s; private working set 29 MB at 30 s, 6 MB at 600 s; working set 76 / 16 MB (peak 85 MB) |
| B7 | 0 | 0 |

**Reading.** The release build drops Linux B2 from 236 MB (debug, step 1) to
173 MB on the runner; a 90 s release run in the agent container gave 169 MB.
Linking libwebrtc (voice engine, not started in this run) adds about 21 MB of
resident memory on Linux (194 MB), still below the 220 MB fail mark but above
the 150 MB target. The Linux numbers include the software Vulkan driver's own
memory, so they are an upper bound. On Windows the app holds 32 MB, then
46 MB with libwebrtc, of private memory; both working sets fall far below that
while idle (G-322), so Windows B2 is private bytes from now on. Linux B1 on the
runner is dominated by lavapipe start-up (778 ms in the agent container with
the same build) and says nothing about the target. The GPU-machine number and
the comparison with the current client on the same PC are still open; the
nightly keeps these runner numbers as a trend.

### Voice engine wired into the app, agent container (2026-12-17)

**Environment.** Agent cloud container: Ubuntu 24.04, kernel 6.18, 4 vCPU
(Intel Xeon), no GPU; Xvfb with Mesa lavapipe 25.2.8. **Build.** `measure`
example, release, at `280af35` (`main`, the app on `UnavailableEngine`)
and at the same commit plus the A7a change (the app on `LiveKitEngine`
with `SystemAudio`, signalling clients registered at start, D-59), each
by `scripts/measure.sh` with `MEASURE_SECS=60`, twice, alternating.

| Build | Binary | B2 run 1 | B2 run 2 |
| --- | --- | --- | --- |
| `UnavailableEngine` | 91 MB | 189 MB | 179 MB |
| `LiveKitEngine` | 129 MB | 184 MB | 184 MB |

**Reading.** Running the real engine adds 38 MB to the binary (the
linker now keeps the engine and libwebrtc code `main` reaches) and no
resident memory this
measurement can see: the difference sits inside the run-to-run spread of
about 10 MB. The thread list of both builds after 50 s idle is the same 28
threads, with no `oc-audio` thread and none of libwebrtc's: nothing starts
media before the first call (section 9.2). The lane G figure of 21 MB above
(194 MB) was measured on CI runners, not here, so the two are not
comparable.

### Speech models of the voice gate, agent container (2026-12-30)

**Environment.** Agent cloud container: Ubuntu 24.04, 4 vCPU (Intel Xeon at
2.1 GHz). **Build.** `owncord-speech` at `opt-level = 3`, 200 verdicts in a row.

| What | Time |
| --- | --- |
| Both models over 32 ms of sound (one verdict) | 0.21 ms |
| Reading both models, once for each opened microphone | 8 ms |

**Reading.** The gate takes 0.7 % of one core while the microphone is open. The
models are read on the sender thread, within the 100 ms its ring holds.
