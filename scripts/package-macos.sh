#!/bin/sh
# Builds a universal (Apple Silicon + Intel) release of Braid and packages it as
#   dist/Braid-<version>-macos-universal.dmg   (drag-to-Applications disk image)
#   dist/Braid-<version>-macos-universal.zip   (the bare .app)
# Usage: scripts/package-macos.sh [native]     ("native" = only this machine's architecture, faster)
set -e
cd "$(dirname "$0")/.."
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
export MACOSX_DEPLOYMENT_TARGET=11.0
DIST=dist
WORK=$(mktemp -d)          # assembled outside the repo so file-sync tools cannot add attributes
APP="$WORK/Braid.app"
mkdir -p "$DIST"

if [ "$1" = "native" ]; then
  cargo build --release --locked
  BIN=target/release/braid
  SUFFIX=$(uname -m | sed 's/arm64/aarch64/')
else
  for t in aarch64-apple-darwin x86_64-apple-darwin; do
    rustup target add "$t" >/dev/null 2>&1 || true
    cargo build --release --locked --target "$t"
  done
  lipo -create -output "$WORK/braid-universal" \
    target/aarch64-apple-darwin/release/braid target/x86_64-apple-darwin/release/braid
  BIN="$WORK/braid-universal"
  SUFFIX=universal
fi

mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp "$BIN" "$APP/Contents/MacOS/braid"
cp packaging/icon/braid.icns "$APP/Contents/Resources/braid.icns"
cp LICENSE THIRD-PARTY-LICENSES.md "$APP/Contents/Resources/"
cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>Braid</string>
  <key>CFBundleDisplayName</key><string>Braid</string>
  <key>CFBundleIdentifier</key><string>dev.braid.app</string>
  <key>CFBundleExecutable</key><string>braid</string>
  <key>CFBundleIconFile</key><string>braid</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$VERSION</string>
  <key>CFBundleVersion</key><string>$VERSION</string>
  <key>LSMinimumSystemVersion</key><string>11.0</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.developer-tools</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSSupportsAutomaticGraphicsSwitching</key><true/>
  <key>NSHumanReadableCopyright</key><string>Copyright (c) 2026 Vincent Shih. MIT License.</string>
</dict>
</plist>
PLIST
# Signing.
#   SIGN_IDENTITY   a "Developer ID Application: Name (TEAMID)" identity -> signed with the hardened runtime
#   notarization    NOTARY_PROFILE (a `notarytool store-credentials` keychain profile), or
#                   APPLE_API_KEY_PATH + APPLE_API_KEY_ID + APPLE_API_ISSUER (App Store Connect API key)
# Without SIGN_IDENTITY the app gets an ad-hoc signature and users see the usual first-launch prompt.
notary() {
  if [ -n "${NOTARY_PROFILE:-}" ]; then
    xcrun notarytool submit "$1" --keychain-profile "$NOTARY_PROFILE" --wait
  else
    xcrun notarytool submit "$1" --key "$APPLE_API_KEY_PATH" --key-id "$APPLE_API_KEY_ID" --issuer "$APPLE_API_ISSUER" --wait
  fi
}
CAN_NOTARIZE=0
if [ -n "${NOTARY_PROFILE:-}" ] || [ -n "${APPLE_API_KEY_PATH:-}" ]; then CAN_NOTARIZE=1; fi

NAME="Braid-$VERSION-macos-$SUFFIX"
rm -f "$DIST/$NAME.dmg" "$DIST/$NAME.zip"

if [ -n "${SIGN_IDENTITY:-}" ]; then
  codesign --force --deep --options runtime --timestamp --sign "$SIGN_IDENTITY" "$APP"
  codesign --verify --deep --strict "$APP"
  if [ "$CAN_NOTARIZE" = 1 ]; then
    ditto -c -k --keepParent "$APP" "$WORK/notarize.zip"
    notary "$WORK/notarize.zip"
    xcrun stapler staple "$APP"
  else
    echo "warning: signed but NOT notarized (set NOTARY_PROFILE or APPLE_API_KEY_*)" >&2
  fi
else
  codesign --force --deep --sign - "$APP"
fi

ditto -c -k --keepParent "$APP" "$DIST/$NAME.zip"
STAGE=$(mktemp -d)
cp -R "$APP" "$STAGE/Braid.app"
ln -s /Applications "$STAGE/Applications"
hdiutil create -quiet -volname "Braid $VERSION" -srcfolder "$STAGE" -ov -format UDZO "$DIST/$NAME.dmg"
if [ -n "${SIGN_IDENTITY:-}" ]; then
  codesign --force --timestamp --sign "$SIGN_IDENTITY" "$DIST/$NAME.dmg"
  if [ "$CAN_NOTARIZE" = 1 ]; then
    notary "$DIST/$NAME.dmg"
    xcrun stapler staple "$DIST/$NAME.dmg"
  fi
fi
rm -rf "$STAGE" "$WORK"
echo "Built:"; ls -lh "$DIST/$NAME".*
