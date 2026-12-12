#!/bin/sh
# Regenerates THIRD-PARTY-LICENSES.md from Cargo.lock. Needs: cargo install cargo-about --locked
set -eu
cd "$(dirname "$0")/.."
cargo about generate about.hbs --locked -o THIRD-PARTY-LICENSES.md
echo "Wrote THIRD-PARTY-LICENSES.md ($(wc -l < THIRD-PARTY-LICENSES.md) lines)"
