# Backup and restore

Everything Beam knows that is not the media itself is in PostgreSQL: users, sessions, libraries,
the catalogue and its enrichment, watch progress, watchlists and collections, preferences and the
admin log. Back that database up and a lost cluster, disk or bad upgrade costs nothing a restore
cannot bring back. The media is yours and Beam only reads it (FR-202); back it up however you
already do.

`/data` (`BEAM_DATA_DIR`, the chart's `persistence.data`) holds server-owned files such as the
artwork cache. Nothing here dumps it: snapshot its volume, or accept that the server rebuilds what
it can.

The restore procedure below is not only written down: `mise run ops:backup-drill` runs it end to
end on every invocation (see [The drill](#the-drill)).

## Taking a backup

A backup is a `pg_dump` in the custom format (`--format=custom`, `-Fc`): compressed, and restorable
selectively with `pg_restore`. Use a `pg_dump` whose major version is at least the server's (19 for
the version Compose and CI run).

**Kubernetes.** Set `backup.enabled: true` in the Helm chart. A `CronJob` dumps the server's
database on `backup.schedule` (default `0 3 * * *`, in `backup.timeZone` when set) to
`beam-<UTC timestamp>.dump` on a `PersistentVolumeClaim` mounted at `/backups`, then deletes all but
the newest `backup.keep` (default 7). It reads the database URL from the same Secret the server
does, runs `pg_dump` from `backup.image` (default `docker.io/postgres:19.0`) as that image's
`postgres` user, and writes each dump under a `.partial` name until it is complete, so a run cut
short never replaces a good dump. A run removes only its own `.partial`, or one nothing has written
for longer than `backup.activeDeadlineSeconds` (default 6 hours, after which Kubernetes kills the
run), so a manual run overlapping a scheduled one leaves the other's dump alone. The claim is kept when the release is uninstalled; name your own
with `backup.persistence.existingClaim`. See `charts/beam/values.yaml` for every value. To take one
now:

```sh
kubectl -n <namespace> create job --from=cronjob/<release>-backup <release>-backup-manual
```

**Installs that wait.** Create the claim yourself where both of these hold:

- its StorageClass has `volumeBindingMode: WaitForFirstConsumer`, as k3s's default `local-path` and
  most zonal cloud disks do (`kubectl get storageclass` shows it);
- the release is installed or upgraded with `helm --wait` or anything that implies it, such as
  `--rollback-on-failure`, or by Flux, which waits unless `disableWait` is set.

Helm then waits for every claim in the chart to be bound, and the backup's is not until the first
backup runs, so the install that turns `backup.enabled` on times out. Helm does not wait for a claim
it did not create, and this one binds when the first backup mounts it:

```yaml
apiVersion: v1
kind: PersistentVolumeClaim
metadata:
  name: beam-dumps
  namespace: beam
spec:
  accessModes: [ReadWriteOnce]
  resources:
    requests:
      storage: 20Gi
```

```yaml
backup:
  enabled: true
  persistence:
    existingClaim: beam-dumps
```

Leaving out `--wait` also works, as does a StorageClass that binds immediately.

A dump on a claim in the same cluster is not off-site. Copy it somewhere else -- `kubectl cp` from a
pod that mounts the claim, or a backup tool that snapshots it. If Postgres runs under an operator
with its own backups (CloudNativePG's barman object store, a managed database's snapshots), use
those instead and leave `backup.enabled` off.

**Compose.** From the directory holding the compose files:

```sh
podman compose exec -T postgres pg_dump --username=beam --format=custom beam \
  > "beam-$(date -u +%Y%m%dT%H%M%SZ).dump"
```

(`docker compose` works the same.) Run it from cron or a systemd timer, and prune old dumps there.

## Restoring

Restore into a **fresh** database rather than over the live one, so a restore that fails halfway
leaves the old database untouched and nothing is merged into existing rows.

1. **Stop the server.** It must not write to either database while you work. Compose:
   `podman compose stop server`. Kubernetes: `replicaCount: 0`, or
   `kubectl -n <namespace> scale deploy/<server deployment> --replicas=0` with GitOps self-heal
   paused first (see [Deployment: Kubernetes](deployment.md#kubernetes-helm)).
2. **Create an empty database** owned by the role Beam connects as. That role needs `CREATE` in it,
   as it always does: the dump recreates the `pg_trgm` extension, which is trusted, so no superuser
   is needed.

   ```sh
   createdb --host=<host> --username=<admin> --owner=beam beam_restored
   ```

3. **Restore the dump** into it, as the role Beam connects as, with a `pg_restore` at least as new
   as the `pg_dump` that wrote it:

   ```sh
   pg_restore --no-owner --no-privileges --exit-on-error --single-transaction \
     --dbname=postgresql://beam:<password>@<host>:5432/beam_restored beam-<timestamp>.dump
   ```

   `--no-owner --no-privileges` makes every object belong to the restoring role, so the dump of one
   cluster restores into another whose role names differ. `--single-transaction` with
   `--exit-on-error` makes it all-or-nothing: on any error nothing is committed, and you can drop
   the database and retry.
4. **Migrate it** to the schema of the image you are about to run:

   ```sh
   DATABASE_URL=postgresql://beam:<password>@<host>:5432/beam_restored beam-migration up
   ```

   The server image ships `beam-migration`
   (`podman run --rm -e DATABASE_URL=... <server image> beam-migration up`; on Kubernetes, the
   chart's migration Job does it on the next upgrade). A dump taken by the release you are running
   has nothing pending, and `up` says so; an older dump is brought forward exactly as an upgrade
   would be ([Database migrations](deployment.md#database-migrations)). A dump taken by a *newer*
   Beam than the image you run is not supported: the image has no migrations to read its schema
   back, so run that newer image or a later one.
5. **Point the server at it and start it.** Change `BEAM_DATABASE_URL` (Compose) or the database
   URL in the chart's Secret, then start the server: `podman compose start server`, or
   `replicaCount: 1`. Keep the old database until you have checked the restore; drop it afterwards.
6. **Check it.** Sign in, browse the catalogue, open the admin user list, and look at Continue
   Watching: the drill checks exactly these.

Two things to know about what comes back:

- **Sessions come back too.** A session is a row, so a device signed in when the dump was taken is
  signed in again after the restore, including one signed out or revoked since. Sessions are stored
  as hashes (see [data model](../architecture/data-model.md)), so a dump does not hand anyone a
  usable session, but if you are restoring after a compromise, disable the affected users from the
  admin user list (`PATCH /v1/admin/users/{id}`, which revokes their sessions) once the server is
  up.
- **Libraries keep their paths.** A library is stored by its root path inside the server's
  filesystem (`/videos/<name>` under the chart). Mount the media at the same paths on the restored
  deployment; a library whose root is missing has its files marked missing (FR-211) until the path
  is back, not deleted.

## Moving to a new PostgreSQL major

PostgreSQL does not open another major version's data directory. When Beam moves its pinned image to
a new major, as it did from 18 to 19, what you do depends on who runs the database.

**Compose.** The new container refuses to start on the old volume, naming the old data, and changes
nothing. Move the data with a dump:

1. **Before you update the compose files**, stop the server and take a dump with the version you are
   still running:

   ```sh
   podman compose stop server
   podman compose exec -T postgres pg_dump --username=beam --format=custom beam > beam-pg18.dump
   ```

   If you have already updated, set the `postgres` image in `compose.dependencies.yaml` back to
   `docker.io/postgres:18.6`, run `podman compose up -d postgres`, and dump from that.
2. **Check that the dump is readable**, since the next step deletes the volume it came from:
   `podman compose exec -T postgres pg_restore --list < beam-pg18.dump`. Copy it off the host too.
3. **Update the compose files, then replace the volume** with an empty one. `podman volume ls` names
   it: `postgres` with the compose project's name in front, such as `beam_postgres`.

   ```sh
   podman compose down
   podman volume rm beam_postgres
   podman compose up -d postgres
   ```

4. **Restore and start**, once `podman compose ps` shows `postgres` healthy:

   ```sh
   podman compose exec -T postgres pg_restore --username=beam --dbname=beam \
     --no-owner --exit-on-error --single-transaction < beam-pg18.dump
   podman compose up -d
   ```

A development database holds nothing worth moving: remove the volume and start again.

**Kubernetes.** The chart runs no database, so nothing has to move: Beam keeps working against the
PostgreSQL 18 you have, and you upgrade that with whatever runs it. The one thing that changes is the
scheduled backup, whose image is now `postgres:19.0`. It dumps an 18 server as well as a 19 one, but
restoring its dumps needs a `pg_restore` 19, which can also load them back into an 18 server. To stay
on 18 tools, set `backup.image.tag` to an 18 release.

## The drill

`mise run ops:backup-drill` proves the procedure above against the current migrations. It composes
Postgres and Dex as the project `beam-backup-drill` (Postgres on `BEAM_BACKUP_DRILL_POSTGRES_PORT`,
default 55432) and then:

1. starts `beam-server` over a new database and fills it through the API: two users signed in
   through Dex, two libraries scanned, progress reported by both users, a title marked watched;
2. dumps it while the server runs, with the script the Helm chart renders into its backup
   `CronJob`, run inside the Postgres container as the `postgres` user -- and checks that script's
   retention kept exactly the newest dumps, left an overlapping run's in-flight `.partial` alone and
   removed a dead run's;
3. restores the dump into a fresh database with the `pg_restore` command in step 3 above, as a role
   that owns that database and is not a superuser, as step 2 says is enough;
4. runs `beam-migration up` on it and checks no migration is left pending;
5. restarts the server on the restored database and reads the catalogue, the user list, each
   user's watch progress and Continue Watching back through the API, comparing them with what it
   read before the dump; a session issued before the dump still works, and signing in again finds
   the same user.

It is outside `mise run ci` for the reason `e2e:server` is: it needs a container runtime, an FFmpeg
CLI with libx264 for the fixture media, and Dex's port 5556 free. The case itself is the ignored
`backup` module of the e2e-server tier (`beam-server/tests/e2e_server/backup.rs`), and
`scripts/backup-drill.sh` is both the task and the hook the case dumps and restores through.
