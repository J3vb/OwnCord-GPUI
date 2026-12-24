#!/usr/bin/env bash
# B1, B1c, B2 and B7 (docs/history/spike-plan.md, docs/measurements.md) from one run
# of the `measure` example of owncord-app, on Linux.
#
#   scripts/measure.sh <measure binary> <output dir>
#
# Starts the binary against its in-process fake server, reads VmRSS at 30 s
# and at the end of the run, RssAnon (the app's own memory, without program
# files and libraries, G-743) and VmHWM (peak) from /proc, and writes
# result.json, summary.md and the binary's own output to <output dir>.
# Without a DISPLAY it starts Xvfb with Mesa lavapipe (software Vulkan,
# G-080), so the numbers are a trend, not the GPU number.
#
# Environment:
#   MEASURE_SECS     run length in seconds (default 600, the B2 mark)
#   MEASURE_SERVERS  passed to the binary: that many populated servers signed
#                    in (B3, scripts/measure-b3.sh compares the runs)
set -euo pipefail

bin="${1:?usage: scripts/measure.sh <measure binary> <output dir>}"
out="${2:?usage: scripts/measure.sh <measure binary> <output dir>}"
secs="${MEASURE_SECS:-600}"
if ! [[ "$secs" =~ ^[0-9]+$ ]] || [ "$secs" -lt 60 ]; then
  echo "MEASURE_SECS must be a whole number >= 60" >&2
  exit 2
fi
mkdir -p "$out"
log="$out/measure.log"

xvfb_pid=""
app_pid=""
cleanup() {
  [ -n "$app_pid" ] && kill "$app_pid" 2>/dev/null || true
  [ -n "$xvfb_pid" ] && kill "$xvfb_pid" 2>/dev/null || true
}
trap cleanup EXIT

renderer="GPU (DISPLAY=${DISPLAY:-})"
if [ -z "${DISPLAY:-}" ]; then
  export DISPLAY=:97
  Xvfb "$DISPLAY" -screen 0 1920x1080x24 -nolisten tcp >"$out/xvfb.log" 2>&1 &
  xvfb_pid=$!
  for _ in $(seq 50); do
    [ -e /tmp/.X11-unix/X97 ] && break
    sleep 0.1
  done
  export VK_ICD_FILENAMES=/usr/share/vulkan/icd.d/lvp_icd.json
  renderer="Xvfb + Mesa lavapipe (software Vulkan)"
fi

kb() { awk -v k="$1:" '$1 == k { print $2 }' "/proc/$app_pid/status" 2>/dev/null || true; }

# The app quits by itself once the hold ends (MEASURE_HOLD_SECS counts from
# READY, which comes about 45 s after start), so it outlives the last sample.
MEASURE_HOLD_SECS="$secs" "$bin" >"$log" 2>&1 &
app_pid=$!
start=$(date +%s)

sample() {
  local at="$1"
  while [ $(( $(date +%s) - start )) -lt "$at" ]; do
    if ! kill -0 "$app_pid" 2>/dev/null; then
      echo "measure: the app exited before ${at} s" >&2
      cat "$log" >&2
      exit 1
    fi
    sleep 1
  done
}

sample 30
rss30=$(kb VmRSS)
sample "$secs"
rss_end=$(kb VmRSS)
anon=$(kb RssAnon)
hwm=$(kb VmHWM)
kill "$app_pid" 2>/dev/null || true
wait "$app_pid" 2>/dev/null || true
app_pid=""

field() { sed -n "s/^$1 \(ms\|frames\)=\([0-9]*\).*/\2/p" "$log" | head -n1; }
b1=$(field B1)
b1c=$(field B1c)
b7=$(field B7)
mb() { [ -n "$1" ] && echo $(( ($1 + 512) / 1024 )) || echo null; }
num() { [ -n "$1" ] && echo "$1" || echo null; }

if grep -q '^ERROR' "$log"; then
  echo "measure: the app reported an error" >&2
  cat "$log" >&2
  exit 1
fi

live=$(sed -n 's/^SERVERS live=\([0-9]*\).*/\1/p' "$log" | head -n1)
if [ -n "${MEASURE_SERVERS:-}" ] && [ "$live" != "$MEASURE_SERVERS" ]; then
  echo "measure: ${live:-no} of $MEASURE_SERVERS servers were connected" >&2
  cat "$log" >&2
  exit 1
fi

cat >"$out/result.json" <<JSON
{"os":"linux","renderer":"$renderer","secs":$secs,"servers":$(num "$live"),"b1_ms":$(num "$b1"),"b1c_ms":$(num "$b1c"),"b7_frames":$(num "$b7"),"b2_rss_30s_mb":$(mb "$rss30"),"b2_rss_end_mb":$(mb "$rss_end"),"b2_peak_mb":$(mb "$hwm"),"b2_anon_mb":$(mb "$anon")}
JSON

cat >"$out/summary.md" <<MD
### Linux: $renderer

| Budget | Target / fail | Result |
| --- | --- | --- |
| B1 | <= 500 ms / > 800 ms | $(num "$b1") ms |
| B1c | <= 150 ms / > 300 ms | $(num "$b1c") ms |
| B2 | <= 150 MB / > 220 MB | $(mb "$rss30") MB RSS at 30 s, $(mb "$rss_end") MB at ${secs} s ($(mb "$anon") MB of it the app's own memory, peak $(mb "$hwm") MB) |
| B7 | 0 frames | $(num "$b7") frames while idle |
MD
cat "$out/summary.md"
