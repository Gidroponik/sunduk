#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"

NATIVE_MANIFEST="$REPO_ROOT/crates/rustyrar-native/Cargo.toml"
NATIVE_BIN="$REPO_ROOT/crates/rustyrar-native/target/release/rustyrar-desktop"
OUT_APP="$REPO_ROOT/crates/rustyrar-native/target/release/RustyRAR.app"

APPEX_NAME="RustyRARFinderSync"
APPEX_DIR="$OUT_APP/Contents/PlugIns/$APPEX_NAME.appex"

ARCH="$(uname -m)"
if [[ "$ARCH" != "arm64" && "$ARCH" != "x86_64" ]]; then
  echo "Unsupported architecture: $ARCH" >&2
  exit 1
fi

echo "==> Building rustyrar-native (release)..."
cargo build --release --manifest-path "$NATIVE_MANIFEST"

echo "==> Assembling $OUT_APP..."
rm -rf "$OUT_APP"
mkdir -p "$OUT_APP/Contents/MacOS"
mkdir -p "$OUT_APP/Contents/Resources"
mkdir -p "$APPEX_DIR/Contents/MacOS"
mkdir -p "$APPEX_DIR/Contents/Resources"

cp "$NATIVE_BIN" "$OUT_APP/Contents/MacOS/rustyrar-desktop"
chmod +x "$OUT_APP/Contents/MacOS/rustyrar-desktop"
cp "$SCRIPT_DIR/App/Info.plist" "$OUT_APP/Contents/Info.plist"

# App icon: reuse existing .icns if present, otherwise generate from 128x128.png
if [[ -f "$REPO_ROOT/target/release/bundle/dmg/RustyRAR.icns" ]]; then
  cp "$REPO_ROOT/target/release/bundle/dmg/RustyRAR.icns" "$OUT_APP/Contents/Resources/RustyRAR.icns"
elif [[ -f "$REPO_ROOT/desktop/src-tauri/icons/128x128.png" ]]; then
  ICONSET="$(mktemp -d)/RustyRAR.iconset"
  mkdir -p "$ICONSET"
  cp "$REPO_ROOT/desktop/src-tauri/icons/128x128.png" "$ICONSET/icon_128x128.png"
  iconutil -c icns "$ICONSET" -o "$OUT_APP/Contents/Resources/RustyRAR.icns"
  rm -rf "$(dirname "$ICONSET")"
fi

# Menu icon for Finder Sync Extension
cp "$REPO_ROOT/desktop/src-tauri/icons/32x32.png" "$APPEX_DIR/Contents/Resources/MenuIcon.png"
cp "$SCRIPT_DIR/FinderSync/Info.plist" "$APPEX_DIR/Contents/Info.plist"

echo "==> Compiling Finder Sync Extension ($ARCH)..."
SDK_PATH="$(xcrun --show-sdk-path)"
swiftc \
  -O \
  -target "$ARCH-apple-macos13.0" \
  -sdk "$SDK_PATH" \
  -module-name "$APPEX_NAME" \
  -application-extension \
  -framework Cocoa \
  -framework FinderSync \
  -Xlinker -e -Xlinker _NSExtensionMain \
  "$SCRIPT_DIR/FinderSync/FinderSync.swift" \
  -o "$APPEX_DIR/Contents/MacOS/$APPEX_NAME"

echo "==> Ad-hoc signing extension and app bundle..."
codesign --force --sign - \
  --entitlements "$SCRIPT_DIR/FinderSync/FinderSync.entitlements" \
  "$APPEX_DIR"

codesign --force --sign - "$OUT_APP"

echo "==> Done: $OUT_APP"
echo ""
echo "To install and enable the Finder context menu:"
echo "  1. Copy RustyRAR.app to /Applications (or keep it here and open it once):"
echo "     cp -R \"$OUT_APP\" /Applications/RustyRAR.app"
echo "     open -a /Applications/RustyRAR.app"
echo "  2. Enable the extension in:"
echo "     System Settings -> General -> Login Items & Extensions -> Finder Extensions -> RustyRAR Finder Extension"
echo "     (or run: pluginkit -e use -i dev.rustyrar.native.FinderSync)"
