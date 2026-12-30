#!/usr/bin/env bash
# Prepares an update to practise with (D-366): signs the packages and an offer
# of them as a release does, with a key that is made here and thrown away, and
# makes older installers to start from.
#
#   practice.sh <packages> <folder with a program folder per installer> <release tool> <folder for the result>
set -euo pipefail

mkdir -p "$4"
packages=$(realpath "$1") programs=$(realpath "$2") tool=$(realpath "$3") out=$(realpath "$4")
here=$(cd "$(dirname "$0")" && pwd)
version=$(sed -n 's/^version = "\(.*\)"/\1/p' "$here/../../Cargo.toml" | head -1)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

mkdir "$out/channel"
cp "$packages"/* "$out/channel/"
for program in "$programs"/*/; do
    "$here/../windows/package.sh" "$program" "$out/old" 0.0.1
done

export OWNCORD_SIGNING_PASSWORD="only for practice"
printf '%s\n%s\n' "$OWNCORD_SIGNING_PASSWORD" "$OWNCORD_SIGNING_PASSWORD" |
    minisign -G -p "$work/key.pub" -s "$work/key" >/dev/null
OWNCORD_SIGNING_KEY=$(cat "$work/key")
export OWNCORD_SIGNING_KEY
key=$(sed -n 2p "$work/key.pub")
echo "$key" >"$out/key.txt"

# The steps of release.yml and offer-update.yml, one by one.
said=$("$tool" has-key 2>&1) || [[ "$said" == *"no release key yet"* ]] ||
    { echo "FAILED: has-key says: $said" >&2; exit 1; }
"$here/sign.sh" package "$version" "$out/channel"
"$tool" check-packages "$out/channel" --version "$version" --key "$key"
"$tool" announce "$out/channel" --version "$version" --changelog "$here/../../CHANGELOG.md"
"$here/sign.sh" manifest "$version" "$out/channel"
"$tool" check-channel "$out/channel" --key "$key"

refused() { # <what> <version> <jq change>
    jq "$3" "$out/channel/update-manifest.json" >"$work/update-manifest.json"
    if "$here/sign.sh" manifest "$2" "$work" >/dev/null 2>&1; then
        echo "FAILED: signed $1" >&2
        exit 1
    fi
    echo "ok: refuses $1"
}
refused "an offer of another version" 0.0.1 .
refused "a number of next week" "$version" '.sequence += 604800'
refused "an offer without an end" "$version" '.expires = "2999-01-01T00:00:00Z"'
