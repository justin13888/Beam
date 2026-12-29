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
# The journeys run twice over, in two APKs. Most drive servers A and B from
# inside the app. The last (`:testing:certificates`, #562) drives the app from
# outside, against a third server on 127.0.0.1:8002 that only its own people
# can reach: a terminator of its own refuses the handshake of anyone without a
# client certificate from a private authority, and the authority, the server's
# certificate and two client keys are generated here, for this run. That APK
# makes itself the device's owner to install them, which Android allows only on
# a device with no accounts, and gives the device up again afterwards.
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
#   https://10.0.2.2:8445 -> server C, to those with a client certificate
#   https://dex.beam.localhost:8446 -> server C's Dex, for the system browser;
#     `adb reverse` carries the emulator's own loopback here
#
# The servers run on the host rather than as an image, as `e2e:server` runs
# them: building beam-server/Containerfile compiles FFmpeg and a release
# server, which is most of an hour cold, and the binary is what that image
# runs anyway.
#
# Needs a container runtime, the FFmpeg CLI with libx264 and openssl on PATH,
# KVM for the emulator, and the host ports 8000-8002, 8443-8446, 5556, 5558 and
# 5559 free -- Dex's 5556 is fixed by its issuer, so a running `dev:up` Dex has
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
# A class under dev.beam.android.testing.certificates runs only that journey,
# and any other only the first APK's.
#
# The same stack serves the release build's baseline profile and its
# macrobenchmarks (#535), whose browse journey signs in to server A and flings
# its library's grid. A first argument of `--profile` or `--benchmark` runs
# those instead of the journeys -- `mise run android:baselineprofile` and
# `mise run android:benchmark` -- with a catalogue of short titles added to
# server A's library so the grid has something to scroll, and with the
# device's animations left on, since a fling with its animation scaled to
# nothing is not the scroll a viewer sees.
#
# A first argument of `--background` runs one check instead, over the journeys'
# whole stack: that the release build already installed on the device stays
# alive for BEAM_ANDROID_BACKGROUND_SECONDS (default 200) in the background
# after each kind of sign-in (#606). `mise run android:release:background`
# installs that build first.
#
# A first argument of `--store` takes Play's screenshots, for
# `mise run android:play:assets`, which is scripts/play-assets.sh. Server A
# then holds the Blender open movies scripts/play-media.sh fetches instead of
# rendered test patterns, so it needs no FFmpeg; its artwork comes from the
# private Dex, as server C's does; and servers B and C are not started. The
# captures are left in beam-android/app/build/outputs/play-captures/.
#
# A first argument of `--hybrid` asks which Android versions work with a server
# that accepts no key exchange but X25519MLKEM768 (#620), for
# `mise run android:hybrid`. Server A is then reached through a terminator that
# accepts nothing else, on https://10.0.2.2:8445, signs in with the private Dex,
# and is the only server. The run first proves the terminator refuses a client
# that offers X25519 alone, and ends by listing who got through it, by user
# agent: the app's core, its player and downloads (OkHttp), and its sign-in page
# (the WebView, with its version). BEAM_ANDROID_E2E_HOLD=1 keeps the stack up
# afterwards until the script is interrupted, for trying the app by hand.
set -eu

root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"
. scripts/compose.sh

mode=journeys
case "${1:-}" in
    --profile) mode=profile; shift ;;
    --benchmark) mode=benchmark; shift ;;
    --background) mode=background; shift ;;
    --store) mode=store; shift ;;
    --hybrid) mode=hybrid; shift ;;
esac
filter=${1:-}
# Whether to run server C, which takes a client certificate.
private_server=false
case "$mode" in journeys | background) private_server=true ;; esac
# Whether to run server C's Dex, which is also what serves artwork over TLS.
private_dex=$private_server
case "$mode" in store | hybrid) private_dex=true ;; esac
# The titles rendered for the grid to scroll: several phone screens of
# posters, so three flings down never reach its end.
catalogue=0
[ "$private_dex" = true ] || catalogue=${BEAM_ANDROID_BENCHMARK_TITLES:-60}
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
private_issuer=https://dex.beam.localhost:8446/dex

stack() {
    compose -p beam-android-e2e --env-file /dev/null \
        -f compose.dependencies.yaml -f beam-android/e2e/compose.e2e.yaml \
        --profile dev-idp --profile android-e2e --profile android-e2e-private "$@"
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
    if [ -n "${certificates_device:-}" ]; then
        "$adb" shell rm -rf "$certificates_device" >/dev/null 2>&1 || true
        "$adb" reverse --remove tcp:8446 >/dev/null 2>&1 || true
        "$adb" shell rm -f "$chrome_flags" >/dev/null 2>&1 || true
        "$adb" shell am clear-debug-app >/dev/null 2>&1 || true
    fi
    if [ -n "$booted_emulator" ]; then
        "$adb" -s "$booted_emulator" emu kill >/dev/null 2>&1 || true
    fi
    stack down -v --remove-orphans >/dev/null 2>&1 || true
    exit "$status"
}

rm -rf "$work"
mkdir -p "$work/tls" "$work/private/artwork"
# Read by every compose command below, the first `down` among them.
export POSTGRES_HOST_PORT="$pg_port"
POSTGRES_PASSWORD=$(random_password)
export POSTGRES_PASSWORD
export BEAM_ANDROID_E2E_TLS_DIR="$work/tls"
export BEAM_ANDROID_E2E_PRIVATE_DIR="$work/private"
if [ "$mode" = hybrid ]; then
    export BEAM_ANDROID_E2E_PRIVATE_ROUTES=traefik-hybrid.yaml
    # Where the tests approve a sign-in: the Dex server A signs in with.
    export BEAM_ANDROID_E2E_DEX_PORT=5559
fi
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
if [ "$mode" = store ]; then
    scripts/play-media.sh "$work/videos-a" "$work/private/artwork"
else
# Long enough that two 30-second skips land well short of the end, which the
# resume journey relies on. The titles are what the journeys look for
# (beam-android/app/src/androidTest/.../E2eStack.kt).
render "$work/videos-a/Films" "Beam Android Journey (2026)" 180
[ "$mode" = hybrid ] || render "$work/videos-b/Films" "Beam Second Server (2025)" 30
[ "$private_server" != true ] || render "$work/videos-c/Films" "Beam Private Server (2024)" 30
# The catalogue's titles are what `:benchmark:journeys` looks for
# (`Stack.CATALOGUE_TITLE_PREFIX`); one second each, since only their posters
# are ever on screen.
n=1
while [ "$n" -le "$catalogue" ]; do
    title=$(printf 'Beam Benchmark %03d (%d)' "$n" $((1950 + n)))
    render "$work/videos-a/Films" "$title" 1
    n=$((n + 1))
done
fi

# The certificate a LAN server would present: self-signed, for the address the
# emulator dials. The core admits a pinned certificate only for a host it
# covers, so the subject alternative name is the point, not decoration.
openssl req -x509 -newkey rsa:2048 -nodes -days 2 \
    -subj "/CN=Beam Android e2e" \
    -addext "subjectAltName=IP:10.0.2.2,DNS:localhost" \
    -keyout "$work/tls/key.pem" -out "$work/tls/cert.pem" 2>/dev/null
chmod a+r "$work/tls/key.pem" "$work/tls/cert.pem"
fingerprint=$(openssl x509 -in "$work/tls/cert.pem" -noout -fingerprint -sha256 | sed 's/^.*=//; s/://g')

# The private authority, and what it signed: server C's certificate, which is
# also its Dex's, and a client certificate for each kind of key Android's store
# holds. DER beside PEM, because that is what Android's own API reads.
private="$work/private"
# sign NAME EXTENSIONS NEWKEY...: a certificate for a new key, from the authority.
sign() {
    name=$1
    extensions=$2
    shift 2
    openssl req -newkey "$@" -nodes -subj "/CN=Beam journey $name" \
        -keyout "$private/$name.key" -out "$private/$name.csr" 2>/dev/null
    printf '%s\n' "$extensions" >"$private/$name.ext"
    openssl x509 -req -in "$private/$name.csr" -days 2 -CA "$private/ca.pem" -CAkey "$private/ca.key" \
        -extfile "$private/$name.ext" -out "$private/$name.pem" 2>/dev/null
    openssl x509 -in "$private/$name.pem" -outform DER -out "$private/$name.crt.der"
    openssl pkcs8 -topk8 -nocrypt -in "$private/$name.key" -outform DER -out "$private/$name.key.der"
}
if [ "$private_dex" = true ]; then
    openssl req -x509 -newkey rsa:2048 -nodes -days 2 -subj "/CN=Beam journey authority" \
        -addext "keyUsage=critical,keyCertSign,cRLSign" \
        -keyout "$private/ca.key" -out "$private/ca.pem" 2>/dev/null
    openssl x509 -in "$private/ca.pem" -outform DER -out "$private/ca.crt.der"
    # Named for the provider alone under `--hybrid`, or Traefik would present it
    # to a client that connects by address, in place of the one to be pinned.
    names=IP:10.0.2.2,IP:127.0.0.1,DNS:dex.beam.localhost
    [ "$mode" != hybrid ] || names=DNS:dex.beam.localhost
    sign server "subjectAltName=$names
extendedKeyUsage=serverAuth" rsa:2048
    sign client-rsa "extendedKeyUsage=clientAuth" rsa:2048
    sign client-ec "extendedKeyUsage=clientAuth" ec -pkeyopt ec_paramgen_curve:P-256
    # The same accounts and client as the other journeys' Dex, at the address
    # server C and the system browser both reach it by.
    sed -e "s|^issuer: .*|issuer: $private_issuer|" \
        -e "s|http://localhost:8000/v1/auth/callback|https://10.0.2.2:8445/v1/auth/callback|" \
        -e "s|/var/dex/dex.db|/tmp/dex.db|" \
        dex/config.yaml >"$private/dex.yaml"
    # Server C's title has a poster, which needs a provider to come from: its
    # Dex's own logo, replaced with a frame of the test pattern
    # (compose.e2e.yaml), is one address over TLS that is already there.
    if [ "$private_server" = true ]; then
        ffmpeg -nostdin -hide_banner -loglevel error -y \
            -f lavfi -i "testsrc2=size=500x750" -frames:v 1 "$private/poster.png"
    else
        : >"$private/poster.png"
    fi
    # Read from the image's directory rather than from inside the binary.
    printf '\nfrontend:\n  dir: /srv/dex/web\n' >>"$private/dex.yaml"
    chmod -R a+rX "$private"
fi
# The tests trust one certificate, so both terminators present it.
if [ "$mode" = hybrid ]; then
    cp "$work/tls/cert.pem" "$private/pinned.pem"
    cp "$work/tls/key.pem" "$private/pinned.key"
fi

# --- 2. Postgres, Dex and the terminators -----------------------------------

stack up -d --wait postgres dex
stack up -d e2e-tls
[ "$private_dex" != true ] || stack up -d e2e-private-dex e2e-private-tls
stack exec -T postgres createdb -U beam beam_b
[ "$private_server" != true ] || stack exec -T postgres createdb -U beam beam_c

# --- 3. The servers ---------------------------------------------------------

server_binary="$root/target/debug/beam-server"
[ -x "$server_binary" ] || {
    echo "android:e2e: $server_binary is missing; the task builds it first" >&2
    exit 1
}

# serve NAME PORT PUBLIC_URL DATABASE VIDEOS ISSUER [AUTHORITY]: start one
# server, trusting only the certificates in AUTHORITY when given, on a cleared
# environment, as beam-test-support's e2e stack does, so a developer's own
# BEAM_* variables cannot change what the journeys test. LD_LIBRARY_PATH is
# passed on when set: a server linked against a system FFmpeg outside the
# loader's default paths, as CI's is, does not start without it.
serve() {
    mkdir -p "$work/data-$1"
    env -i PATH="$PATH" HOME="$HOME" RUST_LOG="${RUST_LOG:-info}" \
        ${LD_LIBRARY_PATH:+"LD_LIBRARY_PATH=$LD_LIBRARY_PATH"} \
        ${7:+"SSL_CERT_FILE=$7"} \
        BEAM_BIND_ADDRESS="127.0.0.1:$2" \
        BEAM_SERVER_URL="$3" \
        BEAM_WEB_URL="$3" \
        BEAM_DATABASE_URL="postgres://beam:$POSTGRES_PASSWORD@127.0.0.1:$pg_port/$4" \
        BEAM_DB_MIN_CONNECTIONS=1 \
        BEAM_DB_MAX_CONNECTIONS=5 \
        BEAM_VIDEO_DIR="$5" \
        BEAM_DATA_DIR="$work/data-$1" \
        BEAM_LIBRARIES="$libraries" \
        BEAM_OIDC_ISSUER="$6" \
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
libraries='[{"name":"Films","path":"Films"}]'
if [ "$mode" = store ]; then
    libraries='[{"name":"Films","path":"Films"},{"name":"Series","path":"Series"}]'
    serve a 8000 https://10.0.2.2:8443 beam "$work/videos-a" "$issuer" "$private/ca.pem"
elif [ "$mode" != hybrid ]; then
    serve a 8000 https://10.0.2.2:8443 beam "$work/videos-a" "$issuer"
    serve b 8001 https://10.0.2.2:8444 beam_b "$work/videos-b" "$issuer"
fi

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
# Started once its Dex answers, because it reads the provider's keys as it
# starts and finds none from a Dex still coming up.
if [ "$private_dex" = true ]; then
    until_ok 60 "server C's Dex to answer through TLS" \
        curl -fs --cacert "$private/ca.pem" "$private_issuer/healthz"
fi
if [ "$mode" = hybrid ]; then
    serve a 8000 https://10.0.2.2:8445 beam "$work/videos-a" "$private_issuer" "$private/ca.pem"
fi
if [ "$private_server" = true ]; then
    serve c 8002 https://10.0.2.2:8445 beam_c "$work/videos-c" "$private_issuer" "$private/ca.pem"
fi
# indexed DATABASE FILES: whether that server has indexed at least FILES files.
indexed() {
    count=$(stack exec -T postgres psql -U beam -d "$1" --no-psqlrc --tuples-only --no-align \
        -c "select count(*) from files" 2>/dev/null | tr -d '[:space:]')
    [ "${count:-0}" -ge "$2" ]
}
until_ok 180 "server A to answer through TLS" curl -fsk https://127.0.0.1:8443/v1/health
case "$mode" in store | hybrid) ;; *) until_ok 180 "server B to answer through TLS" curl -fsk https://127.0.0.1:8444/v1/health ;; esac
until_ok 30 "Dex to answer through TLS" curl -fsk https://127.0.0.1:5558/dex/healthz
if [ "$mode" = store ]; then
    films=$(find "$work/videos-a" -name '*.mp4' | wc -l)
    # Hashing and probing a few hundred megabytes, not test patterns.
    until_ok 600 "server A to index the open movies" indexed beam "$films"
    stack exec -T postgres psql -U beam -d beam --quiet --no-psqlrc \
        -v artwork="$private_issuer/theme/artwork" <beam-android/e2e/store/catalog.sql
else
    until_ok 180 "server A to index its library" indexed beam $((1 + catalogue))
    [ "$mode" = hybrid ] || until_ok 180 "server B to index its library" indexed beam_b 1
fi
if [ "$private_server" = true ]; then
    until_ok 180 "server C to answer a client with a certificate" \
        curl -fs --cacert "$private/ca.pem" --cert "$private/client-ec.pem" --key "$private/client-ec.key" \
        https://127.0.0.1:8445/v1/health
    until_ok 180 "server C to index its library" indexed beam_c 1
    stack exec -T postgres psql -U beam -d beam_c --quiet \
        -c "update movies set poster_url = '$private_issuer/theme/logo.png'"
fi

if [ "$mode" = hybrid ]; then
    # handshake GROUP: whether the terminator completes one with a client that
    # offers GROUP alone, and that the exchange agreed on is that one.
    handshake() {
        openssl s_client -connect 127.0.0.1:8445 -tls1_3 -groups "$1" </dev/null >"$work/handshake-$1.log" 2>&1 &&
            grep -q "Negotiated TLS1.3 group: $1" "$work/handshake-$1.log"
    }
    # Asked first: a terminator that is down, or an openssl older than 3.5,
    # would otherwise pass for one that refuses.
    handshake X25519MLKEM768 || {
        cat "$work/handshake-X25519MLKEM768.log" >&2
        echo "android:e2e: the hybrid-only terminator refused X25519MLKEM768; this needs openssl 3.5 or later" >&2
        exit 1
    }
    for group in X25519 P-256; do
        if handshake "$group"; then
            echo "android:e2e: the hybrid-only terminator accepted $group" >&2
            exit 1
        fi
        grep -q "handshake failure" "$work/handshake-$group.log" || {
            cat "$work/handshake-$group.log" >&2
            echo "android:e2e: $group failed, but not by the terminator refusing it" >&2
            exit 1
        }
    done
    echo "android:e2e: the terminator accepts X25519MLKEM768 and refuses X25519 and P-256"
fi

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
case "$mode" in profile | benchmark) animation_scale=1 ;; esac
for setting in window_animation_scale transition_animation_scale animator_duration_scale; do
    "$adb" shell settings put global "$setting" "$animation_scale"
done
"$adb" shell rm -rf "$screens_device"
"$adb" shell mkdir -p "$screens_device"
certificates_device=/data/local/tmp/beam-e2e-certificates
chrome_flags=/data/local/tmp/chrome-command-line
if [ "$private_server" = true ]; then
    "$adb" shell rm -rf "$certificates_device"
    "$adb" shell mkdir -p "$certificates_device"
    for file in ca.crt client-rsa.crt client-rsa.key client-ec.crt client-ec.key; do
        "$adb" push "$private/$file.der" "$certificates_device/$file.der" >/dev/null
    done
    "$adb" reverse tcp:8446 tcp:8446 >/dev/null
    # Sign-in to server C opens Chrome, whose welcome screens come before any
    # page. Chrome reads flags from this file only while it is the app being
    # debugged, which it is until teardown.
    "$adb" shell "echo '_ --disable-fre --no-first-run --no-default-browser-check' >$chrome_flags"
    "$adb" shell am set-debug-app --persistent com.android.chrome
    "$adb" shell am force-stop com.android.chrome
fi

# --- 5. The journeys --------------------------------------------------------

server_a=https://10.0.2.2:8443
if [ "$mode" = hybrid ]; then
    server_a=https://10.0.2.2:8445
    issuer=$private_issuer
    # Where the sign-in page finds Dex, by the name it is redirected to.
    "$adb" reverse tcp:8446 tcp:8446 >/dev/null
    journeys=dev.beam.android.e2e.JourneysTest
    filter=${filter:-$journeys#j1_deviceCodeSignIn,$journeys#j3_playSeekBackgroundResume,$journeys#j4_downloadAndPlayOffline}
fi
set -- \
    "-Pandroid.testInstrumentationRunnerArguments.beamServerA=$server_a" \
    "-Pandroid.testInstrumentationRunnerArguments.beamServerB=https://10.0.2.2:8444" \
    "-Pandroid.testInstrumentationRunnerArguments.beamDex=https://10.0.2.2:5558" \
    "-Pandroid.testInstrumentationRunnerArguments.beamIssuer=$issuer" \
    "-Pandroid.testInstrumentationRunnerArguments.beamCertificateSha256=$fingerprint" \
    "-Pandroid.testInstrumentationRunnerArguments.beamScreensDir=$screens_device" \
    "-Pandroid.testInstrumentationRunnerArguments.beamPrivateServer=https://10.0.2.2:8445" \
    "-Pandroid.testInstrumentationRunnerArguments.beamCertificatesDir=$certificates_device"
if [ -n "$filter" ]; then
    set -- "$@" "-Pandroid.testInstrumentationRunnerArguments.class=$filter"
fi

case "$mode" in
    journeys)
        # `--continue`, so a failing journey in one APK does not hide the
        # other's.
        task=":app:connectedDebugAndroidTest :testing:certificates:connectedDebugAndroidTest --continue"
        case "$filter" in
            dev.beam.android.testing.certificates.*) task=:testing:certificates:connectedDebugAndroidTest ;;
            ?*) task=:app:connectedDebugAndroidTest ;;
            # Play's screenshots are taken over a library only `--store` has.
            *) set -- "$@" "-Pandroid.testInstrumentationRunnerArguments.notPackage=dev.beam.android.e2e.store" ;;
        esac
        ;;
    store)
        set -- "$@" "-Pandroid.testInstrumentationRunnerArguments.package=dev.beam.android.e2e.store"
        task=:app:connectedDebugAndroidTest
        screens_out="$root/beam-android/app/build/outputs/play-captures"
        ;;
    hybrid) task=:app:connectedDebugAndroidTest ;;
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
    background)
        "$adb" shell pm path dev.beam.android >/dev/null || {
            echo "android:e2e: the release build is not installed; run 'mise run android:release:background'" >&2
            exit 1
        }
        # Which of two cases this device tests. WebView 141 to 154 aborts an
        # app that has used one when Android trims it on a kernel that counts
        # more shared than resident memory, so the app withholds the trim there
        # (docs/testing.md); everywhere else it passes the trim on.
        if "$adb" shell cat /proc/self/statm | awk '{ exit !($3 > $2) }'; then
            echo "android:e2e: $serial counts more shared than resident memory: the app has to withhold the trim"
        else
            echo "android:e2e: $serial counts its memory correctly: the app passes the trim on"
        fi
        set -- "$@" \
            "-Pandroid.testInstrumentationRunnerArguments.beamApp=dev.beam.android" \
            "-Pandroid.testInstrumentationRunnerArguments.beamBackgroundSeconds=${BEAM_ANDROID_BACKGROUND_SECONDS:-200}"
        [ -n "$filter" ] || set -- "$@" \
            "-Pandroid.testInstrumentationRunnerArguments.class=dev.beam.android.testing.certificates.BackgroundAfterSignInTest"
        task=:testing:certificates:connectedDebugAndroidTest
        ;;
esac

tests=0
# shellcheck disable=SC2086 # $task is one or more words
(cd beam-android && ./gradlew --max-workers="$BEAM_GRADLE_WORKERS" $task "$@") || tests=$?
case "$mode" in journeys | store | hybrid) ;; *) exit "$tests" ;; esac

# Which step failed and why, here rather than only in Gradle's HTML report:
# the runner logs each failure under this tag.
if [ "$tests" -ne 0 ]; then
    echo "android:e2e: the failures $serial logged follow" >&2
    "$adb" logcat -d -v raw -s TestRunner:E | grep -v '^--------- ' | head -n 60 >&2 || true
fi

# Pulled whether the journeys passed or not: a failing step's screen is the
# first thing to look at.
rm -rf "$screens_out"
mkdir -p "$screens_out"
"$adb" pull "$screens_device/." "$screens_out" >/dev/null 2>&1 || true
[ "$mode" != store ] || "$adb" shell getprop ro.build.fingerprint | tr -d '\r' >"$screens_out/system-image.txt"
echo "android:e2e: screenshots in ${screens_out#"$root"/}"
if [ "$mode" = hybrid ]; then
    webview=$("$adb" shell dumpsys webviewupdate | tr -d '\r' | sed -n 's/.*Current WebView package (name, version): (\(.*\)).*/\1/p')
    echo "android:e2e: Android $("$adb" shell getprop ro.build.version.release | tr -d '\r')," \
        "API $("$adb" shell getprop ro.build.version.sdk_full | tr -d '\r')" \
        "($("$adb" shell getprop ro.build.version.sdk | tr -d '\r')), WebView ${webview:-unknown}"
    echo "android:e2e: requests that got through the hybrid-only terminator, by client:"
    stack logs e2e-private-tls 2>/dev/null | grep '"RouterName":"hybrid@file"' |
        sed -n 's/.*"request_User-Agent":"\([^"]*\)".*/\1/p; t; s/.*/(no user agent: the core)/p' | sort | uniq -c
    # This script's own two refusals, of X25519 and P-256 alone, are among them.
    echo "android:e2e: handshakes that failed there, by reason:"
    stack logs e2e-private-tls 2>/dev/null | sed -n 's/.*TLS handshake error from [^ ]*: \([^[:cntrl:]]*\).*/\1/p' | sort | uniq -c
    if [ "${BEAM_ANDROID_E2E_HOLD:-0}" = 1 ]; then
        echo "android:e2e: holding the stack up; interrupt this script to take it down"
        wait
    fi
fi
exit "$tests"
