#!/usr/bin/env bash
# Linux build prerequisites for livekit =0.13.0 (webrtc-sys 0.4.0):
# clang >= 21 and the prebuilt libwebrtc webrtc-a6e4448, verified by SHA-256.
# Writes CC, CXX and LK_CUSTOM_WEBRTC to $GITHUB_ENV, or prints exports.
# The apt.llvm.org steps follow Client/scripts/linux-webrtc-toolchain.sh in
# J3vb/OwnCord (AGPL-3.0); the libwebrtc tag and digest are this probe's own.
set -euo pipefail
exec 3>&1 1>&2

WEBRTC_TAG="webrtc-a6e4448"   # webrtc-sys-build 0.3.22 WEBRTC_TAG
WEBRTC_SHA256="f132b5744dc5b3d0a4a5cf5e06b8331a0a71fc955e73901cacb9f0ca027031fa"
LLVM_KEY_FPR="6084F3CF814B57C1CF12EFD515CF4D18AF4F7421"  # gitleaks:allow public LLVM signing-key fingerprint (G-052)
CACHE="${PROBE_WEBRTC_CACHE:-$HOME/.cache/probe-linux-webrtc}"
mkdir -p "$CACHE"

major() { local v; v="$("$1" -dumpversion 2>/dev/null)" || return 0; echo "${v%%.*}"; }
CC_BIN=""; CXX_BIN=""
for s in -21 ""; do
  cxx="$(command -v "clang++$s" || true)"
  if [ -n "$cxx" ] && [ "$(major "$cxx")" -ge 21 ] 2>/dev/null; then
    CC_BIN="$(command -v "clang$s")"; CXX_BIN="$cxx"; break
  fi
done
if [ -z "$CXX_BIN" ]; then
  codename="$(. /etc/os-release && echo "$VERSION_CODENAME")"
  key="$CACHE/llvm.key"
  curl -sSfL --retry 3 -o "$key" https://apt.llvm.org/llvm-snapshot.gpg.key
  home="$(mktemp -d)"
  fpr="$(GNUPGHOME="$home" gpg --batch --show-keys --with-colons "$key" | awk -F: '$1=="pub"{p=1;next} $1=="fpr"&&p{print $10;p=0}')"
  rm -rf "$home"
  [ "$fpr" = "$LLVM_KEY_FPR" ] || { echo "apt.llvm.org key mismatch: $fpr" >&2; exit 1; }
  sudo install -m 0644 -D "$key" /etc/apt/keyrings/llvm-snapshot.asc
  echo "deb [signed-by=/etc/apt/keyrings/llvm-snapshot.asc] https://apt.llvm.org/$codename/ llvm-toolchain-$codename-21 main" \
    | sudo tee /etc/apt/sources.list.d/llvm-21.list >/dev/null
  sudo apt-get update -qq
  sudo apt-get install -y -qq clang-21
  CC_BIN=/usr/bin/clang-21; CXX_BIN=/usr/bin/clang++-21
fi
"$CXX_BIN" --version | head -1

DIR="$CACHE/linux-x64-release"
if [ ! -f "$DIR/lib/libwebrtc.a" ]; then
  zip="$CACHE/webrtc.zip"
  curl -sSfL --retry 3 -o "$zip" "https://github.com/livekit/rust-sdks/releases/download/$WEBRTC_TAG/webrtc-linux-x64-release.zip"
  echo "$WEBRTC_SHA256  $zip" | sha256sum -c -
  rm -rf "$DIR"; unzip -q "$zip" -d "$CACHE"; rm -f "$zip"
fi

if [ -n "${GITHUB_ENV:-}" ]; then
  printf 'CC=%s\nCXX=%s\nLK_CUSTOM_WEBRTC=%s\n' "$CC_BIN" "$CXX_BIN" "$DIR" >> "$GITHUB_ENV"
else
  printf 'export CC=%s\nexport CXX=%s\nexport LK_CUSTOM_WEBRTC=%s\n' "$CC_BIN" "$CXX_BIN" "$DIR" >&3
fi
