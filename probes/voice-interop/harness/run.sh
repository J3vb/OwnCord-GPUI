#!/usr/bin/env bash
# Run the E2EE voice interop (current web client <-> livekit 0.13 probe) on
# Linux against a local OwnCord server and LiveKit SFU, using OwnCord's own
# fullstack Playwright fixtures.
#
#   probes/voice-interop/harness/run.sh <owncord-checkout> <probe-binary>
#
# The OwnCord checkout needs Go (go.mod's toolchain) and Node; this script runs
# `npm ci` when node_modules is missing, builds the server and the web bundle,
# installs the pinned livekit-server and copies the spec and config in.
# OWNCORD_PROBE_CHROMIUM: use this browser binary instead of Playwright's own.
set -euo pipefail

owncord="$(cd "$1" && pwd)"
probe="$(cd "$(dirname "$2")" && pwd)/$(basename "$2")"
here="$(cd "$(dirname "$0")" && pwd)"

cd "$owncord/Client"
[ -d node_modules ] || npm ci
mkdir -p tests/e2e/gpui-probe
cp "$here/gpui-probe.spec.ts" tests/e2e/gpui-probe/
cp "$here/playwright.config.gpui-probe.ts" tests/e2e/config/
node tests/e2e/scripts/install-livekit.mjs
node tests/e2e/scripts/build-server.mjs
npm run build
if [ -z "${OWNCORD_PROBE_CHROMIUM:-}" ]; then npx playwright install ${CI:+--with-deps} chromium; fi

OWNCORD_E2E_LIVEKIT_BINARY=tests/e2e/.bin/livekit-server \
OWNCORD_GPUI_PROBE="$probe" \
  npx playwright test --config tests/e2e/config/playwright.config.gpui-probe.ts "${@:3}"
