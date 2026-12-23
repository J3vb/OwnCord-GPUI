#!/usr/bin/env bash
# Signs a release with minisign (D-366):
#
#   sign.sh package  <version> <folder with the packages>
#   sign.sh manifest <version> <folder with update-manifest.json>
#
# The app reads the comment of a signature to know what was signed, so this
# script writes it from what it finds itself and takes none from outside.
# The secret key comes from OWNCORD_SIGNING_KEY (the whole file), its password
# from OWNCORD_SIGNING_PASSWORD; neither gets into a log. Runs nothing that was
# built from this repository.
set -euo pipefail

kind=$1 version=$2
cd "$3"
refuse() {
    echo "Not signed: $1" >&2
    exit 1
}
[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || refuse "$version is no version"
: "${OWNCORD_SIGNING_KEY:?}" "${OWNCORD_SIGNING_PASSWORD?}"
umask 077
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
printf '%s\n' "$OWNCORD_SIGNING_KEY" >"$work/key"

sign() { # <file> <comment>
    if [ ! -f "$1" ] || [ -L "$1" ]; then
        refuse "$1 is missing"
    fi
    sha256sum "$1"
    minisign -S -s "$work/key" -m "$1" -x "$1.minisig" -t "$2" \
        -c "OwnCord (Native) release" <<<"$OWNCORD_SIGNING_PASSWORD" >/dev/null
    chmod 644 "$1.minisig"
    echo "signed: $2"
}

case $kind in
    package)
        package="owncord-native package version=$version target="
        sign "owncord-native-$version-x64-setup.exe" "${package}windows-x86_64-nsis"
        sign "owncord-native-$version-arm64-setup.exe" "${package}windows-aarch64-nsis"
        sign "owncord-native-$version-x86_64.AppImage" "${package}linux-x86_64-appimage"
        sign "owncord-native_${version}_amd64.deb" "${package}linux-x86_64-deb"
        ;;
    manifest)
        file=update-manifest.json
        IFS=' ' read -r channel named sequence expires < <(
            jq -r '"\(.channel) \(.version) \(.sequence) \(.expires)"' "$file"
        )
        [ "$channel" = stable ] || refuse "the channel is $channel"
        [ "$named" = "$version" ] || refuse "it offers $named"
        # Apps take no lower number and no earlier end than they have seen,
        # so a wrong one here could not be taken back.
        [[ "$sequence" =~ ^[0-9]{10}$ ]] || refuse "its number is $sequence"
        [[ "$expires" =~ ^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9:]{8}Z$ ]] || refuse "it ends at $expires"
        now=$(date +%s) ends=$(date -d "$expires" +%s)
        ((sequence <= now + 600 && sequence > now - 7 * 86400)) || refuse "its number is $sequence"
        ((ends > now && ends <= now + 370 * 86400)) || refuse "it ends at $expires"
        jq . "$file"
        sign "$file" "owncord-native manifest channel=stable version=$version sequence=$sequence expires=$expires"
        ;;
    *) refuse "what is a $kind?" ;;
esac
