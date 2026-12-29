#!/bin/sh
# Install Beam as a release's Compose file does, and use it: what
# `mise run release:install-test` runs.
#
#   scripts/install-test.sh COMPOSE_FILE [PREVIOUS_COMPOSE_FILE]
#
# COMPOSE_FILE is compose.release.yaml naming the images to try, which
# scripts/release-compose.mjs writes. In an empty directory holding that file
# and an `.env`, as an operator has, it checks that
#
#   1. each required setting that is missing stops it, and is named;
#   2. a password Beam's examples have published stops the server, which says
#      how to change it;
#   3. it starts, and in a browser signs in through Pocket ID, from the address
#      a proxy in front reports and no other, adds a library and plays a film;
#   4. given PREVIOUS_COMPOSE_FILE, the same install made with that one keeps
#      its session, library and marks when COMPOSE_FILE replaces it.
#
# Needs a container runtime, and ports 1411 and BEAM_INSTALL_PORT (18080) of
# the loopback. Everything it starts is torn down, volumes and all.
set -eu

root=$(cd "$(dirname "$0")/.." && pwd)
new=$(realpath "$1")
previous=${2:+$(realpath "$2")}
cd "$root"
. scripts/compose.sh

work=$(mktemp -d)
state=setup
stack() {
    (cd "$work" && compose -p beam-install -f compose.yaml -f compose.idp.yaml "$@")
}
finish() {
    status=$?
    if [ "$status" -ne 0 ] && [ -f "$work/compose.yaml" ]; then
        echo "install-test: failed at: $state; the logs follow" >&2
        stack logs --no-color server web pocket-id 2>&1 | tail -n 200 >&2 || true
    fi
    if [ -f "$work/compose.yaml" ]; then stack down -v --remove-orphans > /dev/null 2>&1 || true; fi
    rm -rf "$work"
    exit "$status"
}
trap finish EXIT INT TERM
step() {
    state=$1
    echo "== $1"
}

BEAM_PORT=${BEAM_INSTALL_PORT:-18080}
BEAM_URL=http://localhost:$BEAM_PORT
INSTALL_IDP_API_KEY=$(random_password)
INSTALL_IDP_ENCRYPTION_KEY=$(random_password)
INSTALL_SESSION=$work/session.json
export BEAM_URL INSTALL_IDP_API_KEY INSTALL_IDP_ENCRYPTION_KEY INSTALL_SESSION
# An operator's shell has none of these, and would outrank `.env` if it did.
unset POSTGRES_PASSWORD BEAM_MEDIA_DIR BEAM_STATE_DIR BEAM_OIDC_ISSUER BEAM_OIDC_CLIENT_ID \
    BEAM_OIDC_CLIENT_SECRET BEAM_SERVER_MEMORY BEAM_WEB_MEMORY

film="$work/media/Install Film (2024)"
mkdir -p "$film"
cp beam-index/tests/fixtures/h264_aac_moov_at_end.mp4 "$film/Install Film (2024).mp4"
# Readable by the container's own user whatever the umask is.
chmod -R a+rX "$work"
# What an operator does where SELinux is enforcing (deployment.md).
chcon -R -t container_file_t "$work/media" 2> /dev/null || true
cp beam-web/e2e-install/compose.idp.yaml "$work/"

# settings [OMITTED]: `.env` with everything Beam requires but OMITTED.
settings() {
    {
        echo "BEAM_URL=$BEAM_URL"
        echo "BEAM_PORT=$BEAM_PORT"
        echo "BEAM_MEDIA_DIR=$work/media"
        echo "POSTGRES_PASSWORD=$database_password"
        echo "BEAM_OIDC_ISSUER=http://id.beam.localhost:1411"
        cat "$work/client"
        echo "BEAM_OIDC_ADMIN_CLAIM=groups"
        echo "BEAM_OIDC_ADMIN_VALUE=beam-admin"
        echo 'BEAM_OIDC_SCOPES="openid profile email groups"'
        echo "BEAM_SCAN_SETTLE_SECS=0"
        echo "BEAM_ANILIST_ENABLED=false"
    } | grep -v "^${1:-none}=" > "$work/.env"
}

# start COMPOSE_FILE: run an install made with it, its provider already set up.
start() {
    cp "$1" "$work/compose.yaml"
    stack up -d --wait
}

# provider: start Pocket ID, register Beam with it, and write `.env`.
provider() {
    database_password=$(random_password)
    printf 'BEAM_OIDC_CLIENT_ID=unset\nBEAM_OIDC_CLIENT_SECRET=unset\n' > "$work/client"
    settings
    stack up -d --wait pocket-id
    (cd beam-web && bun e2e-install/pocket-id.ts) > "$work/client"
    settings
}

browser() {
    (cd beam-web && bun x playwright test --config e2e-install/playwright.config.ts --grep "@$1")
}

(cd beam-web && bun x playwright install chromium)
cp "$new" "$work/compose.yaml"
stack down -v --remove-orphans > /dev/null 2>&1 || true

step "a missing setting is named"
database_password=$(random_password)
printf 'BEAM_OIDC_CLIENT_ID=beam\nBEAM_OIDC_CLIENT_SECRET=secret\n' > "$work/client"
for name in BEAM_URL BEAM_MEDIA_DIR POSTGRES_PASSWORD BEAM_OIDC_ISSUER BEAM_OIDC_CLIENT_ID; do
    settings "$name"
    if said=$(unset BEAM_URL && stack config 2>&1); then
        echo "install-test: compose accepts a file without $name" >&2
        exit 1
    fi
    case "$said" in
        *"$name"*) echo "ok   $name" ;;
        *) printf 'install-test: without %s, compose says:\n%s\n' "$name" "$said" >&2; exit 1 ;;
    esac
done

step "a published password is refused"
database_password=password
settings
stack up -d --wait postgres
if said=$(stack run --rm --no-deps -T server 2>&1); then
    echo "install-test: the server started with the password \"password\"" >&2
    exit 1
fi
case "$said" in
    *"ALTER ROLE"*) echo "ok   the server says how to change it" ;;
    *) printf 'install-test: the server says:\n%s\n' "$said" >&2; exit 1 ;;
esac
stack down -v > /dev/null 2>&1

step "a new install"
provider
start "$new"
browser install

if [ -n "$previous" ]; then
    step "an install of the previous release"
    stack down -v > /dev/null 2>&1
    provider
    start "$previous"
    browser install

    step "upgraded to this one"
    start "$new"
    browser upgraded
fi
echo "install-test: passed"
