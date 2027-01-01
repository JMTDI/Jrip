#!/usr/bin/env bash
# Builds the bundled audio tools from pinned sources:
#   <out>/binaries/jrip-ffmpeg-<target>  minimal static FFmpeg (LGPL)
#   <out>/libs/<jripcdio library>        libcdio + libcdio-paranoia (GPL-3)
# Needs a C compiler, make, pkg-config and curl. nasm is optional (faster FFmpeg).
# Usage: scripts/build-deps.sh [out-dir]   (default: src-tauri)
set -euo pipefail

ROOT=$(cd "$(dirname "$0")/.." && pwd)
OUT=${1:-"$ROOT/src-tauri"}
CACHE=${JRIP_BUILD_CACHE:-"$HOME/.cache/jrip-build"}
SRC="$CACHE/src"

EXE=""
case "$(uname -s)" in
  Linux)
    OS=linux
    TARGET=${TARGET:-$(uname -m)-unknown-linux-gnu}
    ;;
  Darwin)
    OS=macos
    ARCH=$(uname -m)
    if [ "$ARCH" = arm64 ]; then ARCH=aarch64; fi
    TARGET=${TARGET:-$ARCH-apple-darwin}
    export MACOSX_DEPLOYMENT_TARGET=${MACOSX_DEPLOYMENT_TARGET:-10.15}
    ;;
  MINGW* | MSYS*)
    OS=windows
    EXE=.exe
    TARGET=${TARGET:-x86_64-pc-windows-msvc}
    ;;
  *)
    echo "Unsupported system: $(uname -s)" >&2
    exit 1
    ;;
esac
JOBS=$(nproc 2>/dev/null || sysctl -n hw.ncpu)
PREFIX="$CACHE/prefix-$TARGET"
BUILD="$CACHE/build-$TARGET"
mkdir -p "$SRC" "$PREFIX" "$BUILD" "$OUT/binaries" "$OUT/libs"
export PKG_CONFIG_PATH="$PREFIX/lib/pkgconfig"

sha256() {
  if command -v sha256sum >/dev/null; then sha256sum "$1"; else shasum -a 256 "$1"; fi | cut -d' ' -f1
}

fetch() { # file sha256 url
  local file="$SRC/$1"
  if [ ! -f "$file" ]; then
    echo "==> Downloading $1"
    curl -fsSL --retry 3 -o "$file.part" "$3"
    mv "$file.part" "$file"
  fi
  if [ "$(sha256 "$file")" != "$2" ]; then
    echo "Checksum mismatch for $file" >&2
    exit 1
  fi
}

fetch ffmpeg-9.1.tar.xz 1a4d394ae63d190a526cd052eb4415c156b5c5e2df37efab41a7de0b8fde2433 \
  https://ffmpeg.org/releases/ffmpeg-9.1.tar.xz
fetch lame-3.101.tar.gz 7578af6eebd578b2bd64e468fac4ae1f03670a7e028166e67f855674b9b6aeac \
  https://downloads.sourceforge.net/project/lame/lame/3.101/lame-3.101.tar.gz
fetch libcdio-2.4.0.tar.bz2 8e6a305f81e45a78b41ce696d34497cc208d97075469d7304c11a6d44bf006ac \
  https://github.com/libcdio/libcdio/releases/download/2.4.0/libcdio-2.4.0.tar.bz2
fetch libcdio-paranoia-10.2+2.0.2.tar.bz2 186892539dedd661276014d71318c8c8f97ecb1250a86625256abd4defbf0d0c \
  https://github.com/libcdio/libcdio-paranoia/releases/download/release-10.2%2B2.0.2/libcdio-paranoia-10.2%2B2.0.2.tar.bz2
fetch libogg-1.3.6.tar.xz 5c8253428e181840cd20d41f3ca16557a9cc04bad4a3d04cce84808677fa1061 \
  https://downloads.xiph.org/releases/ogg/libogg-1.3.6.tar.xz
fetch libvorbis-1.3.7.tar.xz b33cc4934322bcbf6efcbacf49e3ca01aadbea4114ec9589d1b1e9d20f72954b \
  https://downloads.xiph.org/releases/vorbis/libvorbis-1.3.7.tar.xz
fetch opus-1.6.1.tar.gz 6ffcb593207be92584df15b32466ed64bbec99109f007c82205f0194572411a1 \
  https://downloads.xiph.org/releases/opus/opus-1.6.1.tar.gz
# Only Windows builds it, but every platform fetches it: releases ship the sources from Linux.
fetch libiconv-1.19.1.tar.gz 9a06844846d664d7122161700c10a64480d7c7bcead3091925a785b38c91edab \
  https://ftpmirror.gnu.org/libiconv/libiconv-1.19.1.tar.gz

unpack() { # tarball; prints the source directory
  local dir="$BUILD/${1%.tar.*}"
  rm -rf "$dir"
  tar -xf "$SRC/$1" -C "$BUILD"
  echo "$dir"
}

run() { # log command...
  local log=$1
  shift
  "$@" >"$log" 2>&1 || {
    tail -n 60 "$log" >&2
    exit 1
  }
}

library() { # tarball configure-options...
  local tarball=$1
  shift
  if [ -f "$PREFIX/.built-$tarball" ]; then return; fi
  echo "==> Building ${tarball%.tar.*}"
  local dir
  dir=$(unpack "$tarball")
  (
    cd "$dir"
    # libvorbis passes a linker flag that current Apple toolchains reject.
    if [ "$OS" = macos ]; then sed -i.orig 's/-force_cpusubtype_ALL//g' configure; fi
    run configure.log ./configure --prefix="$PREFIX" --disable-shared --enable-static --with-pic "$@"
    run make.log make -C "${SUBDIR:-.}" -j"$JOBS"
    run install.log make -C "${SUBDIR:-.}" install
  )
  touch "$PREFIX/.built-$tarball"
}

library libogg-1.3.6.tar.xz
library libvorbis-1.3.7.tar.xz --with-ogg="$PREFIX" --disable-oggtest --disable-docs --disable-examples
library opus-1.6.1.tar.gz --disable-doc --disable-extra-programs
# LAME's ID3 code (unused here) has a type mismatch that GCC 14+ rejects.
library lame-3.101.tar.gz --disable-frontend --disable-decoder \
  CPPFLAGS=-Wno-error=incompatible-pointer-types
# libcdio needs iconv to decode CD-TEXT. Linux and macOS have it built in.
cdio_options=()
if [ "$OS" = windows ]; then
  library libiconv-1.19.1.tar.gz
  cdio_options+=(--with-libiconv-prefix="$PREFIX")
fi
library libcdio-2.4.0.tar.bz2 --disable-cxx --disable-example-progs --without-cd-drive \
  --without-cd-info --without-cdda-player --without-cd-read --without-iso-info --without-iso-read \
  --without-versioned-libs ${cdio_options[@]+"${cdio_options[@]}"}
# Only the libraries: the cd-paranoia program is not needed, and GCC 15+ rejects its getopt.c.
SUBDIR=lib library libcdio-paranoia-10.2+2.0.2.tar.bz2 --disable-cxx --disable-example-progs

ffmpeg_bin="$OUT/binaries/jrip-ffmpeg-$TARGET$EXE"
if [ ! -f "$PREFIX/.built-ffmpeg-9.1" ]; then
  echo "==> Building ffmpeg-9.1"
  dir=$(unpack ffmpeg-9.1.tar.xz)
  extra=()
  case "$TARGET" in
    x86_64*) command -v nasm >/dev/null || extra+=(--disable-x86asm) ;;
  esac
  if [ "$OS" = windows ]; then extra+=(--extra-ldflags=-static); fi
  (
    cd "$dir"
    run configure.log ./configure --prefix="$PREFIX" --pkg-config-flags=--static \
      --extra-cflags="-I$PREFIX/include" --extra-ldflags="-L$PREFIX/lib" \
      --disable-everything --disable-autodetect --disable-doc --disable-debug --disable-network \
      --disable-ffplay --disable-ffprobe --disable-avdevice --disable-swscale --enable-small \
      --enable-libmp3lame --enable-libopus --enable-libvorbis \
      --enable-encoder=flac,alac,pcm_s16le,pcm_s16be,wavpack,libmp3lame,aac,libopus,libvorbis,wmav2 \
      --enable-decoder=flac,alac,pcm_s16le,pcm_s16be,wavpack,mp3,mp3float,aac,opus,vorbis,wmav2 \
      --enable-muxer=flac,ipod,mov,wav,aiff,wv,mp3,opus,ogg,asf,ffmetadata,pcm_s16le,null \
      --enable-demuxer=flac,mov,wav,aiff,wv,mp3,ogg,asf,ffmetadata,pcm_s16le \
      --enable-parser=flac,mpegaudio,aac,opus,vorbis \
      --enable-filter=aresample,aformat,anull,atrim,null,format,trim \
      --enable-protocol=file,pipe \
      ${extra[@]+"${extra[@]}"}
    run make.log make -j"$JOBS" ffmpeg$EXE
    cp ffmpeg$EXE "$PREFIX/ffmpeg$EXE"
  )
  touch "$PREFIX/.built-ffmpeg-9.1"
fi
cp "$PREFIX/ffmpeg$EXE" "$ffmpeg_bin"

echo "==> Linking jripcdio"
# Libraries libcdio itself needs (iconv, frameworks), from its libtool file.
deps=()
# shellcheck disable=SC2013 # the value is a space-separated list of flags
for flag in $(sed -n "s/^dependency_libs='\(.*\)'$/\1/p" "$PREFIX/lib/libcdio.la"); do
  case "$flag" in
    *.la)
      name=${flag##*/lib}
      deps+=("-l${name%.la}")
      ;;
    *) deps+=("$flag") ;;
  esac
done
archives=("$PREFIX/lib/libcdio_paranoia.a" "$PREFIX/lib/libcdio_cdda.a" "$PREFIX/lib/libcdio.a")
case "$OS" in
  linux)
    lib="$OUT/libs/libjripcdio.so"
    ${CC:-cc} -shared -o "$lib" -Wl,-z,defs -Wl,--whole-archive "${archives[@]}" -Wl,--no-whole-archive \
      ${deps[@]+"${deps[@]}"} -lm
    strip --strip-unneeded "$lib" "$ffmpeg_bin"
    ;;
  macos)
    lib="$OUT/libs/libjripcdio.dylib"
    force=()
    for a in "${archives[@]}"; do force+=("-Wl,-force_load,$a"); done
    ${CC:-cc} -dynamiclib -install_name @rpath/libjripcdio.dylib -o "$lib" "${force[@]}" \
      ${deps[@]+"${deps[@]}"} -framework CoreFoundation -framework IOKit -framework DiskArbitration
    strip -x "$lib" "$ffmpeg_bin"
    codesign --force --sign - "$lib" "$ffmpeg_bin"
    ;;
  windows)
    lib="$OUT/libs/jripcdio.dll"
    ${CC:-gcc} -shared -static -o "$lib" -Wl,--export-all-symbols -Wl,--whole-archive "${archives[@]}" \
      -Wl,--no-whole-archive -L"$PREFIX/lib" ${deps[@]+"${deps[@]}"} -lwinmm
    strip --strip-unneeded "$lib" "$ffmpeg_bin"
    ;;
esac

ls -l "$ffmpeg_bin" "$lib"
