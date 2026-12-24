#!/usr/bin/env bash
# Writes the licences of everything in the app, for Windows and Linux alike:
#
#   make.sh <file.html>
#
# Needs cargo-about, and LK_CUSTOM_WEBRTC from scripts/webrtc-toolchain.sh:
# libwebrtc's own list of its C and C++ parts comes with its library.
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
webrtc=${LK_CUSTOM_WEBRTC:?run scripts/webrtc-toolchain.sh first}/LICENSE.md
crates=$(cargo about generate --config "$here/about.toml" --locked --fail \
    --manifest-path "$here/../../app/owncord-app/Cargo.toml" "$here/about.hbs")
{
    cat <<'HTML'
<!doctype html>
<html lang="en">
<meta charset="utf-8">
<title>OwnCord: third-party notices</title>
<style>
body { font: 15px/1.5 system-ui, sans-serif; max-width: 60rem; margin: 2rem auto; padding: 0 1rem }
pre { white-space: pre-wrap; background: #8881; padding: 1rem }
@media (prefers-color-scheme: dark) { body { background: #16191d; color: #ddd } a { color: #6bf } }
</style>
<h1>Third-party notices</h1>
<p>OwnCord (Native) is free software under the AGPL-3.0. It contains the
libraries below, each under its own licence.</p>
HTML
    printf '%s\n' "$crates"
    fonts="$here/../../app/owncord-ui/assets/fonts"
    for font in Inter JetBrainsMono; do
        printf '<section>\n<h2>The font %s</h2>\n<pre>\n' "$font"
        sed 's/&/\&amp;/g; s/</\&lt;/g' "$fonts/$font-OFL.txt"
        printf '</pre>\n</section>\n'
    done
    # Its text is HTML already.
    printf '<section>\n<h2>WebRTC and its parts</h2>\n<p>On Windows on ARM also compiler-rt, under the licence of libc++.</p>\n<pre>\n'
    cat "$webrtc"
    printf '</pre>\n</section>\n</html>\n'
} >"$1"
