#!/bin/zsh
# Makes assets/ShellDeck.ico and ShellDeck.png, for Linux, from assets/ShellDeck.icns. Runs on macOS.
set -euo pipefail
cd "${0:A:h}/.."
work=target/icon
mkdir -p $work
iconutil -c iconset assets/ShellDeck.icns -o $work/ShellDeck.iconset
# macOS icons keep a margin that the others do not have.
sips -c 824 824 $work/ShellDeck.iconset/icon_512x512@2x.png --out $work/plate.png >/dev/null
for size in 16 24 32 48 64 128 256; do
  sips -z $size $size $work/plate.png --out $work/$size.png >/dev/null
done
cp $work/256.png assets/ShellDeck.png
python3 -I - $work <<'PYTHON'
import struct, sys
sizes = [16, 24, 32, 48, 64, 128, 256]
images = [open(f"{sys.argv[1]}/{size}.png", "rb").read() for size in sizes]
offset = 6 + 16 * len(sizes)
entries = b""
for size, image in zip(sizes, images):
    entries += struct.pack("<BBBBHHII", size % 256, size % 256, 0, 0, 1, 32, len(image), offset)
    offset += len(image)
with open("assets/ShellDeck.ico", "wb") as icon:
    icon.write(struct.pack("<HHH", 0, 1, len(sizes)) + entries + b"".join(images))
PYTHON
