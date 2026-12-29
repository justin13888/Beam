#!/bin/sh
# What `mise run perf:network` runs (#691): how long playback takes to start and
# to resume after a seek, and how often it stalls, over simulated long-distance
# networks.
#
#   scripts/netbench/run.sh [web|verify|android|tcp]     default: web
#
#   web      the web app in Chromium: MP4 and Matroska, over HTTP/2 and HTTP/1.1
#   verify   only the check that each profile's network is what it says
#   android  the Android app on an emulator, over the same networks
#   tcp      TCP settings compared, in a virtual machine (tcp/run.sh)
#
# The stack is the root compose.yaml as its own project, `beam-netbench`, from
# empty volumes, behind a TLS proxy whose answers `shape.sh` delays, limits and
# loses. profiles.json has each network's numbers, and docs/testing.md says what
# they stand for and what this measured. The other settings that differ from an
# operator's are the ones a measurement needs: no rate limiter, which would
# count every viewer as one address, no watcher, and no AniList.
#
# Environment:
#   BEAM_NETBENCH_PROFILES   the profiles to run (default: all, by commas)
#   BEAM_NETBENCH_PROTOCOLS  h2, http/1.1 or both (default), for `web`
#   BEAM_NETBENCH_REPEATS    how many times each case is played (default 3)
#   BEAM_NETBENCH_PORT       the proxy's port (default 8443)
#   BEAM_NETBENCH_SYSCTLS    settings for the proxy's own network, one
#                            `name=value` a line, to compare against none
#   BEAM_NETBENCH_SKIP_BUILD 1 to reuse the images the last run built
#
# Dex keeps port 5556, which its issuer fixes, so this cannot run beside
# `dev:up`, `ts:e2e` or `perf:server`.
set -eu

root=$(cd "$(dirname "$0")/../.." && pwd)
cd "$root"
. scripts/compose.sh

mode=${1:-web}
case "$mode" in
    web | verify | android) ;;
    tcp) exec scripts/netbench/tcp/run.sh ;;
    *)
        echo "usage: $0 [web|verify|android|tcp]" >&2
        exit 2
        ;;
esac

case "$compose_cmd" in
    podman*) engine=podman ;;
    *) engine=docker ;;
esac
engine=${BEAM_CONTAINER:-$engine}

work=$root/target/netbench
mkdir -p "$work/tls"
export NETBENCH_TLS_DIR="$work/tls"
export NETBENCH_PORT="${BEAM_NETBENCH_PORT:-8443}"
# The browser is in a container beside the proxy, whose name this is.
host=edge
# How an emulator reaches the host's loopback.
[ "$mode" != android ] || host=10.0.2.2
origin="https://$host:$NETBENCH_PORT"

# Of the release beam-web's own tests run, which is what can drive it.
NETBENCH_PLAYWRIGHT=$(node -p 'require("./beam-web/node_modules/@playwright/test/package.json").version')
export NETBENCH_PLAYWRIGHT
export NETBENCH_BROWSER_IMAGE="mcr.microsoft.com/playwright:v$NETBENCH_PLAYWRIGHT-noble"

# --- The images and the film -------------------------------------------------

"$engine" build --quiet --tag localhost/beam-netbench-shaper:latest scripts/netbench >/dev/null
if [ "${BEAM_NETBENCH_SKIP_BUILD:-0}" != 1 ]; then
    "$engine" build --tag localhost/beam-netbench-server:latest --file beam-server/Containerfile .
    # No API address, so the app calls the origin it came from.
    "$engine" build --tag localhost/beam-netbench-web:latest --file beam-web/Containerfile .
fi

# Two minutes of 720p at a steady 3 Mbit/s, and the same encoding again in
# Matroska, so that only the container differs.
if [ ! -f "$work/media/done" ]; then
    rm -rf "$work/media"
    mp4="$work/media/Films/Netbench MP4 (2024)"
    mkv="$work/media/Films/Netbench Matroska (2024)"
    mkdir -p "$mp4" "$mkv"
    ffmpeg -nostdin -loglevel error -y \
        -f lavfi -i "testsrc2=size=1280x720:rate=30:duration=120,noise=alls=20:allf=t" \
        -f lavfi -i "sine=frequency=440:sample_rate=48000:duration=120" \
        -c:v libx264 -preset veryfast -b:v 3M -minrate 3M -maxrate 3M -bufsize 3M \
        -x264-params nal-hrd=cbr -g 60 -pix_fmt yuv420p \
        -c:a aac -b:a 128k -shortest -movflags +faststart "$mp4/Netbench MP4 (2024).mp4"
    ffmpeg -nostdin -loglevel error -y -i "$mp4/Netbench MP4 (2024).mp4" -c copy \
        "$mkv/Netbench Matroska (2024).mkv"
    touch "$work/media/done"
fi

openssl req -x509 -newkey rsa:2048 -nodes -days 2 -subj "/CN=Beam netbench" \
    -addext "subjectAltName=DNS:localhost,DNS:edge,IP:10.0.2.2" \
    -keyout "$work/tls/key.pem" -out "$work/tls/cert.pem" 2>/dev/null
chmod a+r "$work/tls/key.pem" "$work/tls/cert.pem"

# --- The stack ---------------------------------------------------------------

# One NAME=VALUE per line, as `ts:e2e` reads dev:up's sign-in settings.
dev_up_env=$(bun -e '
const env = Bun.TOML.parse(await Bun.file("mise.toml").text()).tasks["dev:up"].env;
for (const [name, value] of Object.entries(env)) console.log(`${name}=${value}`);
')
while IFS= read -r assignment; do
    export "$assignment"
done <<ENV
$dev_up_env
ENV
POSTGRES_PASSWORD=$(random_password)
export POSTGRES_PASSWORD
export POSTGRES_HOST_PORT=55433
export BEAM_SERVER_HOST_PORT=8000 WEB_HOST_PORT=8080
export BEAM_WEB_URL="$origin" BEAM_SERVER_URL="$origin"
export BEAM_LIBRARIES='[{"name":"Films","path":"Films"}]'
export BEAM_SCAN_SETTLE_SECS=0 BEAM_WATCH_ENABLED=false
export BEAM_ANILIST_ENABLED=false BEAM_RATE_LIMIT_ENABLED=false
export BEAM_TRICKPLAY_ENABLED=false BEAM_MARKERS_ENABLED=false
unset HOST_VIDEO_DIR HOST_DATA_DIR

# The proxy's own settings, which Compose gives it as it starts, so that nothing
# needs a capability to change them after. They are JSON, which is YAML too.
bun -e '
const settings = (process.env.BEAM_NETBENCH_SYSCTLS ?? "").split("\n").filter((line) => line.trim());
const sysctls = Object.fromEntries(settings.map((line) => {
    const [, name, value] = /^\s*([^=\s]+)\s*=\s*(.*?)\s*$/.exec(line) ?? [];
    if (!name) throw new Error(`BEAM_NETBENCH_SYSCTLS: not name=value: ${line}`);
    return [name, value];
}));
console.log(JSON.stringify({ services: { edge: { sysctls } } }));
' >"$work/sysctls.yaml"

stack() {
    compose -p beam-netbench --env-file /dev/null \
        -f compose.yaml -f scripts/netbench/compose.yaml -f "$work/sysctls.yaml" \
        --profile dev-idp --profile netbench "$@"
}
booted=""
teardown() {
    status=$?
    trap - EXIT INT TERM
    if [ "$status" -ne 0 ]; then
        stack logs server edge 2>&1 | tail -n 60 >&2 || true
    fi
    [ -z "$booted" ] || "$ANDROID_SDK_ROOT/platform-tools/adb" -s "$booted" emu kill >/dev/null 2>&1 || true
    stack --profile netbench-web down -v --remove-orphans >/dev/null 2>&1 || true
    exit "$status"
}
stack down -v --remove-orphans >/dev/null 2>&1 || true
trap teardown EXIT
trap 'exit 130' INT TERM

tar -c -C "$work/media" --exclude done . | stack run --rm -T netbench-media
stack up -d --wait postgres dex
stack up -d --wait server web
stack up -d edge shaper

export NETBENCH_ENGINE="$engine" NETBENCH_ORIGIN="https://localhost:$NETBENCH_PORT"
export NETBENCH_PUBLIC_ORIGIN="$origin" NETBENCH_WORK="$work"
if [ "$mode" != android ]; then
    [ "$mode" = verify ] || stack --profile netbench-web up -d browser-h2 browser-h1
    node scripts/netbench/bench.mjs "$mode"
    exit
fi
. scripts/netbench/android.sh
