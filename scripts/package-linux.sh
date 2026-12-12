#!/bin/sh
# Builds Braid in release mode on this machine's architecture and writes
#   dist/braid-<version>-linux-<arch>.tar.gz   (portable tarball + install.sh)
#   dist/braid_<version>_<debarch>.deb         (Debian / Ubuntu package, if dpkg-deb is available)
# <arch> is x86_64 or aarch64. Run it on each architecture you want to ship (CI does this).
set -e
cd "$(dirname "$0")/.."
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
ARCH=$(uname -m)
case "$ARCH" in
  x86_64|amd64) ARCH=x86_64; DEBARCH=amd64 ;;
  aarch64|arm64) ARCH=aarch64; DEBARCH=arm64 ;;
  *) echo "unsupported architecture: $ARCH" >&2; exit 1 ;;
esac
DIST=dist
mkdir -p "$DIST"

cargo build --release --locked
BIN=target/release/braid

# Lay the files out the way they will be installed (relative to a prefix).
stage() {
  root="$1"; prefix="$2"
  install -Dm755 "$BIN" "$root$prefix/bin/braid"
  install -Dm644 packaging/linux/braid.desktop "$root$prefix/share/applications/braid.desktop"
  for s in 48 128 256 512; do
    install -Dm644 "packaging/icon/braid-$s.png" "$root$prefix/share/icons/hicolor/${s}x${s}/apps/braid.png"
  done
  install -Dm644 LICENSE "$root$prefix/share/doc/braid/LICENSE"
  install -Dm644 THIRD-PARTY-LICENSES.md "$root$prefix/share/doc/braid/THIRD-PARTY-LICENSES.md"
}

# --- tarball ---
NAME="braid-$VERSION-linux-$ARCH"
TMP=$(mktemp -d)
stage "$TMP/$NAME" ""
install -m755 install.sh "$TMP/$NAME/install.sh"
cp LICENSE THIRD-PARTY-LICENSES.md README.md "$TMP/$NAME/"
tar -C "$TMP" -czf "$DIST/$NAME.tar.gz" "$NAME"
rm -rf "$TMP"

# --- .deb ---
if command -v dpkg-deb >/dev/null 2>&1; then
  TMP=$(mktemp -d)
  stage "$TMP" /usr
  mkdir -p "$TMP/DEBIAN"
  SIZE=$(du -sk "$TMP/usr" | cut -f1)
  cat > "$TMP/DEBIAN/control" <<CTL
Package: braid
Version: $VERSION
Section: devel
Priority: optional
Architecture: $DEBARCH
Maintainer: Vincent Shih <noreply@users.noreply.github.com>
Installed-Size: $SIZE
Depends: libc6, git, libxkbcommon0, libxkbcommon-x11-0, libwayland-client0, libx11-xcb1, libxcb1, libfontconfig1, libvulkan1
Recommends: openssh-client, mesa-vulkan-drivers
Homepage: https://github.com/Vincent-Shih/braid
Description: Fast, native Git client with a commit graph
 Braid is a graphical Git client written in Rust with GPUI. It draws a
 colour-coded commit graph, resolves merge conflicts in the app, opens several
 repositories in tabs and can work on repositories over SSH.
CTL
  dpkg-deb --root-owner-group --build "$TMP" "$DIST/braid_${VERSION}_${DEBARCH}.deb" >/dev/null
  rm -rf "$TMP"
fi
echo "Built:"; ls -lh "$DIST" | grep -E "braid[-_]$VERSION"
