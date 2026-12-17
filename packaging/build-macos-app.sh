#!/bin/zsh
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT_DIR"

APP_DIR="$ROOT_DIR/build/AutoBangumi.app"
LAUNCHER_DIR="$ROOT_DIR/packaging/AutoBangumiLauncher"
LAUNCHER_BINARY="$ROOT_DIR/build/AutoBangumiLauncher"

echo "Building WebUI..."
(cd "$ROOT_DIR/webui" && pnpm build)

echo "Building Rust backend..."
(cd "$ROOT_DIR/backend" && cargo build --release --locked)

echo "Building native macOS launcher..."
AUTOBANGUMI_BUILD_CACHE="${TMPDIR:-/tmp}/autobangumi-build-cache"
mkdir -p "$AUTOBANGUMI_BUILD_CACHE/clang" "$AUTOBANGUMI_BUILD_CACHE/swift"
export CLANG_MODULE_CACHE_PATH="$AUTOBANGUMI_BUILD_CACHE/clang"
export SWIFT_MODULECACHE_PATH="$AUTOBANGUMI_BUILD_CACHE/swift"
swiftc -O \
  -framework AppKit \
  -framework Foundation \
  -framework ServiceManagement \
  "$LAUNCHER_DIR/main.swift" \
  -o "$LAUNCHER_BINARY"

rm -rf "$APP_DIR"
mkdir -p \
  "$APP_DIR/Contents/MacOS" \
  "$APP_DIR/Contents/Resources"

ditto "$LAUNCHER_DIR/Info.plist" "$APP_DIR/Contents/Info.plist"
ditto "$LAUNCHER_BINARY" "$APP_DIR/Contents/MacOS/AutoBangumiLauncher"
ditto "$ROOT_DIR/backend/target/release/autobangumi-backend" \
  "$APP_DIR/Contents/Resources/autobangumi-backend"
ditto "$ROOT_DIR/webui/dist" "$APP_DIR/Contents/Resources/dist"
ditto "$LAUNCHER_DIR/AutoBangumi.icns" \
  "$APP_DIR/Contents/Resources/AutoBangumi.icns"

chmod +x \
  "$APP_DIR/Contents/MacOS/AutoBangumiLauncher" \
  "$APP_DIR/Contents/Resources/autobangumi-backend"

codesign --force --deep --sign - \
  --identifier com.autobangumi.desktop \
  "$APP_DIR"

echo "Built: $APP_DIR"
