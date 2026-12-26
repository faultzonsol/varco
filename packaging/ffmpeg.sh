#!/usr/bin/env bash
# The FFmpeg that goes beside the browser and plays the videos and sounds of pages: only what the web uses, under
# the LGPL, from the published sources, which stay in <folder>/sources to be released with it.
#
#   packaging/ffmpeg.sh linux|windows <folder>
#
# On Debian and Ubuntu: build-essential nasm meson ninja-build pkg-config curl xz-utils, and for Windows
# gcc-mingw-w64-x86-64 g++-mingw-w64-x86-64.
set -euo pipefail

system=$1
mkdir -p "$2/sources" "$2/build"
out=$(cd "$2" && pwd)
prefix=$out/build/$system
jobs=${JOBS:-$(nproc)}

get() { # address, SHA-256
  local file=$out/sources/${1##*/}
  [ -f "$file" ] || curl -fsSL --retry 3 -o "$file" "$1"
  echo "$2  $file" | sha256sum -c --quiet
}
get https://ffmpeg.org/releases/ffmpeg-9.1.tar.xz 1a4d394ae63d190a526cd052eb4415c156b5c5e2df37efab41a7de0b8fde2433
get https://downloads.videolan.org/pub/videolan/dav1d/1.6.0/dav1d-1.6.0.tar.xz bf6e056c1260cd0de03bacc41a49c738809750c7c3544ec2629070dc512562b7

work=$out/build/$system-work
rm -rf "$work" "$prefix"
mkdir -p "$work"
for source in "$out"/sources/*.tar.xz; do tar -xf "$source" -C "$work"; done

# AV1, which FFmpeg does not decode by itself.
cross=()
if [ "$system" = windows ]; then cross=(--cross-file "$work/dav1d-1.6.0/package/crossfiles/x86_64-w64-mingw32.meson"); fi
meson setup "$work/dav1d" "$work/dav1d-1.6.0" "${cross[@]}" --prefix "$prefix" --libdir lib --buildtype release \
  --default-library static -Denable_tools=false -Denable_tests=false >/dev/null
ninja -C "$work/dav1d" -j "$jobs" install >/dev/null

target=()
if [ "$system" = windows ]; then
  target=(--enable-cross-compile --cross-prefix=x86_64-w64-mingw32- --arch=x86_64 --target-os=mingw32
    --extra-ldflags=-static)
fi
decoders=h264,hevc,vp8,vp9,libdav1d,theora,mpeg4,aac,aac_latm,mp3,mp3float,opus,vorbis,flac,alac
decoders+=,pcm_u8,pcm_s16le,pcm_s16be,pcm_s24le,pcm_s24be,pcm_s32le,pcm_f32le,pcm_alaw,pcm_mulaw
cd "$work/ffmpeg-9.1"
PKG_CONFIG_LIBDIR=$prefix/lib/pkgconfig ./configure "${target[@]}" --prefix="$prefix" \
  --pkg-config=pkg-config --pkg-config-flags=--static \
  --disable-everything --disable-autodetect --disable-network --disable-doc --disable-debug \
  --disable-ffplay --disable-ffprobe --disable-avdevice \
  --enable-libdav1d \
  --enable-protocol=file,pipe \
  --enable-demuxer=mov,matroska,ogg,mp3,aac,wav,flac \
  --enable-decoder="$decoders" \
  --enable-parser=h264,hevc,vp8,vp9,av1,mpeg4video,aac,aac_latm,mpegaudio,opus,vorbis,flac \
  --enable-encoder=rawvideo,pcm_f32le --enable-muxer=rawvideo,pcm_f32le \
  --enable-filter=fps,scale,format,premultiply,trim,atrim,aresample,aformat,atempo,null,anull,setpts,asetpts,hflip,vflip,transpose,rotate \
  >configure.log || { tail -20 configure.log ffbuild/config.log; exit 1; }
make -j "$jobs" >make.log 2>&1 || { tail -40 make.log; exit 1; }

program=ffmpeg$([ "$system" = windows ] && echo .exe || true)
cp "$program" "$out/$program"
if [ "$system" = windows ]; then x86_64-w64-mingw32-strip "$out/$program"; else strip "$out/$program"; fi
cp COPYING.LGPLv2.1 "$out/FFMPEG-LICENSE.txt"
cp "$work/dav1d-1.6.0/COPYING" "$out/DAV1D-LICENSE.txt"
ls -l "$out/$program"
