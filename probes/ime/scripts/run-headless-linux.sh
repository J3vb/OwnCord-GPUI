#!/usr/bin/env bash
# Headless IME run of the IME probe on Linux (probes/ime/README.md test strings).
#
# Starts Xvfb with Mesa software Vulkan (lavapipe), an input method framework
# (IBus or Fcitx5 over XIM), launches the probe, drives real key events with
# xdotool (XTEST, so the IME composes) and writes the probe's stdout, screenshots
# and a PASS/FAIL table per scenario. A Wayland pass runs sway headless with
# Fcitx5 (input-method-v2 / text-input-v3) and wtype.
#
# Usage: run-headless-linux.sh [--out DIR] [--probe PATH] [--only "x11-ibus x11-fcitx5 wayland-fcitx5"]
#                              [--no-install] [--strict]
# Output: DIR/summary.tsv (one row per scenario), DIR/<cell>/probe.log (the
# probe's stdout), DIR/<cell>/*.png (screenshots), versions and daemon logs.
# Exit 0 when the harness ran, whatever the results; --strict exits 1 on a FAIL;
# 3 when the harness could not drive a cell (no IME connection at all).
# Default probe: probes/ime/target/release/owncord-ime-probe (build it first with
# `cargo build --release --locked`, or `cargo +1.100.1 ...` outside the repo).
#
# IME daemons refuse to run as root (Mozc exits at once), so when started as root
# the scenarios run as a throwaway user `imeprobe`.
set -euo pipefail

SCRIPT="$(readlink -f "${BASH_SOURCE[0]}")"
PROBE_DIR="$(cd "$(dirname "$SCRIPT")/.." && pwd)"
OUT="$PWD/ime-headless-out"
PROBE="$PROBE_DIR/target/release/owncord-ime-probe"
ONLY="x11-ibus x11-fcitx5 wayland-fcitx5"
INSTALL=1
AS_USER=0
while [ $# -gt 0 ]; do
  case "$1" in
    --out) OUT="$(readlink -m "$2")"; shift 2 ;;
    --probe) PROBE="$(readlink -f "$2")"; shift 2 ;;
    --only) ONLY="$2"; shift 2 ;;
    --no-install) INSTALL=0; shift ;;
    --as-user) AS_USER=1; INSTALL=0; shift ;;
    --strict) export STRICT=1; shift ;;
    *) echo "unknown argument: $1" >&2; exit 2 ;;
  esac
done

RUNTIME_PKGS=(
  mesa-vulkan-drivers libvulkan1 xvfb xdotool x11-utils imagemagick
  fonts-noto-cjk dbus-x11
  ibus ibus-libpinyin ibus-mozc
  fcitx5 fcitx5-chinese-addons fcitx5-mozc
  sway grim wtype
)

sudo_() { if [ "$(id -u)" = 0 ]; then "$@"; else sudo "$@"; fi; }

install_pkgs() {
  local missing=()
  for p in "${RUNTIME_PKGS[@]}"; do
    grep -q "install ok installed" <<<"$(dpkg-query -W -f='${Status}' "$p" 2>/dev/null)" || missing+=("$p")
  done
  if [ ${#missing[@]} -gt 0 ]; then
    echo "installing: ${missing[*]}"
    sudo_ apt-get update -qq
    sudo_ env DEBIAN_FRONTEND=noninteractive apt-get install -y -qq --no-install-recommends "${missing[@]}"
  fi
}

# ---------------------------------------------------------------- entry (root)
if [ "$AS_USER" = 0 ]; then
  [ "$INSTALL" = 1 ] && install_pkgs
  [ -x "$PROBE" ] || { echo "probe binary not found: $PROBE (build it first)" >&2; exit 2; }
  mkdir -p "$OUT/bin"
  cp "$PROBE" "$OUT/bin/owncord-ime-probe"
  cp "$SCRIPT" "$OUT/bin/run-headless-linux.sh"
  if [ "$(id -u)" = 0 ]; then
    id imeprobe >/dev/null 2>&1 || useradd -m -s /bin/bash imeprobe
    chown -R imeprobe: "$OUT"
    exec runuser -u imeprobe -- env -i PATH="$PATH" HOME=/home/imeprobe USER=imeprobe LANG=C.UTF-8 IME_TRACE="${IME_TRACE:-}" STRICT="${STRICT:-0}" \
      bash ${IME_TRACE:+-x} "$OUT/bin/run-headless-linux.sh" --as-user --out "$OUT" --probe "$OUT/bin/owncord-ime-probe" --only "$ONLY"
  fi
  # A clean environment, as for root: a CI runner exports XDG_CONFIG_HOME, a
  # session D-Bus and more, which would point the IMEs at the runner's own
  # settings instead of ours (G-092).
  exec env -i PATH="$PATH" USER="$(id -un)" LANG=C.UTF-8 IME_TRACE="${IME_TRACE:-}" STRICT="${STRICT:-0}" \
    GITHUB_STEP_SUMMARY="${GITHUB_STEP_SUMMARY:-}" \
    bash ${IME_TRACE:+-x} "$OUT/bin/run-headless-linux.sh" --as-user --out "$OUT" --probe "$OUT/bin/owncord-ime-probe" --only "$ONLY"
fi

# ---------------------------------------------------------- scenarios (user)
export LANG=C.UTF-8
export VK_ICD_FILENAMES=/usr/share/vulkan/icd.d/lvp_icd.json
# A fresh HOME per run: IMEs learn from every selection (candidate order would
# drift between runs), and the caller's own IME settings stay untouched.
HOME="$(mktemp -d /tmp/ime-home.XXXXXX)"; export HOME
# IBus, Fcitx5 and Mozc read their settings from $XDG_CONFIG_HOME when it is
# set; pin every XDG base directory inside the fresh HOME (G-092).
export XDG_CONFIG_HOME="$HOME/.config" XDG_DATA_HOME="$HOME/.local/share" \
  XDG_CACHE_HOME="$HOME/.cache" XDG_STATE_HOME="$HOME/.local/state"
unset DBUS_SESSION_BUS_ADDRESS GTK_IM_MODULE QT_IM_MODULE XMODIFIERS WAYLAND_DISPLAY DISPLAY
mkdir -p "$XDG_CONFIG_HOME" "$XDG_DATA_HOME" "$XDG_CACHE_HOME" "$XDG_STATE_HOME"   # Mozc exits when it cannot create ~/.config/mozc
XDG_RUNTIME_DIR="$(mktemp -d /tmp/ime-xdg.XXXXXX)"; export XDG_RUNTIME_DIR
chmod 700 "$XDG_RUNTIME_DIR"
SUMMARY="$OUT/summary.tsv"
printf 'cell\tscenario\tinput\tresult\texpected\tcommitted\tnotes\n' > "$SUMMARY"
PIDS=()
cleanup() {
  for p in "${PIDS[@]}"; do kill "$p" 2>/dev/null || true; done
  sleep 1
  rm -rf "$HOME" "$XDG_RUNTIME_DIR" 2>/dev/null || true
}
trap cleanup EXIT

CELL="" ; CELL_DIR="" ; LOG="" ; MARK=0 ; BACKEND=x11 ; WL_FOCUS=single ; HARNESS_ERROR=0
KEY_DELAY=0.15

key() { # real key events, one at a time
  local k
  for k in "$@"; do
    if [ "$BACKEND" = x11 ]; then
      xdotool key --clearmodifiers "$k"
    else
      wayland_key "$k"
    fi
    sleep "$KEY_DELAY"
  done
}

shot() {
  sleep 0.6
  if [ "$BACKEND" = x11 ]; then
    import -window root "$CELL_DIR/$1.png"
  else
    grim "$CELL_DIR/$1.png"
  fi
}

mark() { MARK=$(wc -l < "$LOG"); }
last_selection() { sleep 0.3; slice | grep "^\[ime:$1\]" | sed -n 's/.*selection \([0-9.]*\) |.*/\1/p' | tail -1; }
slice() { tail -n +"$((MARK + 1))" "$LOG"; }

# Last committed string in the slice (decoded from the probe's Rust {:?} output).
last_commit() { slice | sed -n 's/^\[commit #[0-9]* [a-z]*\] "\(.*\)" | utf8.*/\1/p' | tail -1; }

# Was the candidate popup (any other mapped top-level window) next to the caret?
popup_check() {
  [ "$BACKEND" = x11 ] || { echo "popup: n/a"; return; }
  local probe_geo
  probe_geo=$(xwininfo -id "$PROBE_WIN" | awk '/Absolute upper-left X/{x=$4} /Absolute upper-left Y/{y=$4} END{print x, y}')
  local found="none"
  for w in $(xwininfo -root -children | awk '/^ +0x/{print $1}'); do
    [ "$w" = "$PROBE_WIN" ] && continue
    local info; info=$(xwininfo -id "$w" 2>/dev/null) || continue
    grep -q 'Map State: IsViewable' <<<"$info" || continue
    local x y wd ht
    x=$(echo "$info" | awk '/Absolute upper-left X/{print $4}')
    y=$(echo "$info" | awk '/Absolute upper-left Y/{print $4}')
    wd=$(echo "$info" | awk '/Width:/{print $2}')
    ht=$(echo "$info" | awk '/Height:/{print $2}')
    [ "$wd" -gt 40 ] && [ "$ht" -gt 15 ] || continue
    found="${x},${y} ${wd}x${ht}"
  done
  echo "popup: $found (probe window at ${probe_geo/ /,})"
}

# judge <scenario> <input> <expected|"!=<other>"|"*"> [require_preedit=1] [notes]
judge() {
  local scen="$1" input="$2" expected="$3" need_pre="${4:-1}" notes="${5:-}"
  local got result="PASS" why=()
  got="$(last_commit)"
  local sl; sl="$(slice)"
  if [ "$need_pre" = 1 ] && ! grep -q "\[ime:$input\] composition-start: composing" <<<"$sl"; then
    result="FAIL"; why+=("no preedit")
  fi
  if grep -q "\[ime:$input\] .*not composing.*value now \"[^\"]*[a-z][^\"]*\"" <<<"$sl"; then
    result="FAIL"; why+=("raw ASCII reached the input")
  fi
  case "$expected" in
    "*") [ -n "$got" ] || { result="FAIL"; why+=("nothing committed"); } ;;
    "!="*) if [ -z "$got" ] || [ "$got" = "${expected#!=}" ]; then result="FAIL"; why+=("same as candidate 1"); fi ;;
    "") [ -z "$got" ] || { result="FAIL"; why+=("unexpected commit"); } ;;
    *) [ "$got" = "$expected" ] || { result="FAIL"; why+=("expected $expected"); } ;;
  esac
  local reason; reason="$(IFS=';'; echo "${why[*]:-}")"
  printf '%s\t%s\t%s\t%s\t%s\t%s\t%s\n' "$CELL" "$scen" "$input" "$result" "$expected" "$got" "${reason:+$reason; }$notes" >> "$SUMMARY"
  echo "  $scen [$input]: $result (committed ${got:-<none>}) ${reason}"
}

# Click into an input. Coordinates are relative to the probe window (820x680).
FOCUSED_INPUT=single
focus_input() {
  FOCUSED_INPUT="$1"
  local rx=360 ry=198
  [ "$1" = multi ] && ry=308
  if [ "$BACKEND" = x11 ]; then
    xdotool mousemove --window "$PROBE_WIN" "$rx" "$ry" click 1
  elif [ "$1" != "$WL_FOCUS" ]; then
    # Headless sway has no pointer: Tab order is single, its Send, multi.
    [ "$1" = multi ] || { echo "Wayland focus moves forward only" >&2; return 1; }
    key Tab Tab
    WL_FOCUS="$1"
  fi
  sleep 0.4
}

send_key() { if [ "$1" = single ]; then key Return; else key ctrl+Return; fi; sleep 0.4; }

select_ime() { "${CELL_SELECT}" "$1"; sleep 0.8; }

pinyin_scenarios() {
  local input="$1"
  focus_input "$input"; select_ime pinyin
  mark; key n i h a o; shot "$input-1-nihao-preedit"; local pop; pop="$(popup_check)"
  key space; send_key "$input"; shot "$input-1-nihao-sent"
  judge 1-nihao "$input" "你好" 1 "$pop"

  mark; key z h o n g w e n space; send_key "$input"; local first; first="$(last_commit)"
  mark; key z h o n g w e n; shot "$input-2-zhongwen-candidates"; key 2; send_key "$input"
  judge 2-zhongwen-cand2 "$input" "!=$first" 1 "candidate 1 is $first"

  mark; key w o m e n; shot "$input-3-women-before-bs"; key BackSpace BackSpace BackSpace
  shot "$input-3-women-after-bs"; key m e n space; send_key "$input"
  judge 3-women-backspace "$input" "我们" 1

  mark; key z h o n g g u o; local sel_before; sel_before="$(last_selection "$input")"
  key Left Left; shot "$input-4-zhongguo-left"; local sel_after; sel_after="$(last_selection "$input")"
  key space; send_key "$input"
  judge 4-zhongguo-left "$input" "中国" 1
  # A native field shows a collapsed caret two characters further left.
  # ibus-x11 always reports the caret at the end of the preedit (IBus moves the
  # pinyin cursor inside its own popup), so there the caret must stay put.
  local caret=FAIL expect="collapsed caret moves left"
  if [ "${sel_after%..*}" = "${sel_after#*..}" ]; then
    if [ "$CELL" = x11-ibus ]; then
      expect="collapsed caret stays at the end"
      [ "$sel_before" = "$sel_after" ] && caret=PASS
    elif [ "$sel_before" != "$sel_after" ]; then
      caret=PASS
    fi
  fi
  printf '%s\t%s\t%s\t%s\t%s\t%s\t%s\n' "$CELL" 4-caret-in-preedit "$input" "$caret" "$expect" "" \
    "selection before Left $sel_before, after $sel_after" >> "$SUMMARY"
  echo "  4-caret-in-preedit [$input]: $caret ($sel_before -> $sel_after)"

  mark; key n i h a o; key Escape; shot "$input-8-after-esc"; send_key "$input"; shot "$input-8-esc-cancel-sent"
  judge 8-esc-cancel "$input" "" 1 "Esc must drop the composition, nothing sent"

  [ "$BACKEND" = x11 ] && [ "$input" = single ] && move_during_composition "$input"
  return 0
}

# README: "once with the window moved during composition: the candidate popup
# should stay next to the caret". X11 only (no window manager, so the move is
# exact); compares the popup's offset from the window before and after.
move_during_composition() {
  local input="$1" before after
  # IBus 1.5.29's panel moves a shown popup only on its next update, so one more
  # preedit key follows the move.
  mark; key n i h a; before="$(popup_offset)"
  xdotool windowmove "$PROBE_WIN" 132 20; sleep 0.5; key o; sleep 1.5; after="$(popup_offset)"
  shot "$input-9-moved-during-composition"
  key space; send_key "$input"
  xdotool windowmove "$PROBE_WIN" 232 60; sleep 0.5
  judge 9-window-moved "$input" "你好" 1 "popup offset from window before $before, after $after"
  # One more preedit character after the move: allow 40 px of x drift.
  local r=FAIL
  if [ "$before" != none ] && [ "$after" != none ]; then
    local dx=$(( ${after%,*} - ${before%,*} )) dy=$(( ${after#*,} - ${before#*,} ))
    [ "${dx#-}" -le 40 ] && [ "${dy#-}" -le 5 ] && r=PASS
  fi
  printf '%s\t%s\t%s\t%s\t%s\t%s\t%s\n' "$CELL" 9-popup-follows-window "$input" "$r" "same offset" "" "before $before, after $after" >> "$SUMMARY"
  echo "  9-popup-follows-window [$input]: $r ($before -> $after)"
}

popup_offset() {
  local line; line="$(popup_check)"
  echo "$line" | awk '{ if ($2 == "none") { print "none"; exit }
    split($2, p, ","); sub(/\)/, "", $NF); split($NF, w, ","); print p[1] - w[1] "," p[2] - w[2] }'
}

japanese_scenarios() {
  local input=single
  focus_input "$input"; select_ime japanese
  mark; key n i h o n g o; shot "$input-5-nihongo-preedit"; key space; shot "$input-5-nihongo-converted"
  key Return; send_key "$input"
  judge 5a-nihongo "$input" "日本語" 1

  mark; key k y o u space; local first_pre; first_pre="$(slice | sed -n 's/.*preedit: composing "\([^"]*\)".*/\1/p' | tail -1)"
  key space; shot "$input-5-kyou-candidates"; local pop; pop="$(popup_check)"
  key Down Down; shot "$input-5-kyou-chosen"; key Return; send_key "$input"
  judge 5b-kyou-list "$input" "!=$first_pre" 1 "first conversion was $first_pre; $pop"

  mark; key w a t a s h i; shot "$input-6-watashi-before-bs"; key BackSpace BackSpace
  shot "$input-6-watashi-after-bs"; key t a s h i space Return; send_key "$input"
  judge 6a-watashi-backspace "$input" "私" 1

  mark; key n i h o n g o Left Left; shot "$input-6-nihongo-left"; key space Return; send_key "$input"
  judge 6b-nihongo-left "$input" "*" 1 "check the screenshot: no lost or doubled kana"
}

# Japanese runs before the multi-line pass: on Wayland focus moves forward
# with Tab only.
run_all_scenarios() {
  pinyin_scenarios single
  japanese_scenarios
  pinyin_scenarios multi
}

# The probe looks up its XIM server once at start-up: wait until the framework
# has registered it on the root window.
wait_xim_server() {
  for _ in $(seq 1 60); do
    grep -q "@server=$1" <<<"$(xprop -root XIM_SERVERS 2>/dev/null)" && return 0
    sleep 0.25
  done
  echo "XIM server @server=$1 not registered" >&2; return 1
}

start_probe() {
  : > "$LOG"
  "$PROBE" >> "$LOG" 2>&1 &
  PIDS+=($!); PROBE_PID=$!
  for _ in $(seq 1 60); do
    grep -q '^\[env\] windowing backend' "$LOG" && break
    sleep 0.5
  done
  sleep 2
  if [ "$BACKEND" = x11 ]; then
    PROBE_WIN=$(xwininfo -root -children | awk '/820x680/{print $1; exit}')
    [ -n "$PROBE_WIN" ] || { echo "probe window not found" >&2; return 1; }
    xdotool windowfocus "$PROBE_WIN"
  fi
  shot 00-window
}

stop_probe() { kill "$PROBE_PID" 2>/dev/null || true; wait "$PROBE_PID" 2>/dev/null || true; }

# ------------------------------------------------------------------- X11 cells
# One X server per cell: a stopped XIM server can leave its entry in the root
# window's XIM_SERVERS list, and the next framework's XIM connection then fails.
XVFB_PID=""
start_xvfb() {
  export DISPLAY=":$((77 + RANDOM % 100))"
  Xvfb "$DISPLAY" -screen 0 1280x800x24 -nolisten tcp >> "$OUT/xvfb.log" 2>&1 &
  XVFB_PID=$!; PIDS+=("$XVFB_PID")
  for _ in $(seq 1 40); do xdpyinfo >/dev/null 2>&1 && break; sleep 0.25; done
  eval "$(dbus-launch --sh-syntax)"
  PIDS+=("$DBUS_SESSION_BUS_PID")
}
stop_xvfb() {
  kill "$XVFB_PID" "$DBUS_SESSION_BUS_PID" 2>/dev/null || true
  sleep 1
}

# `ibus engine NAME` can exit 1 although the switch happened (the engine
# process starts after the call returns); read the engine back instead.
ibus_select() {
  local engine=libpinyin
  [ "$1" = japanese ] && engine=mozc-jp
  for _ in $(seq 1 20); do
    ibus engine "$engine" >/dev/null 2>&1 || true
    sleep 0.5
    [ "$(ibus engine 2>/dev/null)" = "$engine" ] && return 0
  done
  echo "could not select IBus engine $engine" >&2; return 1
}

run_x11_ibus() {
  CELL=x11-ibus; CELL_DIR="$OUT/$CELL"; LOG="$CELL_DIR/probe.log"; BACKEND=x11; CELL_SELECT=ibus_select
  mkdir -p "$CELL_DIR"
  # Mozc starts in direct (ASCII) mode under IBus unless told otherwise.
  mkdir -p "$HOME/.config/mozc"
  cat > "$HOME/.config/mozc/ibus_config.textproto" <<'EOF'
engines {
  name : "mozc-jp"
  longname : "Mozc"
  layout : "default"
  layout_variant : ""
  layout_option : ""
  rank : 80
}
active_on_launch: True
EOF
  export GTK_IM_MODULE=ibus QT_IM_MODULE=ibus XMODIFIERS=@im=ibus
  ibus-daemon -drx > "$CELL_DIR/ibus-daemon.log" 2>&1
  for _ in $(seq 1 40); do ibus list-engine >/dev/null 2>&1 && break; sleep 0.25; done
  wait_xim_server ibus
  { echo "ibus $(ibus version)"; dpkg-query -W ibus-libpinyin ibus-mozc mesa-vulkan-drivers; } > "$CELL_DIR/versions.txt"
  start_probe
  run_all_scenarios
  stop_probe
  ibus exit || true
  sleep 1
}

# fcitx5-remote acts on the focused input context. Over XIM, Fcitx5 learns the
# probe's focus only with its first forwarded key, so tap Ctrl (a no-op) while
# `fcitx5-remote` says 0 (no focused context); then retry until active.
fcitx_select() {
  local im=pinyin
  [ "$1" = japanese ] && im=mozc
  local n
  for n in $(seq 1 20); do
    if [ "$(fcitx5-remote 2>/dev/null)" = 0 ]; then
      key ctrl; sleep 0.3
      # Still nothing: focus the window again and send a real key (removed again).
      if [ "$n" -ge 4 ] && [ "$BACKEND" = x11 ] && [ "$(fcitx5-remote 2>/dev/null)" = 0 ]; then
        xdotool windowfocus "$PROBE_WIN"; focus_input "$FOCUSED_INPUT"; key x BackSpace
      fi
    fi
    fcitx5-remote -o >/dev/null 2>&1 || true
    fcitx5-remote -s "$im" >/dev/null 2>&1 || true
    sleep 0.5
    [ "$(fcitx5-remote 2>/dev/null)" = 2 ] && [ "$(fcitx5-remote -n 2>/dev/null)" = "$im" ] && return 0
  done
  echo "could not activate Fcitx5 input method $im (fcitx5-remote: state $(fcitx5-remote 2>&1), current $(fcitx5-remote -n 2>&1))" >&2
  return 1
}

write_fcitx_config() {
  mkdir -p "$HOME/.config/fcitx5/conf"
  cat > "$HOME/.config/fcitx5/profile" <<'EOF'
[Groups/0]
Name=Default
Default Layout=us
DefaultIM=pinyin

[Groups/0/Items/0]
Name=keyboard-us
Layout=

[Groups/0/Items/1]
Name=pinyin
Layout=

[Groups/0/Items/2]
Name=mozc
Layout=

[GroupOrder]
0=Default
EOF
  # On-the-spot XIM: the preedit is drawn by the application (the probe), not
  # by an Fcitx5 window over it. Fcitx5's default is over-the-spot.
  echo "UseOnTheSpot=${FCITX_ON_THE_SPOT:-True}" > "$HOME/.config/fcitx5/conf/xim.conf"
}

run_x11_fcitx5() {
  CELL=x11-fcitx5; CELL_DIR="$OUT/$CELL"; LOG="$CELL_DIR/probe.log"; BACKEND=x11; CELL_SELECT=fcitx_select
  mkdir -p "$CELL_DIR"
  write_fcitx_config
  export GTK_IM_MODULE=fcitx QT_IM_MODULE=fcitx XMODIFIERS=@im=fcitx
  fcitx5 --replace --disable=cloudpinyin,wayland,waylandim,notificationitem > "$CELL_DIR/fcitx5.log" 2>&1 &
  PIDS+=($!); local fpid=$!
  for _ in $(seq 1 40); do fcitx5-remote >/dev/null 2>&1 && break; sleep 0.25; done
  wait_xim_server fcitx
  sleep 2
  { fcitx5 --version; dpkg-query -W fcitx5 fcitx5-chinese-addons fcitx5-mozc mesa-vulkan-drivers; } > "$CELL_DIR/versions.txt" 2>&1
  # Some probe starts never get an XIM connection to Fcitx5 (keys arrive as
  # plain ASCII for the whole session, G-090). Restart the probe until one does
  # and record how many starts it took.
  local attempt
  for attempt in 1 2 3 4 5; do
    start_probe
    focus_input single
    local err
    if err="$(fcitx_select pinyin 2>&1)"; then attempt="ok$attempt"; break; fi
    echo "  probe start $attempt: $err; restarting"
    cp "$LOG" "$CELL_DIR/probe-start-$attempt-no-xim.log"
    stop_probe
  done
  local starts="${attempt#ok}"
  if [ "$attempt" = "$starts" ]; then
    # Never connected: a result row, and no scenarios against a closed window.
    printf '%s\t%s\t%s\t%s\t%s\t%s\t%s\n' "$CELL" 0-xim-connect - FAIL "first start connects" "" \
      "no XIM connection in $starts starts; scenarios skipped" >> "$SUMMARY"
    # Five misses in a row has so far always been the harness, not the probe
    # (G-092): report it as a harness error.
    HARNESS_ERROR=1
  else
    # A later start that connects is G-090 (open): KNOWN, which --strict
    # does not fail on; no connection in five starts is a FAIL.
    printf '%s\t%s\t%s\t%s\t%s\t%s\t%s\n' "$CELL" 0-xim-connect - "$( [ "$starts" = 1 ] && echo PASS || echo KNOWN )" \
      "first start connects" "" "probe starts needed: $starts" >> "$SUMMARY"
    run_all_scenarios
    stop_probe
  fi
  kill "$fpid" 2>/dev/null || true
  sleep 1
}

# --------------------------------------------------------------- Wayland cell
# sway (wlroots) offers text-input-v3 to the probe and input-method-v2 to
# Fcitx5; wtype types through virtual-keyboard-v1, which sway routes through
# the input method's keyboard grab like a physical keyboard.
wayland_key() {
  case "$1" in
    ctrl+*) wtype -M ctrl -k "${1#ctrl+}" -m ctrl ;;
    ctrl) wtype -M ctrl -m ctrl ;;
    *) wtype -k "$1" ;;
  esac
}

run_wayland_fcitx5() {
  CELL=wayland-fcitx5; CELL_DIR="$OUT/$CELL"; LOG="$CELL_DIR/probe.log"; BACKEND=wayland; CELL_SELECT=fcitx_select
  mkdir -p "$CELL_DIR"
  write_fcitx_config
  eval "$(dbus-launch --sh-syntax)"
  PIDS+=("$DBUS_SESSION_BUS_PID")
  printf 'output HEADLESS-1 resolution 1280x800 position 0,0\ndefault_border none\nxwayland disable\n' > "$CELL_DIR/sway.conf"
  WLR_BACKENDS=headless WLR_RENDERER=pixman WLR_LIBINPUT_NO_DEVICES=1 \
    sway -c "$CELL_DIR/sway.conf" > "$CELL_DIR/sway.log" 2>&1 &
  PIDS+=($!)
  local sock=""
  for _ in $(seq 1 40); do
    sock=$(find "$XDG_RUNTIME_DIR" -maxdepth 1 -name 'wayland-[0-9]*' ! -name '*.lock' -printf '%f\n' | head -1)
    [ -n "$sock" ] && break; sleep 0.25
  done
  [ -n "$sock" ] || { echo "sway did not start" >&2; return 1; }
  local saved_display="${DISPLAY:-}"
  unset DISPLAY GTK_IM_MODULE QT_IM_MODULE XMODIFIERS
  export WAYLAND_DISPLAY="$sock"
  fcitx5 --replace --disable=cloudpinyin,xim,notificationitem > "$CELL_DIR/fcitx5.log" 2>&1 &
  PIDS+=($!); local fpid=$!
  for _ in $(seq 1 40); do fcitx5-remote >/dev/null 2>&1 && break; sleep 0.25; done
  sleep 2
  { sway --version; fcitx5 --version; dpkg-query -W fcitx5 fcitx5-chinese-addons fcitx5-mozc mesa-vulkan-drivers; } > "$CELL_DIR/versions.txt" 2>&1
  start_probe
  run_all_scenarios
  stop_probe
  kill "$fpid" 2>/dev/null || true
  unset WAYLAND_DISPLAY
  [ -n "$saved_display" ] && export DISPLAY="$saved_display"
  sleep 1
}

for cell in $ONLY; do
  echo "== $cell"
  case "$cell" in
    x11-ibus) start_xvfb; run_x11_ibus; stop_xvfb ;;
    x11-fcitx5) start_xvfb; run_x11_fcitx5; stop_xvfb ;;
    wayland-fcitx5) run_wayland_fcitx5 ;;
    *) echo "unknown cell $cell" >&2 ;;
  esac
done

echo
column -t -s $'\t' "$SUMMARY" || cat "$SUMMARY"
if [ -n "${GITHUB_STEP_SUMMARY:-}" ] && [ -w "${GITHUB_STEP_SUMMARY}" ]; then
  { echo "### IME probe, headless Linux"; echo
    head -1 "$SUMMARY" | sed 's/\t/ | /g; s/^/| /; s/$/ |/'
    head -1 "$SUMMARY" | sed 's/[^\t]*/---/g; s/\t/ | /g; s/^/| /; s/$/ |/'
    tail -n +2 "$SUMMARY" | sed 's/|/\\|/g; s/\t/ | /g; s/^/| /; s/$/ |/'; } >> "$GITHUB_STEP_SUMMARY"
fi
if [ "$HARNESS_ERROR" = 1 ]; then echo "harness error: see the 0-xim-connect row" >&2; exit 3; fi
# Scenario FAILs are results, not harness errors; --strict turns them into a
# non-zero exit.
if [ "${STRICT:-0}" = 1 ] && grep -q $'\tFAIL\t' "$SUMMARY"; then exit 1; fi
exit 0
