#!/usr/bin/env bash
# Makes the .deb and the AppImage (D-364).
#
#   package.sh <version> <binary> <third-party-notices.html> <folder for the result>
#
# Run it on the oldest Linux we support (Ubuntu 22.04): the .deb names the
# library versions found here. Needs dpkg-dev, squashfs-tools and curl.
set -euo pipefail

version=$1 binary=$(realpath "$2") notices=$(realpath "$3")
mkdir -p "$4"
out=$(realpath "$4")
here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../.." && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
umask 022
# The same input gives the same packages.
export SOURCE_DATE_EPOCH=${SOURCE_DATE_EPOCH:-$(git -C "$repo" log -1 --format=%ct)}

# The program that starts an AppImage, put in front of its file system.
runtime_url=https://github.com/AppImage/type2-runtime/releases/download/20251108/runtime-x86_64
runtime_sha256=2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d

tree() { # <folder>: what both packages have
    install -Dm755 "$binary" "$1/usr/bin/owncord-native"
    install -Dm644 "$here/com.owncord.native.desktop" \
        "$1/usr/share/applications/com.owncord.native.desktop"
    for size in 32 128 256; do
        install -Dm644 "$here/icons/$size.png" \
            "$1/usr/share/icons/hicolor/${size}x$size/apps/com.owncord.native.png"
    done
    install -Dm644 "$notices" "$1/usr/share/doc/owncord-native/third-party-notices.html"
    install -Dm644 "$repo/LICENSE" "$1/usr/share/doc/owncord-native/copyright"
}

deb=$work/deb
tree "$deb"
mkdir -p "$deb/DEBIAN" "$work/debian"
# dpkg-shlibdeps reads the package names of the linked libraries from here.
printf 'Source: owncord-native\n\nPackage: owncord-native\nArchitecture: amd64\n' >"$work/debian/control"
linked=$(cd "$work" && dpkg-shlibdeps -O "$binary" 2>/dev/null | sed -n 's/^shlibs:Depends=//p')
cat >"$deb/DEBIAN/control" <<CONTROL
Package: owncord-native
Version: $version
Architecture: amd64
Maintainer: J3vb <192430104+J3vb@users.noreply.github.com>
Installed-Size: $(du -k -s --apparent-size "$deb/usr" | cut -f1)
Depends: $linked, libvulkan1, libfontconfig1, xdg-utils
Recommends: mesa-vulkan-drivers | vulkan-icd, libwayland-client0, gstreamer1.0-plugins-base, gstreamer1.0-plugins-good, gstreamer1.0-pipewire, xdg-desktop-portal, gnome-keyring | org.freedesktop.secrets
Section: net
Priority: optional
Homepage: https://github.com/J3vb/OwnCord-GPUI
Description: Desktop app for OwnCord, chat on your own server
 Text channels, direct messages, voice and video on a self-hosted OwnCord
 server.
CONTROL
(cd "$deb" && find usr -type f -print0 | sort -z | xargs -0 md5sum >DEBIAN/md5sums)
dpkg-deb --root-owner-group -Zxz --build "$deb" "$out/owncord-native_${version}_amd64.deb"

app=$work/app
tree "$app"
install -m755 "$here/AppRun" "$app/AppRun"
cp "$here/com.owncord.native.desktop" "$app/"
cp "$here/icons/256.png" "$app/com.owncord.native.png"
ln -s com.owncord.native.png "$app/.DirIcon"
curl -sSfL --proto '=https' --retry 3 -o "$work/runtime" "$runtime_url"
echo "$runtime_sha256  $work/runtime" | sha256sum --check --quiet
# mksquashfs takes its times from SOURCE_DATE_EPOCH.
mksquashfs "$app" "$work/fs" -root-owned -noappend -comp zstd -quiet -no-progress
image=$out/owncord-native-$version-x86_64.AppImage
cat "$work/runtime" "$work/fs" >"$image"
chmod 755 "$image"
ls -l "$out"
