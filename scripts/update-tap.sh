#!/bin/sh
# Updates the Homebrew tap (Vincent-Shih/homebrew-braid) for a published release.
#
#   scripts/update-tap.sh            # version from Cargo.toml
#   scripts/update-tap.sh 0.2.0      # a specific version
#   scripts/update-tap.sh --dry-run  # show the cask, do not push
#
# It downloads the macOS zip from the GitHub Release, computes its SHA-256, renders
# packaging/homebrew/braid.rb and pushes Casks/braid.rb to the tap. Publish the GitHub
# Release first. Needs git push access to the tap (for example `gh auth setup-git`).
set -eu
cd "$(dirname "$0")/.."

DRY=0; VERSION=""
for a in "$@"; do
  case "$a" in
    --dry-run) DRY=1 ;;
    -*) echo "unknown option: $a" >&2; exit 2 ;;
    *) VERSION="$a" ;;
  esac
done
[ -n "$VERSION" ] || VERSION=$(sed -n 's/^version *= *"\(.*\)"/\1/p' Cargo.toml | head -1)
REPO="Vincent-Shih/braid"
TAP="https://github.com/Vincent-Shih/homebrew-braid.git"
URL="https://github.com/$REPO/releases/download/v$VERSION/Braid-$VERSION-macos-universal.zip"

WORK=$(mktemp -d); trap 'rm -rf "$WORK"' EXIT
echo "Downloading $URL"
curl -fsSL -o "$WORK/braid.zip" "$URL" || { echo "error: release v$VERSION not found; publish it first" >&2; exit 1; }
SHA=$(shasum -a 256 "$WORK/braid.zip" | cut -d' ' -f1)
echo "sha256 $SHA"

git clone -q "$TAP" "$WORK/tap"
mkdir -p "$WORK/tap/Casks"
sed -e "s/@VERSION@/$VERSION/" -e "s/@SHA256@/$SHA/" packaging/homebrew/braid.rb > "$WORK/tap/Casks/braid.rb"

if [ "$DRY" = 1 ]; then cat "$WORK/tap/Casks/braid.rb"; echo "(dry run: nothing pushed)"; exit 0; fi

cd "$WORK/tap"
git add Casks/braid.rb
if git diff --cached --quiet; then echo "Tap already up to date for $VERSION."; exit 0; fi
git commit -q -m "braid $VERSION"
git push -q origin HEAD
echo "Tap updated to $VERSION."
