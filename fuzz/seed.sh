#!/usr/bin/env bash
# Writes the seeds of each target into corpus/<target>/: the frames of the
# protocol transcripts, the sample pictures and a few links.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
mkdir -p "$here/corpus/frames" "$here/corpus/images" "$here/corpus/deep_link"
cp "$here"/seeds/images/* "$here/corpus/images/"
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
