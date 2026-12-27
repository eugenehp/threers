#!/usr/bin/env bash
# Site media that lives outside the repository, in a release named
# `site-media` the Pages build fetches (.github/workflows/pages.yml):
#
# - clips.tar: the video cards' clips (forty MP4s are ~10 MB that every clone
#   would carry) → web/examples/clips/
# - quadruped.tar: the quadruped robot page's model (a 6.5 MB GLB and its
#   part list and tree) → web/quadruped/
# - workstation-data.tar.gz: data tables (floorplan, solids, materials, explode
#   offsets) → web/workstation/data/, for examples/chip_floorplan.rs, the
#   chip floorplan page (the site ships floorplan.json only) and
#   examples/workstation_teardown.rs
# - workstation-models.tar.gz: that teardown's meshopt GLBs, ~24 MB gzipped →
#   web/workstation/models/ (native examples only; not copied into the site)
# - workstation-textures.tar.gz: the logic board's 8K masks → web/workstation/textures/
# - glsl.tar: the WebGL2 shader recording (threers_glsl.bin) → web/glsl/,
#   which web/build-site.sh builds the site's wasm with (GLSL=1). Record it in
#   a real browser, on a Mac (a runner's software GL would not match):
#     GLSL_RECORD=1 SPLIT=1 VARIANT=full WEBGL=1 SPLATS=1 XR=1 UI=1 bash web/build.sh
#     node web/scripts/record-glsl.mjs
#   then upload it, and rebuild the wasm without GLSL_RECORD. Record again
#   after shaders change: stages the recording lacks are translated in the
#   browser, as without one.
#
#   bash web/scripts/site-media.sh upload [clips|quadruped|glsl|workstation-data|workstation-models|workstation-textures]   # folders → the release
#   bash web/scripts/site-media.sh fetch                      # the release → folders
#
# Upload sends the one named, or else each folder that has its files (and
# replaces that tarball, so name one to leave the other alone); fetch takes
# whichever tarballs the release has.
#
# Make the clips first: CLIPS_ONLY=1 node web/scripts/capture-thumbs.mjs
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
TAG=site-media

# asset name, folder, a file that must be there before an upload
SETS=(
    "clips.tar web/examples/clips *.mp4"
    "quadruped.tar web/quadruped quadruped-display.glb"
    "glsl.tar web/glsl threers_glsl.bin"
    "workstation-data.tar.gz web/workstation/data floorplan.json"
    "workstation-models.tar.gz web/workstation/models chassis.glb"
    "workstation-textures.tar.gz web/workstation/textures board_top.png"
)

# A `.tar.gz` asset is gzipped (the GLBs are meshopt buffers that still halve).
zflag() { case "$1" in *.gz) echo -z ;; esac; }

case "${1:-}" in
upload)
    if ! gh release view "$TAG" >/dev/null 2>&1; then
        gh release create "$TAG" --title "Site media" --latest=false \
            --notes "Media for https://threers.dev/ (the video cards' clips, demo models, the WebGL2 shader recording), fetched by the Pages build. Not a release of threers."
    fi
    tmp="$(mktemp -d)"
    for set in "${SETS[@]}"; do
        read -r asset dir probe <<<"$set"
        [ -n "${2:-}" ] && [ "${asset%%.*}" != "$2" ] && continue
        # shellcheck disable=SC2086
        if ! ls "$ROOT/$dir"/$probe >/dev/null 2>&1; then
            echo "==> $dir has no $probe: $asset left as it is"
            continue
        fi
        tar -C "$ROOT/$dir" $(zflag "$asset") -cf "$tmp/$asset" .
        gh release upload "$TAG" "$tmp/$asset" --clobber
        echo "==> uploaded $dir ($(du -h "$tmp/$asset" | cut -f1)) as $asset"
    done
    rm -rf "$tmp"
    ;;
fetch)
    tmp="$(mktemp -d)"
    for set in "${SETS[@]}"; do
        read -r asset dir _ <<<"$set"
        if gh release download "$TAG" -p "$asset" -D "$tmp" 2>/dev/null; then
            mkdir -p "$ROOT/$dir"
            tar -C "$ROOT/$dir" $(zflag "$asset") -xf "$tmp/$asset"
            echo "==> fetched $asset into $dir ($(ls "$ROOT/$dir" | wc -l | tr -d ' ') files)"
        else
            echo "==> no $asset in the $TAG release: $dir stays as it is"
        fi
    done
    rm -rf "$tmp"
    ;;
*)
    echo "usage: $0 upload|fetch" >&2
    exit 2
    ;;
esac
