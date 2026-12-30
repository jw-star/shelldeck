#!/bin/zsh
# Builds target/ShellDeck-<version>-macos-<arm64|intel>.dmg, for dragging the app into Applications.
# Usage: scripts/dmg.sh [arm64|x86_64], by default for the processor of this Mac.
# Needs uv, which fetches dmgbuild to lay out the window.
set -euo pipefail
cd "${0:A:h}/.."
arch=${1:-$(uname -m)}
# What people call it.
name=${arch/x86_64/intel}
command -v uv >/dev/null || { echo "uv is missing: brew install uv" >&2; exit 1; }
# Keeps the builder's home folder out of the released program.
RUSTFLAGS="--remap-path-prefix=$HOME=/build ${RUSTFLAGS:-}" scripts/bundle.sh release $arch

version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
dmg=target/ShellDeck-$version-macos-$name.dmg
# Spotlight skips folders with this suffix, so the copy does not show up as a second app.
folder=target/dmg.noindex
[[ $name == intel ]] && folder=target/dmg-intel.noindex
rm -rf $folder
mkdir -p $folder
mv target/ShellDeck.app $folder/
uvx --from dmgbuild==2.0.0 dmgbuild -s assets/dmg/settings.py -D app=$folder/ShellDeck.app ShellDeck $dmg

# The layout must not have damaged the signature.
volume=$(mktemp -d)
hdiutil attach -quiet -nobrowse -readonly -mountpoint $volume $dmg
trap 'hdiutil detach -quiet $volume; rmdir $volume' EXIT
codesign --verify --strict $volume/ShellDeck.app
echo "$dmg"
