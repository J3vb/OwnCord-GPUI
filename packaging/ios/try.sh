#!/usr/bin/env bash
# Starts OwnCord.app in an iPhone simulator and fails unless it shows the
# sign-in screen, still runs half a minute later, and opens a link:
#
#   try.sh <OwnCord.app> <folder for the picture and the logs>
set -euo pipefail

app=$1
id=com.owncord.native
here=$(cd "$(dirname "$0")" && pwd)
mkdir -p "$2"
out=$(cd "$2" && pwd)

# The newest iPhone with a notch this Mac has.
phone=$(xcrun simctl list devices available | sed -n 's/^ *iPhone.* Pro (\([0-9A-F-]\{36\}\)).*/\1/p' | tail -1)
[ -n "$phone" ] || { echo "no iPhone simulator on this Mac" >&2; exit 1; }
xcrun simctl boot "$phone"
trap 'xcrun simctl shutdown "$phone" || true' EXIT
xcrun simctl bootstatus "$phone" -b
xcrun simctl install "$phone" "$app"
# iOS asks before a link opens an app; this is what it writes down for a yes.
xcrun simctl spawn "$phone" defaults write com.apple.launchservices.schemeapproval \
    'com.apple.CoreSimulator.CoreSimulatorBridge-->owncord-next' "$id"
launched=$(xcrun simctl launch "$phone" "$id")
echo "$launched"
pid=${launched##*: }
sleep 30
xcrun simctl io "$phone" screenshot "$out/screen.png"
# An invitation fills in the address of its server.
xcrun simctl openurl "$phone" 'owncord-next://invite/TRY?host=chat.example'
sleep 10
xcrun simctl io "$phone" screenshot "$out/link.png"

data=$(xcrun simctl get_app_container "$phone" "$id" data)
find "$data" -name '*.log*' -type f -exec cp {} "$out/" \;
for log in "$out"/*.log*; do
    [ -e "$log" ] || continue
    echo "::group::$(basename "$log")"
    cat "$log"
    echo "::endgroup::"
done
# An app in the simulator is a process of the Mac.
if ! kill -0 "$pid" 2>/dev/null; then
    echo "the app ended by itself" >&2
    find ~/Library/Logs/DiagnosticReports -name 'owncord-native*' -exec head -c 20000 {} \; >&2
    exit 1
fi
shows() { # <picture> <text>
    local texts
    texts=$(swift "$here/read-text.swift" "$1")
    echo "$texts"
    grep -qi "$2" <<<"$texts" || { echo "$(basename "$1") does not show '$2'" >&2; exit 1; }
}
shows "$out/screen.png" 'server address'
shows "$out/link.png" 'chat\.example'
