# IME probe

## Linux, headless and automated (2026-12-16)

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

## Linux and Windows with the patched crates (2026-12-17)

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

## Linux, Wayland with IBus (2026-12-23)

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
