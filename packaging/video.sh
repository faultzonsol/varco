#!/usr/bin/env bash
# varco-video (crates/gpu/video), which goes beside the browser and its FFmpeg on Linux and decodes the videos of
# pages on the graphics card. FFmpeg's decoders are inside it, under the LGPL, from the published sources, which stay
# in <folder>/sources to be released with it. libva and libdrm are the system's: where they are missing it does not
# start, and FFmpeg decodes.
#
#   packaging/video.sh <folder>
#
# On Debian and Ubuntu: build-essential nasm pkg-config curl xz-utils libva-dev libdrm-dev.
set -euo pipefail

here=$(cd "$(dirname "$0")/.." && pwd)
mkdir -p "$1/sources" "$1/build"
out=$(cd "$1" && pwd)
prefix=$out/build/video
work=$out/build/video-work
jobs=${JOBS:-$(nproc)}

# The same as in ffmpeg.sh.
source=$out/sources/ffmpeg-9.1.tar.xz
[ -f "$source" ] || curl -fsSL --retry 3 -o "$source" https://ffmpeg.org/releases/ffmpeg-9.1.tar.xz
echo "1a4d394ae63d190a526cd052eb4415c156b5c5e2df37efab41a7de0b8fde2433  $source" | sha256sum -c --quiet

rm -rf "$work" "$prefix"
mkdir -p "$work"
tar -xf "$source" -C "$work"
cd "$work/ffmpeg-9.1"
./configure --prefix="$prefix" \
  --disable-everything --disable-autodetect --disable-programs --disable-doc --disable-debug --disable-network \
  --disable-avdevice --disable-avfilter --disable-swscale --disable-swresample \
  --enable-libdrm --enable-vaapi \
  --enable-protocol=fd,pipe \
  --enable-demuxer=mov,matroska \
  --enable-decoder=h264,hevc,vp8,vp9,av1 \
  --enable-parser=h264,hevc,vp8,vp9,av1 \
  --enable-hwaccel=h264_vaapi,hevc_vaapi,vp8_vaapi,vp9_vaapi,av1_vaapi \
  >configure.log || { tail -20 configure.log ffbuild/config.log; exit 1; }
make -j "$jobs" install >make.log 2>&1 || { tail -40 make.log; exit 1; }

${CC:-cc} -O2 -Wall -s -o "$out/varco-video" "$here/crates/gpu/video/varco-video.c" -I"$prefix/include" \
  $(pkg-config --cflags libva libdrm) -L"$prefix/lib" -lavformat -lavcodec -lavutil \
  $(pkg-config --libs libva-drm libva libdrm) -lm -lpthread
cp COPYING.LGPLv2.1 "$out/FFMPEG-LICENSE.txt"
ls -l "$out/varco-video"
