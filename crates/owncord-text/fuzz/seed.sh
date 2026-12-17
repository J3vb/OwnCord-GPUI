#!/usr/bin/env bash
# Writes the parity corpus inputs as fuzz seeds into corpus/markup/.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
mkdir -p "$here/corpus/markup"
node -e '
const cases = JSON.parse(require("fs").readFileSync(process.argv[1], "utf8"));
cases.forEach((c, i) => require("fs").writeFileSync(`${process.argv[2]}/seed-${i}`, c));
' "$here/../tests/corpus/cases.json" "$here/corpus/markup"
