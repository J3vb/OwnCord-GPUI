#!/usr/bin/env bash
# Build prerequisites for livekit =0.13.0 (webrtc-sys 0.4.0, G-026, G-059):
# the prebuilt libwebrtc webrtc-a6e4448, verified by SHA-256 (G-024), and on
# Linux clang >= 21. Writes LK_CUSTOM_WEBRTC (on Linux also CC and CXX) to
# $GITHUB_ENV, or prints exports to eval. Where apt.llvm.org is unreachable,
# set CC and CXX to a clang 21 first (G-209). On Windows run it from Git Bash.
# On a Mac it fetches the one for the iPhone, or for its simulator with
# OWNCORD_IOS=simulator.
# The apt.llvm.org steps follow Client/scripts/linux-webrtc-toolchain.sh in
# J3vb/OwnCord (AGPL-3.0).
set -euo pipefail
exec 3>&1 1>&2

WEBRTC_TAG="webrtc-a6e4448"   # webrtc-sys-build 0.3.22 WEBRTC_TAG
WEBRTC_SHA256_LINUX="f132b5744dc5b3d0a4a5cf5e06b8331a0a71fc955e73901cacb9f0ca027031fa"
WEBRTC_SHA256_WINDOWS="464c2aff2ff84f78e08c205a21cff82ef093a2532cf0bd800bb34347a0f0360c"
WEBRTC_SHA256_WINDOWS_ARM="c261d5a05b6f9ae0daca9dcfd2e55cf64ea34a013f452c14f923c71c9120c030"
WEBRTC_SHA256_IOS="bbfc180fa6eca3727ce69caec88a40835ef1871cab92f472e0e1b94f112c9aa8"
WEBRTC_SHA256_IOS_SIMULATOR="90416e5cccab74305f947eba02351a1c50f44dc787be774f6cf8ebd46b6aa30f"
LLVM_KEY_FPR="6084F3CF814B57C1CF12EFD515CF4D18AF4F7421"  # gitleaks:allow public LLVM signing-key fingerprint (G-052)
CACHE="${OWNCORD_WEBRTC_CACHE:-$HOME/.cache/owncord-linux-webrtc}"
mkdir -p "$CACHE"
# macOS has no sha256sum of its own.
command -v sha256sum >/dev/null || sha256sum() { shasum -a 256 "$@"; }

# The archive is kept and checked against the pinned digest on every run; the
# tree the build uses is unpacked from it afresh each time. Sets DIR.
fetch_webrtc() {
  local platform="$1" digest="$2"
  local zip="$CACHE/webrtc-$WEBRTC_TAG-$platform.zip" out="$CACHE/unpacked"
  if ! echo "$digest  $zip" | sha256sum -c - >/dev/null 2>&1; then
    rm -f "$zip"
    curl -sSfL --retry 3 -o "$zip" "https://github.com/livekit/rust-sdks/releases/download/$WEBRTC_TAG/webrtc-$platform-release.zip"
    echo "$digest  $zip" | sha256sum -c -
  fi
  rm -rf "$out"; mkdir -p "$out"
  # Git Bash on the Windows runners has 7-Zip and no unzip.
  if command -v unzip >/dev/null; then
    unzip -q "$zip" -d "$out"
  else
    7z x -y -bso0 -bsp0 "-o$(cygpath -w "$out")" "$(cygpath -w "$zip")"
  fi
  DIR="$out/$platform-release"
}

# Prints NAME=value lines to $GITHUB_ENV, or exports on the script's stdout.
emit() {
  local line
  for line in "$@"; do
    if [ -n "${GITHUB_ENV:-}" ]; then
      printf '%s\n' "$line" >> "$GITHUB_ENV"
    else
      printf 'export %s\n' "$line" >&3
    fi
  done
}

case "$(uname -s)" in
  MINGW* | MSYS*)
    # What Rust builds for: this shell may be an x64 one on an ARM machine.
    rust="$(rustc -vV)"
    case "$rust" in
      *"host: aarch64-"*) fetch_webrtc win-arm64 "$WEBRTC_SHA256_WINDOWS_ARM" ;;
      *) fetch_webrtc win-x64 "$WEBRTC_SHA256_WINDOWS" ;;
    esac
    emit "LK_CUSTOM_WEBRTC=$(cygpath -m "$DIR")"
    exit 0
    ;;
  Darwin)
    case "${OWNCORD_IOS:-device}" in
      device) fetch_webrtc ios-device-arm64 "$WEBRTC_SHA256_IOS" ;;
      simulator) fetch_webrtc ios-simulator-arm64 "$WEBRTC_SHA256_IOS_SIMULATOR" ;;
      *) echo "OWNCORD_IOS is device or simulator, not $OWNCORD_IOS" >&2; exit 1 ;;
    esac
    emit "LK_CUSTOM_WEBRTC=$DIR"
    exit 0
    ;;
esac

major() { local v; v="$("$1" -dumpversion 2>/dev/null)" || return 0; echo "${v%%.*}"; }
CC_BIN=""; CXX_BIN=""
if [ -n "${CXX:-}" ] && [ "$(major "$CXX")" -ge 21 ] 2>/dev/null; then
  CC_BIN="${CC:-${CXX%++}}"; CXX_BIN="$CXX"
fi
for s in -21 ""; do
  [ -n "$CXX_BIN" ] && break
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
  GNUPGHOME="$home" gpg --batch --quiet --import "$key"
  listing="$(GNUPGHOME="$home" gpg --batch --with-colons --list-keys "$LLVM_KEY_FPR" || true)"
  grep -q "^fpr:.*:$LLVM_KEY_FPR:" <<< "$listing" \
    || { echo "apt.llvm.org key $LLVM_KEY_FPR not found" >&2; rm -rf "$home"; exit 1; }
  # Trust only the verified key, not every key the downloaded file may hold.
  GNUPGHOME="$home" gpg --batch --export "$LLVM_KEY_FPR" > "$CACHE/llvm-snapshot.gpg"
  rm -rf "$home"
  sudo install -m 0644 -D "$CACHE/llvm-snapshot.gpg" /etc/apt/keyrings/llvm-snapshot.gpg
  echo "deb [signed-by=/etc/apt/keyrings/llvm-snapshot.gpg] https://apt.llvm.org/$codename/ llvm-toolchain-$codename-21 main" \
    | sudo tee /etc/apt/sources.list.d/llvm-21.list >/dev/null
  sudo apt-get update -qq
  sudo apt-get install -y -qq clang-21
  CC_BIN=/usr/bin/clang-21; CXX_BIN=/usr/bin/clang++-21
fi
if ! pkg-config --exists glib-2.0 2>/dev/null; then
  sudo apt-get install -y -qq libglib2.0-dev pkg-config
fi
# owncord-voice's audio devices (cpal's ALSA host) need the ALSA headers (G-216).
if ! pkg-config --exists alsa 2>/dev/null; then
  sudo apt-get install -y -qq libasound2-dev
fi
# owncord-platform opens cameras through GStreamer (D-282): the headers to
# build, and the plugins its tests run.
if ! pkg-config --exists gstreamer-app-1.0 gstreamer-video-1.0 2>/dev/null; then
  sudo apt-get install -y -qq libgstreamer1.0-dev libgstreamer-plugins-base1.0-dev \
    gstreamer1.0-plugins-base gstreamer1.0-plugins-good
fi
"$CXX_BIN" --version | head -1

fetch_webrtc linux-x64 "$WEBRTC_SHA256_LINUX"
emit "CC=$CC_BIN" "CXX=$CXX_BIN" "LK_CUSTOM_WEBRTC=$DIR"
