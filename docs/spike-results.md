# Spike results

Measurements and probe outcomes, each with the machine, OS and build used.
Newest first.

---

## All budgets, before the first release (2026-12-23)

The table of `docs/architecture.md` section 1, measured one by one. No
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

---

## B5: the call view with moving pictures (lane V1)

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

---

## B5: scroll frame time, 10,000 messages (lane B)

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

---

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

**OpenGL beside Vulkan**, in a program that only lists the graphics cards: 12
MB own and 13 MB mapped memory, 12 to 17 ms. The container has no graphics card,
so the start above still loads both; a PC with one saves this.

---

## B1, B2, B7: first numbers (step 1)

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

### Release build, CI runners (2026-12-17, lane G)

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

### Voice engine wired into the app, agent container (2026-12-17, lane A)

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

---

## IME probe

### Linux, headless and automated (2026-12-16)

**Environment.** Agent cloud container: Ubuntu 24.04.5, kernel 6.18, 4 vCPU,
no GPU. Rendering through Mesa lavapipe 25.2.8 (LLVM 20.1.2, software
Vulkan). X11: Xvfb 1280x800x24 with **no window manager**. Wayland: sway 1.9
headless (`WLR_BACKENDS=headless WLR_RENDERER=pixman`), no Xwayland. Keys are
real key events, one at a time: `xdotool key` (XTEST) on X11, `wtype -k`
(virtual-keyboard-v1) on Wayland. Fresh `HOME` per run.

**Build.** `probes/ime` at `ac57f1b`, `cargo +1.100.1 build --release --locked`
(gpui 0.3.0, gpui-kit 1.0.0).

**IMEs.** IBus 1.5.29-rc2 with ibus-libpinyin 1.15.7 (Intelligent Pinyin) and
ibus-mozc 2.28.4715.102, over XIM (`XMODIFIERS=@im=ibus`). Fcitx5 5.1.7 with
fcitx5-chinese-addons 5.1.3 (Pinyin) and fcitx5-mozc 2.28.4715.102, over XIM
(`@im=fcitx`, on-the-spot) and over Wayland input-method-v2 / text-input-v3.

**How.** `probes/ime/scripts/run-headless-linux.sh`; each row is judged from
the probe's stdout (`[ime:...]` and `[commit ...]` lines) and, where noted, a
screenshot. The window header showed `X11` resp. `Wayland` in every run.

**Evidence.** `probes/ime/results/2026-12-16-headless-linux/`: `summary.tsv`
(every scenario row), `<cell>/probe.log` (full probe stdout), `versions.txt`
and the key screenshots named below. The CI job `ime-headless` in the "Probes"
workflow repeats the run and uploads all screenshots (artifact
`ime-headless-linux`).

| # | String (README) | X11 + IBus | X11 + Fcitx5 | Wayland (sway) + Fcitx5 |
|---|---|---|---|---|
| 1 | `nihao` Space, send | PASS single and multi: `"你好"`, `E4 BD A0 E5 A5 BD`, 2 graphemes; underlined preedit at the caret, candidate popup directly below it (`x11-ibus/single-1-nihao-preedit.png`) | PASS single and multi, same bytes; pinyin preedit `ni hao` underlined, popup below the caret (`x11-fcitx5/single-1-nihao-preedit.png`) | PASS single and multi, same bytes; preedit `ni hao` underlined (`wayland-fcitx5/single-1-nihao-preedit.png`); popup not visible (G-088) |
| 2 | `zhongwen` then `2` | PASS: `中文名` committed, candidate 1 was `中文` | PASS: `中温`, candidate 1 `中文` | PASS: `中温`, candidate 1 `中文` |
| 3 | `women`, Backspace x3, `men`, Space | PASS: preedit shrinks and grows, `我们`, no stray ASCII | PASS: `我们` | PASS: `我们` |
| 4 | `zhongguo`, Left x2, Space | Commit PASS (`中国`, nothing lost or doubled). Caret **FAIL**: the in-field caret stays at the end of the preedit (selection `2..2` before and after); IBus moves its own cursor in the pinyin line of its popup | Commit PASS (`中国`). Caret **FAIL**: caret stays after `zhong guo` (selection `9..9` before and after; `x11-fcitx5/single-4-zhongguo-left.png`) | Commit PASS (`中国`). Caret **FAIL**: the input reports a range `0..7` instead of a caret at 7 and draws the caret at the end (`wayland-fcitx5/single-4-zhongguo-left.png`) |
| 5 | `nihongo` Space Enter | PASS: `日本語` | PASS: `日本語` | PASS: `日本語` |
| 5 | `kyou` Space Space, Down x2, Enter | PASS: the highlighted candidate `2026/12/16` (Mozc's date entry) committed; candidate list below the caret (`x11-ibus/single-5-kyou-chosen.png`) | PASS: same, list below the caret | PASS: `2026/12/16` committed, differs from the first conversion `今日`; list not visible (G-088) |
| 6 | `watashi`, Backspace x2, `tashi`, Space | PASS: `私` | PASS: `私` | PASS: `私` |
| 6 | `nihongo`, Left x2, Space | PASS: `日本語`, no lost or doubled kana | PASS | PASS |
| - | `nihao` then Esc, then Enter | **FAIL** single and multi: the IME closes its popup but the input keeps the marked text `你好`, and Enter sends it (`x11-ibus/single-8-after-esc.png`) | PASS single and multi: preedit removed, nothing sent | PASS single and multi |
| - | Window moved during composition (X11, single) | **FAIL**, intermittent: popup stays at the old screen position after the move and one more key (3 of 4 runs with a 1.5 s settle; `x11-ibus/single-9-moved-during-composition.png`) | PASS: popup follows the caret | not run (no window moves in headless sway) |
| 7 | Emoji | not run | not run | not run |

**Cell verdicts (README pass/fail, all criteria).**

- X11 + IBus: **FAIL**. Composition and commit work for Chinese and Japanese,
  but Esc leaves the preedit in the input (and it gets sent), the caret does
  not move inside the preedit, and the popup does not always follow a moved
  window.
- X11 + Fcitx5: **FAIL** on one criterion: the caret does not move inside the
  preedit. Everything else passed. Separately, about 4 of 10 probe starts got
  no XIM connection to Fcitx5 at all (keys arrive as ASCII for the whole
  session, G-090); the script restarts the probe and records it.
- Wayland (sway) + Fcitx5: **FAIL** on the caret criterion; candidate popup
  placement **not checked** (popup not shown by headless sway, G-088).
  Everything else passed.

**Where the X11 behaviour comes from (reading, not a fix).** gpui 0.3.0's XIM
handler (`gpui_platform_linux` `linux/x11/xim_handler.rs`) implements
preedit-draw but ignores its caret position and does not handle preedit-done,
which fits the caret and Esc rows; Fcitx5's Esc clears the preedit through
some other path (not traced).

### Linux and Windows with the patched crates (2026-12-17)

**Build.** `probes/ime` with `[patch.crates-io]` on `patches/` (D-70),
`cargo build --release` (gpui 0.3.0, gpui-kit 1.0.0, patched
`gpui_platform_linux` 0.3.0 and `gpui-base` 1.0.0). Same container, IMEs and
script as above; the scenario 4 caret judgement now expects the caret to stay
at the end under IBus (G-241), and the window-move check types one more key
after the move (G-243).

| Scenario | X11 + IBus | X11 + Fcitx5 | Wayland (sway) + Fcitx5 |
|---|---|---|---|
| 4 caret inside the preedit | PASS 20 of 20 (10 runs, single and multi; stays at the end, `2..2`) | PASS 20 of 20 (`9..9` to `7..7` after Left Left) | PASS 2 of 2 (`9..9` to `7..7`) |
| `nihao` then Esc, then Enter | PASS 20 of 20, nothing sent | PASS 20 of 20 | PASS 2 of 2 |
| Window moved during composition | PASS 10 of 10 (offset `38,209` before and `52,209` after the next key) | PASS 10 of 10 | not run |
| Strings 1 to 6 | PASS (one full run) | PASS (one full run) | PASS (one full run) |

Fcitx5 over XIM still needed a second probe start in 1 of 10 runs (G-090,
open).

**Windows (GitHub-hosted `windows-2025`).** `probes/ime/scripts/run-windows.ps1`
in the "Probes" workflow, run 49977139908 (unpatched build; the Linux patches
do not touch Windows): Microsoft Pinyin composed `ni'hao` and committed
`你好`; Esc then Enter sent nothing. The Microsoft Japanese IME composed
`にほんご` and committed `日本語`. Keys came from `SendInput` into a real
desktop session (G-247). The job now judges each scenario and fails on a FAIL.

### Linux, Wayland with IBus (2026-12-23)

**Environment.** The same kind of container. KWin 5.27.11 (Wayland, in a
window on Xvfb, drawn by its software painter) with IBus 1.5.29 as its input
method and ibus-libpinyin 1.15.7; how: G-087. Keys: `xdotool key` into KWin's
window. Probe: `probes/ime` on main `0db4236` with the patched crates, release
build, single-line box. Judged by hand from the probe's log
(`probes/ime/results/2026-12-23-kwin-ibus/`).

| Scenario | Result |
|---|---|
| 1 `nihao` Space, send | PASS: `你好`; underlined text at the caret, candidate list directly below it |
| 2 `zhongwen` then `2` | PASS: `中文名`, candidate 1 was `中文` |
| 3 `women`, Backspace x3, `men`, Space | PASS: `我们` |
| 4 `zhongguo`, Left x2, Space | PASS: `中国`; the caret moves inside the text (`2..2` to `1..1`) |
| `nihao` then Esc, then Enter | **FAIL**, in IBus: it never says that the text is gone, so it stays and Enter sends it (G-723) |
| Shift to English, `hi` | PASS |

Not run: Japanese (Mozc refuses to run as root), the multi-line box, GNOME.
The list showed the candidates of the first letter while the text in the box
was already further; IBus draws it, the app does not.

**Not automated here, and why.**

- Wayland + IBus on GNOME: `gnome-shell --headless` aborts in this container
  because there is no systemd-logind (G-087). On KDE: done on 2026-12-23,
  below. Windows: see above.
- Emoji pickers (string 7): not scripted.
- X11 runs had no window manager; a desktop with one can change focus and
  popup behaviour.

Raw counts: 44 PASS and 9 FAIL rows in `summary.tsv` of the evidence run.

---

## Week 1: E2EE voice interop probe (2026-12-16)

**Question** (architecture section 14): can a Rust program on
`livekit =0.13.0`, unpatched, join an OwnCord voice channel next to a
current-client user, run OwnCord's E2EE key exchange, and both hear each other
with no key errors, on Linux and Windows?

**Answer so far: yes on Linux** (observed, details below). **Windows: build
job added, not yet run; the live check needs a human** (list at the end).
D-07's fallback (the current client's livekit 0.10 + patch) is not needed on
the evidence so far.

### What was built

`probes/voice-interop/` (own Cargo package and workspace, throwaway):

- `src/e2ee.rs`: the E2EE port on aws-lc-rs (reusable
  `agreement::PrivateKey`, ECDSA P-256 fixed signatures, HKDF-SHA256,
  AES-256-GCM): announce signature over
  `"owncord-voice-e2ee-announce-v1" || decimal user id || raw ephemeral key`,
  offer wrap/unwrap v1, v2 (key slot + stage flag) and v3 (sender/recipient
  bound HKDF info), all receive checks (version, slot <= 1, reserved flags).
  Frame key = UTF-8 bytes of the base64 room key text (G-018).
- `src/main.rs`: REST sign-in, WebSocket `auth` with `epoch: 2` and a fresh
  per-device `identity_public_key`, `voice_join`, `voice_token`, announce
  (`key_slots` and `bound_offers` true), holder role from `is_key_holder`
  (stands down on a lower id; takes over when the holder leaves), offers per
  peer with the layout the peer announced, epoch rollback check, staged
  rotation into the other slot with the 2 s switch, rotation on leave and an
  optional rotation timer, every key error printed as a JSON line.
- `src/media.rs`: livekit 0.13 room with GCM frame E2EE (the deprecated
  `e2ee` field, G-058), ratchet window 0, failure tolerance -1, separate
  publish/subscribe peer connections; a 440 Hz sine (amplitude 8000)
  published as the microphone; every remote audio track decoded and its RMS
  reported each second.
- `src/tls.rs`: certificate pin (`--pin`, SHA-256 of the leaf) for REST, the
  WebSocket and, through livekit-net's `set_ws_client` hook, LiveKit
  signalling via the server's `/livekit` path.
- `testdata/vectors.json` from `testdata/gen-vectors.mjs`: WebCrypto
  (Node 26) golden vectors; `cargo test` verifies a WebCrypto announce
  signature and unwraps WebCrypto v1/v2/v3 offers (5 tests pass).
- `harness/`: a Playwright spec and config that run inside an OwnCord
  checkout on OwnCord's own fullstack fixtures (real `chatserver`, real
  `livekit-server` 1.13.11, the production web bundle in Chromium, which is
  the same livekit-client E2EE path the Windows client runs in WebView2), and
  `run.sh` to set it up.
- `.github/workflows/probes-voice.yml`: build, fmt, clippy, test and release
  artifacts on ubuntu-24.04 and windows-2025; on Linux the interop job runs
  the harness against J3vb/OwnCord at the commit below.

### Environment of the observed runs

- Machine: cloud container, Intel Xeon @ 2.30 GHz, 4 vCPU, 15 GiB RAM,
  Ubuntu 24.04.5 LTS, no audio device.
- Rust 1.97.0; livekit 0.13.0, libwebrtc 0.5.0, webrtc-sys 0.4.0 with
  libwebrtc `webrtc-a6e4448` (linux-x64-release, SHA-256 checked),
  clang 21.1.8 (LLVM release tarball), aws-lc-rs 1.20.0 / aws-lc-sys 0.48.0,
  rustls 0.23.49.
- OwnCord J3vb/OwnCord `43bfd23e3376bb3ba1f2f7380387c71fca5fe7f6`
  (client 3.0.0, Go 1.27.3 server), livekit-server 1.13.11 (OwnCord's
  pinned archive), Chrome for Testing 158.0.8127.88 headless.
- Probe release binary: 44.6 MB (Linux x64, not stripped); cold release
  build of the probe crate after dependencies: 127 s.

### Results (all observed in this container)

All runs are Playwright runs of `harness/gpui-probe.spec.ts`; every run listed
passed, none failed (earlier runs that failed while the harness was being
written are not counted: a missing rustls provider, G-061, and the input
gate, G-063).

| Case | Runs (debug / release probe) | Result |
| --- | --- | --- |
| Web client (alice, user 1) is key holder; probe (user 3) joins | 12 (8 / 4) | all pass |
| Probe is key holder (signs in as user 1), web client (bob) joins; probe rotates every 6 s in key slots (4 staged rotations per run, epochs 2-5, slots 1/0 alternating) | 12 (8 / 4) | all pass |
| Negative control: probe uses a wrong frame key | 6 (2 / 4) | all pass (nothing decodes either way) |
| Two probes, self-signed TLS server, `--pin`, LiveKit via `wss://.../livekit` (pinned hook); holder leaves, the other takes over and rotates | 2 (1 / 1) | all pass |

Numbers over all passing runs:

- Probe hears the web client's 660 Hz fake microphone (sine, amplitude 8000,
  RMS 5657): median decoded RMS per call 5578-5677 over 28 heard tracks;
  lowest single second after the first 2 s: 5489 (no dip during rotations).
- Web client decodes the probe's 440 Hz tone: `totalAudioEnergy` gain
  0.3034-0.3052 per 5 s (12 runs), i.e. audio level about 0.246 =
  8000/32768, the tone's peak; per 2 s window after rotations 0.1209-0.1263
  (72 windows, every one non-zero).
- Key exchange: 34 probe summaries, `key_errors` 0 in all; every announce
  verified against the announced device identity key
  (`announces_unverified: 0`); offers were v3 in both directions;
  `server_errors: 0`; every frame cryptor state `Ok`; the web client logged no
  E2EE warning or error on the console in any of 24 calls (filter
  `E2EE|decrypt|encryption|InvalidKey|MissingKey`).
- Negative control: the web client decoded 0 samples from the probe in 5 s
  (6/6); the probe decoded RMS 0 from the web client after its first second
  (one first second read 110) and listed it under `silent_peers`; no
  `E2eeStateChanged` error arrived (G-060).
- Linking aws-lc-sys next to libwebrtc's BoringSSL: links and runs on Linux
  (G-016, Linux half). ring is only a build dependency (G-062).

Not covered here: the Linux native client of the current release (livekit
0.10 + patch) as a peer; the Windows Tauri app itself; real audio devices;
NAT/remote LiveKit; reconnect and resume paths; video.

### What still needs a human on Windows

1. Run the `Probe - voice interop` workflow (push or `workflow_dispatch`) and
   check the `windows-2025` build job: fmt, clippy, `cargo test`, release
   build with `+crt-static` (G-023) and aws-lc-sys next to libwebrtc
   (G-016, Windows half). Record the result here. If the link fails, switch
   `src/e2ee.rs` and `src/tls.rs` to the D-05 fallback (RustCrypto for E2EE).
   Pin the Windows libwebrtc digest (G-059).
2. On a Windows 10/11 PC with the current OwnCord Windows app: start an
   OwnCord server with LiveKit (same commit as above, or a release of it),
   either on that PC (the probe then uses `direct_url`) or on a LAN host with
   a self-signed certificate (probe: `--pin <sha256 of the leaf>`;
   LiveKit goes through `/livekit`, add `--via-proxy` if `direct_url` is
   loopback-only on the server host).
3. Create two accounts: `A` for the Windows app, `P` for the probe. Run the
   two cases and record each probe summary line:
   - app is holder: `A` must have the lower user id; `A` joins the voice
     channel first, then
     `voice-interop-probe.exe --server https://HOST:PORT --pin PIN --user P --channel NAME --secs 60`
     (password in `OWNCORD_PROBE_PASSWORD`).
   - probe is holder: use accounts where `P` has the lower id; start the probe
     with `--rotate-secs 10 --secs 90` first, then join with the app.
   Pass: probe exit code 0 (`pass: true`, `key_errors: 0`, empty
   `silent_peers`, `median_rms` well above 300 while `A` speaks or with
   input sensitivity at 100, G-063), the app plays a steady 440 Hz tone for
   the whole call including across rotations, its call badge stays secured,
   and its diagnostics show no decrypt errors.
4. Same two cases with the probe itself running on that Windows PC against
   the Windows app (proves the probe's Windows audio path and libwebrtc
   runtime, not only its build).
5. Optional: repeat case 3 with the current Linux desktop app (native voice,
   livekit 0.10 + patch) as the peer.

### How to rerun on Linux

```
eval "$(probes/voice-interop/scripts/linux-toolchain.sh)"
(cd probes/voice-interop && cargo build --release)
probes/voice-interop/harness/run.sh <OwnCord checkout> \
  probes/voice-interop/target/release/voice-interop-probe
```

## A6: voice interop test, real client stack (2026-12-17)

`tests/interop` (D-58, `docs/architecture-notes/voice.md` "Interop test"):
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

## B5: scroll with the columns cached (2026-12-22)

Same PC, OS and build as the section above; `SCROLL_FRAMES=300`, draw time per frame in ms, two runs each, before and after the sidebar, member list and message list became cached views (D-440).

| Members / extra channels | Before p50 | Before p99 | After p50 | After p99 |
| --- | --- | --- | --- | --- |
| 5 / 0 | 5.7, 6.0 | 9.8, 10.4 | 5.8, 4.9 | 11.0, 10.1 |
| 200 / 100 | 12.3, 10.0 | 17.8, 20.5 | 5.1, 4.9 | 10.7, 11.3 |
| 2,000 / 100 | 10.3, 7.3 | 17.0, 14.2 | 5.0, 4.9 | 9.3, 10.3 |
| 2,000 / 0 | 6.4, 4.7 | 13.2, 10.3 | 4.5, 5.4 | 8.9, 9.5 |

Scrolling now draws the message list alone, so the number of channels and members no longer shows in the frame time.
