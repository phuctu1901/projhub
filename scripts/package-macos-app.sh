#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")/.." && pwd)"
BIN_PATH="$ROOT_DIR/target/release/projhub"
APP_DIR="/Applications/ProjHub.app"
ICONSET_DIR="$ROOT_DIR/target/AppIcon.iconset"
ICNS_PATH="$ROOT_DIR/target/AppIcon.icns"

if [[ ! -x "$BIN_PATH" ]]; then
  echo "❌ Chưa thấy binary release tại $BIN_PATH. Hãy chạy cargo build --release trước."
  exit 1
fi

# 1. Sinh biểu tượng AppIcon.icns (macOS squircle xanh dương - cyan) bằng Python + sips/iconutil
rm -rf "$ICONSET_DIR" "$ICNS_PATH"
mkdir -p "$ICONSET_DIR"

python3 - <<'PY' "$ICONSET_DIR/icon_1024.png"
import math, struct, zlib, sys

out_path = sys.argv[1]
W = H = 1024

def clamp(x, lo=0.0, hi=1.0):
    return lo if x < lo else (hi if x > hi else x)

def smoothstep(e0, e1, x):
    t = clamp((x - e0) / (e1 - e0))
    return t * t * (3 - 2 * t)

def sd_rounded_box(px, py, bx, by, r):
    qx = abs(px) - bx + r
    qy = abs(py) - by + r
    return math.hypot(max(qx, 0.0), max(qy, 0.0)) + min(max(qx, qy), 0.0) - r

def sd_segment(px, py, ax, ay, bx, by):
    pax, pay = px - ax, py - ay
    bax, bay = bx - ax, by - ay
    h = clamp((pax * bax + pay * bay) / (bax * bax + bay * bay + 1e-9))
    return math.hypot(pax - bax * h, pay - bay * h)

rows = []
for y in range(H):
    row = bytearray(W * 4)
    ny = (y - H / 2.0) / (H / 2.0)
    for x in range(W):
        nx = (x - W / 2.0) / (W / 2.0)

        # Squircle backdrop (macOS icon margin ~82%)
        d_bg = sd_rounded_box(nx, ny, 0.84, 0.84, 0.36)
        a_bg = 1.0 - smoothstep(-0.008, 0.008, d_bg)
        if a_bg <= 0.001:
            continue

        # Deep electric blue -> cyan diagonal gradient
        g = clamp((nx * 0.45 + ny * 0.55 + 0.9) / 1.8)
        r = 18 + (14 - 18) * g
        gr = 76 + (165 - 76) * g
        b = 214 + (233 - 214) * g

        # Subtle top glass highlight
        hl = smoothstep(0.35, -0.85, ny) * 0.18
        r = min(255, r + 255 * hl)
        gr = min(255, gr + 255 * hl)
        b = min(255, b + 255 * hl)

        # Folder tab + body (white frosted silhouette)
        d_tab = sd_rounded_box(nx + 0.21, ny + 0.28, 0.22, 0.09, 0.05)
        d_body = sd_rounded_box(nx, ny - 0.03, 0.45, 0.30, 0.09)
        d_folder = min(d_tab, d_body)
        a_folder = 1.0 - smoothstep(-0.007, 0.007, d_folder)

        # Magnifier cutout inside folder (blue-accent ring + handle)
        cx, cy = 0.07, 0.03
        dist_c = math.hypot(nx - cx, ny - cy)
        d_ring = abs(dist_c - 0.125) - 0.032
        d_handle = sd_segment(nx, ny, cx + 0.09, cy + 0.09, cx + 0.20, cy + 0.20) - 0.032
        d_lens = min(d_ring, d_handle)
        a_lens = 1.0 - smoothstep(-0.007, 0.007, d_lens)

        # Blend white folder
        fr, fg, fb = 248.0, 250.0, 252.0
        r = r * (1 - a_folder * 0.96) + fr * (a_folder * 0.96)
        gr = gr * (1 - a_folder * 0.96) + fg * (a_folder * 0.96)
        b = b * (1 - a_folder * 0.96) + fb * (a_folder * 0.96)

        # Blend vibrant cobalt lens icon on top of folder
        lr, lg, lb = 24.0, 92.0, 224.0
        r = r * (1 - a_lens) + lr * a_lens
        gr = gr * (1 - a_lens) + lg * a_lens
        b = b * (1 - a_lens) + lb * a_lens

        idx = x * 4
        row[idx] = int(clamp(r, 0, 255))
        row[idx + 1] = int(clamp(gr, 0, 255))
        row[idx + 2] = int(clamp(b, 0, 255))
        row[idx + 3] = int(clamp(a_bg * 255, 0, 255))
    rows.append(b"\x00" + bytes(row))

def chunk(tag, data):
    return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", zlib.crc32(tag + data) & 0xffffffff)

raw = b"".join(rows)
ihdr = struct.pack(">IIBBBBB", W, H, 8, 6, 0, 0, 0)
png = b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", ihdr) + chunk(b"IDAT", zlib.compress(raw, 6)) + chunk(b"IEND", b"")
with open(out_path, "wb") as f:
    f.write(png)
PY

for sz in 16 32 128 256 512; do
  sips -z $sz $sz "$ICONSET_DIR/icon_1024.png" --out "$ICONSET_DIR/icon_${sz}x${sz}.png" >/dev/null
  sz2=$((sz * 2))
  sips -z $sz2 $sz2 "$ICONSET_DIR/icon_1024.png" --out "$ICONSET_DIR/icon_${sz}x${sz}@2x.png" >/dev/null
done
rm -f "$ICONSET_DIR/icon_1024.png"
iconutil -c icns "$ICONSET_DIR" -o "$ICNS_PATH"

# 2. Dựng gói /Applications/ProjHub.app
rm -rf "$APP_DIR"
mkdir -p "$APP_DIR/Contents/MacOS" "$APP_DIR/Contents/Resources"
cp "$BIN_PATH" "$APP_DIR/Contents/MacOS/projhub"
chmod +x "$APP_DIR/Contents/MacOS/projhub"
cp "$ICNS_PATH" "$APP_DIR/Contents/Resources/AppIcon.icns"

cat > "$APP_DIR/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleDevelopmentRegion</key>
  <string>vi</string>
  <key>CFBundleDisplayName</key>
  <string>ProjHub</string>
  <key>CFBundleExecutable</key>
  <string>projhub</string>
  <key>CFBundleIconFile</key>
  <string>AppIcon</string>
  <key>CFBundleIdentifier</key>
  <string>vn.jedix.projhub</string>
  <key>CFBundleInfoDictionaryVersion</key>
  <string>6.0</string>
  <key>CFBundleName</key>
  <string>ProjHub</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>CFBundleShortVersionString</key>
  <string>0.1.0</string>
  <key>CFBundleVersion</key>
  <string>1</string>
  <key>LSMinimumSystemVersion</key>
  <string>13.0</string>
  <key>NSHighResolutionCapable</key>
  <true/>
</dict>
</plist>
PLIST

codesign --force --deep --sign - "$APP_DIR" >/dev/null 2>&1 || true

# 3. Cài lệnh CLI projhub vào ~/.local/bin/projhub
mkdir -p "$HOME/.local/bin"
ln -sf "$APP_DIR/Contents/MacOS/projhub" "$HOME/.local/bin/projhub"

echo "✅ Đã đóng gói: $APP_DIR"
echo "✅ Đã cài CLI:  $HOME/.local/bin/projhub"
ls -lh "$APP_DIR/Contents/MacOS/projhub"
