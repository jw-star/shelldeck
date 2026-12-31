#!/usr/bin/env bash
# Adds packages to the release of a tag, and makes the release if it is the
# first to arrive. GitHub runs this for each system on its own.
# Usage: scripts/publish.sh <tag> <file>...
set -euo pipefail
cd "$(dirname "$0")/.."
tag=${1:?usage: scripts/publish.sh <tag> <file>...}
shift
[[ $# -gt 0 ]] || { echo "no packages to publish" >&2; exit 1; }
version=${tag#v}
built=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
[[ $version == "$built" ]] || { echo "the tag is $tag, but Cargo.toml says $built" >&2; exit 1; }

notes=$(mktemp)
scripts/release-notes.sh "$version" > "$notes"
# Another system may make it at the same moment, so look again after a failure.
gh release view "$tag" > /dev/null 2>&1 \
  || gh release create "$tag" --verify-tag --title "ShellDeck $version" --notes-file "$notes" \
  || gh release view "$tag" > /dev/null
# Also right when a version is published again.
gh release edit "$tag" --notes-file "$notes" > /dev/null
gh release upload "$tag" --clobber "$@"
