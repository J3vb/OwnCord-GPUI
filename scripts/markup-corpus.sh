#!/usr/bin/env bash
# Regenerates crates/owncord-text/tests/corpus/expected.jsonl from the current
# client's markup parser at the commit pinned in
# crates/owncord-proto/schema/OWNCORD_COMMIT. Needs Node 23.6 or later (it
# loads the client's TypeScript sources directly) and git.
#   scripts/markup-corpus.sh [path to an OwnCord checkout]
set -euo pipefail
repo="$(cd "$(dirname "$0")/.." && pwd)"
commit="$(tr -d '[:space:]' < "$repo/crates/owncord-proto/schema/OWNCORD_COMMIT")"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
if [ $# -ge 1 ]; then
  git -C "$1" archive "$commit" Client/src | tar -x -C "$work"
else
  git -C "$work" init -q
  git -C "$work" fetch -q --depth 1 https://github.com/J3vb/OwnCord.git "$commit"
  git -C "$work" checkout -q FETCH_HEAD -- Client/src
fi
corpus="$repo/crates/owncord-text/tests/corpus"
OWNCORD_CLIENT_SRC="$work/Client/src" OWNCORD_COMMIT="$commit" \
  node --no-warnings --import "$repo/scripts/markup-corpus/hooks.mjs" \
  "$repo/scripts/markup-corpus/gen.mjs" "$corpus/cases.json" "${MARKUP_CORPUS_OUT:-$corpus/expected.jsonl}"
