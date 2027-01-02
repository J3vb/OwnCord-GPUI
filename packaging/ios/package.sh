#!/usr/bin/env bash
# Makes OwnCord.app and, for a phone, the .ipa around it (D-716).
#
#   package.sh device|simulator <version> <binary> <notices.html> <folder for the result>
#
# The .ipa is not signed: whoever installs it signs it with their own Apple
# account, which the usual sideloading programs do. Run it on a Mac.
set -euo pipefail

kind=$1 version=$2 binary=$3 notices=$4
mkdir -p "$5"
out=$(cd "$5" && pwd)
here=$(cd "$(dirname "$0")" && pwd)
case "$kind" in
    device) platform=iPhoneOS ;;
    simulator) platform=iPhoneSimulator ;;
    *) echo "device or simulator, not $kind" >&2; exit 1 ;;
esac
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

app=$work/Payload/OwnCord.app
mkdir -p "$app"
install -m 755 "$binary" "$app/owncord-native"
strip -Sx "$app/owncord-native"
install -m 644 "$here"/icons/*.png "$here/../../LICENSE" "$app/"
# The app looks for them beside its program.
install -m 644 "$notices" "$app/third-party-notices.html"
sed "s/>VERSION</>$version</; s/>PLATFORM</>$platform</" "$here/Info.plist" >"$app/Info.plist"
plutil -lint "$app/Info.plist"
plutil -convert binary1 "$app/Info.plist"
printf 'APPL????' >"$app/PkgInfo"

if [ "$kind" = simulator ]; then
    codesign --force --sign - --timestamp=none "$app"
    rm -rf "$out/OwnCord.app"
    cp -R "$app" "$out/OwnCord.app"
else
    # The linker's own signature: a sideloading program puts a real one there.
    codesign --remove-signature "$app/owncord-native"
    ipa=$out/OwnCord-$version-unsigned.ipa
    rm -f "$ipa"
    (cd "$work" && zip -qry -9 "$ipa" Payload)
fi
ls -la "$out"
