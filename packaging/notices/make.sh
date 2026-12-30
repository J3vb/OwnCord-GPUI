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
runtime=$(sed -n 's,.*/type2-runtime/releases/download/\([^/]*\)/.*,\1,p' "$here/../linux/package.sh")
if [ -z "$runtime" ] || ! grep -qF "release $runtime," "$here/appimage-runtime.txt"; then
    echo "appimage-runtime.txt is not about the release '$runtime' of package.sh" >&2
    exit 1
fi
found=$(mktemp)
trap 'rm -f "$found"' EXIT
cargo about generate --config "$here/about.toml" --locked --fail --format json \
    --manifest-path "$here/../../app/owncord-app/Cargo.toml" >"$found"
libraries=$(cd "$here/../.." && cargo xtask notices "$found")

part() { # <title> <file>: one text as it is
    printf '<section>\n<h2>%s</h2>\n<pre>\n' "$1"
    sed 's/&/\&amp;/g; s/</\&lt;/g' "$2"
    printf '</pre>\n</section>\n'
}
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
parts below, each under its own licence. The source of a library in Rust is on
<a href="https://crates.io">crates.io</a>, under the name and version given here.</p>
HTML
    fonts="$here/../../app/owncord-ui/assets/fonts"
    for font in Inter JetBrainsMono; do
        part "The font $font" "$fonts/$font-OFL.txt"
    done
    part "The Silero speech models" "$here/../../crates/owncord-speech/models/LICENSE.txt"
    part "On Windows: the WebView2 loader" "$here/webview2-loader.txt"
    part "In the AppImage: its start program" "$here/appimage-runtime.txt"
    printf '%s\n' "$libraries"
    # Its text is HTML already.
    printf '<section>\n<h2>WebRTC and its parts</h2>\n<p>On Windows also compiler-rt, under the licence of libc++.</p>\n<pre>\n'
    cat "$webrtc"
    printf '</pre>\n</section>\n</html>\n'
} >"$1"
