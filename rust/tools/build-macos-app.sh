#!/bin/bash
# C-009 #44: rebuild the local x86_64 Inkcove.app skeleton from a release build.
# Run from anywhere: bash inkcove-remac/rust/tools/build-macos-app.sh
set -euo pipefail

RUST_DIR="$(cd "$(dirname "$0")/.." && pwd)"
APP_PARENT="$(cd "$RUST_DIR/.." && pwd)"
APP="$APP_PARENT/Inkcove.app"
ASSETS="$RUST_DIR/tools/macos"

echo "[package] rust dir: $RUST_DIR"
if [[ "${INKCOVE_SKIP_RELEASE_BUILD:-0}" != "1" ]]; then
  echo "[package] cargo build -p mochi-app --release"
  cargo build --manifest-path "$RUST_DIR/Cargo.toml" -p mochi-app --release
fi

BIN="$RUST_DIR/target/release/Inkcove"
if [[ ! -x "$BIN" ]]; then
  echo "[package] missing release binary: $BIN" >&2
  exit 1
fi

WORK="$(mktemp -d "${TMPDIR:-/tmp}/inkcove-app.XXXXXX")"
trap 'rm -rf "$WORK"' EXIT
ICONSET="$WORK/AppIcon.iconset"
mkdir -p "$ICONSET"

# Rasterize the copied upstream 512 SVG at 1024, then produce the ten standard iconset sizes.
sips -s format png -z 1024 1024 "$ASSETS/Inkcove.svg" --out "$WORK/icon-1024.png" >/dev/null
while read -r name size; do
  sips -z "$size" "$size" "$WORK/icon-1024.png" --out "$ICONSET/$name.png" >/dev/null
done <<'ICONS'
icon_16x16 16
icon_16x16@2x 32
icon_32x32 32
icon_32x32@2x 64
icon_128x128 128
icon_128x128@2x 256
icon_256x256 256
icon_256x256@2x 512
icon_512x512 512
icon_512x512@2x 1024
ICONS
iconutil -c icns "$ICONSET" -o "$WORK/AppIcon.icns"

# Remove only this script's own previous output.
if [[ "$APP" != "$APP_PARENT/Inkcove.app" ]]; then
  echo "[package] refusing unexpected app path: $APP" >&2
  exit 1
fi
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp "$BIN" "$APP/Contents/MacOS/Inkcove"
chmod 755 "$APP/Contents/MacOS/Inkcove"
cp "$ASSETS/Info.plist" "$APP/Contents/Info.plist"
cp "$WORK/AppIcon.icns" "$APP/Contents/Resources/AppIcon.icns"
printf 'APPL????' > "$APP/Contents/PkgInfo"
plutil -lint "$APP/Contents/Info.plist"
codesign --force --deep --sign - "$APP"
codesign --verify --deep --strict --verbose=2 "$APP"
echo "[package] wrote $APP"
