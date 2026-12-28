#!/bin/sh
# Build the FFmpeg the server image ships, into the prefix given (default
# /opt/ffmpeg). beam-server/Containerfile and .github/actions/setup-ffmpeg both
# run this, so CI tests the very build the image carries (ADR-0007).
#
# Beam reads media and never encodes video: it probes, makes scrub previews and
# listens for intros. So this holds the demuxers, decoders and parsers those
# three use, and the one encoder previews are written with. There is no other
# encoder, no muxer, no filter, no program, no network, and no protocol at all:
# beam-index hands FFmpeg an open file to read and never a name to open. Every
# library is FFmpeg's own except zlib, so the result is LGPL.
#
# A file whose codec is missing here cannot be indexed, so add to the lists
# before adding a format to VIDEO_EXTENSIONS; the format samples in
# beam-index/tests/fixtures/formats are tested against this build.
#
# Needs curl, xz, make, a C compiler, nasm, pkg-config, readelf and zlib's
# headers.
set -eu

# The release `ffmpeg-next` is pinned to (`mise run check:ffmpeg-version`). The
# checksum was taken from an archive whose signature by FFmpeg's release key,
# FCF9 86EA 15E6 E293 A564 4F10 B432 2F04 D676 58D8, was good; check a new one
# the same way before changing it.
source=ffmpeg-9.1
sha256=1a4d394ae63d190a526cd052eb4415c156b5c5e2df37efab41a7de0b8fde2433

prefix=${1:-/opt/ffmpeg}

# What reads each of VIDEO_EXTENSIONS (beam-domain's path_policy.rs).
demuxers=asf,avi,flv,matroska,mov,mpegps,mpegts,mpegtsraw,mpegvideo,ogg
# What a transport stream recognises a track it does not label by, and what
# reads the DV inside an AVI or a QuickTime file.
demuxers=$demuxers,aac,ac3,av1,dts,dvbsub,dvbtxt,eac3,h264,hevc,loas,m4v,mp3,truehd,vvc,dv

# The video those containers hold, then the pictures they carry as cover art.
decoders=h264,hevc,vvc,av1,vp3,vp4,vp5,vp6,vp6a,vp6f,vp7,vp8,vp9,theora
decoders=$decoders,mpeg1video,mpeg2video,mpegvideo,mpeg4,h261,h263,h263i,h263p
decoders=$decoders,msmpeg4v1,msmpeg4v2,msmpeg4v3,wmv1,wmv2,wmv3,wmv3image,vc1,vc1image
decoders=$decoders,mss1,mss2,mts2,flv,flashsv,flashsv2,svq1,svq3,rv10,rv20,rv30,rv40
decoders=$decoders,cinepak,indeo2,indeo3,indeo4,indeo5,msvideo1,msrle,rpza,smc,qtrle
decoders=$decoders,huffyuv,ffvhuff,ffv1,utvideo,lagarith,magicyuv,rawvideo,v210,yuv4
decoders=$decoders,dvvideo,prores,prores_raw,dnxhd,cfhd,hap,dirac,snow,cavs,jpeg2000
decoders=$decoders,mjpeg,mjpegb,tscc,tscc2,cscd,zmbv,apv
decoders=$decoders,png,apng,bmp,gif,webp,tiff
# The audio.
decoders=$decoders,aac,aac_latm,ac3,eac3,dca,truehd,mlp,flac,alac,als,vorbis,opus
decoders=$decoders,mp1,mp1float,mp2,mp2float,mp3,mp3float,mp3adu,mp3adufloat,mp3on4,mp3on4float
decoders=$decoders,wmav1,wmav2,wmapro,wmalossless,wmavoice,speex,nellymoser
decoders=$decoders,amrnb,amrwb,qcelp,evrc,qdm2,qdmc,mace3,mace6,gsm,gsm_ms,g723_1,truespeech
decoders=$decoders,cook,ra_144,ra_288,sipr,atrac1,atrac3,atrac3p,wavpack,tta,tak,ape
decoders=$decoders,s302m,dolby_e,dvaudio,imc,iac,on2avc
decoders=$decoders,adpcm_ms,adpcm_ima_wav,adpcm_ima_qt,adpcm_swf,adpcm_yamaha,adpcm_g722,adpcm_g726,adpcm_ct
decoders=$decoders,pcm_alaw,pcm_mulaw,pcm_bluray,pcm_dvd,pcm_u8,pcm_s8
decoders=$decoders,pcm_s16le,pcm_s16be,pcm_u16le,pcm_u16be,pcm_s24le,pcm_s24be,pcm_u24le,pcm_u24be
decoders=$decoders,pcm_s32le,pcm_s32be,pcm_u32le,pcm_u32be,pcm_s64le,pcm_s64be
decoders=$decoders,pcm_f16le,pcm_f24le,pcm_f32le,pcm_f32be,pcm_f64le,pcm_f64be

# What splits a raw stream into frames, for the codecs above.
parsers=aac,aac_latm,ac3,amr,apv,av1,bmp,cavsvideo,cook,dca,dirac,dnxhd,dolby_e,dvaudio
parsers=$parsers,ffv1,flac,g723_1,gif,gsm,h261,h263,h264,hevc,jpeg2000,mjpeg,mlp,mpeg4video
parsers=$parsers,mpegaudio,mpegvideo,opus,png,prores,prores_raw,rv34,sipr,tak,vc1,vorbis
parsers=$parsers,vp3,vp8,vp9,vvc,webp

# Scrub previews are JPEG sheets.
encoders=mjpeg

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
archive="$work/$source.tar.xz"
curl --fail --silent --show-error --location --retry 5 --retry-all-errors \
    --output "$archive" "https://ffmpeg.org/releases/$source.tar.xz"
echo "$sha256  $archive" | sha256sum --check --quiet
tar -xf "$archive" -C "$work"
cd "$work/$source"

# configure only warns about a name it does not know, and the format behind a
# misspelt one would be missing from the image.
for kind in demuxer decoder parser encoder; do
    eval "wanted=\$${kind}s"
    # shellcheck disable=SC2154
    known=$(./configure "--list-${kind}s" | tr -s ' \t' '\n')
    for name in $(echo "$wanted" | tr , ' '); do
        if ! echo "$known" | grep -qx "$name"; then
            echo "build-ffmpeg: $source has no $kind named $name" >&2
            exit 1
        fi
    done
done

if ! ./configure \
    --prefix="$prefix" \
    --enable-shared --disable-static \
    --disable-debug --disable-doc --disable-programs \
    --enable-small \
    --disable-everything --disable-autodetect --disable-network \
    --disable-avdevice --disable-avfilter \
    --enable-zlib \
    --enable-demuxer="$demuxers" \
    --enable-decoder="$decoders" \
    --enable-parser="$parsers" \
    --enable-encoder="$encoders" > configure.log 2>&1; then
    tail -n 40 configure.log ffbuild/config.log >&2
    exit 1
fi
if ! make -j"$(nproc)" > make.log 2>&1; then
    tail -n 60 make.log >&2
    exit 1
fi
make install > /dev/null
install -D -m 644 COPYING.LGPLv2.1 "$prefix/share/doc/ffmpeg/COPYING.LGPLv2.1"

# What was built, not what was asked for: configure turns on whatever a chosen
# part selects.
fail() {
    echo "build-ffmpeg: $1" >&2
    exit 1
}
enabled() { # KIND: the parts of it that were built
    # FRAME_THREAD_ENCODER is a helper of libavcodec's, not an encoder.
    sed -n "s/^CONFIG_\([A-Z0-9_]*\)_$1=yes\$/\1/p" ffbuild/config.mak \
        | grep -vx FRAME_THREAD | sort | tr '\n' ' '
}
license=$(sed -n 's/^#define FFMPEG_LICENSE "\(.*\)"$/\1/p' config.h)
[ "$license" = "LGPL version 2.1 or later" ] || fail "the licence is \"$license\""
[ "$(enabled ENCODER)" = "MJPEG " ] || fail "encoders were built: $(enabled ENCODER)"
for kind in MUXER PROTOCOL FILTER INDEV OUTDEV; do
    [ -z "$(enabled "$kind")" ] || fail "$kind parts were built: $(enabled "$kind")"
done
[ -z "$(ls "$prefix/bin" 2> /dev/null)" ] || fail "programs were installed"
for library in "$prefix"/lib/*.so; do
    for needed in $(readelf --dynamic "$library" | sed -n 's/.*(NEEDED).*\[\(.*\)\]$/\1/p'); do
        case "$needed" in
            libavutil.so.* | libavcodec.so.* | libavformat.so.* | libsw*.so.*) ;;
            libc.so.* | libm.so.* | ld-linux* | libz.so.*) ;;
            *) fail "$library links $needed" ;;
        esac
    done
done
echo "build-ffmpeg: $source is in $prefix ($license)"
