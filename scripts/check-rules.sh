#!/usr/bin/env bash
# The rules in rules/checks, which say what our code may not do where clippy
# has no lint for it, and their tests (D-552). Needs Node; ast-grep is pinned
# in .github/tools.
#
#   scripts/check-rules.sh
#
# `// ast-grep-ignore: <rule>` above a line excepts it; say why next to it.
set -euo pipefail

cd "$(dirname "${BASH_SOURCE[0]}")/.."
tools=.github/tools
# npm writes that file last, so an old or broken-off install does not count.
[ "$tools/node_modules/.package-lock.json" -nt "$tools/package-lock.json" ] ||
  npm ci --prefix "$tools" --ignore-scripts --no-audit --no-fund >&2
PATH="$PWD/$tools/node_modules/.bin:$PATH"
ast-grep test --skip-snapshot-tests
ast-grep scan --error=unused-suppression
