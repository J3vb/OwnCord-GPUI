#!/usr/bin/env bash
# Runs the probe under Xvfb and samples the PSS of its whole process tree.
set -euo pipefail
mkdir -p dist
export DISPLAY=:97 GDK_BACKEND=x11
Xvfb :97 -screen 0 1280x800x24 >/dev/null 2>&1 &
sleep 2
target/release/owncord-youtube-probe >dist/probe.log 2>dist/probe.err &
pid=$!
tree() { echo "$1"; for c in $(pgrep -P "$1" || true); do tree "$c"; done; }
shot=
while kill -0 "$pid" 2>/dev/null; do
  ids=$(tree "$pid"); kb=0; n=0
  for i in $ids; do
    v=$(awk '/^Pss:/{print $2}' "/proc/$i/smaps_rollup" 2>/dev/null || true)
    kb=$((kb + ${v:-0})); n=$((n + 1))
  done
  printf '%4ss processes=%s pss=%sMB\n' "$SECONDS" "$n" "$((kb / 1024))" | tee -a dist/memory.txt
  if [[ -z $shot && $SECONDS -gt 37 ]]; then import -window root -quality 60 dist/screen.jpg || true; shot=1; fi
  sleep 4
done
cat dist/probe.log dist/probe.err
echo "SCREEN $(base64 -w0 dist/screen.jpg)"
