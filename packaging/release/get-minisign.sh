#!/usr/bin/env bash
# Installs minisign on a Linux build machine, from its own release and checked
# against the hash below: the one of Ubuntu 24.04 is 0.11, which cannot use our
# key (D-593).
set -euo pipefail

version=2.0.1
sha256=a6e6f0eb5affcd13b730fcd04acc0537c9260ef03eee0b510af2c35255c4273d
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

curl -sSfL --retry 3 -o "$work/minisign.tar.gz" \
    "https://github.com/jedisct1/minisign/releases/download/$version/minisign-$version-linux.tar.gz"
echo "$sha256  $work/minisign.tar.gz" | sha256sum --check --quiet
program="minisign-linux/$(uname -m)/minisign"
tar -xzf "$work/minisign.tar.gz" -C "$work" --warning=no-unknown-keyword "$program"
sudo install "$work/$program" /usr/local/bin/minisign
minisign -v
