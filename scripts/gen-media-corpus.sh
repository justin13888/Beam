#!/usr/bin/env bash
# gen-media-corpus.sh [-s SEED] [-n SCALE] OUT -- a large, messy media library
# for the `scan_at_scale` end-to-end case (#523), built deterministically.
#
# OUT must not exist yet. The tree it creates mirrors what a real home or
# commercial library holds on day one:
#
#   * movies in odd containers (MP4, Matroska, QuickTime, MPEG-TS, M2TS, FLV,
#     AVI, MPEG-PS) and codecs (H.264/AAC, MPEG-2/MP2), with subtitles,
#     artwork, extras folders, trailers and samples beside them;
#   * multi-part movies (`- CD1`, `- CD2`);
#   * series numbered by season (`S01E02`, `1x02`) and absolutely
#     (`[Group] Show - 012`), plus files in a season folder that name no
#     episode, which no path can classify;
#   * DVD (`VIDEO_TS/`) and Blu-ray (`BDMV/`) disc structures;
#   * empty, truncated, corrupted, garbage and sparse files named as video;
#   * Unicode names (accents, CJK, right-to-left, emoji, decomposed accents)
#     and names that are not valid UTF-8 at all;
#   * deep folder chains, NAS housekeeping folders, hidden files, junk;
#   * symbolic links that loop, dangle, escape the library or point at media.
#
# Every video is a hard link to one of a handful of tiny FFmpeg-rendered
# sources (or broken variants of them) kept in the hidden `OUT/.sources/`,
# which the indexer never reads; the one sparse file is a hole. So the default
# scale's roughly 13,000 entries cost a few megabytes of disk.
#
# SEED (default 1) chooses every title, year and container; the same SEED and
# SCALE produce the same tree, byte for byte, on every run. SCALE (default 1)
# multiplies the number of titles of every kind.
#
# On stdout, one `name=value` line per count of what the tree holds, as a
# person reading it would classify it -- what a scan of it must report:
#
#   entries          every path beneath OUT, sources included
#   indexed_files    files a scan indexes: media outside extras and hidden
#                    folders, and each disc's main-title stream file
#   movie_files      ... of which belong to a movie
#   episode_files    ... of which belong to an episode
#   unclassified_files  ... of which belong to no title: in a season folder
#                    but naming no episode, or holding no readable media
#   broken_files     ... of which hold no readable media
#   invalid_utf8_files  ... of which have a name that is not valid UTF-8
#   movie_titles     distinct movies
#   show_titles      distinct shows
#
# Needs an FFmpeg CLI with libx264, AAC, MPEG-2 video and MP2 on PATH -- what
# the e2e-server tier already requires.
set -euo pipefail

seed=1
scale=1
while getopts 's:n:' opt; do
    case "$opt" in
        s) seed=$OPTARG ;;
        n) scale=$OPTARG ;;
        *) echo "usage: $0 [-s SEED] [-n SCALE] OUT" >&2; exit 2 ;;
    esac
done
shift $((OPTIND - 1))
if [ "$#" -ne 1 ]; then
    echo "usage: $0 [-s SEED] [-n SCALE] OUT" >&2
    exit 2
fi
out=$1
case "$seed$scale" in
    *[!0-9]*) echo "$0: SEED and SCALE are non-negative integers" >&2; exit 2 ;;
esac
if [ "$scale" -lt 1 ] || [ "$scale" -gt 6 ]; then
    # Every title draws a distinct three-word name from 26^3 = 17,576.
    echo "$0: SCALE is between 1 and 6" >&2
    exit 2
fi
if [ -e "$out" ] || [ -L "$out" ]; then
    echo "$0: $out already exists" >&2
    exit 1
fi
export LC_ALL=C

# ---------------------------------------------------------------------------
# A seeded generator: the C library's classic LCG, in shell arithmetic.

rng=$(( (seed * 2654435761 + 1) % 2147483648 ))
# rand N: a number in [0, N), in $r.
rand() {
    rng=$(( (rng * 1103515245 + 12345) % 2147483648 ))
    r=$(( (rng / 65536) % $1 ))
}

words=(Alfa Bravo Charlie Delta Echo Foxtrot Golf Hotel India Juliett Kilo Lima
    Mike November Oscar Papa Quebec Romeo Sierra Tango Uniform Victor Whiskey
    Xray Yankee Zulu)
# Shuffled by the seed, so a seed decides which names exist.
for ((i = ${#words[@]} - 1; i > 0; i--)); do
    rand $((i + 1))
    t=${words[i]}
    words[i]=${words[r]}
    words[r]=$t
done

next_title=0
# title: a name no other title in the corpus has, and a year, in $title and
# $year.
title() {
    local n=$next_title
    next_title=$((next_title + 1))
    title="${words[n % 26]} ${words[(n / 26) % 26]} ${words[(n / 676) % 26]}"
    rand 71
    year=$((1950 + r))
}

# ---------------------------------------------------------------------------
# The sources every video links to.

src=$out/.sources
mkdir -p "$src"

render() { # render DEST CODEC-ARGS... -- one second of 64x36 test pattern and tone
    local dest=$1
    shift
    ffmpeg -nostdin -hide_banner -loglevel error -y \
        -f lavfi -i "testsrc2=size=64x36:rate=12:duration=1" \
        -f lavfi -i "sine=frequency=440:sample_rate=48000:duration=1" \
        -threads 1 -shortest -map_metadata -1 \
        -fflags +bitexact -flags:v +bitexact -flags:a +bitexact \
        "$@" "$dest"
}
h264=(-c:v libx264 -preset ultrafast -pix_fmt yuv420p -c:a aac -b:a 32k)
mpeg2=(-c:v mpeg2video -c:a mp2 -b:a 64k)
render "$src/clip.mp4" "${h264[@]}" -movflags +faststart -f mp4
render "$src/clip.mkv" "${h264[@]}" -f matroska
render "$src/clip.mov" "${h264[@]}" -f mov
render "$src/clip.ts" "${h264[@]}" -f mpegts
render "$src/clip.m2ts" "${h264[@]}" -mpegts_m2ts_mode 1 -f mpegts
render "$src/clip.flv" "${h264[@]}" -f flv
render "$src/clip.avi" "${mpeg2[@]}" -f avi
render "$src/clip.mpg" "${mpeg2[@]}" -f vob
render "$src/clip-mpeg2.mkv" "${mpeg2[@]}" -f matroska
cp "$src/clip.mpg" "$src/VTS.VOB"
containers=(mp4 mkv mov ts m2ts flv avi mpg mkv)
sources=(clip.mp4 clip.mkv clip.mov clip.ts clip.m2ts clip.flv clip.avi clip.mpg clip-mpeg2.mkv)

# The broken files: nothing in any of them is media a probe can read.
: > "$src/empty"
head -c 700 "$src/clip.mp4" > "$src/truncated"
cp "$src/clip.mkv" "$src/corrupt"
size=$(wc -c < "$src/corrupt")
(yes "corrupted by seed $seed" || true) | head -c $((size - 16)) |
    dd of="$src/corrupt" bs=1 seek=16 conv=notrunc status=none
(yes "not a video, seed $seed" || true) | head -c 4096 > "$src/garbage"
: > "$src/sparse"
truncate -s 4M "$src/sparse"
broken_sources=(empty truncated corrupt garbage sparse)
broken_extensions=(mkv mp4 mkv avi mkv)

# Disc structures' own files: metadata no reader can parse, and a menu
# stream far smaller than the main title, so the largest stream is chosen.
(yes "not an IFO" || true) | head -c 2048 > "$src/IFO"
head -c 2048 "$src/clip.mpg" > "$src/MENU.VOB"
head -c 1880 "$src/clip.m2ts" > "$src/menu.m2ts"
printf 'INDX0200' > "$src/index.bdmv"
printf 'subtitle\n' > "$src/subtitle.srt"
printf 'not an image\n' > "$src/poster.jpg"
printf 'junk\n' > "$src/junk"

# ---------------------------------------------------------------------------
# What the tree holds, counted as it is written.

indexed_files=0
movie_files=0
episode_files=0
unclassified_files=0
broken_files=0
invalid_utf8_files=0
movie_titles=0
show_titles=0

link() { # link SOURCE REL -- hard-link a source at OUT/REL
    local dir=$out/${2%/*}
    [ -d "$dir" ] || mkdir -p "$dir"
    ln "$src/$1" "$out/$2"
}
movie_file() { # movie_file SOURCE REL
    link "$1" "$2"
    indexed_files=$((indexed_files + 1))
    movie_files=$((movie_files + 1))
}
episode_file() { # episode_file SOURCE REL
    link "$1" "$2"
    indexed_files=$((indexed_files + 1))
    episode_files=$((episode_files + 1))
}
unclassified_file() { # unclassified_file SOURCE REL -- indexed, of no title
    link "$1" "$2"
    indexed_files=$((indexed_files + 1))
    unclassified_files=$((unclassified_files + 1))
}
excluded() { # excluded SOURCE REL -- a file the indexer must leave out
    link "$1" "$2"
}
any_source() { # a source and its container's extension, in $s and $ext
    rand ${#sources[@]}
    s=${sources[r]}
    ext=${containers[r]}
}

# Movies, each in its folder with a subtitle and a poster; every fourth with
# extras the indexer must leave out.
for ((i = 0; i < 1200 * scale; i++)); do
    title
    dir="Movies/$title ($year)"
    any_source
    movie_file "$s" "$dir/$title ($year).$ext"
    movie_titles=$((movie_titles + 1))
    excluded subtitle.srt "$dir/$title ($year).en.srt"
    excluded poster.jpg "$dir/poster.jpg"
    if ((i % 4 == 0)); then
        excluded clip.mkv "$dir/Extras/Making Of.mkv"
        excluded clip.mp4 "$dir/$title ($year)-trailer.mp4"
        excluded clip.mkv "$dir/Featurettes/Featurette.mkv"
        excluded clip.mkv "$dir/Sample/sample.mkv"
    fi
done

# Multi-part movies: one title, two files.
for ((i = 0; i < 100 * scale; i++)); do
    title
    dir="Movies/$title ($year)"
    movie_file clip.avi "$dir/$title ($year) - CD1.avi"
    movie_file clip.avi "$dir/$title ($year) - CD2.avi"
    movie_titles=$((movie_titles + 1))
done

# Series numbered by season, in two naming styles; every fourth show has a
# file in a season folder that names no episode.
for ((i = 0; i < 40 * scale; i++)); do
    title
    show="TV/$title ($year)"
    show_titles=$((show_titles + 1))
    for season in 1 2; do
        for ((e = 1; e <= 12; e++)); do
            if ((e % 2)); then
                printf -v name '%s - S%02dE%02d - Chapter %d.mkv' "$title" "$season" "$e" "$e"
            else
                printf -v name '%s.%dx%02d.720p.mkv' "${title// /.}" "$season" "$e"
            fi
            printf -v folder 'Season %02d' "$season"
            episode_file clip.mkv "$show/$folder/$name"
        done
    done
    excluded subtitle.srt "$show/Season 01/$title - S01E01 - Chapter 1.srt"
    excluded clip.mkv "$show/Extras/Bloopers.mkv"
    if ((i % 4 == 0)); then
        unclassified_file clip.mkv "$show/Season 02/Recap.mkv"
    fi
done

# Series numbered absolutely, as fansub releases are.
for ((i = 0; i < 20 * scale; i++)); do
    title
    show="Anime/$title ($year)"
    show_titles=$((show_titles + 1))
    for ((e = 1; e <= 50; e++)); do
        printf -v name '[Group] %s - %03d [1080p].mkv' "$title" "$e"
        episode_file clip-mpeg2.mkv "$show/$name"
    done
done

# DVD rips: one main title set the indexer picks by size, the IFOs being
# unreadable, beside a menu set and the AUDIO_TS folder.
for ((i = 0; i < 100 * scale; i++)); do
    title
    disc="Discs/$title ($year)/VIDEO_TS"
    excluded IFO "$disc/VIDEO_TS.IFO"
    excluded IFO "$disc/VTS_01_0.IFO"
    movie_file VTS.VOB "$disc/VTS_01_1.VOB"
    excluded MENU.VOB "$disc/VTS_02_1.VOB"
    excluded junk "Discs/$title ($year)/AUDIO_TS/junk"
    movie_titles=$((movie_titles + 1))
done

# Blu-ray rips with no playlist: the largest clip is the main title.
for ((i = 0; i < 100 * scale; i++)); do
    title
    disc="Discs/$title ($year)/BDMV"
    mkdir -p "$out/$disc/PLAYLIST"
    excluded index.bdmv "$disc/index.bdmv"
    movie_file clip.m2ts "$disc/STREAM/00000.m2ts"
    excluded menu.m2ts "$disc/STREAM/00001.m2ts"
    movie_titles=$((movie_titles + 1))
done

# Broken files named as video: indexed as files no probe could read, which
# belong to no title until one can -- whatever their path says.
for ((i = 0; i < 200 * scale; i++)); do
    title
    k=$((i % ${#broken_sources[@]}))
    unclassified_file "${broken_sources[k]}" "Broken/$title ($year)/$title ($year).${broken_extensions[k]}"
    broken_files=$((broken_files + 1))
done

# Unicode names, one script or form at a time, and names no UTF-8 decoder
# accepts. Each also carries a three-word name of its own, so no two titles
# fold to the same identity.
flavours=("Café" "東京物語" "שלום" "Ünïcödé" "🎬 Première" $'Cafe\xcc\x81' "Ελληνικά" "Москва")
for ((i = 0; i < 200 * scale; i++)); do
    title
    name="$title ${flavours[i % ${#flavours[@]}]}"
    any_source
    movie_file "$s" "Unicode/$name ($year)/$name ($year).$ext"
    movie_titles=$((movie_titles + 1))
done
invalid=($'\xff' $'\xfe\xfd' $'\xc3\x28' $'\xe2\x82' $'\x80bad')
for ((i = 0; i < 50 * scale; i++)); do
    title
    name="$title ${invalid[i % ${#invalid[@]}]}"
    movie_file clip.mkv "Invalid/$name ($year)/$name ($year).mkv"
    invalid_utf8_files=$((invalid_utf8_files + 1))
    movie_titles=$((movie_titles + 1))
done

# Deep folder chains.
for ((i = 0; i < 20 * scale; i++)); do
    title
    deep="Deep/$i"
    for ((d = 0; d < 24; d++)); do
        deep="$deep/level $d"
    done
    movie_file clip.mp4 "$deep/$title ($year).mp4"
    movie_titles=$((movie_titles + 1))
done

# Housekeeping, hidden files and junk: nothing here is indexed.
for ((i = 0; i < 40 * scale; i++)); do
    excluded clip.mkv "Movies/@eaDir/thumb $i.mkv"
    excluded clip.mkv "Movies/.hidden $i/film.mkv"
    excluded clip.mp4 "Movies/.partial $i.mp4"
    excluded junk "Movies/#recycle/$i/deleted.mkv"
    excluded junk "Movies/notes $i.txt"
done
excluded junk "Movies/Thumbs.db"
excluded junk "Movies/.DS_Store"

# Symbolic links: loops, a dangling one, one out of the library and one to a
# film already in it. None is followed, so none adds a file.
for ((i = 0; i < 20 * scale; i++)); do
    loops="Links/$i"
    mkdir -p "$out/$loops/ring"
    ln -s . "$out/$loops/self"
    ln -s .. "$out/$loops/parent"
    ln -s b "$out/$loops/a"
    ln -s a "$out/$loops/b"
    ln -s ../ring "$out/$loops/ring/again"
    ln -s "missing $i.mkv" "$out/$loops/dangling.mkv"
    ln -s / "$out/$loops/escape"
    ln -s "../../.sources/clip.mkv" "$out/$loops/linked (2001).mkv"
done

entries=$(find "$out" -mindepth 1 | wc -l)
entries=${entries// /}

for count in entries indexed_files movie_files episode_files unclassified_files \
    broken_files invalid_utf8_files movie_titles show_titles; do
    echo "$count=${!count}"
done
