#!/usr/bin/env bash
# Deployment preflight for Beam.
# Checks that the environment variables beam-server and beam-web actually
# read are set to something sane before you run `podman compose up`.
# beam-server/src/config.rs is the single authority for server variable
# names and defaults -- keep this script in sync with it (full reference:
# docs/operations/configuration.md).

set -e

echo "=== Beam Deployment Configuration Verification ==="
echo ""

if [ ! -f .env ]; then
    echo "❌ .env file not found!"
    echo "   Please copy .env.example to .env and configure it:"
    echo "   cp .env.example .env"
    exit 1
fi

echo "✅ .env file found"
echo ""

set -a
source .env
set +a

ERRORS=0

check_var() {
    local var_name=$1
    local var_value=${!var_name}
    local is_critical=${2:-false}

    if [ -z "$var_value" ]; then
        if [ "$is_critical" = "true" ]; then
            echo "❌ $var_name is not set (CRITICAL)"
            ERRORS=$((ERRORS + 1))
        else
            echo "⚠️  $var_name is not set (optional; server default applies)"
        fi
    else
        echo "✅ $var_name = $var_value"
    fi
}

# Like check_var, but never echoes the value -- for secrets.
check_secret() {
    local var_name=$1
    local var_value=${!var_name}

    if [ -z "$var_value" ]; then
        echo "⚠️  $var_name is not set (optional)"
    else
        echo "✅ $var_name is set (value hidden)"
    fi
}

echo "Checking Database Configuration:"
check_var "POSTGRES_USER" true
if [ -z "${POSTGRES_PASSWORD:-}" ]; then
    echo "❌ POSTGRES_PASSWORD is not set (CRITICAL): use the output of openssl rand -hex 24"
    ERRORS=$((ERRORS + 1))
else
    check_secret "POSTGRES_PASSWORD"
fi
check_var "POSTGRES_DB" true
check_secret "BEAM_DATABASE_URL"
echo ""

echo "Checking Backend Server Configuration:"
check_var "BEAM_BIND_ADDRESS"
check_var "BEAM_SERVER_URL" true
check_var "BEAM_VIDEO_DIR"
check_var "BEAM_DATA_DIR"
check_var "BEAM_TRICKPLAY_ENABLED"
check_var "BEAM_TRICKPLAY_MIN_FREE_BYTES"
check_var "BEAM_MARKERS_ENABLED"
check_var "BEAM_AUTO_MIGRATE"
check_var "BEAM_ENABLE_METRICS"
# A collector URL may carry an ingest token, so its value is not echoed.
check_secret "BEAM_TELEMETRY_URL"
check_var "RUST_LOG"
echo ""

echo "Checking Indexing / Filesystem Watcher Configuration:"
check_var "BEAM_SCAN_IGNORE"
if [ -n "${BEAM_HASH_UNKNOWN_FILES:-}" ]; then
    echo "⚠️  BEAM_HASH_UNKNOWN_FILES is set but no longer has any effect: only video files are indexed"
fi
check_var "BEAM_SCAN_INTERVAL_SECS"
check_var "BEAM_MISSING_FILE_GRACE_DAYS"
check_var "BEAM_SCAN_SETTLE_SECS"
check_var "BEAM_WATCH_ENABLED"
check_var "BEAM_WATCH_DEBOUNCE_MS"
check_var "BEAM_WATCH_POLL_INTERVAL_SECS"
echo ""

echo "Checking Metadata Enrichment Configuration (cameo -> TMDB/AniList, then TheTVDB):"
check_var "BEAM_ENRICH_INTERVAL_SECS"
check_secret "BEAM_TMDB_API_TOKEN"
check_var "BEAM_ANILIST_ENABLED"
check_var "BEAM_CONTENT_RATING_COUNTRY"
check_secret "BEAM_TVDB_API_KEY"
check_secret "BEAM_TVDB_PIN"
if [ -n "${BEAM_TVDB_PIN:-}" ] && [ -z "${BEAM_TVDB_API_KEY:-}" ]; then
    echo "⚠️  BEAM_TVDB_PIN is set without BEAM_TVDB_API_KEY -- the PIN has no effect"
fi
if [ -z "$BEAM_TMDB_API_TOKEN" ] && [ "${BEAM_ANILIST_ENABLED:-true}" = "false" ] && [ -z "${BEAM_TVDB_API_KEY:-}" ]; then
    echo "⚠️  No TMDB token, AniList disabled and no TheTVDB key -- metadata enrichment will be entirely disabled"
fi
echo ""

echo "Checking OIDC Auth Configuration (see ADR-0003):"
check_var "BEAM_OIDC_ISSUER"
check_var "BEAM_OIDC_CLIENT_ID"
check_secret "BEAM_OIDC_CLIENT_SECRET"
check_secret "BEAM_OIDC_CLIENT_KEY"
check_var "BEAM_OIDC_CLIENT_AUTH_METHOD"
check_var "BEAM_OIDC_SCOPES"
check_var "BEAM_WEB_URL"
check_var "BEAM_EXTRA_ALLOWED_ORIGINS"
check_var "BEAM_OIDC_ADMIN_CLAIM"
check_var "BEAM_OIDC_ADMIN_VALUE"
check_var "BEAM_COOKIE_SECURE"
check_var "BEAM_SESSION_IDLE_DAYS"
check_var "BEAM_SESSION_MAX_DAYS"
# Issuer, client id and a credential must be set together; a partial set is
# the most common misconfiguration and the server treats it as "not configured".
if [ -n "$BEAM_OIDC_CLIENT_SECRET" ] && [ -n "$BEAM_OIDC_CLIENT_KEY" ]; then
    echo "❌ BEAM_OIDC_CLIENT_SECRET and BEAM_OIDC_CLIENT_KEY are both set -- the server refuses to start"
    ERRORS=$((ERRORS + 1))
fi
OIDC_SET=0
[ -n "$BEAM_OIDC_ISSUER" ] && OIDC_SET=$((OIDC_SET + 1))
[ -n "$BEAM_OIDC_CLIENT_ID" ] && OIDC_SET=$((OIDC_SET + 1))
[ -n "$BEAM_OIDC_CLIENT_SECRET$BEAM_OIDC_CLIENT_KEY" ] && OIDC_SET=$((OIDC_SET + 1))
if [ "$OIDC_SET" -eq 0 ]; then
    echo "⚠️  OIDC is not configured -- login will be disabled"
elif [ "$OIDC_SET" -lt 3 ]; then
    echo "❌ OIDC is partially configured ($OIDC_SET of 3): issuer, client id, and a client secret or key must all be set -- login will be disabled"
    ERRORS=$((ERRORS + 1))
fi
# The method Beam's client is registered with at the IdP (ADR-0017 D151-9);
# unset or empty means client_secret_basic, and anything but the two RFC 7591
# names fails startup.
case "${BEAM_OIDC_CLIENT_AUTH_METHOD:-client_secret_basic}" in
    client_secret_basic|client_secret_post) ;;
    *)
        echo "❌ BEAM_OIDC_CLIENT_AUTH_METHOD must be client_secret_basic or client_secret_post -- the server refuses to start"
        ERRORS=$((ERRORS + 1))
        ;;
esac
# Admin is derived solely from an IdP-asserted claim (issue #85). A value with
# no claim to read it from is a startup error; no claim at all means no admins.
if [ -n "$BEAM_OIDC_ADMIN_VALUE" ] && [ -z "$BEAM_OIDC_ADMIN_CLAIM" ]; then
    echo "❌ BEAM_OIDC_ADMIN_VALUE is set but BEAM_OIDC_ADMIN_CLAIM is not -- the server refuses to start"
    ERRORS=$((ERRORS + 1))
elif [ -z "$BEAM_OIDC_ADMIN_CLAIM" ]; then
    echo "⚠️  BEAM_OIDC_ADMIN_CLAIM is unset -- no user will be granted admin (existing admins are demoted at next login)"
fi
echo ""

echo "Checking Frontend Configuration:"
check_var "C_APP_TITLE"
# Set but empty is a choice: the web app calls the origin it was loaded from.
if [ -z "${C_STREAM_SERVER_URL-unset}" ]; then
    echo "✅ C_STREAM_SERVER_URL is empty: the web app calls the origin it is served from"
else
    check_var "C_STREAM_SERVER_URL" true
fi
echo ""

echo "Checking Port Mappings:"
check_var "BEAM_SERVER_HOST_PORT"
check_var "WEB_HOST_PORT"
check_var "POSTGRES_HOST_PORT"
echo ""

# Security warnings
echo "=== Security Checks ==="
# The common ones the server refuses; published_password.rs has them all.
if [ "${POSTGRES_PASSWORD:-}" = "password" ] || [[ "${BEAM_DATABASE_URL:-}" == *:password@* ]]; then
    echo "❌ The database password is one Beam's examples published -- the server refuses to start."
    echo "   docs/operations/deployment.md, \"Changing the database password\", has the steps."
    ERRORS=$((ERRORS + 1))
fi

if [[ "$BEAM_SERVER_URL" == *"localhost"* ]] || [[ "$C_STREAM_SERVER_URL" == *"localhost"* ]]; then
    echo "⚠️  INFO: Using localhost URLs (OK for development)"
fi

# Mirrors beam-server's startup check (ServerConfig::cookie_security_verdict):
# an HTTPS-looking deployment whose cookies would resolve insecure refuses to
# boot unless BEAM_COOKIE_SECURE is set explicitly.
if [[ "${BEAM_WEB_URL:-}" == https://* ]] && [[ "${BEAM_SERVER_URL:-http://localhost:8000}" != https://* ]] && [ -z "${BEAM_COOKIE_SECURE:-}" ]; then
    echo "❌ BEAM_WEB_URL is HTTPS but BEAM_SERVER_URL is not, and BEAM_COOKIE_SECURE is unset."
    echo "   beam-server will refuse to start. Set BEAM_SERVER_URL to the externally-visible"
    echo "   HTTPS URL, or set BEAM_COOKIE_SECURE explicitly."
    ERRORS=$((ERRORS + 1))
fi
if [ "${BEAM_COOKIE_SECURE:-}" = "false" ] && [[ "${BEAM_SERVER_URL:-}" != *"localhost"* ]]; then
    echo "⚠️  WARNING: BEAM_COOKIE_SECURE=false with a non-localhost BEAM_SERVER_URL -- session cookies will not be marked Secure!"
fi

echo ""
echo "=== Summary ==="
if [ $ERRORS -eq 0 ]; then
    echo "✅ Configuration is valid! You can start the services with:"
    echo "   podman compose up -d"
    echo "   # or"
    echo "   docker compose up -d"
    exit 0
else
    echo "❌ Found $ERRORS critical configuration error(s)"
    echo "   Please fix the errors above before deploying"
    exit 1
fi
