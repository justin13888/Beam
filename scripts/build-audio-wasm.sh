#!/bin/sh
# Build the AC-3 and DTS decoders beam-web runs where the browser has none
# (ADR-0027), and put the module where beam-web imports it from. `mise run
# audio:wasm` and beam-web/Containerfile both run this.
#
# It is FFmpeg's own source, unpatched, under the LGPL: nothing but these two
# decoders is configured in, and scripts/audio-wasm.c is what calls them. Which
# codecs may be here is ADR-0027's to say, not this script's.
#
# Needs curl, make, a C compiler for FFmpeg's own build tools, and a wasi-sdk
# named by WASI_SDK_PATH.
set -eu
cd "$(dirname "$0")/.."
: "${WASI_SDK_PATH:?names the wasi-sdk to build with; use \`mise run audio:wasm\`}"

# The FFmpeg everything else here builds (`mise run check:ffmpeg-version`).
source=ffmpeg-9.1
sha256=1a4d394ae63d190a526cd052eb4415c156b5c5e2df37efab41a7de0b8fde2433

out=beam-web/src/lib/matroska/beam_audio.wasm
licence=beam-web/src/lib/matroska/beam_audio.LICENSE
root=$PWD
work=target/audio-wasm
stamp=$(cat scripts/build-audio-wasm.sh scripts/audio-wasm.c | cksum)
if [ -f "$out" ] && [ -f "$licence" ] && [ "$(cat "$work/stamp" 2> /dev/null)" = "$stamp" ]; then
    exit 0
fi

rm -rf "$work"
mkdir -p "$work"
archive="$work/$source.tar.xz"
curl --fail --silent --show-error --location --retry 5 --retry-all-errors \
    --output "$archive" "https://ffmpeg.org/releases/$source.tar.xz"
echo "$sha256  $archive" | sha256sum --check --quiet
tar -xf "$archive" -C "$work"

flags="--target=wasm32-wasip1 -O3 -msimd128"
cd "$work/$source"
# shellcheck disable=SC2086
if ! ./configure \
    --cc="$WASI_SDK_PATH/bin/clang" --ar="$WASI_SDK_PATH/bin/llvm-ar" \
    --ranlib="$WASI_SDK_PATH/bin/llvm-ranlib" --nm="$WASI_SDK_PATH/bin/llvm-nm" \
    --host-cc=cc --enable-cross-compile --target-os=none --arch=wasm32 \
    --extra-cflags="$flags" --extra-ldflags="$flags" \
    --disable-everything --disable-autodetect --disable-programs \
    --disable-doc --disable-debug --disable-network --disable-pthreads \
    --disable-avdevice --disable-avformat --disable-avfilter \
    --disable-swscale --disable-swresample --disable-runtime-cpudetect \
    --enable-decoder=ac3,dca > configure.log 2>&1; then
    tail -n 40 configure.log ffbuild/config.log >&2
    exit 1
fi
if ! make -j"${BEAM_AUDIO_WASM_JOBS:-4}" libavcodec/libavcodec.a \
    libavutil/libavutil.a > make.log 2>&1; then
    tail -n 40 make.log >&2
    exit 1
fi
# A library to call into rather than a program, holding no more memory than 32 MiB.
# shellcheck disable=SC2086
"$WASI_SDK_PATH/bin/clang" $flags -mexec-model=reactor -I. \
    -Wl,--gc-sections -Wl,--strip-all -Wl,--max-memory=33554432 \
    -o "$root/$work/beam_audio.wasm" "$root/scripts/audio-wasm.c" \
    libavcodec/libavcodec.a libavutil/libavutil.a -lm -lwasi-emulated-process-clocks
cd "$root"
# LGPL: the text goes wherever the module does (beam-web/vite.config.ts).
cp "$work/$source/COPYING.LGPLv2.1" "$licence"
rm -rf "${work:?}/$source" "$archive"
mv "$work/beam_audio.wasm" "$out"
echo "$stamp" > "$work/stamp"
