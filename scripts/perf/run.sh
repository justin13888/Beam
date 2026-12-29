#!/bin/sh
# What `mise run perf:server` runs (#524): Beam under concurrent load and a
# 30-minute soak, held to the bounds NFR-308 records in
# docs/requirements/non-functional.md.
#
#   scripts/perf/run.sh [all|load|soak]     default: all
#
# Postgres and Dex are composed from compose.dependencies.yaml as their own
# project, `beam-perf`, torn down, volumes and all, before and after. The
# server is the release build of the `beam-server` binary, run on the host
# over them as an operator's process -- the image's binary is this one, and
# building the image would cost a from-source FFmpeg per run for nothing a
# load measures. Its settings are compose.beam.yaml's defaults, apart from
# those a measurement needs:
#
#   * BEAM_ENABLE_METRICS=true -- the soak reads `/metrics`;
#   * BEAM_RATE_LIMIT_ENABLED=false -- every virtual user shares one address,
#     so the limiter would answer the load with 429s and measure itself;
#   * BEAM_WATCH_ENABLED=false, BEAM_SCAN_INTERVAL_SECS=86400 -- scans start
#     when a scenario starts them, never on a timer the run cannot see;
#   * BEAM_ANILIST_ENABLED=false -- enrichment would query AniList over the
#     internet for every corpus title, and the result would measure AniList.
#
# The library is two roots under target/perf/media, built once and reused:
# `corpus`, the ~13,000-entry tree scripts/gen-media-corpus.sh builds for
# `scan_at_scale`, and `stream`, one two-minute 720p film the stream scenario
# seeks through. While the load profile runs, every corpus file's
# modification time is moved every 20 s, so each rescan the scenarios run
# under rereads the whole library rather than skipping it as unchanged
# (NFR-306).
#
# Environment:
#   BEAM_PERF_PORT            the server's port (default 8080)
#   BEAM_PERF_POSTGRES_PORT   the composed Postgres's host port (default 55433)
#   BEAM_PERF_LOAD_DURATION   shorten the load profile, e.g. 30s (default 3m)
#   BEAM_PERF_SOAK_DURATION   shorten the soak, e.g. 5m (default 30m)
#   BEAM_PERF_INJECT_STALL_MS stop the server for this many milliseconds of
#                             every 250 while the scenarios run -- the
#                             deliberate slowdown that proves the bounds bite
#
# Dex keeps port 5556, which its issuer fixes, so this cannot run beside
# `dev:up`, `e2e:server` or `ops:backup-drill`.
set -eu

root=$(cd "$(dirname "$0")/../.." && pwd)
cd "$root"
. scripts/compose.sh

profile=${1:-all}
case "$profile" in
    all | load | soak) ;;
    *)
        echo "usage: $0 [all|load|soak]" >&2
        exit 2
        ;;
esac

port=${BEAM_PERF_PORT:-8080}
pg_port=${BEAM_PERF_POSTGRES_PORT:-55433}
# Read by every compose command below.
POSTGRES_PASSWORD=$(random_password)
export POSTGRES_PASSWORD
stall_ms=${BEAM_PERF_INJECT_STALL_MS:-0}
case "$stall_ms" in
    *[!0-9]* | "") echo "$0: BEAM_PERF_INJECT_STALL_MS is a whole number of milliseconds" >&2; exit 2 ;;
esac
if [ "$stall_ms" -ge 250 ]; then
    echo "$0: BEAM_PERF_INJECT_STALL_MS is under 250, the period it stalls within" >&2
    exit 2
fi

work=$root/target/perf
media=$work/media
run_dir=$work/run
base_url="http://localhost:$port"

deps() {
    compose -p beam-perf --env-file /dev/null \
        -f compose.dependencies.yaml --profile dev-idp "$@"
}

# What every number this run prints was measured under: NFR-308's baselines
# are recorded with it, and a run on a busier host is read against it. The
# load average alone misleads: it counts tasks blocked on I/O, and two runs at
# the same load average measured an order of magnitude apart. CPU pressure
# (PSI, the share of the last 60 s some runnable task waited for a CPU) is
# what a latency moves with, so it is printed where the kernel offers it.
conditions() {
    pressure=""
    if [ -r /proc/pressure/cpu ]; then
        pressure=", CPU pressure $(sed -n 's/^some .*avg60=\([0-9.]*\).*/\1/p' /proc/pressure/cpu)% over 60 s"
    fi
    echo "host: $(nproc) CPUs, load average $(cut -d' ' -f1-3 /proc/loadavg)$pressure ($1)"
}

# --- The library -------------------------------------------------------------

if [ ! -d "$media/corpus" ]; then
    rm -rf "$work/corpus.partial"
    mkdir -p "$media"
    scripts/gen-media-corpus.sh "$work/corpus.partial" >"$work/corpus.counts"
    mv "$work/corpus.partial" "$media/corpus"
fi
film_dir="$media/stream/Perf Stream (2024)"
film="$film_dir/Perf Stream (2024).mkv"
if [ ! -f "$film" ]; then
    mkdir -p "$film_dir"
    # Two minutes of 720p at about 6 Mbit/s: ~90 MB, large enough that a
    # random seek lands far from the last one.
    ffmpeg -nostdin -loglevel error -y \
        -f lavfi -i "testsrc2=size=1280x720:rate=30:duration=120" \
        -f lavfi -i "sine=frequency=440:sample_rate=48000:duration=120" \
        -c:v libx264 -preset veryfast -b:v 6M -maxrate 6M -bufsize 12M -pix_fmt yuv420p \
        -c:a aac -b:a 128k -shortest "$film_dir/.partial.mkv"
    mv "$film_dir/.partial.mkv" "$film"
fi

# --- The server --------------------------------------------------------------

features=""
case "${BEAM_CARGO_FEATURES:-}" in
    *prebuilt-ffmpeg*) features="beam-server/prebuilt-ffmpeg" ;;
    *vendored-ffmpeg*) features="beam-server/vendored-ffmpeg" ;;
esac
cargo build --release --package beam-server ${features:+--features "$features"}
server_bin=$root/target/release/beam-server

rm -rf "$run_dir"
mkdir -p "$run_dir/data"
server_pid=""
stall_pid=""

stop_stall() {
    if [ -n "$stall_pid" ]; then
        kill "$stall_pid" 2>/dev/null || true
        wait "$stall_pid" 2>/dev/null || true
        stall_pid=""
    fi
    # Never leave the server stopped behind a killed stall loop.
    [ -z "$server_pid" ] || kill -CONT "$server_pid" 2>/dev/null || true
}

cleanup() {
    [ -z "${toucher_pid:-}" ] || kill "$toucher_pid" 2>/dev/null || true
    stop_stall
    if [ -n "$server_pid" ]; then
        kill "$server_pid" 2>/dev/null || true
        wait "$server_pid" 2>/dev/null || true
    fi
    deps down -v >/dev/null 2>&1 || true
}

deps down -v >/dev/null 2>&1 || true
trap cleanup EXIT
trap 'exit 130' INT TERM
POSTGRES_HOST_PORT=$pg_port deps up -d --wait postgres dex

# A cleared environment, as the e2e tier starts the binary: a developer's own
# BEAM_* variables, or a .env in the working directory, cannot change what is
# measured.
(
    cd "$run_dir"
    exec env -i PATH="$PATH" HOME="$HOME" \
        RUST_LOG="beam_server=info,beam_auth=info,beam_domain=info,beam_entity=info,beam_index=info,beam_migration=info,kynos=info" \
        BEAM_BIND_ADDRESS="127.0.0.1:$port" \
        BEAM_SERVER_URL="$base_url" \
        BEAM_WEB_URL="$base_url" \
        BEAM_DATABASE_URL="postgres://beam:$POSTGRES_PASSWORD@localhost:$pg_port/beam" \
        BEAM_DB_MAX_CONNECTIONS=20 \
        BEAM_DB_MIN_CONNECTIONS=5 \
        BEAM_VIDEO_DIR="$media" \
        BEAM_DATA_DIR="$run_dir/data" \
        BEAM_ENABLE_METRICS=true \
        BEAM_RATE_LIMIT_ENABLED=false \
        BEAM_WATCH_ENABLED=false \
        BEAM_SCAN_INTERVAL_SECS=86400 \
        BEAM_SCAN_SETTLE_SECS=0 \
        BEAM_ANILIST_ENABLED=false \
        BEAM_OIDC_ISSUER="http://dex.beam.localhost:5556/dex" \
        BEAM_OIDC_CLIENT_ID=beam \
        BEAM_OIDC_CLIENT_SECRET=beam-dev-secret \
        BEAM_OIDC_CLIENT_AUTH_METHOD=client_secret_post \
        BEAM_OIDC_SCOPES="openid profile email groups" \
        BEAM_OIDC_ADMIN_CLAIM=groups \
        BEAM_OIDC_ADMIN_VALUE=beam-admin \
        "$server_bin"
) >"$run_dir/beam-server.log" 2>&1 &
server_pid=$!

healthy=""
for _ in $(seq 1 120); do
    if ! kill -0 "$server_pid" 2>/dev/null; then
        echo "FAIL  beam-server exited during startup; its log:" >&2
        tail -n 100 "$run_dir/beam-server.log" >&2
        exit 1
    fi
    if curl -fsS -o /dev/null "$base_url/v1/health" 2>/dev/null; then
        healthy=1
        break
    fi
    sleep 1
done
if [ -z "$healthy" ]; then
    echo "FAIL  beam-server did not answer /v1/health within 120 s" >&2
    exit 1
fi

# --- The runs ----------------------------------------------------------------

start_stall() {
    [ "$stall_ms" -gt 0 ] || return 0
    stop_s=$(awk "BEGIN { printf \"%.3f\", $stall_ms / 1000 }")
    run_s=$(awk "BEGIN { printf \"%.3f\", (250 - $stall_ms) / 1000 }")
    echo "injecting a slowdown: beam-server stopped for $stall_ms ms of every 250"
    (
        while kill -STOP "$server_pid" 2>/dev/null; do
            sleep "$stop_s"
            kill -CONT "$server_pid" 2>/dev/null || exit 0
            sleep "$run_s"
        done
    ) &
    stall_pid=$!
}

k6_run() {
    script=$1
    conditions "before $script"
    start_stall
    status=0
    BEAM_PERF_BASE_URL="$base_url" \
        BEAM_PERF_BOUNDS_DOC="$root/docs/requirements/non-functional.md" \
        k6 run --quiet "scripts/perf/$script" || status=$?
    stop_stall
    conditions "after $script"
    if [ "$status" -ne 0 ]; then
        echo "FAIL  $script missed a bound NFR-308 records, or could not run (k6 exit $status)" >&2
        failed="$failed $script"
    fi
}

# A profile that misses a bound does not stop the next: the run reports
# every bound it missed, and fails at the end.
failed=""

# Setup sends no load, so it is never stalled.
conditions "before setup.js"
BEAM_PERF_BASE_URL="$base_url" k6 run --quiet scripts/perf/setup.js

if [ "$profile" != soak ]; then
    # Every corpus video is a hard link to one of the files in .sources, so
    # moving theirs moves every video's: the next scan rereads them all
    # rather than skipping them as unchanged. Moved again every 20 s while
    # the load runs, so each rescan the scenario starts is a full one too.
    touch_sources() { find "$media/corpus/.sources" -type f -exec touch {} +; }
    touch_sources
    (
        while sleep 20; do touch_sources; done
    ) &
    toucher_pid=$!
    k6_run load.js
    kill "$toucher_pid" 2>/dev/null || true
    wait "$toucher_pid" 2>/dev/null || true
fi
if [ "$profile" != load ]; then
    k6_run soak.js
fi

if grep -q 'panicked' "$run_dir/beam-server.log"; then
    echo "FAIL  beam-server panicked during the run; see $run_dir/beam-server.log" >&2
    grep -n -A5 'panicked' "$run_dir/beam-server.log" | head -n 40 >&2
    exit 1
fi
if [ -n "$failed" ]; then
    echo "FAIL  perf:server $profile missed NFR-308 in:$failed" >&2
    exit 1
fi
echo "ok    perf:server $profile held every bound NFR-308 records"
