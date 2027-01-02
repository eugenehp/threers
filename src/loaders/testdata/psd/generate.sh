#!/bin/sh
# The fixtures here, as ImageMagick 7 writes them: three layers over a flat
# picture (8 bits, run-length packed), the same kind at 16 bits, zipped and
# as a large document, two layers in CMYK, and a grey image with no layers. `src/loaders/psd/tests.rs` says what is in
# each.
set -e
cd "$(dirname "$0")"
magick -size 6x5 xc:'rgb(200,100,50)' -alpha opaque -depth 8 PNG32:base.png
magick -size 6x5 xc:none -fill 'rgba(0,0,255,0.5)' -draw 'rectangle 1,1 3,3' -depth 8 PNG32:spot.png
magick -size 6x5 gradient:'rgb(255,255,0)-rgb(0,64,128)' -alpha opaque -depth 8 PNG32:ramp.png
flat='( -clone 0--1 -background none -flatten ) -insert 0 -type TrueColorAlpha'
magick \( base.png -set label Base \) \( spot.png -set label 'Spot é' \) \( ramp.png -set label Ramp \) $flat -depth 8 three.psd
magick \( base.png -set label Base \) \( spot.png -set label Spot \) $flat -depth 16 deep.psd
magick \( base.png -set label Base \) \( spot.png -set label Spot \) $flat -depth 8 -compress Zip zip.psd
magick base.png -colorspace Gray -type Grayscale -depth 8 gray.psd
magick \( base.png -set label Base \) \( spot.png -set label Spot \) $flat -depth 8 big.psb
magick \( ramp.png -alpha off -set label Ramp \) \( base.png -alpha off -set label Base \) \( -clone 1 \) -insert 0 -colorspace CMYK -depth 8 cmyk.psd
rm base.png spot.png ramp.png
