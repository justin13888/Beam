#!/bin/sh
# What `mise run browser:matrix` runs (#139): what each browser plays of every
# container, video codec and audio codec Beam meets, measured by playing it.
#
#   scripts/browser-matrix/run.sh [all|chrome|firefox|serve|report]   default: all
#
#   all      Chrome, then Firefox, each in the container Containerfile describes
#   serve    the same page for a browser on another machine: it waits, prints the
#            address to open, and saves what each one sends until interrupted
#   report   only writes the tables again, from the results there are
#
# Results go to results/<name>.json and, as tables, into docs/browser-matrix.md.
#
# Environment:
#   BEAM_BROWSER_MATRIX_PORT  the port `serve` listens on (default 8139)
#   PROBE_DEBUG               1 to see what the browser prints
set -eu
cd "$(dirname "$0")"

mode=${1:-all}
case "$mode" in
    all) set -- chrome firefox ;;
    chrome | firefox | serve) set -- "$mode" ;;
    report) exec node report.mjs </dev/null ;;
    *) echo "usage: $0 [all|chrome|firefox|serve|report]" >&2; exit 2 ;;
esac

engine=$(command -v podman || command -v docker) || {
    echo "$0: needs podman or docker" >&2
    exit 1
}
# To a file first, so that a browser that fails stops the run.
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

"$engine" build --tag localhost/beam-browser-matrix-ffmpeg:latest - <../../beam-web/e2e/Containerfile.fixtures >&2
"$engine" build --tag localhost/beam-browser-matrix:latest . >&2

for what in "$@"; do
    if [ "$what" = serve ]; then
        port=${BEAM_BROWSER_MATRIX_PORT:-8139}
        "$engine" run --rm --init --publish "$port:8139" --env "PUBLISHED_PORT=$port" \
            localhost/beam-browser-matrix:latest serve |
            while IFS= read -r line; do printf '%s\n' "$line" | node report.mjs; done
    else
        "$engine" run --rm --init --env PROBE_DEBUG localhost/beam-browser-matrix:latest "$what" >"$work/$what"
        node report.mjs <"$work/$what"
    fi
done
