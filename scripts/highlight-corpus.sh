#!/usr/bin/env bash
# Regenerates crates/owncord-text/tests/highlight/expected.jsonl from the
# current client's code colouring at the commit pinned in
# crates/owncord-proto/schema/OWNCORD_COMMIT. Needs Node 23.6 or later (it
# loads the client's TypeScript source directly) and git.
#   scripts/highlight-corpus.sh [path to an OwnCord checkout]
# HIGHLIGHT_CORPUS_RANDOM=count:seed and HIGHLIGHT_CORPUS_OUT write a larger
# set elsewhere; OWNCORD_HIGHLIGHT_CORPUS points the test at it.
set -euo pipefail
repo="$(cd "$(dirname "$0")/.." && pwd)"
commit="$(tr -d '[:space:]' < "$repo/crates/owncord-proto/schema/OWNCORD_COMMIT")"
source=Client/src/features/messaging/content/syntaxHighlight.ts
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
if [ $# -ge 1 ]; then
  git -C "$1" archive "$commit" "$source" | tar -x -C "$work"
else
  git -C "$work" init -q
  git -C "$work" fetch -q --depth 1 https://github.com/J3vb/OwnCord.git "$commit"
  git -C "$work" checkout -q FETCH_HEAD -- "$source"
fi
corpus="$repo/crates/owncord-text/tests/highlight"
node --no-warnings "$repo/scripts/highlight-corpus/gen.mjs" "$work/$source" \
  "$corpus/cases.json" "${HIGHLIGHT_CORPUS_OUT:-$corpus/expected.jsonl}"
