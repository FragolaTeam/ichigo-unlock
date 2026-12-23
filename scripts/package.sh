#!/usr/bin/env bash
# Bundles the release artefacts into dist/ichigo-unlock-<version>-x86_64-windows.zip
set -euo pipefail
cd "$(dirname "$0")/.."
[[ -f dist/ichigo-unlock.exe ]] || { echo "run scripts/build.sh first" >&2; exit 1; }
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n1)
OUT="dist/ichigo-unlock-${VERSION}-x86_64-windows.zip"
rm -f "$OUT"
zip -j "$OUT" dist/ichigo-unlock.exe dist/ichigo-unlock.exe.sha256 README.md LICENSE NOTICE docs/GAME_SUPPORT.md docs/PROTON.md
echo "Created $OUT"
