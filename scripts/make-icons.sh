#!/bin/sh
# Regenerates every icon format from packaging/icon/braid.svg.
# Needs: rsvg-convert (librsvg), iconutil (macOS), python3.
set -e
cd "$(dirname "$0")/../packaging/icon"
SVG=braid.svg
rm -rf braid.iconset && mkdir braid.iconset
for s in 16 32 128 256 512; do
  rsvg-convert -w $s -h $s $SVG -o braid.iconset/icon_${s}x${s}.png
  rsvg-convert -w $((s * 2)) -h $((s * 2)) $SVG -o braid.iconset/icon_${s}x${s}@2x.png
done
iconutil -c icns braid.iconset -o braid.icns
rm -rf braid.iconset
rsvg-convert -w 512 -h 512 $SVG -o braid-512.png
rsvg-convert -w 256 -h 256 $SVG -o braid-256.png
rsvg-convert -w 128 -h 128 $SVG -o braid-128.png
rsvg-convert -w 48 -h 48 $SVG -o braid-48.png
# Windows .ico with embedded PNGs
python3 - <<'PY'
import struct, subprocess
sizes = [16, 24, 32, 48, 64, 128, 256]
imgs = []
for s in sizes:
    png = subprocess.run(["rsvg-convert", "-w", str(s), "-h", str(s), "braid.svg"], capture_output=True, check=True).stdout
    imgs.append((s, png))
out = struct.pack("<HHH", 0, 1, len(imgs))
offset = 6 + 16 * len(imgs)
for s, png in imgs:
    out += struct.pack("<BBBBHHII", s % 256, s % 256, 0, 0, 1, 32, len(png), offset)
    offset += len(png)
open("braid.ico", "wb").write(out + b"".join(p for _, p in imgs))
PY
echo "icons written to packaging/icon"
