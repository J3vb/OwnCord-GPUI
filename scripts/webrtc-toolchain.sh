#!/usr/bin/env bash
# Linux build prerequisites for livekit =0.13.0 (webrtc-sys 0.4.0, G-026,
# G-059): clang >= 21 and the prebuilt libwebrtc webrtc-a6e4448, verified by
# SHA-256 (G-024). Writes CC, CXX and LK_CUSTOM_WEBRTC to $GITHUB_ENV, or
# prints exports to eval. Where apt.llvm.org is unreachable, set CC and CXX
# to a clang 21 first (G-209).
# The apt.llvm.org steps follow Client/scripts/linux-webrtc-toolchain.sh in
# J3vb/OwnCord (AGPL-3.0).
set -euo pipefail
exec 3>&1 1>&2

WEBRTC_TAG="webrtc-a6e4448"   # webrtc-sys-build 0.3.22 WEBRTC_TAG
WEBRTC_SHA256="f132b5744dc5b3d0a4a5cf5e06b8331a0a71fc955e73901cacb9f0ca027031fa"
LLVM_KEY_FPR="6084F3CF814B57C1CF12EFD515CF4D18AF4F7421"  # gitleaks:allow public LLVM signing-key fingerprint (G-052)
CACHE="${OWNCORD_WEBRTC_CACHE:-$HOME/.cache/owncord-linux-webrtc}"
mkdir -p "$CACHE"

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

# The archive is kept and checked against the pinned digest on every run;
# the tree the build uses is unpacked from it afresh each time.
zip="$CACHE/webrtc-$WEBRTC_TAG.zip"
if ! echo "$WEBRTC_SHA256  $zip" | sha256sum -c --status - 2>/dev/null; then
  rm -f "$zip"
  curl -sSfL --retry 3 -o "$zip" "https://github.com/livekit/rust-sdks/releases/download/$WEBRTC_TAG/webrtc-linux-x64-release.zip"
  echo "$WEBRTC_SHA256  $zip" | sha256sum -c -
fi
OUT="$CACHE/unpacked"
rm -rf "$OUT"; mkdir -p "$OUT"; unzip -q "$zip" -d "$OUT"
DIR="$OUT/linux-x64-release"

if [ -n "${GITHUB_ENV:-}" ]; then
  printf 'CC=%s\nCXX=%s\nLK_CUSTOM_WEBRTC=%s\n' "$CC_BIN" "$CXX_BIN" "$DIR" >> "$GITHUB_ENV"
else
  printf 'export CC=%s\nexport CXX=%s\nexport LK_CUSTOM_WEBRTC=%s\n' "$CC_BIN" "$CXX_BIN" "$DIR" >&3
fi
