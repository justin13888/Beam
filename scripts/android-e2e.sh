#!/bin/sh
# The Android end-to-end tier (#534): what `mise run android:e2e` runs.
#
# The app on an emulator against the real stack -- two beam-server processes
# over a composed Postgres and Dex, each with a library of FFmpeg-rendered
# fixture media, behind a TLS terminator with a self-signed certificate --
# driven through the journeys in beam-android/app/src/androidTest:
#
#   1. render the fixture media and a self-signed certificate for 10.0.2.2
#   2. compose Postgres, Dex and the TLS terminator (beam-android/e2e) as the
#      project `beam-android-e2e`, torn down before and after, volumes and all
#   3. start server A on 127.0.0.1:8000 and server B on 127.0.0.1:8001, each
#      over a database of its own, and wait until each has indexed its library
#   4. use the device adb already has, or boot the `medium_phone` AVD
#      `android:avd` creates, headless, and shut it down afterwards
#   5. run `:app:connectedDebugAndroidTest` and copy each step's screenshot to
#      beam-android/app/build/outputs/e2e-screens/ -- or, with `--profile` or
#      `--benchmark` (below), the baseline profile's generators or the
#      macrobenchmarks
#
# Why TLS at all: Android refuses cleartext HTTP to anything but loopback, and
# the emulator reaches its host through 10.0.2.2, so a plain-HTTP server is one
# the app's player and the tests' own client cannot reach. A self-signed
# certificate is also exactly what a LAN server presents, which is the
# trust-on-first-use prompt journey 1 has to answer. The terminator listens on
# the host's loopback, which is what the emulator's 10.0.2.2 is:
#
#   https://10.0.2.2:8443 -> server A    https://10.0.2.2:8444 -> server B
#   https://10.0.2.2:5558 -> Dex, for the tests approving a device sign-in
#
# The servers run on the host rather than as an image, as `e2e:server` runs
# them: building beam-server/Containerfile compiles FFmpeg and a release
# server, which is most of an hour cold, and the binary is what that image
# runs anyway.
#
# Needs a container runtime, the FFmpeg CLI with libx264 and openssl on PATH,
# KVM for the emulator, and the host ports 8000, 8001, 8443, 8444, 5556 and
# 5558 free -- Dex's 5556 is fixed by its issuer, so a running `dev:up` Dex has
# to be stopped first. BEAM_ANDROID_E2E_POSTGRES_PORT moves Postgres (default
# 55433). BEAM_ANDROID_E2E_AVD picks the AVD (default `medium_phone`), and
# BEAM_ANDROID_E2E_GPU its renderer: `guest` by default, the mode that boots
# headless on a Linux host without a usable GPU, where the host-side
# renderers -- `swiftshader_indirect` among them -- segfault (`android:avd`).
#
# On Android 17 -- the API 37 AVD `android:avd` creates -- the app asks for
# the local network permission before it first connects (#552), and the
# journeys allow it through UiAutomator. Boot an API 36 emulator first and the
# script uses it instead, where nothing is asked; the nightly job does that.
#
# The optional argument narrows the run to a test class or method, as the
# instrumentation runner's `class` argument takes it:
# `mise run android:e2e dev.beam.android.e2e.JourneysTest#j3_playSeekBackgroundResume`.
#
# The same stack serves the release build's baseline profile and its
# macrobenchmarks (#535), whose browse journey signs in to server A and flings
# its library's grid. A first argument of `--profile` or `--benchmark` runs
# those instead of the journeys -- `mise run android:baselineprofile` and
# `mise run android:benchmark` -- with a catalogue of short titles added to
# server A's library so the grid has something to scroll, and with the
# device's animations left on, since a fling with its animation scaled to
# nothing is not the scroll a viewer sees.
set -eu

root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"
. scripts/compose.sh

mode=journeys
case "${1:-}" in
    --profile) mode=profile; shift ;;
    --benchmark) mode=benchmark; shift ;;
esac
filter=${1:-}
# The titles rendered for the grid to scroll: several phone screens of
# posters, so three flings down never reach its end.
catalogue=0
[ "$mode" = journeys ] || catalogue=${BEAM_ANDROID_BENCHMARK_TITLES:-60}
work="$root/beam-android/app/build/e2e-stack"
screens_out="$root/beam-android/app/build/outputs/e2e-screens"
# Where the tests write their screenshots on the device: a directory the
# shell user owns, because `screencap` runs as that user, and one that
# outlives the app -- the Gradle task uninstalls it when the run ends.
screens_device=/data/local/tmp/beam-e2e-screens
adb="$ANDROID_SDK_ROOT/platform-tools/adb"
emulator="$ANDROID_SDK_ROOT/emulator/emulator"
avd=${BEAM_ANDROID_E2E_AVD:-medium_phone}
gpu=${BEAM_ANDROID_E2E_GPU:-guest}
pg_port=${BEAM_ANDROID_E2E_POSTGRES_PORT:-55433}
# Dex's issuer and static client, from dex/config.yaml; the OIDC settings are
# the ones `dev:up` runs Dex with, and beam-test-support's e2e stack too.
issuer=http://dex.beam.localhost:5556/dex

stack() {
    compose -p beam-android-e2e --env-file /dev/null \
        -f compose.dependencies.yaml -f beam-android/e2e/compose.e2e.yaml \
        --profile dev-idp --profile android-e2e "$@"
}

server_pids=""
booted_emulator=""
teardown() {
    status=$?
    trap - EXIT INT TERM
    if [ "$status" -ne 0 ]; then
        for log in "$work"/server-*.log; do
            [ -f "$log" ] || continue
            echo "android:e2e: failed; the last of $(basename "$log") follows" >&2
            tail -n 120 "$log" >&2 || true
        done
    fi
    for pid in $server_pids; do
        kill "$pid" 2>/dev/null || true
    done
    if [ -n "$booted_emulator" ]; then
        "$adb" -s "$booted_emulator" emu kill >/dev/null 2>&1 || true
    fi
    stack down -v --remove-orphans >/dev/null 2>&1 || true
    exit "$status"
}

rm -rf "$work"
mkdir -p "$work/tls"
stack down -v --remove-orphans >/dev/null 2>&1 || true
trap teardown EXIT
trap 'exit 130' INT TERM

# --- 1. Fixture media and the certificate -----------------------------------

# render DIR TITLE SECONDS: one H.264/AAC file, the codecs every client
# direct-plays (ADR-0004), at DIR/TITLE/TITLE.mp4.
#
# MP4 because it is what a library most often holds, and its probe is
# FFmpeg's demuxer list (`mov,mp4,m4a,3gp,3g2,mj2`) rather than one name:
# playing it proves the client core matches that list (#554). `+faststart`
# puts the index first, as a remux for streaming does.
render() {
    mkdir -p "$1/$2"
    ffmpeg -nostdin -hide_banner -loglevel error -y \
        -f lavfi -i "testsrc2=size=640x360:rate=24:duration=$3" \
        -f lavfi -i "sine=frequency=440:sample_rate=48000:duration=$3" \
        -c:v libx264 -pix_fmt yuv420p -profile:v main -g 48 \
        -c:a aac -b:a 96k \
        -shortest -movflags +faststart \
        "$1/$2/$2.mp4"
}
# Long enough that two 30-second skips land well short of the end, which the
# resume journey relies on. The titles are what the journeys look for
# (beam-android/app/src/androidTest/.../E2eStack.kt).
render "$work/videos-a/Films" "Beam Android Journey (2026)" 180
render "$work/videos-b/Films" "Beam Second Server (2025)" 30
# The catalogue's titles are what `:benchmark:journeys` looks for
# (`Stack.CATALOGUE_TITLE_PREFIX`); one second each, since only their posters
# are ever on screen.
n=1
while [ "$n" -le "$catalogue" ]; do
    title=$(printf 'Beam Benchmark %03d (%d)' "$n" $((1950 + n)))
    render "$work/videos-a/Films" "$title" 1
    n=$((n + 1))
done

# The certificate a LAN server would present: self-signed, for the address the
# emulator dials. The core admits a pinned certificate only for a host it
# covers, so the subject alternative name is the point, not decoration.
openssl req -x509 -newkey rsa:2048 -nodes -days 2 \
    -subj "/CN=Beam Android e2e" \
    -addext "subjectAltName=IP:10.0.2.2,DNS:localhost" \
    -keyout "$work/tls/key.pem" -out "$work/tls/cert.pem" 2>/dev/null
chmod a+r "$work/tls/key.pem" "$work/tls/cert.pem"
fingerprint=$(openssl x509 -in "$work/tls/cert.pem" -noout -fingerprint -sha256 | sed 's/^.*=//; s/://g')

# --- 2. Postgres, Dex and the terminator ------------------------------------

export POSTGRES_HOST_PORT="$pg_port"
export BEAM_ANDROID_E2E_TLS_DIR="$work/tls"
stack up -d --wait postgres dex
stack up -d e2e-tls
stack exec -T postgres createdb -U beam beam_b

# --- 3. The servers ---------------------------------------------------------

server_binary="$root/target/debug/beam-server"
[ -x "$server_binary" ] || {
    echo "android:e2e: $server_binary is missing; the task builds it first" >&2
    exit 1
}

# serve NAME PORT PUBLIC_URL DATABASE VIDEOS: start one server on a cleared
# environment, as beam-test-support's e2e stack does, so a developer's own
# BEAM_* variables cannot change what the journeys test. LD_LIBRARY_PATH is
# passed on when set: a server linked against a system FFmpeg outside the
# loader's default paths, as CI's is, does not start without it.
serve() {
    mkdir -p "$work/data-$1"
    env -i PATH="$PATH" HOME="$HOME" RUST_LOG="${RUST_LOG:-info}" \
        ${LD_LIBRARY_PATH:+"LD_LIBRARY_PATH=$LD_LIBRARY_PATH"} \
        BEAM_BIND_ADDRESS="127.0.0.1:$2" \
        BEAM_SERVER_URL="$3" \
        BEAM_WEB_URL="$3" \
        BEAM_DATABASE_URL="postgres://beam:password@127.0.0.1:$pg_port/$4" \
        BEAM_DB_MIN_CONNECTIONS=1 \
        BEAM_DB_MAX_CONNECTIONS=5 \
        BEAM_VIDEO_DIR="$5" \
        BEAM_DATA_DIR="$work/data-$1" \
        BEAM_LIBRARIES='[{"name":"Films","path":"Films"}]' \
        BEAM_OIDC_ISSUER="$issuer" \
        BEAM_OIDC_CLIENT_ID=beam \
        BEAM_OIDC_CLIENT_SECRET=beam-dev-secret \
        BEAM_OIDC_CLIENT_AUTH_METHOD=client_secret_post \
        BEAM_OIDC_SCOPES="openid profile email groups" \
        BEAM_OIDC_ADMIN_CLAIM=groups \
        BEAM_OIDC_ADMIN_VALUE=beam-admin \
        BEAM_SCAN_SETTLE_SECS=0 \
        BEAM_WATCH_ENABLED=false \
        BEAM_ANILIST_ENABLED=false \
        "$server_binary" >"$work/server-$1.log" 2>&1 &
    server_pids="$server_pids $!"
}
serve a 8000 https://10.0.2.2:8443 beam "$work/videos-a"
serve b 8001 https://10.0.2.2:8444 beam_b "$work/videos-b"

# until SECONDS WHAT COMMAND...: run COMMAND once a second until it succeeds,
# failing with WHAT after SECONDS.
until_ok() {
    deadline=$(($(date +%s) + $1))
    what=$2
    shift 2
    until "$@" >/dev/null 2>&1; do
        if [ "$(date +%s)" -ge "$deadline" ]; then
            echo "android:e2e: gave up waiting for $what" >&2
            exit 1
        fi
        sleep 1
    done
}
# indexed DATABASE FILES: whether that server has indexed at least FILES files.
indexed() {
    count=$(stack exec -T postgres psql -U beam -d "$1" --no-psqlrc --tuples-only --no-align \
        -c "select count(*) from files" 2>/dev/null | tr -d '[:space:]')
    [ "${count:-0}" -ge "$2" ]
}
until_ok 180 "server A to answer through TLS" curl -fsk https://127.0.0.1:8443/v1/health
until_ok 180 "server B to answer through TLS" curl -fsk https://127.0.0.1:8444/v1/health
until_ok 30 "Dex to answer through TLS" curl -fsk https://127.0.0.1:5558/dex/healthz
until_ok 180 "server A to index its library" indexed beam $((1 + catalogue))
until_ok 180 "server B to index its library" indexed beam_b 1

# --- 4. The device ----------------------------------------------------------

if [ "$("$adb" get-state 2>/dev/null || true)" = "device" ]; then
    serial=$("$adb" get-serialno)
    echo "android:e2e: using the attached device $serial"
else
    [ -x "$emulator" ] || {
        echo "android:e2e: no device attached and no emulator installed; run 'mise run android:avd' first" >&2
        exit 1
    }
    port=5580
    serial="emulator-$port"
    echo "android:e2e: booting $avd as $serial"
    # Read-only, so the run writes nothing back into an AVD a developer also
    # uses by hand; everything it does is discarded at shutdown.
    "$emulator" -avd "$avd" -port "$port" -no-window -no-audio -no-boot-anim \
        -no-snapshot -read-only -gpu "$gpu" >"$work/emulator.log" 2>&1 &
    booted_emulator="$serial"
    until_ok 120 "the emulator to attach" "$adb" -s "$serial" get-state
    booted() {
        [ "$("$adb" -s "$serial" shell getprop sys.boot_completed 2>/dev/null | tr -d '\r')" = "1" ]
    }
    until_ok 600 "the emulator to boot" booted
fi
export ANDROID_SERIAL="$serial"
# The journeys wait on what is drawn, never on how long an animation takes;
# turning animations off keeps a slow host from timing a wait out. The
# profile and the benchmarks put them back: a fling whose animation is scaled
# to nothing draws a frame or two, not the scroll a viewer sees.
animation_scale=0
[ "$mode" = journeys ] || animation_scale=1
for setting in window_animation_scale transition_animation_scale animator_duration_scale; do
    "$adb" shell settings put global "$setting" "$animation_scale"
done
"$adb" shell rm -rf "$screens_device"
"$adb" shell mkdir -p "$screens_device"

# --- 5. The journeys --------------------------------------------------------

set -- \
    "-Pandroid.testInstrumentationRunnerArguments.beamServerA=https://10.0.2.2:8443" \
    "-Pandroid.testInstrumentationRunnerArguments.beamServerB=https://10.0.2.2:8444" \
    "-Pandroid.testInstrumentationRunnerArguments.beamDex=https://10.0.2.2:5558" \
    "-Pandroid.testInstrumentationRunnerArguments.beamIssuer=$issuer" \
    "-Pandroid.testInstrumentationRunnerArguments.beamCertificateSha256=$fingerprint" \
    "-Pandroid.testInstrumentationRunnerArguments.beamScreensDir=$screens_device"
if [ -n "$filter" ]; then
    set -- "$@" "-Pandroid.testInstrumentationRunnerArguments.class=$filter"
fi

case "$mode" in
    journeys)
        task=:app:connectedDebugAndroidTest
        ;;
    profile)
        # Runs `:baselineprofile`'s generators on this device and copies the
        # profile into app/src/release/generated/baselineProfiles/.
        task=:app:generateBaselineProfile
        ;;
    benchmark)
        # Macrobenchmark refuses an emulator unless told this is deliberate:
        # its numbers are for comparing runs on one host, not for a phone.
        set -- "$@" "-Pandroid.testInstrumentationRunnerArguments.androidx.benchmark.suppressErrors=EMULATOR"
        task=:benchmark:connectedBenchmarkReleaseAndroidTest
        ;;
esac

tests=0
(cd beam-android && ./gradlew --max-workers="$BEAM_GRADLE_WORKERS" "$task" "$@") || tests=$?
[ "$mode" = journeys ] || exit "$tests"

# Pulled whether the journeys passed or not: a failing step's screen is the
# first thing to look at.
rm -rf "$screens_out"
mkdir -p "$screens_out"
"$adb" pull "$screens_device/." "$screens_out" >/dev/null 2>&1 || true
echo "android:e2e: screenshots in ${screens_out#"$root"/}"
exit "$tests"
