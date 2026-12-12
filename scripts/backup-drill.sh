#!/bin/sh
# The backup drill (#525): what `mise run ops:backup-drill` runs, and the hook
# the drill calls back into.
#
#   scripts/backup-drill.sh              the whole drill
#   scripts/backup-drill.sh dump DB      hook: dump DB with the Helm chart's
#                                        own backup script, beside Postgres
#   scripts/backup-drill.sh restore DB   hook: restore the newest dump into DB,
#                                        as docs/operations/backup-restore.md
#
# The drill itself is the ignored `backup` case of the e2e-server tier
# (beam-server/tests/e2e_server/backup.rs): it fills a database through the
# API, calls `dump`, creates a fresh database, calls `restore`, runs
# `beam-migration up`, serves the restored database and reads the catalogue,
# the users and their watch progress back. This script composes Postgres and
# Dex for it as their own project, `beam-backup-drill`, torn down, volumes and
# all, before and after.
#
# Both hooks run their PostgreSQL clients inside the composed Postgres
# container, so they are the version the database is, as the chart's CronJob
# runs the postgres image's. The dump is the script the chart renders into its
# CronJob, run as that image's postgres user, so the drill restores exactly
# what a scheduled backup writes -- and checks its retention on the way.
set -eu

root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"
. scripts/compose.sh

deps() {
    compose -p beam-backup-drill --env-file /dev/null \
        -f compose.dependencies.yaml --profile dev-idp "$@"
}

# The compose file's defaults, which `--env-file /dev/null` leaves in force.
user=beam
# Over the container's Unix socket, where the image trusts local connections.
socket_url() {
    printf 'postgresql://%s@/%s?host=/var/run/postgresql' "$user" "$1"
}

# The script the chart's backup CronJob runs, rendered from the chart.
# shellcheck disable=SC2016 # the single-quoted program is JavaScript
chart_backup_script() {
    helm template beam charts/beam -f charts/beam/ci/minimal-values.yaml \
        --set backup.enabled=true --show-only templates/backup-cronjob.yaml |
        bun -e '
const docs = [Bun.YAML.parse(await Bun.stdin.text())].flat().filter(Boolean);
const jobs = docs.filter((d) => d.kind === "CronJob");
if (jobs.length !== 1) throw new Error(`expected one CronJob, rendered ${jobs.length}`);
const [container, ...more] = jobs[0].spec.jobTemplate.spec.template.spec.containers;
if (more.length !== 0 || JSON.stringify(container.command) !== JSON.stringify(["/bin/sh", "-c"]))
  throw new Error("the CronJob no longer runs one /bin/sh -c script");
process.stdout.write(container.args[0]);
'
}

dump() {
    db=$1
    script=$(chart_backup_script)
    # /backups stands in for the CronJob's claim: owned by the image's
    # postgres user, as the pod's fsGroup makes the claim. Two dumps older
    # than any this run writes are already there; with BEAM_BACKUP_KEEP=2 the
    # run must delete the older and keep the other beside its own.
    deps exec -T postgres sh -c 'rm -rf /backups && mkdir /backups && chown postgres:postgres /backups'
    deps exec -T -u postgres postgres \
        touch /backups/beam-20000101T000000Z.dump /backups/beam-20000102T000000Z.dump
    deps exec -T -u postgres -e "DATABASE_URL=$(socket_url "$db")" -e BEAM_BACKUP_KEEP=2 \
        postgres sh -c "$script"
    kept=$(deps exec -T postgres sh -c 'ls -1 /backups')
    echo "dumps kept: $(printf '%s' "$kept" | tr '\n' ' ')"
    count=$(printf '%s\n' "$kept" | grep -c .)
    if [ "$count" -ne 2 ] ||
        ! printf '%s\n' "$kept" | grep -qx 'beam-20000102T000000Z.dump' ||
        printf '%s\n' "$kept" | grep -qx 'beam-20000101T000000Z.dump' ||
        printf '%s\n' "$kept" | grep -q 'partial'; then
        echo "FAIL  the backup script's retention did not keep exactly the newest 2 dumps" >&2
        exit 1
    fi
}

restore() {
    db=$1
    newest=$(deps exec -T postgres sh -c 'ls -1 /backups/beam-*.dump | sort -r | head -n 1')
    echo "restoring $newest into $db"
    # The runbook's command (docs/operations/backup-restore.md).
    deps exec -T -u postgres postgres \
        pg_restore --no-owner --no-privileges --exit-on-error --single-transaction \
        --dbname="$(socket_url "$db")" "$newest"
}

drill() {
    port=${BEAM_BACKUP_DRILL_POSTGRES_PORT:-55432}
    export POSTGRES_HOST_PORT="$port"
    deps down -v >/dev/null 2>&1 || true
    trap 'deps down -v >/dev/null 2>&1 || true' EXIT
    deps up -d --wait postgres dex

    export BEAM_E2E_DATABASE_URL="postgres://$user:password@localhost:$port/beam"
    export BEAM_BACKUP_DRILL_HOOK="$root/scripts/backup-drill.sh"
    features="beam-server/e2e-server"
    case "${BEAM_CARGO_FEATURES:-}" in
        *prebuilt-ffmpeg*) features="$features,beam-server/prebuilt-ffmpeg" ;;
        *vendored-ffmpeg*) features="$features,beam-server/vendored-ffmpeg" ;;
    esac
    # The drill runs the beam-migration binary it finds beside itself.
    cargo build --package beam-migration --bin beam-migration
    cargo test --package beam-server --features "$features" --test e2e_server \
        -- --ignored --exact backup::a_dump_restored_into_a_fresh_database_serves_the_same_catalogue_users_and_progress
}

case "${1:-}" in
    "") drill ;;
    dump) dump "$2" ;;
    restore) restore "$2" ;;
    *)
        echo "usage: $0 [dump DATABASE | restore DATABASE]" >&2
        exit 2
        ;;
esac
