#!/bin/sh
# Braid installer for macOS and Linux.
#
#   curl -fsSL https://raw.githubusercontent.com/Vincent-Shih/braid/main/install.sh | sh
#
# Options (or environment variables):
#   --version X.Y.Z   install a specific release          (BRAID_VERSION)
#   --prefix DIR      Linux install prefix, default ~/.local (BRAID_PREFIX)
#   --uninstall       remove a previous installation
set -e

REPO="Vincent-Shih/braid"
VERSION="${BRAID_VERSION:-latest}"
PREFIX="${BRAID_PREFIX:-$HOME/.local}"
UNINSTALL=0

while [ $# -gt 0 ]; do
  case "$1" in
    --version) VERSION="$2"; shift 2 ;;
    --prefix) PREFIX="$2"; shift 2 ;;
    --uninstall) UNINSTALL=1; shift ;;
    -h|--help) sed -n '2,11p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
    *) echo "unknown option: $1" >&2; exit 1 ;;
  esac
done

OS=$(uname -s)
ARCH=$(uname -m)
case "$ARCH" in arm64|aarch64) ARCH=aarch64 ;; x86_64|amd64) ARCH=x86_64 ;; *) echo "unsupported architecture: $ARCH" >&2; exit 1 ;; esac

say() { printf '%s\n' "$*"; }

# ---------- uninstall ----------
if [ "$UNINSTALL" = 1 ]; then
  case "$OS" in
    Darwin) rm -rf /Applications/Braid.app "$HOME/Applications/Braid.app"; say "Removed Braid.app" ;;
    Linux)
      rm -f "$PREFIX/bin/braid" "$PREFIX/share/applications/braid.desktop"
      rm -f "$PREFIX"/share/icons/hicolor/*/apps/braid.png
      rm -rf "$PREFIX/share/doc/braid"
      say "Removed Braid from $PREFIX" ;;
  esac
  say "Your settings in ~/.config/braid were kept."
  exit 0
fi

# ---------- installing from an unpacked release (tarball contents) ----------
HERE=$(cd "$(dirname "$0")" 2>/dev/null && pwd || echo .)
if [ "$OS" = Linux ] && [ -x "$HERE/bin/braid" ]; then
  SRC="$HERE"
else
  # ---------- download ----------
  command -v curl >/dev/null 2>&1 || { echo "curl is required" >&2; exit 1; }
  if [ "$VERSION" = latest ]; then
    VERSION=$(curl -fsSLI -o /dev/null -w '%{url_effective}' "https://github.com/$REPO/releases/latest" | sed 's|.*/tag/v\{0,1\}||')
    [ -n "$VERSION" ] || { echo "could not determine the latest version" >&2; exit 1; }
  fi
  VERSION=${VERSION#v}
  BASE="https://github.com/$REPO/releases/download/v$VERSION"
  case "$OS" in
    Darwin) FILE="Braid-$VERSION-macos-universal.zip" ;;
    Linux)  FILE="braid-$VERSION-linux-$ARCH.tar.gz" ;;
    *) echo "unsupported system: $OS (see the README for Windows)" >&2; exit 1 ;;
  esac
  TMP=$(mktemp -d); trap 'rm -rf "$TMP"' EXIT
  if [ -n "$BRAID_ARCHIVE" ]; then cp "$BRAID_ARCHIVE" "$TMP/$FILE"; else
    say "Downloading Braid $VERSION ($FILE)…"
    curl -fSL --progress-bar -o "$TMP/$FILE" "$BASE/$FILE"
    if curl -fsSL -o "$TMP/SHA256SUMS" "$BASE/SHA256SUMS" 2>/dev/null; then
      want=$(grep " $FILE\$" "$TMP/SHA256SUMS" | cut -d' ' -f1)
      if command -v shasum >/dev/null 2>&1; then got=$(shasum -a 256 "$TMP/$FILE" | cut -d' ' -f1); else got=$(sha256sum "$TMP/$FILE" | cut -d' ' -f1); fi
      [ -z "$want" ] || [ "$want" = "$got" ] || { echo "checksum mismatch for $FILE" >&2; exit 1; }
    fi
  fi
  case "$FILE" in
    *.zip) unzip -q "$TMP/$FILE" -d "$TMP/x" ;;
    *.tar.gz) mkdir "$TMP/x" && tar -xzf "$TMP/$FILE" -C "$TMP/x" ;;
  esac
  SRC="$TMP/x"; [ "$OS" = Linux ] && SRC=$(echo "$TMP"/x/braid-*)
fi

# ---------- install ----------
case "$OS" in
  Darwin)
    DEST=/Applications; [ -w "$DEST" ] || { DEST="$HOME/Applications"; mkdir -p "$DEST"; }
    rm -rf "$DEST/Braid.app"
    cp -R "$SRC/Braid.app" "$DEST/Braid.app"
    xattr -dr com.apple.quarantine "$DEST/Braid.app" 2>/dev/null || true
    say "Installed $DEST/Braid.app"
    ;;
  Linux)
    mkdir -p "$PREFIX"
    cp -R "$SRC/bin" "$SRC/share" "$PREFIX/"
    command -v update-desktop-database >/dev/null 2>&1 && update-desktop-database "$PREFIX/share/applications" 2>/dev/null || true
    command -v gtk-update-icon-cache >/dev/null 2>&1 && gtk-update-icon-cache -q -t "$PREFIX/share/icons/hicolor" 2>/dev/null || true
    say "Installed to $PREFIX (binary: $PREFIX/bin/braid)"
    case ":$PATH:" in *":$PREFIX/bin:"*) ;; *) say "Add $PREFIX/bin to your PATH to run 'braid' from a terminal." ;; esac
    ;;
esac
say "Done. Run 'braid' (Linux) or open Braid from Applications (macOS)."
