#!/usr/bin/env bash
# Writes release notes for a tag: the commit subjects since the previous v* tag.
# Release notes are generated from the project history's "generate release notes", so CI uses this.
# Usage: scripts/release_notes.sh <tag> <output-file>
set -euo pipefail
cd "$(dirname "$0")/.."

TAG="${1:?usage: release_notes.sh <tag> <output-file>}"
OUT="${2:?usage: release_notes.sh <tag> <output-file>}"

git rev-parse --verify --quiet "refs/tags/$TAG" >/dev/null || { echo "error: tag '$TAG' not found (is the clone shallow?)" >&2; exit 1; }

PREV=$(git describe --tags --abbrev=0 --match 'v*' "$TAG^" 2>/dev/null || true)
RANGE="$TAG"
[[ -n "$PREV" ]] && RANGE="$PREV..$TAG"

{
    echo "## What's changed"
    echo
    git log --no-merges --pretty='- %s (%h)' "$RANGE"
    if [[ -n "$PREV" && -n "${GITHUB_REPOSITORY:-}" ]]; then
        echo
        echo "**Full changelog**: https://github.com/${GITHUB_REPOSITORY}/compare/${PREV}...${TAG}"
    fi
} > "$OUT"

echo "Wrote $OUT ($(wc -l < "$OUT") lines, range: $RANGE)"
