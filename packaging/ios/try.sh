#!/usr/bin/env bash
# Starts OwnCord.app in an iPhone simulator and fails unless it shows the
# sign-in screen and still runs half a minute later:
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
launched=$(xcrun simctl launch "$phone" "$id")
echo "$launched"
pid=${launched##*: }
sleep 30
xcrun simctl io "$phone" screenshot "$out/screen.png"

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
texts=$(swift "$here/read-text.swift" "$out/screen.png")
echo "$texts"
grep -qi 'server address' <<<"$texts" || { echo "no sign-in screen" >&2; exit 1; }
