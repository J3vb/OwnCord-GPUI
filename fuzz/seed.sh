#!/usr/bin/env bash
# Writes the seeds of each target into corpus/<target>/: the frames of the
# protocol transcripts, the sample pictures, sounds and videos, and a few links, pages
# and themes.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
mkdir -p "$here"/corpus/{frames,images,clip,video,page,theme,deep_link}
cp "$here"/seeds/images/* "$here/corpus/images/"
cp "$here"/seeds/clip/* "$here/corpus/clip/"
cp "$here"/../crates/owncord-client/tests/fixtures/videos/*.{mp4,mov,mkv,webm} "$here/corpus/video/"
cat > "$here/corpus/page/seed-html" <<'EOF'
<html><head><title>A page</title><!-- <title>no</title> -->
<meta property="og:title" content="A &amp; B"><meta content="x" name="description">
<meta property="og:image" content="/a.png"><meta property="og:image:width" content="640">
<script>var a = "<meta property='og:title'>";</script></head><body></body></html>
EOF
printf '{"type":"video","version":"1.0","title":"A video"}' > "$here/corpus/page/seed-json"
cat > "$here/corpus/theme/seed" <<'EOF'
/* Night */ @import url("x.css");
:root, body { --bg-primary: #101418; --text-normal: rgb(200 210 220 / 90%); --accent: hsl(210, 40%, 50%); --border: rgb(0 0 0 / 99.9%); }
.other { color: red; background: url(https://example.org/a.png); }
EOF
python3 - "$here/../crates/owncord-proto/fixtures/epoch-2" "$here/corpus/frames" <<'PY'
import json, pathlib, sys

def frames(value):
    if isinstance(value, dict):
        if isinstance(value.get("type"), str):
            yield value
        for inner in value.values():
            yield from frames(inner)
    elif isinstance(value, list):
        for inner in value:
            yield from frames(inner)

out, n = pathlib.Path(sys.argv[2]), 0
for path in sorted(pathlib.Path(sys.argv[1]).glob("*.json")):
    for frame in frames(json.loads(path.read_text())):
        (out / f"seed-{n}").write_text(json.dumps(frame))
        n += 1
PY
n=0
for link in "owncord-next://invite/abc123" "owncord-next://message/4/17?host=chat.example.org" \
  "owncord-next://channel/4?host=chat.example.org%3A8443&notice=t"; do
  printf '%s' "$link" > "$here/corpus/deep_link/seed-$n"
  n=$((n + 1))
done
