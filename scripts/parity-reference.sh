#!/usr/bin/env bash
# Regenerate the MuJoCo references the parity test compares against, in the
# parity image (crates/threers-physics/parity/Dockerfile): MuJoCo built on
# Linux with GCC and -ffp-contract=off, as the port follows it.
#
#     scripts/parity-reference.sh [scene...]     # all scenes, or these
#
# The image is built (cached) from this checkout; see parity/entrypoint.sh
# for what is written.
set -euo pipefail
here=$(cd "$(dirname "$0")/.." && pwd)
docker build -t threers-parity -f "$here/crates/threers-physics/parity/Dockerfile" "$here/crates/threers-physics"
docker run --rm -v "$here":/threers threers-parity reference "$@"
