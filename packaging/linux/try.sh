#!/usr/bin/env bash
# Installs the .deb as a user would, starts it, removes it, then starts the
# AppImage. For a container that is thrown away:
#
#   try.sh <folder with the packages> <practice folder (D-366)> <release tool>
set -euo pipefail

out=$(realpath "$1") practice=$(realpath "$2") tool=$(realpath "$3")
export DEBIAN_FRONTEND=noninteractive
check() { # <what> <command...>
    local what=$1
    shift
    "$@" || { echo "FAILED: $what" >&2; exit 1; }
    echo "ok: $what"
}
opens() { # <program>: whether it shows a window and keeps running
    local home seen=
    home=$(mktemp -d)
    mkdir -m 700 "$home/run"
    HOME=$home XDG_RUNTIME_DIR=$home/run "$@" >"$home/log" 2>&1 &
    local app=$!
    for _ in $(seq 60); do
        sleep 1
        xdotool search --onlyvisible --name OwnCord >/dev/null 2>&1 && seen=1 && break
    done
    sleep 5
    if [ -z "$seen" ] || ! kill -0 "$app"; then
        cat "$home/log" >&2
        return 1
    fi
    # By its name: the AppImage's own process ends with the app it started.
    pkill -x owncord-native || true
    timeout 20 tail --pid="$app" -f /dev/null
}

apt-get update -qq
apt-get install -y -qq --no-install-recommends xvfb xdotool desktop-file-utils procps
check "the .deb installs" apt-get install -y -qq --no-install-recommends "$out"/*.deb
echo "installed: $(dpkg-query -W -f='${Installed-Size}' owncord-native | awk '{printf "%.1f", $1 / 1024}') MB"
# What a desktop has and the package recommends.
apt-get install -y -qq --no-install-recommends mesa-vulkan-drivers fonts-dejavu-core libwayland-client0
check "the menu entry is right" desktop-file-validate /usr/share/applications/com.owncord.native.desktop
update-desktop-database
check "it opens its own links" grep -q "owncord-next=.*com.owncord.native.desktop" /usr/share/applications/mimeinfo.cache

Xvfb :77 -screen 0 1280x800x24 >/dev/null 2>&1 &
export DISPLAY=:77
sleep 1
check "the installed app opens" opens owncord-native
check "it goes away" apt-get purge -y -qq owncord-native
check "nothing is left" test ! -e /usr/share/doc/owncord-native -a ! -e /usr/bin/owncord-native

chmod +x "$out"/*.AppImage
# A container has no FUSE, which a desktop has.
export APPIMAGE_EXTRACT_AND_RUN=1
check "the AppImage opens" opens "$out"/*.AppImage

# An old AppImage finds the signed offer and is replaced; then the way back.
image=$(mktemp -d)/OwnCord.AppImage
cp "$out"/*.AppImage "$image"
echo "an older one" >>"$image"
cp "$image" "$image.before"
check "the updater takes the offer" "$tool" rehearse "$practice/channel" \
    --key "$(cat "$practice/key.txt")" --from 0.0.1 --appimage "$image"
check "the new one is in its place" cmp "$image" "$out"/*.AppImage
check "it can be started" test -x "$image"
check "it opens" opens "$image"
check "the old one is kept" cmp "$image.old" "$image.before"
mv "$image.old" "$image"
check "the old one opens again" opens "$image"
