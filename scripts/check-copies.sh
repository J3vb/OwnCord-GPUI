#!/usr/bin/env bash
# How much of our Rust code is copied: the lines in blocks of 50 tokens or
# more that occur twice, held to budgets.json (D-552).
#
#   scripts/check-copies.sh [<revision>]
#
# With a revision it also holds what was added since then, so that a pull
# request does not use up what is left for the next one. Needs Node, npm and
# jq; jscpd is pinned in .github/tools.
set -euo pipefail

cd "$(dirname "${BASH_SOURCE[0]}")/.."
since="${1:-}"
tools=.github/tools
# npm writes that file last, so an old or broken-off install does not count.
[ "$tools/node_modules/.package-lock.json" -nt "$tools/package-lock.json" ] ||
  npm ci --prefix "$tools" --ignore-scripts --no-audit --no-fund >&2
jscpd="$PWD/$tools/node_modules/.bin/jscpd"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

report() { echo "$work/$1/jscpd-report.json"; }
# <name> <files> <not these> <folder>...
copies() {
  "$jscpd" --min-tokens 50 --max-lines 20000 --max-size 5mb \
    --reporters json --silent --output "$work/$1" --pattern "$2" --ignore "$3" "${@:4}"
}
# <name>: the production code and the tests of the folder we are in.
both() {
  local not_ours="**/fixtures/**,**/target/**" tests="**/tests.rs,**/*_tests.rs,**/tests/**"
  copies "$1-production" "**/*.rs" "$tests,**/examples/**,$not_ours" app crates xtask &
  copies "$1-tests" "{$tests/*.rs}" "$not_ours" app crates tests xtask &
  wait
}
# <name>: the copied lines of both, as one object.
lines() {
  jq -s 'map(.statistics.total.duplicatedLines) | {production: .[0], tests: .[1]}' \
    "$(report "$1-production")" "$(report "$1-tests")"
}

if [ -n "$since" ]; then
  mkdir "$work/before"
  git archive "$since" app crates tests xtask | tar -x -C "$work/before"
  (cd "$work/before" && both before) &
fi
both now
wait

failed=0
lines now | scripts/check-budgets.sh copied-code-lines || failed=1
if [ -n "$since" ]; then
  jq -s '.[0] as $before | .[1] | with_entries(.value -= $before[.key])' <(lines before) <(lines now) |
    scripts/check-budgets.sh new-copied-lines || failed=1
fi
if [ "$failed" = 1 ] && [ -n "$since" ]; then
  echo "Copies in the files changed since $since:"
  git diff --name-only "$since" | jq -R . | jq -rs --slurpfile a "$(report now-production)" \
    --slurpfile b "$(report now-tests)" '
      . as $changed | $a[0].duplicates + $b[0].duplicates | .[]
      | select([.firstFile.name, .secondFile.name] | any(IN($changed[])))
      | "  \(.firstFile.name):\(.firstFile.start) and \(.secondFile.name):\(.secondFile.start), \(.lines) lines"'
fi
exit "$failed"
