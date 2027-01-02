#!/usr/bin/env bash
# The copy of the current client's texts in xtask/words (D-713).
#   scripts/update-words.sh --check  fail when the copy differs from the pinned
#                                    commit
#   scripts/update-words.sh <sha>    copy from that commit and pin it
# OWNCORD_REPO names another source, such as a local clone.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
words="$root/xtask/words"
pinned="$(tr -d '[:space:]' < "$words/OWNCORD_COMMIT")"

case "${1:-}" in
  --check) sha="$pinned" ;;
  *) sha="${1:-}" ;;
esac
if ! [[ "$sha" =~ ^[0-9a-f]{40}$ ]]; then
  echo "usage: scripts/update-words.sh --check | <full commit id>" >&2
  exit 2
fi

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
git -C "$tmp" init -q
git -C "$tmp" config core.autocrlf false
# A clean-up in the background would still write while the folder goes.
git -C "$tmp" config gc.auto 0
git -C "$tmp" remote add origin "${OWNCORD_REPO:-https://github.com/J3vb/OwnCord}"
git -C "$tmp" fetch -q --depth 1 --filter=blob:none origin "$sha"
git -C "$tmp" checkout -q FETCH_HEAD -- Client/src/i18n Client/src-tauri/src/text.rs
(cd "$root" && cargo xtask copy-words "$tmp" "$tmp/current.json")

if [ "${1:-}" = --check ]; then
  if diff "$tmp/current.json" "$words/current.json"; then
    echo "the copy of the texts matches $pinned"
    exit 0
  fi
  echo "the copy differs from $pinned; do not edit it by hand, run scripts/update-words.sh" >&2
  exit 1
fi

cp "$tmp/current.json" "$words/current.json"
echo "$sha" > "$words/OWNCORD_COMMIT"
echo "pinned $sha. Now run: cargo xtask check-words"
