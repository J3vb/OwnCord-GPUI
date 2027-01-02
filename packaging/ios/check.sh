#!/usr/bin/env bash
# Fails unless a folder holds the .ipa of one version and nothing else, with
# all that belongs in it. Runs on Linux:
#
#   check.sh <version> <folder>
set -euo pipefail

version=$1 folder=$2
name=OwnCord-$version-unsigned.ipa
if [ "$(ls -A "$folder")" != "$name" ]; then
    echo "$folder should hold $name alone:" >&2
    ls -lA "$folder" >&2
    exit 1
fi
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
unzip -q "$folder/$name" -d "$work"
app=$work/Payload/OwnCord.app
for file in owncord-native Info.plist PkgInfo LICENSE third-party-notices.html AppIcon60x60@2x.png; do
    [ -s "$app/$file" ] || { echo "$name has no $file" >&2; exit 1; }
done
python3 -I - "$app" "$version" <<'PY'
import pathlib
import plistlib
import sys

app, version = pathlib.Path(sys.argv[1]), sys.argv[2]
info = plistlib.loads((app / "Info.plist").read_bytes())
found = (info["CFBundleShortVersionString"], info["CFBundleSupportedPlatforms"])
if found != (version, ["iPhoneOS"]):
    sys.exit(f"Info.plist says {found}")
# Mach-O, 64 bits, arm64.
if (app / "owncord-native").read_bytes()[:8].hex() != "cffaedfe0c000001":
    sys.exit("owncord-native is not a program for an iPhone")
PY
echo "$name is complete"
