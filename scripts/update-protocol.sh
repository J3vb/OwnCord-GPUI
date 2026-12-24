#!/usr/bin/env bash
# The copy of OwnCord's protocol/ in crates/owncord-proto (D-23), and the bits
# of a role's permissions, which the server has in Go.
#   scripts/update-protocol.sh --check  fail when the copy differs from the
#                                       pinned commit
#   scripts/update-protocol.sh <sha>    copy from that commit and pin it
# OWNCORD_REPO names another source, such as a local clone.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
proto="$root/crates/owncord-proto"
pinned="$(tr -d '[:space:]' < "$proto/schema/OWNCORD_COMMIT")"

case "${1:-}" in
  --check) sha="$pinned" ;;
  *) sha="${1:-}" ;;
esac
if ! [[ "$sha" =~ ^[0-9a-f]{40}$ ]]; then
  echo "usage: scripts/update-protocol.sh --check | <full commit id>" >&2
  exit 2
fi

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
git -C "$tmp" init -q
git -C "$tmp" config core.autocrlf false
git -C "$tmp" remote add origin "${OWNCORD_REPO:-https://github.com/J3vb/OwnCord}"
git -C "$tmp" fetch -q --depth 1 --filter=blob:none origin "$sha"
git -C "$tmp" checkout -q FETCH_HEAD -- protocol Server/permissions/permissions.go

epoch="$(sed -n 's/.*"protocol_epoch": *\([0-9]*\).*/\1/p' "$tmp/protocol/schema.json")"
want="$tmp/want"
mkdir -p "$want/schema" "$want/fixtures"
cp "$tmp/protocol/schema.json" "$want/schema/schema.json"
cp -R "$tmp/protocol/fixtures/epoch-$epoch" "$want/fixtures/epoch-$epoch"
cp "$tmp/protocol/fixtures/link-url-normalisation.json" "$want/fixtures/"
# `KickMembers = int64(0x40000)  // ...` becomes `"KickMembers": "0x40000"`.
bits="$(sed -nE 's/^\t([A-Z][A-Za-z]*) *= int64\((0x[0-9a-f]+)\).*/  "\1": "\2",/p' \
  "$tmp/Server/permissions/permissions.go")"
printf '{\n%s\n}\n' "${bits%,}" > "$want/schema/permissions.json"

if [ "${1:-}" = --check ]; then
  echo "$pinned" > "$want/schema/OWNCORD_COMMIT"
  if diff -r "$want/schema" "$proto/schema" && diff -r "$want/fixtures" "$proto/fixtures"; then
    echo "protocol copy matches $pinned"
    exit 0
  fi
  echo "the copy differs from $pinned; do not edit it by hand, run scripts/update-protocol.sh" >&2
  exit 1
fi

rm -rf "$proto/fixtures"
mkdir -p "$proto/fixtures"
cp -R "$want/fixtures/." "$proto/fixtures/"
cp "$want/schema/"*.json "$proto/schema/"
echo "$sha" > "$proto/schema/OWNCORD_COMMIT"
sed -i "s/$pinned/$sha/g" "$root/Cargo.toml"
echo "pinned $sha. Now run: cargo update -p owncord-parse, then review git diff frame by frame."
