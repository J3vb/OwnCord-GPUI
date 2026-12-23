#!/usr/bin/env bash
# Makes the Windows installer (D-364), on Linux, with NSIS from the system:
#
#   package.sh <folder with owncord-native.exe and third-party-notices.html> <folder for the result> [version]
set -euo pipefail

files=$(realpath "$1")
mkdir -p "$2"
out=$(realpath "$2")
here=$(cd "$(dirname "$0")" && pwd)
version=${3:-$(sed -n 's/^version = "\(.*\)"/\1/p' "$here/../../Cargo.toml" | head -1)}
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

cp "$files/owncord-native.exe" "$files/third-party-notices.html" "$work/"
cp "$here/../../LICENSE" "$work/LICENSE.txt"
makensis -V2 -WX "-DVERSION=$version" "-DAPP_DIR=$work" \
    "-DOUTFILE=$out/owncord-native-$version-x64-setup.exe" "$here/installer.nsi"
ls -l "$out"
