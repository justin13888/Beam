#!/bin/sh
# The remote access guide, tried as it is written: what `mise run
# docs:remote-recipes` runs (#719).
#
#   scripts/remote-access/run.sh SERVER_IMAGE WEB_IMAGE
#
# The configuration files are the ones printed in
# beam-docs/src/content/docs/operate/remote-access.mdx, read out of the page, over
# compose.release.yaml with the two images. Changed in them are only the keys, the
# token and the addresses, and that a private authority signs in place of Let's
# Encrypt, which cannot see these containers.
#
# For each recipe, with and without client certificates, a viewer on another
# network signs in, and scripts/remote-check.sh has to pass. Then one thing at a
# time is broken, and it has to fail for that and for nothing else. Nothing it
# prints may hold the session or a file's name.
#
# Needs a container runtime whose containers may make a WireGuard interface.
# Everything it starts is torn down.
set -eu

root=$(cd "$(dirname "$0")/../.." && pwd)
server_image=$1
web_image=$2
cd "$root"
# shellcheck disable=SC1091 # sourced from the root
. scripts/compose.sh
# shellcheck disable=SC2154
case "$compose_cmd" in podman*) engine=podman ;; *) engine=docker ;; esac
here=scripts/remote-access
page=beam-docs/src/content/docs/operate/remote-access.mdx

work=$(mktemp -d)
state=setup
stack() { (cd "$work" && compose -p beam-remote -f compose.yaml -f compose.override.yaml -f compose.test.yaml "$@"); }
finish() {
    status=$?
    trap - EXIT
    if [ "$status" -ne 0 ]; then
        echo "remote-recipes: failed at: $state; the logs follow" >&2
        stack logs server caddy frpc frps id 2>&1 | tail -n 60 | cut -c1-300 >&2 || true
    fi
    "$engine" rm -f beam-remote-viewer > /dev/null 2>&1 || true
    stack down -v --remove-orphans > /dev/null 2>&1 || true
    rm -rf "$work"
    exit "$status"
}
trap finish EXIT
trap 'exit 130' INT TERM
step() {
    state=$1
    echo "== $1"
}

# printed TITLE: the code block of that title, as the page has it.
printed() {
    awk -v title="title=\"$1\"" '
        !inside && /^ *```/ && index($0, title) { inside = 1; indent = match($0, /`/) - 1; found = 1; next }
        inside && /^ *```$/ { exit }
        inside { print substr($0, indent + 1) }
        END { if (!found) { print "no block has " title > "/dev/stderr"; exit 1 } }
    ' "$page"
}

# --- The files ----------------------------------------------------------------

mkdir -p "$work/caddy" "$work/frpc" "$work/wireguard-home" "$work/wireguard-device" "$work/viewer" \
    "$work/extra-ca" "$work/media/Hidden Title (2024)"
bun scripts/release-compose.mjs "$server_image" "$web_image" < compose.release.yaml > "$work/compose.yaml"
printed compose.override.yaml > "$work/compose.override.yaml"
cp "$here/compose.yaml" "$work/compose.test.yaml"
cp "$here/dex.yaml" "$work/dex.yaml"
cp scripts/remote-check.sh "$work/viewer/"

# A film with 270 MB of nothing after it, which a player skips: large enough for
# the check to tell whether something buffers.
film="$work/media/Hidden Title (2024)/Hidden Title (2024).mp4"
cp beam-index/tests/fixtures/h264_aac_moov_at_end.mp4 "$film"
printf '\020\100\000\000free' >> "$film" # a box of 0x10400000 bytes
head -c $((0x10400000 - 8)) /dev/zero >> "$film"

openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes -days 30 -subj "/CN=Test authority" \
    -keyout "$work/caddy/root.key" -out "$work/caddy/root.crt" 2> /dev/null
cp "$work/caddy/root.crt" "$work/viewer/root.crt"
cp "$work/caddy/root.crt" "$work/extra-ca/root.crt"
printed "Make a client certificate" > "$work/certificates.sh"
(cd "$work/viewer" && sh -eu "$work/certificates.sh" 2> /dev/null)
cp "$work/viewer/client-ca.crt" "$work/caddy/"

token=$(random_password)
tunnel_config() { sed -e "s/YOUR_TOKEN/$token/" -e "s/vps\.example\.com/203.0.113.20/"; }
printed "frps.toml on the rented server" | tunnel_config > "$work/frps.toml"
printed "frpc.toml at home" | tunnel_config > "$work/frpc/frpc.toml"

cat > "$work/.env" << ENV
BEAM_URL=https://beam.example.com
BEAM_MEDIA_DIR=$work/media
POSTGRES_PASSWORD=$(random_password)
BEAM_OIDC_ISSUER=https://id.example.com
BEAM_OIDC_CLIENT_ID=beam
BEAM_OIDC_CLIENT_SECRET=remote-access-test
BEAM_OIDC_ADMIN_CLAIM=groups
BEAM_OIDC_ADMIN_VALUE=beam-admin
BEAM_OIDC_SCOPES="openid profile email groups"
BEAM_LIBRARIES='[{"name":"Films","path":"."}]'
BEAM_PORT=${BEAM_REMOTE_PORT:-18081}
BEAM_SCAN_SETTLE_SECS=0
BEAM_ANILIST_ENABLED=false
BEAM_TRICKPLAY_ENABLED=false
BEAM_RATE_LIMIT_AUTH_PER_MINUTE=60
ENV

# caddyfile TITLE [mutual]: the page's Caddyfile of that title, signed by the
# test's authority, and with `mutual` its block for client certificates.
caddyfile() {
    printed "$1" > "$work/printed"
    if [ "${2:-}" = mutual ]; then
        case "$1" in *VPN) tls="tls internal {" ;; *) tls="tls {" ;; esac
        printed "Beam with client certificates" | sed "s/tls {/$tls/" > "$work/beam-site"
        awk -v site="$work/beam-site" '
            /^beam\.example\.com/ { while ((getline line < site) > 0) print line; skipping = 1 }
            !skipping { print }
            /^}/ { skipping = 0 }
        ' "$work/printed" > "$work/mutual"
        mv "$work/mutual" "$work/printed"
    fi
    authority='    local_certs
    pki {
        ca local {
            root {
                cert /etc/caddy/root.crt
                key /etc/caddy/root.key
            }
        }
    }'
    {
        echo "{"
        echo "$authority"
        if [ "$(head -n 1 "$work/printed")" = "{" ]; then
            tail -n +2 "$work/printed"
        else
            echo "}"
            cat "$work/printed"
        fi
    } > "$work/caddy/Caddyfile"
}
# serve: have Caddy take the Caddyfile up, as an operator does.
serve() { stack restart caddy > /dev/null; }

# --- The viewer ---------------------------------------------------------------

# viewer_on NETWORK ADDRESS SERVER: a laptop there, for which both names are SERVER.
viewer_on() {
    "$engine" rm -f beam-remote-viewer > /dev/null 2>&1 || true
    "$engine" run -d --name beam-remote-viewer --network "$1" --ip "$2" --cap-add NET_ADMIN \
        --add-host "beam.example.com:$3" --add-host "id.example.com:$3" \
        --add-host home.example.com:203.0.113.10 \
        -v "$work/viewer:/viewer:ro,z" -v "$work/wireguard-device:/etc/wireguard:ro,z" \
        localhost/beam-remote-access:latest tail -f /dev/null > /dev/null
}
viewer() { "$engine" exec -i -w /tmp beam-remote-viewer "$@"; }

# sign_in: sign in at Beam as a browser does, by the provider's own form, and
# leave the session's value in $session.
sign_in() {
    # shellcheck disable=SC2016 # expanded in the container
    session=$(viewer env MUTUAL="$mutual" sh -euc '
        rm -f jar
        ask() {
            [ -z "$MUTUAL" ] || set -- --cert /viewer/device.crt --key /viewer/device.key "$@"
            curl -sS --cacert /viewer/root.crt -b jar -c jar "$@"
        }
        # Caddy, and Beam once it has found the provider, take a moment to be there.
        ask -L --retry 40 --retry-delay 2 --retry-all-errors --fail --no-progress-meter -o form -w "%{url_effective}" \
            https://beam.example.com/v1/auth/login > at 2> refused || { cat refused >&2; exit 1; }
        action=$(sed -n "s/.*<form[^>]*action=\"\([^\"]*\)\".*/\1/p" form | sed "s/&amp;/\&/g")
        # Back to Beam one redirect at a time: curl does not show the certificate
        # to a host it was redirected to, and a browser does.
        next=$(ask --fail -o /dev/null -w "%{redirect_url}" --data login=ada@example.com \
            --data password=password "https://id.example.com$action")
        while [ -n "$next" ]; do
            next=$(ask --fail -o /dev/null -w "%{redirect_url}" "$next")
        done
        awk "\$6 == \"__Host-beam_session\" { print \$7 }" jar
    ')
    [ -n "$session" ] || {
        echo "remote-recipes: the sign-in gave no session" >&2
        exit 1
    }
}

# check: run the self-check as the viewer, into $work/said, and leave its status
# in $result. Fails the test if it told what it must not.
check() {
    if [ -n "$mutual" ]; then
        set -- "$@" BEAM_CLIENT_CERT=/viewer/device.crt BEAM_CLIENT_KEY=/viewer/device.key
    fi
    result=0
    printf '%s\n' "$session" | viewer env BEAM_CA=/viewer/root.crt BEAM_ISSUER=https://id.example.com "$@" \
        sh /viewer/remote-check.sh --signed-in https://beam.example.com > "$work/said" 2>&1 || result=$?
    if grep -qF -e "$session" -e "Hidden Title" -e "$token" "$work/said"; then
        echo "remote-recipes: the check printed a secret" >&2
        exit 1
    fi
}
# passes ADDRESS: the check passes, whole, and Beam sees the viewer at ADDRESS.
passes() {
    check "BEAM_EXPECT_ADDRESS=$1"
    sed 's/^/     /' "$work/said"
    if [ "$result" != 0 ] || grep -q '^skip' "$work/said"; then
        echo "remote-recipes: the check does not pass whole" >&2
        exit 1
    fi
}
# fails WHAT [SETTING...]: the check fails for WHAT, and for nothing else.
fails() {
    what=$1
    shift
    check "$@"
    grep '^FAIL' "$work/said" | sed 's/^/     /' || true
    if [ "$result" != 1 ] || [ "$(grep -c '^FAIL' "$work/said")" != 1 ] ||
        ! grep -q "^FAIL  $what" "$work/said"; then
        echo "remote-recipes: it had to fail for \"$what\" alone, and exited $result:" >&2
        cat "$work/said" >&2
        exit 1
    fi
}

# --- The recipes --------------------------------------------------------------

step "start"
"$engine" build -q -t localhost/beam-remote-access:latest "$here" > /dev/null
private=$("$engine" run --rm localhost/beam-remote-access:latest sh -c 'wg genkey; wg genkey')
home_private=$(printf '%s\n' "$private" | sed -n 1p)
device_private=$(printf '%s\n' "$private" | sed -n 2p)
public_of() { printf '%s\n' "$1" | "$engine" run --rm -i localhost/beam-remote-access:latest wg pubkey; }
home_public=$(public_of "$home_private")
device_public=$(public_of "$device_private")
vpn_config() {
    sed -e "s|HOME_PRIVATE_KEY|$home_private|" -e "s|HOME_PUBLIC_KEY|$home_public|" \
        -e "s|DEVICE_PRIVATE_KEY|$device_private|" -e "s|DEVICE_PUBLIC_KEY|$device_public|"
}
printed "wg0.conf at home" | vpn_config > "$work/wireguard-home/wg0.conf"
printed "wg0.conf on a device" | vpn_config > "$work/wireguard-device/wg0.conf"
caddyfile "Caddyfile for a public address"
chmod -R a+rX "$work"
# What the guides have an operator do where SELinux is enforcing.
chcon -R -t container_file_t "$work/media" "$work/extra-ca" 2> /dev/null || true
stack down -v --remove-orphans > /dev/null 2>&1 || true
stack up -d > /dev/null

for mutual in "" mutual; do
    with=${mutual:+, with client certificates}

    step "a public address$with"
    caddyfile "Caddyfile for a public address" $mutual
    serve
    viewer_on beam-remote-outside 203.0.113.50 203.0.113.10
    sign_in
    # The first time, the scan may still be finding the film.
    # shellcheck disable=SC2016 # expanded in the container
    printf 'header = "Cookie: __Host-beam_session=%s"\n' "$session" > "$work/viewer/cookie"
    chmod a+r "$work/viewer/cookie"
    viewer env MUTUAL="$mutual" sh -euc '
        [ -z "$MUTUAL" ] || set -- --cert /viewer/device.crt --key /viewer/device.key
        ask() { curl -sS --cacert /viewer/root.crt -K /viewer/cookie "$@"; }
        for try in $(seq 60); do
            id=$(ask "$@" https://beam.example.com/v1/libraries | jq -r ".items[0].id")
            files=$(ask "$@" "https://beam.example.com/v1/libraries/$id/files" | jq ".items | length")
            [ "$files" = 0 ] || exit 0
            sleep 1
        done
        echo "the film was never indexed" >&2
        exit 1
    '
    rm "$work/viewer/cookie"
    passes 203.0.113.50

    step "a VPN$with"
    caddyfile "Caddyfile for a VPN" $mutual
    serve
    viewer_on beam-remote-outside 203.0.113.50 10.8.0.1
    [ -n "$mutual" ] || stack exec -T vpn wg-quick up wg0 > /dev/null 2>&1
    if viewer curl -sk --max-time 3 -o /dev/null https://beam.example.com; then
        echo "remote-recipes: Beam is reached without the VPN" >&2
        exit 1
    fi
    viewer wg-quick up wg0 > /dev/null 2>&1
    sign_in
    passes 10.8.0.2

    step "a tunnel$with"
    caddyfile "Caddyfile for a tunnel" $mutual
    serve
    viewer_on beam-remote-far 192.0.2.50 192.0.2.20
    if viewer curl -sk --max-time 3 -o /dev/null https://203.0.113.10; then
        echo "remote-recipes: home is reached without the tunnel" >&2
        exit 1
    fi
    sign_in
    passes 192.0.2.50
done

# --- Broken ones --------------------------------------------------------------

mutual=""
step "broken: a tunnel that does not pass on the viewer's address"
sed -i.bak '/proxyProtocolVersion/d' "$work/frpc/frpc.toml"
caddyfile "Caddyfile for a tunnel"
serve
stack restart frpc > /dev/null
sign_in
fails "your address: Beam sees 127.0.0.1"

viewer_on beam-remote-outside 203.0.113.50 203.0.113.10
# broken LINES: the public recipe with these in place of the one that proxies to Beam.
broken() {
    caddyfile "Caddyfile for a public address"
    LINES_NOW=$1 awk '
        $0 == "    reverse_proxy 127.0.0.1:8080" { print ENVIRON["LINES_NOW"]; found = 1; next }
        { print }
        END { exit !found }
    ' "$work/caddy/Caddyfile" > "$work/broken" || {
        echo "remote-recipes: nothing was broken" >&2
        exit 1
    }
    # Written over, not moved: Caddy may have the file itself mounted.
    cat "$work/broken" > "$work/caddy/Caddyfile"
    serve
    sign_in
}

step "broken: the server's own port is forwarded"
broken '    reverse_proxy /metrics server:8000
    reverse_proxy 127.0.0.1:8080'
fails "/metrics"

step "broken: a proxy that drops the Range header"
broken '    reverse_proxy 127.0.0.1:8080 {
        header_up -Range
    }'
fails "byte ranges"

step "broken: a proxy that buffers"
broken '    reverse_proxy 127.0.0.1:8080 {
        response_buffers 400MiB
    }'
fails "buffering"

caddyfile "Caddyfile for a public address"
serve
sign_in

step "broken: client certificates that nothing demands"
fails "client certificate" BEAM_CLIENT_CERT=/viewer/device.crt BEAM_CLIENT_KEY=/viewer/device.key

step "broken: a certificate this device does not trust"
fails "certificate" BEAM_CA=/viewer/client-ca.crt

step "broken: an identity provider that is only reachable at home"
fails "identity provider" BEAM_ISSUER=https://192.0.2.1

echo "remote-recipes: passed"
