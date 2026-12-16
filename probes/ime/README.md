# IME probe (throwaway)

Question: do Chinese and Japanese IMEs compose and commit in a gpui-kit text
input on Windows, Linux X11 (IBus, Fcitx5) and Linux Wayland? This decides the
spike (`docs/spike-plan.md`, pass mark "IME"; `docs/architecture.md` section 14).

Pins: `gpui =0.3.0`, `gpui_platform =0.3.0`, `gpui-kit =1.0.0` (default features
off). The probe is its own Cargo package, not part of any workspace. Linux
X11 (IBus, Fcitx5) and Wayland (Fcitx5 under sway) also run headless and
automated, see [Automated headless run](#automated-headless-run-linux); results
in `docs/spike-results.md` (section "IME probe"). Windows, GNOME and KDE
still need a human.

## What the window shows

- OS, windowing backend (gpui's compositor name: X11 / Wayland / Windows), and
  the gpui and gpui-kit versions; on Linux also the session and IM environment
  variables.
- A single-line input (Enter sends) and a multi-line input (Ctrl+Enter or the
  Send button sends; plain Enter is a newline).
- A live preedit line per input: whether a composition is active, the marked
  text, its UTF-16 range, and the selection. Read through the same
  input-handler calls the IME uses.
- A committed-text log (newest first): each sent string with its UTF-8 bytes,
  byte length, grapheme count and char count.

Everything in the log and every preedit change is also printed to stdout.
Lines start with `[env]`, `[ime:single|multi]` (composition-start, preedit,
composition-end, with the current value) or `[commit #N single|multi]`.

## Run it

Prebuilt: GitHub Actions, workflow "Probes", artifact `ime-probe-ubuntu-24.04`
(Linux) or `ime-probe-windows-2025` (Windows), kept 14 days. On Linux
`chmod +x` the file. Needs a GPU driver with Vulkan.

From source (current stable Rust; older toolchains fail, see G-043 in
`docs/gotchas.md`):

```
cd probes/ime
cargo run --release
```

Linux build packages (Debian/Ubuntu): `libxkbcommon-dev libxkbcommon-x11-dev
libwayland-dev libvulkan-dev libx11-xcb-dev libxcb1-dev libxcb-xkb-dev
libfontconfig-dev libfreetype-dev libasound2-dev libssl-dev libdbus-1-dev`.
Windows needs the Windows SDK (`fxc.exe`, G-033).

Save the output so you can paste it: `./owncord-ime-probe 2>&1 | tee ime.log`
(on Windows PowerShell: `.\owncord-ime-probe.exe *>&1 | Tee-Object ime.log`).
CJK glyphs need a CJK font installed (Noto Sans CJK, Microsoft YaHei, Yu Gothic).

## Test strings

Pinyin (Chinese):

1. `nihao` then Space: candidate 1 is `你好`. Commit, then Send. Expect
   `"你好"`, 6 bytes, 2 graphemes.
2. `zhongwen` then press `2` (or arrow to the second candidate, Enter): the
   chosen candidate is committed, not the first. Send and note the string.
3. `women` then Backspace three times while the preedit is still shown (the
   preedit shrinks to `wo`, then `w`...), retype `men`, Space. Expect `我们`; the
   composition must not leave stray ASCII behind.
4. `zhongguo`, then press Left Arrow twice before committing. The cursor moves
   inside the preedit (or the IME commits first, which is also acceptable but
   must be noted), then Enter or Space commits. No duplicated or lost text.

Japanese (Mozc or Microsoft IME, hiragana mode):

5. `nihongo` Space then Enter: `日本語`. Then `kyou` Space, Space (open the
   candidate list), choose with arrow keys, Enter. Send.
6. Same as test 3 with `watashi` (backspace during composition) and test 4
   (Left Arrow during composition).

Emoji and symbols:

7. Windows: Win+. opens the emoji picker. Pick an emoji (try a ZWJ one such
   as the family emoji, and a flag). Expect it inserted as one grapheme
   (grapheme count 1) and the log byte count to match the emoji. Linux:
   Ctrl+Shift+E (IBus) or Ctrl+Alt+Space / the Fcitx5 emoji module, if enabled.

Also run strings 1 to 4 in the **multi-line** input, and once with the window
resized or moved during composition: the candidate popup should stay next to
the caret.

## Per platform setup

**Windows 11** (record the build number): Settings, Time and language,
Language and region, add Chinese (Simplified) with Microsoft Pinyin and
Japanese with Microsoft IME. Switch with Win+Space. Run strings 1-4 with
Pinyin, 5-6 with the Japanese IME (Ctrl+Caps or the IME toggle for hiragana),
7 with the emoji picker.

**Linux X11, IBus:** install `ibus ibus-libpinyin` (or `ibus-pinyin`) and
`ibus-mozc`; run `ibus-setup` and add Chinese - Intelligent Pinyin and
Japanese - Mozc. Start `ibus-daemon -drx`. Environment:
`GTK_IM_MODULE=ibus QT_IM_MODULE=ibus XMODIFIERS=@im=ibus`. Log in with an X11
session, then launch the probe from that same shell.

**Linux X11, Fcitx5:** install `fcitx5 fcitx5-chinese-addons fcitx5-mozc
fcitx5-configtool`; add Pinyin and Mozc in `fcitx5-configtool`. Environment:
`GTK_IM_MODULE=fcitx QT_IM_MODULE=fcitx XMODIFIERS=@im=fcitx`. Make sure only
one of IBus and Fcitx5 is running (`pgrep -a 'ibus|fcitx'`).

**Linux Wayland:** same packages as above, in a Wayland session (GNOME
or KDE Plasma; note which). The compositor must offer text-input v3 for the
IME. GNOME uses IBus built in; for Fcitx5 on KDE set Fcitx5 as the virtual
keyboard in System Settings. Check the window header says Wayland, and that
`WAYLAND_DISPLAY` is set. Launch with `WAYLAND_DISPLAY` set and, to force the
backend for a comparison, `WAYLAND_DISPLAY= ` (empty) for X11.

Do one full pass per IME framework per backend: Windows (Pinyin, Japanese),
X11+IBus, X11+Fcitx5, Wayland+IBus (GNOME), Wayland+Fcitx5 (KDE).

## Pass / fail

Per cell of the matrix, PASS needs all of:

- Preedit text appears **in the input at the caret** (underlined or marked), and
  the live preedit line shows `composing ...` with a non-empty marked range.
- The candidate popup appears next to the caret, not at a screen corner.
- Selecting a candidate commits that exact string; backspace and cursor move
  during composition behave as in a native text field; no stray ASCII, no
  duplicated text, no crash.
- After Send the log line shows the expected UTF-8 bytes and grapheme count
  (`你好` = `E4 BD A0 E5 A5 BD`, 2 graphemes), and the input is cleared.
- Emoji from the picker arrive as one grapheme (Windows, strings 7).

FAIL if any of: no preedit shown (keys arrive as raw ASCII), candidate popup
misplaced or missing, committed text wrong or duplicated, composition cannot be
cancelled with Esc, or a crash or hang.

## Automated headless run (Linux)

`scripts/run-headless-linux.sh` runs strings 1 to 6 (plus Esc cancel and a
window move during composition) with real IMEs and no desktop: Xvfb with Mesa
lavapipe (software Vulkan), IBus (Intelligent Pinyin, Mozc) and Fcitx5
(Pinyin, Mozc) over XIM, and sway headless with Fcitx5 over text-input-v3.
Keys are sent one at a time with `xdotool key` / `wtype -k` so the IME
composes. Ubuntu 24.04:

```
cd probes/ime
cargo build --release --locked
scripts/run-headless-linux.sh --out /tmp/ime-out    # apt-installs what is missing (sudo)
```

It writes `summary.tsv` (one PASS/FAIL row per scenario, judged from the
probe's stdout), and per cell `probe.log`, screenshots and versions. A FAIL is
a result, not an error: the exit status is 0 unless the harness breaks
(`--strict` exits 1 on any FAIL). When started as root it runs the IMEs as a
throwaway user (Mozc refuses root, G-081). The "Probes" workflow runs it as job
`ime-headless` and uploads the folder as artifact `ime-headless-linux`. What it
cannot check: Wayland with IBus (needs GNOME Shell, G-087) and the candidate
popup on Wayland (G-088). Problems met while building it: G-080 to G-090 in
`docs/gotchas.md`.

## Report back

Paste per cell: OS and version, desktop and compositor, IME and version, the
`[env]` lines, PASS or FAIL, and the stdout log for any failing string. A
screenshot of a misplaced candidate popup is useful.
