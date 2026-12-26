#!/bin/sh
# play-media.sh VIDEOS ARTWORK -- lay out the library Play's screenshots show.
#
# Fetches every file beam-android/e2e/store/media.tsv lists, once per host,
# into ~/.cache/beam/play-media, named by its SHA-256 and checked against it,
# and links or copies it into place: videos under VIDEOS, posters and stills
# into ARTWORK. About 650 MB, all of it the Blender Foundation's open movies.
set -eu

root=$(cd "$(dirname "$0")/.." && pwd)
videos=$1
artwork=$2
cache="${XDG_CACHE_HOME:-$HOME/.cache}/beam/play-media"
mkdir -p "$cache" "$videos" "$artwork"

sha256() {
    if command -v sha256sum >/dev/null 2>&1; then sha256sum "$1"; else shasum -a 256 "$1"; fi | cut -d' ' -f1
}

tab=$(printf '\t')
grep -v '^#' "$root/beam-android/e2e/store/media.tsv" | while IFS="$tab" read -r path url sha; do
    cached="$cache/$sha"
    if [ ! -f "$cached" ]; then
        echo "play-media: fetching $path"
        # Renamed into place only once it is whole and is the file expected, so
        # an interrupted run leaves nothing the next would trust.
        partial=$(mktemp "$cache/partial.XXXXXX")
        curl -fsSL --retry 3 -o "$partial" "$url" || {
            rm -f "$partial"
            echo "play-media: could not fetch $url" >&2
            exit 1
        }
        got=$(sha256 "$partial")
        if [ "$got" != "$sha" ]; then
            rm -f "$partial"
            echo "play-media: $url is $got, not the $sha media.tsv pins" >&2
            exit 1
        fi
        chmod a+r "$partial"
        mv "$partial" "$cached"
    fi
    case "$path" in
        art/*) target="$artwork/${path#art/}" ;;
        *) target="$videos/$path" ;;
    esac
    mkdir -p "$(dirname "$target")"
    # A copy where the cache is on another filesystem. Never a symlink: the
    # indexer does not follow one, and a container could not.
    ln -f "$cached" "$target" 2>/dev/null || cp "$cached" "$target"
done
