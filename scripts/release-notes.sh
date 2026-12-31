#!/usr/bin/env bash
# Prints the notes of a release: what is new, from docs/releases/<version>.md,
# and how to install it, which is the same each time.
set -euo pipefail
cd "$(dirname "$0")/.."
version=${1:?usage: scripts/release-notes.sh <version>}
news=docs/releases/$version.md
[[ -s $news ]] || { echo "$news is missing: say what is new in $version" >&2; exit 1; }
cat "$news"
echo
sed "s/{{VERSION}}/$version/g" docs/releases/download.md
