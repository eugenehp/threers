#!/usr/bin/env bash
# The video cards' clips live outside the repository (forty MP4s are ~10 MB
# that every clone would carry): in a release named `site-media`, as one
# tarball the Pages build fetches (.github/workflows/pages.yml).
#
#   bash web/scripts/site-media.sh upload     # web/examples/clips/ → the release
#   bash web/scripts/site-media.sh fetch      # the release → web/examples/clips/
#
# Make the clips first: CLIPS_ONLY=1 node web/scripts/capture-thumbs.mjs
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
DIR="$ROOT/web/examples/clips"
TAG=site-media
ASSET=clips.tar

case "${1:-}" in
upload)
    ls "$DIR"/*.mp4 >/dev/null
    tmp="$(mktemp -d)"
    tar -C "$DIR" -cf "$tmp/$ASSET" .
    if ! gh release view "$TAG" >/dev/null 2>&1; then
        gh release create "$TAG" --title "Site media" --latest=false \
            --notes "Clips for the video cards on https://threers.dev/examples/, fetched by the Pages build. Not a release of threers."
    fi
    gh release upload "$TAG" "$tmp/$ASSET" --clobber
    echo "==> uploaded $(ls "$DIR"/*.mp4 | wc -l | tr -d ' ') clips ($(du -h "$tmp/$ASSET" | cut -f1)) to the $TAG release"
    rm -rf "$tmp"
    ;;
fetch)
    tmp="$(mktemp -d)"
    if gh release download "$TAG" -p "$ASSET" -D "$tmp" 2>/dev/null; then
        mkdir -p "$DIR"
        tar -C "$DIR" -xf "$tmp/$ASSET"
        echo "==> fetched $(ls "$DIR"/*.mp4 | wc -l | tr -d ' ') clips"
    else
        echo "==> no $TAG release: the cards stay pictures"
    fi
    rm -rf "$tmp"
    ;;
*)
    echo "usage: $0 upload|fetch" >&2
    exit 2
    ;;
esac
