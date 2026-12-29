#!/bin/sh
# Write `formats/` and the MPEG fixtures beside this file. The README says
# what each is for. Run it in a container, whose FFmpeg has every encoder used:
#
#   podman run --rm -v "$PWD/beam-index/tests/fixtures:/f:z" docker.io/debian:trixie-slim \
#       sh /f/generate.sh
set -eu
apt-get update -qq > /dev/null
apt-get install -y -qq --no-install-recommends ffmpeg > /dev/null 2>&1
cd "$(dirname "$0")"
mkdir -p formats
make_sample() { # extension, then the codec and format arguments
    out="formats/sample.$1"; shift
    ffmpeg -nostdin -hide_banner -loglevel error -y \
        -f lavfi -i "testsrc2=size=128x96:rate=25:duration=1.5" \
        -f lavfi -i "sine=frequency=440:duration=1.5:sample_rate=44100" \
        -map_metadata -1 -fflags +bitexact -flags:v +bitexact -flags:a +bitexact \
        -pix_fmt yuv420p -g 5 "$@" "$out"
}
x264="-c:v libx264 -preset veryfast -crf 40"
make_sample mp4 $x264 -c:a aac -b:a 24k
make_sample m4v -c:v mpeg4 -q:v 20 -c:a aac -b:a 24k -f mp4
make_sample f4v $x264 -c:a libmp3lame -b:a 32k -f f4v
make_sample 3gp -c:v h263 -s 128x96 -q:v 20 -c:a aac -b:a 24k -f 3gp
make_sample mov -c:v prores_ks -r 5 -profile:v proxy -pix_fmt yuv422p10le -q:v 30 -c:a pcm_s16le -ar 8000
make_sample mkv -c:v libx265 -preset ultrafast -x265-params log-level=none -crf 40 -c:a eac3 -b:a 32k
make_sample webm -c:v libvpx -b:v 30k -c:a libvorbis -q:a 0
make_sample avi -c:v msmpeg4 -q:v 20 -c:a libmp3lame -b:a 32k
make_sample divx -c:v mpeg4 -q:v 20 -c:a ac3 -b:a 48k -f avi
make_sample ts $x264 -c:a ac3 -b:a 48k -f mpegts
make_sample m2ts -c:v libx265 -preset ultrafast -x265-params log-level=none -crf 40 -c:a ac3 -b:a 48k -f mpegts -mpegts_m2ts_mode 1
make_sample mts $x264 -c:a mp2 -b:a 32k -f mpegts -mpegts_m2ts_mode 1
make_sample flv -c:v flv -q:v 20 -c:a libmp3lame -b:a 32k
make_sample wmv -c:v wmv2 -q:v 20 -c:a wmav2 -b:a 32k -f asf
make_sample asf -c:v wmv1 -q:v 20 -c:a wmav1 -b:a 32k -f asf
make_sample ogv -c:v libtheora -q:v 1 -c:a libvorbis -q:a 0 -f ogg
make_sample mpg -c:v mpeg2video -q:v 20 -c:a mp2 -b:a 32k -f vob
make_sample mpeg -c:v mpeg1video -q:v 20 -c:a mp2 -b:a 32k -f mpeg

# The rest: what a test needs that no sample above has.
video() { echo "testsrc2=size=64x64:rate=25:duration=$1"; }
bitexact="-fflags +bitexact -flags:v +bitexact"
printf ';FFMETADATA1\n[CHAPTER]\nTIMEBASE=1/1000\nSTART=0\nEND=1000\ntitle=Opening\n[CHAPTER]\nTIMEBASE=1/1000\nSTART=1000\nEND=2500\ntitle=Part A\n[CHAPTER]\nTIMEBASE=1/1000\nSTART=2500\nEND=3000\ntitle=Ending\n' > /tmp/chapters.txt
FF="ffmpeg -nostdin -hide_banner -loglevel error -y"
$FF -f lavfi -i "$(video 3)" -i /tmp/chapters.txt $bitexact -map_chapters 1 -c:v mpeg2video -q:v 20 mpeg2video_chapters.mkv
$FF -f lavfi -i "$(video 1)" $bitexact -c:v mpeg4 -q:v 20 -live 1 mpeg4_live.mkv
$FF -f lavfi -i "color=black:size=64x64:rate=25:duration=6,format=yuv420p,geq=lum=16+N:cb=128:cr=128" $bitexact -c:v mpeg2video -q:v 4 -output_ts_offset 10 -muxdelay 0 -muxpreload 0 -f mpegts mpeg2video_from_10s.ts
