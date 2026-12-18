#!/usr/bin/env bash
# Regenerates the committed icon and packaging assets from the SVG sources in crates/app/icons
# and crates/app/packaging. macOS only (`sips`, `iconutil`, and `actool` from Xcode 26 or later).
# Requires resvg 0.51.0 (`cargo install resvg --version 0.51.0 --locked`) and python3.
set -euo pipefail
cd "$(dirname "$0")/.."

command -v resvg >/dev/null || { echo "error: resvg not found; install it with: cargo install resvg --version 0.51.0 --locked" >&2; exit 1; }
command -v python3 >/dev/null || { echo "error: python3 not found" >&2; exit 1; }
command -v sips >/dev/null || { echo "error: sips not found (macOS only)" >&2; exit 1; }
command -v iconutil >/dev/null || { echo "error: iconutil not found (macOS only)" >&2; exit 1; }
xcrun --find actool >/dev/null 2>&1 || { echo "error: actool not found; install Xcode 26 or later" >&2; exit 1; }
[[ "$(resvg --version)" == *0.51.0* ]] || echo "warning: resvg $(resvg --version) is not 0.51.0; the rendered outputs may differ from the committed ones" >&2

icons=crates/app/icons
packaging=crates/app/packaging
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

# The in-app brand icon (`ui::brand`).
for size in 32 256; do
  resvg -w "$size" -h "$size" "$icons/icon.svg" "$icons/${size}x${size}.png"
done

# macOS 26 and later take the app icon from Assets.car (CFBundleIconName) and mask it themselves;
# an .icns alone gets a grey plate there. The catalog is an Icon Composer document compiled by
# actool: the tile colour as its fill, and as its only layer icon.svg's drawing cropped to the tile,
# square, without the tile.
mkdir -p "$tmp/Amarre.icon/Assets" "$tmp/car"
sed -e 's/viewBox="0 0 1024 1024"/viewBox="100 100 824 824"/' -e 's/ rx="185"//g' -e '/fill="#3B82F6"/d' \
  "$icons/icon.svg" >"$tmp/Amarre.icon/Assets/drawing.svg"
if ! grep -q 'viewBox="100 100 824 824"' "$tmp/Amarre.icon/Assets/drawing.svg" ||
  grep -q 'rx="185"\|#3B82F6' "$tmp/Amarre.icon/Assets/drawing.svg"; then
  echo "error: icon.svg no longer draws an 824 #3B82F6 tile with rx=185 on a 1024 canvas; update the Assets.car layer" >&2
  exit 1
fi
cat >"$tmp/Amarre.icon/icon.json" <<'EOF'
{
  "fill" : { "solid" : "srgb:0.23137,0.50980,0.96471,1.00000" },
  "groups" : [
    {
      "layers" : [ { "glass" : false, "image-name" : "drawing.svg", "name" : "drawing" } ],
      "shadow" : { "kind" : "none", "opacity" : 0 },
      "translucency" : { "enabled" : false, "value" : 0 }
    }
  ],
  "supported-platforms" : { "squares" : [ "macOS" ] }
}
EOF
xcrun actool "$tmp/Amarre.icon" --compile "$tmp/car" --output-format human-readable-text --errors --warnings \
  --output-partial-info-plist "$tmp/car/partial.plist" --app-icon Amarre --include-all-app-icons \
  --enable-on-demand-resources NO --development-region en --target-device mac \
  --minimum-deployment-target 26.0 --platform macosx >/dev/null
# ponytail: actool stamps UUIDs into the catalog, so every run rewrites Assets.car; commit it only
# when icon.svg changed. Compare `assetutil --info` output if that ever needs automating.
cp "$tmp/car/Assets.car" "$icons/Assets.car"

# The .icns serves macOS before 26 and the DMG volume icon, which macOS never masks: icon.svg as
# drawn, rounded tile with its margin.
mkdir "$tmp/icon.iconset"
for size in 16 32 128 256 512; do
  resvg -w "$size" -h "$size" "$icons/icon.svg" "$tmp/icon.iconset/icon_${size}x${size}.png"
  resvg -w $((size * 2)) -h $((size * 2)) "$icons/icon.svg" "$tmp/icon.iconset/icon_${size}x${size}@2x.png"
done
iconutil -c icns "$tmp/icon.iconset" -o "$icons/icon.icns"

for size in 16 24 32 48 64 128 256; do
  resvg -w "$size" -h "$size" "$icons/icon.svg" "$tmp/ico-$size.png"
done
resvg -w 32 -h 32 "$icons/tray.svg" "$tmp/tray.png"

# Rendered at 2x then tagged 144 dpi: Finder shows it at 660 x 460, sharp on Retina.
# Its text uses the embedded Inter only, so the output does not depend on the installed fonts.
resvg --skip-system-fonts --use-fonts-dir crates/app/assets/fonts -w 1320 -h 920 \
  "$packaging/dmg-background.svg" "$packaging/dmg-background.png"
sips -s dpiWidth 144 -s dpiHeight 144 "$packaging/dmg-background.png" >/dev/null
resvg "$packaging/nsis-header.svg" "$tmp/nsis-header.png"
resvg "$packaging/nsis-sidebar.svg" "$tmp/nsis-sidebar.png"

python3 - "$tmp" "$icons" "$packaging" <<'EOF'
import struct, sys, zlib

tmp, icons, packaging = sys.argv[1], sys.argv[2], sys.argv[3]

def decode_rgba(path):
    """Decode an 8-bit RGBA non-interlaced PNG into (width, height, bytes)."""
    data = open(path, "rb").read()
    if data[:8] != b"\x89PNG\r\n\x1a\n":
        sys.exit(f"{path}: not a PNG")
    pos, idat, header = 8, b"", None
    while pos < len(data):
        length, kind = struct.unpack(">I4s", data[pos:pos + 8])
        body = data[pos + 8:pos + 8 + length]
        pos += 12 + length
        if kind == b"IHDR":
            header = struct.unpack(">IIBBBBB", body)
        elif kind == b"IDAT":
            idat += body
        elif kind == b"IEND":
            break
    if header is None:
        sys.exit(f"{path}: missing IHDR chunk")
    width, height, depth, color, _, _, interlace = header
    if (depth, color, interlace) != (8, 6, 0):
        sys.exit(f"{path}: expected 8-bit RGBA non-interlaced PNG, got depth={depth} color={color} interlace={interlace}")
    raw, stride, bpp = zlib.decompress(idat), width * 4, 4
    out, prev = bytearray(), bytearray(stride)
    for y in range(height):
        start = y * (stride + 1)
        kind, line = raw[start], bytearray(raw[start + 1:start + 1 + stride])
        for i in range(stride):
            a = line[i - bpp] if i >= bpp else 0
            b = prev[i]
            c = prev[i - bpp] if i >= bpp else 0
            if kind == 0:
                pred = 0
            elif kind == 1:
                pred = a
            elif kind == 2:
                pred = b
            elif kind == 3:
                pred = (a + b) // 2
            elif kind == 4:
                p = a + b - c
                pa, pb, pc = abs(p - a), abs(p - b), abs(p - c)
                pred = a if pa <= pb and pa <= pc else b if pb <= pc else c
            else:
                sys.exit(f"{path}: unknown filter {kind}")
            line[i] = (line[i] + pred) & 0xFF
        out += line
        prev = line
    return width, height, bytes(out)

sizes = [16, 24, 32, 48, 64, 128, 256]
images = [open(f"{tmp}/ico-{s}.png", "rb").read() for s in sizes]
ico = struct.pack("<HHH", 0, 1, len(sizes))
offset = 6 + 16 * len(sizes)
for size, png in zip(sizes, images):
    dim = 0 if size == 256 else size
    ico += struct.pack("<BBBBHHII", dim, dim, 0, 0, 1, 32, len(png), offset)
    offset += len(png)
open(f"{icons}/icon.ico", "wb").write(ico + b"".join(images))

width, height, rgba = decode_rgba(f"{tmp}/tray.png")
if (width, height) != (32, 32):
    sys.exit(f"tray.png: expected 32x32, got {width}x{height}")
open(f"{icons}/tray.rgba", "wb").write(rgba)

# NSIS wants 24-bit BMPs without alpha: composite onto white, then BGR rows bottom-up,
# each padded to 4 bytes, behind a BITMAPFILEHEADER and a BITMAPINFOHEADER.
for name in ("nsis-header", "nsis-sidebar"):
    width, height, rgba = decode_rgba(f"{tmp}/{name}.png")
    pad = b"\0" * (-width * 3 % 4)
    rows = []
    for y in range(height):
        row = bytearray()
        for x in range(width):
            r, g, b, a = rgba[(y * width + x) * 4:(y * width + x + 1) * 4]
            row += bytes(c * a // 255 + 255 - a for c in (b, g, r))
        rows.append(bytes(row) + pad)
    pixels = b"".join(reversed(rows))
    header = struct.pack("<2sIHHI", b"BM", 54 + len(pixels), 0, 0, 54)
    info = struct.pack("<IiiHHIIiiII", 40, width, height, 1, 24, 0, len(pixels), 2835, 2835, 0, 0)
    open(f"{packaging}/{name}.bmp", "wb").write(header + info + pixels)
EOF
