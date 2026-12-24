#!/usr/bin/env bash
# Holds what was measured to budgets.json (D-552): fails on a number over its
# budget, and on a budget nothing was measured for.
#
#   scripts/check-budgets.sh <group>... < values.json
#
# <group> is the path to one table of budgets.json, such as `nightly linux`;
# values.json is one object with the measured numbers under the same names.
# Prints a table, also into the job summary.
set -euo pipefail

[ $# -gt 0 ] || { echo "usage: scripts/check-budgets.sh <group>... < values.json" >&2; exit 2; }
budgets="$(dirname "${BASH_SOURCE[0]}")/../budgets.json"

report=$(jq -nr --slurpfile budgets "$budgets" '
  input as $now
  | ($budgets[0] | getpath($ARGS.positional)) as $group
  | if $group == null then error("budgets.json has no \($ARGS.positional | join(" "))") else . end
  | "### Budgets: \($ARGS.positional | join(" "))", "",
    "| | Now | At most | |", "| --- | --- | --- | --- |",
    ($group | to_entries[]
      | $now[.key] as $n
      | "| \(.key) | \($n // "not measured") | \(.value) | \(
          if ($n | type) == "number" and $n <= .value then "ok" else "**over**" end) |")
' --args "$@" | tr -d '\r')

echo "$report"
echo "$report" >>"${GITHUB_STEP_SUMMARY:-/dev/null}"
if grep -q '\*\*over\*\*' <<<"$report"; then
  echo "::error::Over budget: $*. Make it smaller, or raise budgets.json with the reason and the label raise-baseline."
  exit 1
fi
