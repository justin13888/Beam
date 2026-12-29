#!/bin/sh
# Is this Beam server reached safely, and as it should be, from where you are?
#
#   sh remote-check.sh https://beam.example.com               what anybody can see
#   sh remote-check.sh --signed-in https://beam.example.com   and what a viewer gets
#
# Run it from outside your home: from a phone's hotspot, say, and not from the
# server or its network. It needs curl and openssl, and jq with --signed-in.
#
# It only reads. It signs nobody in, changes nothing at the server, and sends
# requests to the addresses you name and nowhere else. It never prints your
# session, a title, or a file's name.
#
# --signed-in asks for the value of your browser's `__Host-beam_session` cookie,
# or reads it from standard input. It must not be an argument, which other
# programs on the machine could read. An administrator's session also shows
# whether a proxy buffers films, which takes about a minute.
#
# Environment, all of it optional:
#   BEAM_ISSUER           your identity provider's address, as in BEAM_OIDC_ISSUER,
#                         to check that a sign-in could reach it from here
#   BEAM_CLIENT_CERT      a client certificate and its key, both PEM files, where
#   BEAM_CLIENT_KEY       your proxy demands one
#   BEAM_CA               a PEM file of your own certificate authority, trusted
#                         beside no other
#   BEAM_EXPECT_ADDRESS   the address you had when you signed in, to compare
#
# Exits 0 when nothing failed, 1 when something did, 2 when it could not run.
#
# The guide: https://beam.justinchung.net/operate/remote-access/
set -eu

usage() {
    echo "usage: remote-check.sh [--signed-in] https://beam.example.com" >&2
    exit 2
}
need() {
    command -v "$1" > /dev/null || {
        echo "remote-check: $1 is not installed" >&2
        exit 2
    }
}

signed_in=0
[ "${1:-}" != --signed-in ] || {
    signed_in=1
    shift
}
[ $# -eq 1 ] || usage
# An origin and nothing else: no path, and nobody's name or password.
origin=${1%/}
authority=${origin#https://}
case "$origin" in https://*) ;; *) usage ;; esac
case "$authority" in "" | *[!A-Za-z0-9.:-]*) usage ;; esac
host=${authority%%:*}
port=${authority#"$host"}
port=${port#:}
port=${port:-443}

need curl
need openssl
session=""
if [ "$signed_in" = 1 ]; then
    need jq
    if [ -t 0 ]; then
        printf 'The value of the __Host-beam_session cookie (not shown): ' >&2
        saved=$(stty -g)
        trap 'stty "$saved"' EXIT INT TERM
        stty -echo
        IFS= read -r session || true
        stty "$saved"
        trap - EXIT INT TERM
        echo >&2
    else
        IFS= read -r session || true
    fi
    # What Beam writes, which also keeps curl's configuration, below, one line.
    case "$session" in
        "" | *[!A-Za-z0-9_-]*)
            echo "remote-check: that is not a session cookie's value" >&2
            exit 2
            ;;
    esac
fi

work=$(mktemp -d)
reader=""
finish() {
    [ -z "$reader" ] || kill "$reader" 2> /dev/null || true
    rm -rf "$work"
}
trap finish EXIT
trap 'exit 130' INT TERM

failed=0
ok() { printf 'ok    %s\n' "$1"; }
fail() {
    printf 'FAIL  %s\n' "$1"
    failed=1
}
skip() { printf 'skip  %s\n' "$1"; }
note() { printf 'note  %s\n' "$1"; }

# get ARGUMENT...: curl, as this check always runs it. A redirect is not
# followed, so nothing goes to a server nobody named, and the settings in the
# user's own .curlrc, `insecure` among them, do not count. With `replace` set,
# curl takes the place of the shell that runs this.
replace=""
get() {
    [ -z "${BEAM_CA:-}" ] || set -- --cacert "$BEAM_CA" "$@"
    ${replace:+exec} curl -q --silent --show-error --max-time 20 --proto =https "$@"
}
# beam ARGUMENT...: the same with the client certificate, for Beam alone.
beam() {
    [ -z "${BEAM_CLIENT_CERT:-}" ] || set -- --cert "$BEAM_CLIENT_CERT" "$@"
    [ -z "${BEAM_CLIENT_KEY:-}" ] || set -- --key "$BEAM_CLIENT_KEY" "$@"
    get "$@"
}
# viewer ARGUMENT...: the same as the signed-in viewer. The cookie goes in on
# standard input, where no other program sees it.
viewer() { cookie | beam --config - "$@"; }
cookie() { printf 'header = "Cookie: __Host-beam_session=%s"\n' "$session"; }
# private ADDRESS: whether it is one of a private network, or of this machine.
private() {
    case "$1" in
        10.* | 192.168.* | 169.254.* | 127.* | ::1 | [Ff][CcDd]*:* | [Ff][Ee][89AaBb]*:*) return 0 ;;
        172.1[6-9].* | 172.2[0-9].* | 172.3[01].*) return 0 ;;
        100.6[4-9].* | 100.[7-9][0-9].* | 100.1[01][0-9].* | 100.12[0-7].*) return 0 ;;
        *) return 1 ;;
    esac
}

# --- What anybody can see -----------------------------------------------------

if ! seen=$(beam --output "$work/health" \
    --write-out '%{http_code} %{http_version} %{remote_ip} %{local_ip}' \
    "$origin/v1/health" 2> "$work/error"); then
    fail "certificate and connection: $(head -n 1 "$work/error")"
    echo "Nothing else can be checked until this works."
    exit 1
fi
read -r status version server_address local_address << EOT
$seen
EOT
if grep -q '"status" *: *"healthy"' "$work/health"; then
    ok "certificate: trusted, and for $host"
    ok "Beam answers, over HTTP/$version"
else
    ok "certificate: trusted, and for $host"
    fail "Beam: /v1/health answered $status, and not that it is healthy"
fi

# The certificate is in the greeting, before a client's own is asked for.
if openssl s_client -connect "$host:$port" -servername "$host" < /dev/null 2> /dev/null |
    openssl x509 -out "$work/certificate" 2> /dev/null; then
    until=$(openssl x509 -in "$work/certificate" -noout -enddate)
    # Caddy's own authority signs for twelve hours and renews by itself.
    if openssl x509 -in "$work/certificate" -noout -checkend 7200 > /dev/null; then
        ok "certificate: valid until ${until#notAfter=}"
    else
        fail "certificate: runs out within two hours, at ${until#notAfter=}: is it being renewed?"
    fi
else
    skip "certificate: how long it is valid could not be read"
fi

if [ -n "${BEAM_CLIENT_CERT:-}" ]; then
    # Refused in the greeting, or with an answer that is not Beam's.
    if get --output "$work/bare" "$origin/v1/health" 2> /dev/null &&
        grep -q '"status" *: *"' "$work/bare"; then
        fail "client certificate: Beam also answers a device that has none"
    else
        ok "client certificate: a device without one is refused"
    fi
fi

# answers_as PATH TYPE...: whether PATH answers as Beam does, with one of these
# content types or a problem document. The web app's page, a proxy's own refusal
# or nothing at all is right.
answers_as() {
    path=$1
    shift
    seen=$(beam --output /dev/null --write-out '%{http_code} %{content_type}' "$origin$path" 2> /dev/null) || true
    case "$seen" in *" application/problem+json"*) return 0 ;; esac
    for wanted in "$@"; do
        case "$seen" in "200 $wanted"*) return 0 ;; esac
    done
    return 1
}
# With metrics turned off Beam's answer is a problem document, and the route is
# still open.
if answers_as /metrics text/plain application/openmetrics-text; then
    fail "/metrics: anybody can reach it. Forward only the web app's port, or only /v1"
else
    ok "/metrics: not reachable"
fi
if answers_as /api-doc/openapi.json application/json application/openapi+json; then
    fail "/openapi: the server's own port is forwarded. Forward only the web app's port, or only /v1"
else
    ok "/openapi: not reachable"
fi

if [ -n "${BEAM_ISSUER:-}" ]; then
    issuer=${BEAM_ISSUER%/}
    if ! get --output "$work/issuer" --fail \
        "$issuer/.well-known/openid-configuration" 2> "$work/error"; then
        fail "identity provider: nobody can sign in from here: $(head -n 1 "$work/error")"
    elif grep -q '"authorization_endpoint"' "$work/issuer"; then
        ok "identity provider: reachable from here, without a client certificate"
    else
        fail "identity provider: its address answers, but not as an OpenID Connect provider"
    fi
else
    skip "identity provider: set BEAM_ISSUER to check that it can be reached from here"
fi

# --- What a viewer gets -------------------------------------------------------

conclude() {
    [ "$failed" = 0 ] || {
        echo "Something is wrong. https://beam.justinchung.net/operate/remote-access/ says how to put it right."
        exit 1
    }
    echo "Nothing failed."
    exit 0
}

if [ "$signed_in" = 0 ]; then
    skip "your address, byte ranges and buffering: run it with --signed-in"
    conclude
fi

if ! viewer --fail --output "$work/sessions" "$origin/v1/sessions" 2> /dev/null ||
    ! address=$(jq -er '.items[] | select(.current) | .ip' "$work/sessions" 2> /dev/null); then
    fail "session: Beam does not accept it. Copy the cookie again, from a browser that is signed in"
    conclude
fi
when="when you signed in"

# streams FILE: what Beam is sending on this session, which it tells only an
# administrator: its id and address, one a line. It names no title or file.
viewer --fail --output "$work/me" "$origin/v1/me" 2> /dev/null || true
streams() {
    viewer --fail --output "$work/streams" "$origin/v1/admin/streams" 2> /dev/null &&
        jq -r --slurpfile me "$work/me" --slurpfile sessions "$work/sessions" '
            ($sessions[0].items[] | select(.current).name) as $device
            | .items[] | select(.user_id == $me[0].id and .device == $device)
            | "\(.id) \(.address)"' "$work/streams" > "$1" 2> /dev/null
}

# The largest file among the first of each library, since a small one tells
# nothing of buffering. Only its id and its size are read.
film=""
size=0
viewer --fail --output "$work/libraries" "$origin/v1/libraries" 2> /dev/null || true
for library in $(jq -r '.items[].id' "$work/libraries" 2> /dev/null); do
    viewer --fail --output "$work/files" "$origin/v1/libraries/$library/files" 2> /dev/null || continue
    largest=$(jq -r '.items | max_by(.size_bytes) // empty | "\(.id) \(.size_bytes)"' "$work/files")
    if [ -n "$largest" ] && [ "${largest#* }" -gt "$size" ]; then
        film=${largest% *}
        size=${largest#* }
    fi
done

ranges=""
stream=""
if [ -n "$film" ]; then
    piece=2097152
    [ "$size" -gt "$piece" ] || piece=$((size / 2))
    streams "$work/before" && administrator=1 || administrator=0
    # From the second byte, so that a whole file cannot pass for the part.
    answer=$(viewer --range "1-$piece" --max-filesize "$piece" --max-time 60 --output /dev/null \
        --dump-header "$work/headers" --write-out '%{http_code} %{size_download} %{speed_download}' \
        "$origin/v1/files/$film/stream" 2> /dev/null) || answer="none 0 0"
    read -r status got speed << EOT
$answer
EOT
    speed=${speed%.*}
    if [ "$status" = 206 ] && [ "$got" = "$piece" ] && [ "$speed" -gt 0 ] &&
        tr -d '\r' < "$work/headers" | grep -qi "^content-range: bytes 1-$piece/$size\$"; then
        ranges=1
    else
        ranges=0
    fi
    # The one that was not there before is this check's own.
    if [ "$administrator" = 1 ] && streams "$work/after"; then
        # Not every grep takes a file of no patterns for one that matches nothing.
        if [ -s "$work/before" ]; then
            fresh=$(grep -vxF -f "$work/before" "$work/after" || true)
        else
            fresh=$(cat "$work/after")
        fi
        if [ "$(printf '%s\n' "$fresh" | grep -c .)" = 1 ]; then
            stream=${fresh%% *}
            address=${fresh#* }
            when="now"
        fi
    fi
fi

if [ -n "${BEAM_EXPECT_ADDRESS:-}" ]; then
    if [ "$address" = "$BEAM_EXPECT_ADDRESS" ]; then
        ok "your address: Beam sees $address ($when)"
    else
        fail "your address: Beam sees $address ($when), and not $BEAM_EXPECT_ADDRESS"
    fi
else
    case "$address" in
        127.* | ::1) proxy=1 ;;
        *) if private "$address" && ! private "$server_address"; then proxy=1; else proxy=0; fi ;;
    esac
    if [ "$proxy" = 1 ]; then
        fail "your address: Beam sees $address ($when), which is a proxy's or a router's, and not yours"
    elif [ "$address" = "$local_address" ]; then
        ok "your address: Beam sees $address ($when), which is this device's"
    else
        ok "your address: Beam sees $address ($when)"
        note "compare that with the address you have here: another means everybody shares one"
    fi
fi

case "$ranges" in
    1) ok "byte ranges: a part of a file arrives as asked, at $((speed * 8 / 1000)) kbit/s" ;;
    0)
        fail "byte ranges: asked for a part of a file, and did not get it. Seeking will not work"
        conclude
        ;;
    *)
        skip "byte ranges and buffering: this account sees no file to try them on"
        conclude
        ;;
esac

# Much of a file is asked for and little of it read. With nothing in between that
# collects it, Beam is still sending when the time is up. A proxy that buffers
# has taken it all by then, and Beam no longer lists the stream, which it does
# for thirty seconds after the end. The part is that large because the machines on
# the way hold some of it whatever the proxy does: 10 MB for each connection as
# Linux comes, several times that where it was tuned, and a tunnel has five.
part=268435456
[ "$size" -ge "$part" ] || part=$size
seconds=$((part / speed + 40))
if [ -z "$stream" ]; then
    skip "buffering: only an administrator's session can tell, with nothing played on it for thirty seconds"
elif [ "$part" -lt 268435456 ]; then
    skip "buffering: no file of 256 MB or more to try it on"
elif [ "$seconds" -gt 150 ]; then
    skip "buffering: this connection is too slow to tell"
else
    note "buffering: this takes $seconds seconds"
    # As `viewer`, but `$!` has to be curl itself: ending a shell around it would
    # leave it downloading.
    cookie | {
        replace=1
        beam --config - --http1.1 --range "0-$((part - 1))" --limit-rate 50k \
            --max-time $((seconds + 10)) --output /dev/null "$origin/v1/files/$film/stream"
    } 2> /dev/null &
    reader=$!
    sleep "$seconds"
    if ! kill -0 "$reader" 2> /dev/null || ! streams "$work/after"; then
        skip "buffering: the connection ended before it could be told"
    elif grep -q "^$stream " "$work/after"; then
        ok "buffering: nothing on the way collects a film before passing it on"
    else
        fail "buffering: a proxy collects films before passing them on. Turn its buffering off"
    fi
fi
conclude
