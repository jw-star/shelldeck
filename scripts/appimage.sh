#!/bin/bash
# Builds target/ShellDeck-<version>-linux-x64.AppImage. Runs on x86-64 Linux.
# It needs at least the glibc of the system it is built on, so releases are built on an old one.
# Needs mksquashfs (squashfs-tools) and curl.
set -euo pipefail
cd "$(dirname "$0")/.."
[[ $(uname -sm) == "Linux x86_64" ]] || { echo "this runs on x86-64 Linux only" >&2; exit 1; }

# The start of every AppImage: mounts the rest and runs it.
runtime_url=https://github.com/AppImage/type2-runtime/releases/download/20251108/runtime-x86_64
runtime_sum=2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d

work=target/appimage
rm -rf $work
mkdir -p $work/AppDir/usr/bin
curl -fsSL --retry 3 -o $work/runtime $runtime_url
echo "$runtime_sum  $work/runtime" | sha256sum --check --quiet

# Keeps the builder's home folder out of the released program.
RUSTFLAGS="--remap-path-prefix=$HOME=/build ${RUSTFLAGS:-}" cargo build --locked --release

install -m 755 target/release/shelldeck $work/AppDir/usr/bin/shelldeck
install -m 644 assets/linux/shelldeck.desktop $work/AppDir/shelldeck.desktop
install -m 644 assets/ShellDeck.png $work/AppDir/shelldeck.png
ln -s usr/bin/shelldeck $work/AppDir/AppRun
ln -s shelldeck.png $work/AppDir/.DirIcon
mksquashfs $work/AppDir $work/content -root-owned -noappend -quiet -no-progress -comp zstd

version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
package=target/ShellDeck-$version-linux-x64.AppImage
cat $work/runtime $work/content > "$package"
chmod +x "$package"
echo "$package"
