#!/usr/bin/env bash
# Checks every patched crate under patches/ against its upstream release:
# downloads the .crate from crates.io, checks its SHA-256 against
# patches/patches.toml, applies patches/<dir>.patch and compares the result
# with the vendored tree. With --write, regenerates the .patch files from the
# vendored trees instead (run after changing a patched crate).
#
# Usage: patches/verify.sh [--write]
set -euo pipefail

ROOT="$(cd "$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")/.." && pwd)"
PATCHES="$ROOT/patches"
WRITE=0
[ "${1:-}" = --write ] && WRITE=1

WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT

# Files cargo adds when it unpacks a .crate; the vendored trees leave them out.
strip_cargo_files() {
  rm -f "$1/.cargo-ok" "$1/.cargo_vcs_info.json" "$1/Cargo.lock"
}

status=0
rows=0
# patches.toml rows: name = "...", version = "...", sha256 = "...", and for some
# omit = ["...", ...] on one line: what the vendored tree leaves out.
while IFS=$'\t' read -r name version sha omit; do
  rows=$((rows + 1))
  if [ -z "$name" ] || [ -z "$version" ] || [ -z "$sha" ]; then
    echo "patches.toml: a [[crate]] lacks name, version or sha256" >&2
    status=1
    continue
  fi
  dir="$name-$version"
  crate="$WORK/$dir.crate"
  curl --proto '=https' --tlsv1.2 -sSfL --retry 3 \
    "https://static.crates.io/crates/$name/$name-$version.crate" -o "$crate"
  got="$(sha256sum "$crate" | cut -d' ' -f1)"
  if [ "$got" != "$sha" ]; then
    echo "$dir: crate SHA-256 is $got, patches.toml says $sha" >&2
    status=1
    continue
  fi
  mkdir -p "$WORK/a" "$WORK/b"
  tar -xzf "$crate" -C "$WORK/a"
  strip_cargo_files "$WORK/a/$dir"
  for path in $omit; do
    if [ ! -e "$WORK/a/$dir/$path" ]; then
      echo "$dir: upstream has no $path to omit" >&2
      status=1
    fi
    rm -rf "${WORK:?}/a/$dir/$path"
  done
  if [ "$WRITE" = 1 ]; then
    cp -R "$PATCHES/$dir" "$WORK/b/$dir"
    # Paths a/<dir>/... and b/<dir>/..., no timestamps.
    rc=0
    (cd "$WORK" && diff -ruN "a/$dir" "b/$dir") > "$WORK/$dir.raw" || rc=$?
    if [ "$rc" -gt 1 ]; then echo "$dir: diff failed" >&2; exit 2; fi
    sed -E 's#^((---|\+\+\+) [^\t]*)\t.*#\1#' "$WORK/$dir.raw" > "$PATCHES/$dir.patch"
    echo "$dir: wrote patches/$dir.patch"
    continue
  fi
  (cd "$WORK/a/$dir" && patch -p2 -E --quiet --no-backup-if-mismatch < "$PATCHES/$dir.patch")
  if ! diff -r "$WORK/a/$dir" "$PATCHES/$dir" > "$WORK/$dir.diff"; then
    echo "$dir: the vendored tree is not upstream + $dir.patch:" >&2
    head -n 40 "$WORK/$dir.diff" >&2
    status=1
  else
    echo "$dir: ok"
  fi
done < <(awk '
  /^\[\[crate\]\]/ { if (n) print n "\t" v "\t" s "\t" o; n = v = s = o = "" }
  /^name *=/ { sub(/^name *= */, ""); gsub(/"/, ""); n = $0 }
  /^version *=/ { sub(/^version *= */, ""); gsub(/"/, ""); v = $0 }
  /^sha256 *=/ { sub(/^sha256 *= */, ""); gsub(/"/, ""); s = $0 }
  /^omit *=/ { sub(/^omit *= */, ""); gsub(/["\[\],]/, ""); o = $0 }
  END { if (n) print n "\t" v "\t" s "\t" o }
' "$PATCHES/patches.toml")
entries="$(grep -c '^\[\[crate\]\]' "$PATCHES/patches.toml" || true)"
if [ "$rows" = 0 ] || [ "$rows" != "$entries" ]; then
  echo "patches.toml: read $rows crate(s) of $entries" >&2
  status=1
fi
exit "$status"
