#!/bin/sh
# Re-export TemporalAaPass's learned resolve from trained rlx-taa weights.
#
#   scripts/export-learned-taa.sh WEIGHTS [MAX_W MAX_H]
#
# WEIGHTS is an `rlx-taa train` checkpoint (best.weights). MAX_W × MAX_H is the
# largest frame the shader runs at (default 1920 1080; multiples of 4); past it
# the pass falls back to its hand-written resolve. Writes
# src/postprocessing/learned_taa/net.{wgsl,json,weights,compose}: the network,
# and the weights of its full-resolution filter branch, which runs in the
# resolve's fragment shader (empty for a network without one). F16=1 exports
# the convolutions in 16-bit floats; it measured slower on Apple GPUs.
#
# Needs the sibling checkouts: RLX_MODELS (rlx-models, which has rlx-taa) and
# RLX (rlx, which has rlx-bake and rlx-shader), defaulting to ../rlx-models and
# ../rlx. Training data comes from `cargo run --release --example aa_dataset`;
# see docs/headless-render.md, "Learned temporal".
set -eu
ROOT=$(cd "$(dirname "$0")/.." && pwd)
WEIGHTS=$(cd "$(dirname "$1")" && pwd)/$(basename "$1")
MAX_W=${2:-1920}
MAX_H=${3:-1080}
RLX=${RLX:-$ROOT/../rlx}
RLX_MODELS=${RLX_MODELS:-$ROOT/../rlx-models}
OUT=$ROOT/src/postprocessing/learned_taa
WORK=$ROOT/.scratch/learned-taa-export
mkdir -p "$WORK"
rm -f "$WORK/net.compose"
export CARGO_TARGET_DIR=$ROOT/target-learned-taa

(cd "$RLX_MODELS" && cargo run -q --release -p rlx-taa -- export \
    --weights "$WEIGHTS" --size "$MAX_W" "$MAX_H" --out "$WORK/net")
(cd "$RLX" && cargo run -q --release -p rlx-bake -- \
    "$WORK/net.graph.json" --weights "$WORK/net.safetensors" --opt merge -o "$WORK/net.rlx" >/dev/null)
(cd "$RLX" && cargo run -q --release -p rlx-bake -- shader "$WORK/net.rlx" -o "$OUT/net" --dynamic ${F16:+--f16})
cp "$WORK/net.compose" "$OUT/net.compose"
