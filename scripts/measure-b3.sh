#!/usr/bin/env bash
# B3 (docs/architecture.md): idle memory with several live servers, from two
# measure runs that differ only in MEASURE_SERVERS.
#
#   scripts/measure-b3.sh <one server dir> <several servers dir> <output dir>
#
# Reads each run's result.json (scripts/measure.sh, measure.ps1) and appends
# the B3 row to <output dir>/summary.md. Linux counts resident memory,
# Windows private bytes (G-322). The fake servers run inside the measured
# process, so the cost per server is an upper bound.
set -euo pipefail

one="${1:?usage: scripts/measure-b3.sh <one> <several> <output dir>}/result.json"
several="${2:?usage: scripts/measure-b3.sh <one> <several> <output dir>}/result.json"
out="${3:?usage: scripts/measure-b3.sh <one> <several> <output dir>}"

read -r n1 mb1 n2 mb2 < <(jq -rs '[.[0].servers, .[0].b2_rss_end_mb, .[1].servers, .[1].b2_rss_end_mb] | @tsv' "$one" "$several" | tr -d '\r')
if ! [[ "$n1 $mb1 $n2 $mb2" =~ ^[0-9]+\ [0-9]+\ [0-9]+\ [0-9]+$ ]] || [ "$n2" -le "$n1" ]; then
  echo "measure-b3: the runs do not give two server counts: $n1 $mb1 $n2 $mb2" >&2
  exit 1
fi
each=$(( (mb2 - mb1) / (n2 - n1) ))
cat >>"$out/summary.md" <<MD

| Budget | Target / fail | Result |
| --- | --- | --- |
| B3 | $n2 servers <= 260 MB, <= 20 MB per extra server / > 400 MB | $mb2 MB with $n2 servers, $mb1 MB with $n1, about $each MB per extra server |
MD
tail -n 4 "$out/summary.md"
