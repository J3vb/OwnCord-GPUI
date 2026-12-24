#!/usr/bin/env bash
# Real-server scenarios (docs/architecture/12-testing.md section 12, integration row).
#
#   scripts/realserver.sh build          # server + livekit-server, cached
#   scripts/realserver.sh test [args]    # build if needed, run the suite
#
# Builds the OwnCord server at the commit pinned in
# crates/owncord-proto/schema/OWNCORD_COMMIT (the same commit the protocol
# types come from) with `go build`, as its Dockerfile does, and installs the
# livekit-server version and SHA-256 that the server's Dockerfile pins at
# that commit. The scenarios in crates/owncord-realserver-tests start their
# own server (and livekit-server, for voice) per test from these binaries.
#
# Needs git, Go (go.mod's toolchain; GOTOOLCHAIN=auto fetches it), curl,
# sha256sum and tar. Linux x86-64 only.
#
# Environment:
#   OWNCORD_REALSERVER_DIR  where the binaries go (default target/realserver)
#   OWNCORD_SRC             an OwnCord checkout to take the source from
#                           instead of fetching the commit from GitHub
#   OWNCORD_REALSERVER_LOGS set to print every server log, not only on failure
#   OWNCORD_REALSERVER_COMMIT  build this J3vb/OwnCord commit instead of the
#                           pinned one (the nightly drift run against `dev`)
set -euo pipefail

repo="$(cd "$(dirname "$0")/.." && pwd)"
commit="${OWNCORD_REALSERVER_COMMIT:-$(tr -d '[:space:]' < "$repo/crates/owncord-proto/schema/OWNCORD_COMMIT")}"
if ! [[ "$commit" =~ ^[0-9a-f]{40}$ ]]; then
  echo "not a commit id: $commit" >&2
  exit 1
fi
out="${OWNCORD_REALSERVER_DIR:-$repo/target/realserver}/$commit"
server_bin="$out/chatserver"
livekit_bin="$out/livekit-server"

build() {
  if [ -x "$server_bin" ] && [ -x "$livekit_bin" ]; then
    echo "realserver: using the cached build in $out"
    return
  fi
  work="$(mktemp -d)"
  trap 'rm -rf "$work"' EXIT
  mkdir -p "$out"

  # Source at the pinned commit.
  if [ -n "${OWNCORD_SRC:-}" ]; then
    git -C "$OWNCORD_SRC" archive "$commit" Server | tar -x -C "$work"
  else
    git -C "$work" init -q
    git -C "$work" fetch -q --depth 1 https://github.com/J3vb/OwnCord "$commit"
    git -C "$work" archive FETCH_HEAD Server | tar -x -C "$work"
  fi

  # The server, built as its Dockerfile builds it (pure Go, no cgo).
  echo "realserver: building the server at $commit"
  (cd "$work/Server" && CGO_ENABLED=0 go build -trimpath -o "$server_bin.tmp" .)
  mv "$server_bin.tmp" "$server_bin"

  # livekit-server: the version and digest the server's Dockerfile pins.
  local version sha file
  version="$(sed -n 's/^ARG LIVEKIT_VERSION=//p' "$work/Server/Dockerfile")"
  sha="$(sed -n 's/^ARG LIVEKIT_SHA256_AMD64=//p' "$work/Server/Dockerfile")"
  if [ -z "$version" ] || [ -z "$sha" ]; then
    echo "realserver: no pinned LiveKit in the server's Dockerfile" >&2
    exit 1
  fi
  file="livekit_${version}_linux_amd64.tar.gz"
  echo "realserver: installing livekit-server $version"
  curl -fsSL -o "$work/$file" \
    "https://github.com/livekit/livekit/releases/download/v${version}/${file}"
  echo "${sha}  $work/$file" | sha256sum -c - >/dev/null
  tar -xzf "$work/$file" -C "$work" livekit-server
  mv "$work/livekit-server" "$livekit_bin"
  echo "realserver: built in $out"
}

case "${1:-}" in
  build)
    build
    ;;
  test)
    shift
    build
    cd "$repo"
    OWNCORD_SERVER_BIN="$server_bin" OWNCORD_LIVEKIT_BIN="$livekit_bin" \
      cargo test --locked -p owncord-realserver-tests --test realserver -- --ignored "$@"
    ;;
  *)
    echo "usage: scripts/realserver.sh build | test [cargo test args]" >&2
    exit 2
    ;;
esac
