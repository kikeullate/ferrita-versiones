#!/bin/bash
# FFmpeg con solo los descodificadores que usan las páginas: el de Arch pesa 50 MB y arrastra otros cien.
# La versión tiene que ser la misma que en Arch, para que sirva a su complemento de GStreamer.
#   ffmpeg.sh TALLER
set -e -o pipefail
V=9.1 SHA=0ac7c9b9806b58eda00a528dcba316a2f33d291d949438900efa811d04b051bd
# Si lo que hay bajado no es lo que se espera (una descarga cortada), se baja otra vez en lugar de pararse siempre en la suma.
W=$1; t=$W/dl/ffmpeg-$V.tar.gz; mkdir -p $W/dl $W/web; [ "$(sha256sum $t 2>/dev/null | cut -d' ' -f1)" = $SHA ] || curl -sSfL --retry 3 https://codeload.github.com/FFmpeg/FFmpeg/tar.gz/refs/tags/n$V -o $t
[ "$(sha256sum $t | cut -d' ' -f1)" = $SHA ] || { echo "la suma de FFmpeg no coincide"; sha256sum $t; exit 1; }
f=$W/web/fuente-ffmpeg; [ -d $f ] || { mkdir -p $f.n; tar -C $f.n --strip-components=1 -xf $t; mv $f.n $f; }
D=h264,hevc,vp8,vp9,mpeg4,mjpeg,theora,flv,h263,mpeg1video,mpeg2video,aac,aac_latm,ac3,eac3,mp3,mp3float,mp2,opus,vorbis,flac,alac,pcm_s16le,pcm_s24le,pcm_f32le,pcm_mulaw,pcm_alaw
P=h264,hevc,vp8,vp9,av1,mpeg4video,mpegvideo,mjpeg,aac,aac_latm,ac3,mpegaudio,opus,vorbis,flac
mkdir -p $W/web/obra-ffmpeg; cd $W/web/obra-ffmpeg
$f/configure --prefix=/usr --enable-shared --disable-static --disable-everything --disable-programs --disable-doc --disable-autodetect --disable-network --disable-debug \
  --enable-decoder=$D --enable-parser=$P --enable-bsf=h264_mp4toannexb,hevc_mp4toannexb,vp9_superframe_split --enable-filter=yadif,buffer,buffersink --enable-pic
make -j$(nproc); rm -rf $W/web/ffmpeg $W/web/puesto-ffmpeg; make DESTDIR=$W/web/puesto-ffmpeg install
mkdir -p $W/web/ffmpeg/{lib,licencia}; for x in $W/web/puesto-ffmpeg/usr/lib/lib*.so.*; do case $x in *.so.*.*) ;; *) strip -o $W/web/ffmpeg/lib/$(basename $x) "$(realpath $x)";; esac; done
cp $f/LICENSE.md $f/COPYING.LGPLv2.1 $W/web/ffmpeg/licencia; ls -la $W/web/ffmpeg/lib
