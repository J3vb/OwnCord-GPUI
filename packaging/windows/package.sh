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
# The program itself says what it is built for, so no name can be wrong.
pe=$(od -An -tu4 -j60 -N4 "$files/owncord-native.exe" | tr -d ' ')
case $(od -An -tx2 -j$((pe + 4)) -N2 "$files/owncord-native.exe" | tr -d ' ') in
    8664) arch=x64 ;;
    aa64) arch=arm64 ;;
    *) echo "owncord-native.exe is not for a system we know" >&2 && exit 1 ;;
esac
setup=$out/owncord-native-$version-$arch-setup.exe
[ ! -e "$setup" ] || { echo "$setup is there already" >&2 && exit 1; }
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

cp "$files/owncord-native.exe" "$files/third-party-notices.html" "$work/"
cp "$here/../../LICENSE" "$work/LICENSE.txt"
makensis -V2 -WX "-DVERSION=$version" "-DARCH=$arch" "-DAPP_DIR=$work" \
    "-DOUTFILE=$setup" "$here/installer.nsi"
ls -l "$out"
