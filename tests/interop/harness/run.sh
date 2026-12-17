#!/usr/bin/env bash
# Run the voice interop (the real OwnCord-GPUI client stack <-> the current web
# client) against a local OwnCord server and LiveKit SFU, using OwnCord's own
# fullstack Playwright fixtures. Linux and Windows (Git Bash).
#
#   tests/interop/harness/run.sh <owncord-checkout> <interop-peer-binary> [playwright args]
#
# The OwnCord checkout (at the commit in crates/owncord-proto/schema/OWNCORD_COMMIT)
# needs Go (go.mod's toolchain) and Node; this script runs `npm ci` when
# node_modules is missing, builds the server, installs the pinned
# livekit-server and copies the spec and config in.
# OWNCORD_INTEROP_CHROMIUM: use this browser binary instead of Playwright's own.
set -euo pipefail

owncord="$(cd "$1" && pwd)"
peer="$(cd "$(dirname "$2")" && pwd)/$(basename "$2")"
here="$(cd "$(dirname "$0")" && pwd)"
if command -v cygpath >/dev/null 2>&1; then peer="$(cygpath -w "$peer")"; fi

cd "$owncord/Client"
[ -d node_modules ] || npm ci
mkdir -p tests/e2e/interop
cp "$here/interop.spec.ts" tests/e2e/interop/
cp "$here/playwright.config.interop.ts" tests/e2e/config/
node tests/e2e/scripts/install-livekit.mjs
node tests/e2e/scripts/build-server.mjs
npm run build
if [ -z "${OWNCORD_INTEROP_CHROMIUM:-}" ]; then
  deps=""
  if [ -n "${CI:-}" ] && [ "$(uname -s)" = Linux ]; then deps="--with-deps"; fi
  npx playwright install $deps chromium
fi

livekit=tests/e2e/.bin/livekit-server
case "$(uname -s)" in MINGW* | MSYS* | CYGWIN*) livekit="$livekit.exe" ;; esac

OWNCORD_E2E_LIVEKIT_BINARY="$livekit" \
OWNCORD_INTEROP_PEER="$peer" \
  npx playwright test --config tests/e2e/config/playwright.config.interop.ts "${@:3}"
