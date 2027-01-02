# Deployment

Beam has two supported deployments, both running exactly one `beam-server` process: a single host
running Podman/Docker Compose, from [a release's images](#install-a-release) or
[from source](#compose-topology), and Kubernetes through the Helm chart in `charts/beam`
([Kubernetes](#kubernetes-helm), [ADR-0018](../architecture/decisions/ADR-0018-kubernetes-helm-chart.md)).
Running more than one server replica is not supported on either: the indexer and enrichment worker
are not leader-elected. The modular-monolith design
([ADR-0001](../architecture/decisions/ADR-0001-modular-monolith.md)) keeps a future split possible
without a rewrite.

Each release publishes multi-arch (`linux/amd64`, `linux/arm64`) images to
`ghcr.io/justin13888/beam-server` and `ghcr.io/justin13888/beam-web`, tagged `vX.Y.Z`, `X.Y`, and
`latest`, and the Helm chart as an OCI artifact at `oci://ghcr.io/justin13888/charts/beam`,
versioned `X.Y.Z` (see [FluxCD](#fluxcd)). A release candidate is tagged `vX.Y.Z-rc.N` alone and
never moves `X.Y` or `latest`, so until the first final release neither of those exists: name the
candidate's tag. The [releases page](https://github.com/justin13888/beam/releases) lists them; until
it lists one there is no image to pull. `compose.beam.yaml` builds both images from the in-repo
Containerfiles, and `beam-server/Containerfile` compiles FFmpeg from source, so expect the first
`compose build` to be slow. See
[ADR-0009](../architecture/decisions/ADR-0009-release-engineering.md) for how a release is cut.

Merging the `chore: release` pull request publishes a release. While the project is in a candidate
series, each later one publishes `rc.2`, `rc.3` and so on; a `build(release)` commit that sets
`"prerelease": false` in `release-please-config.json` makes the next one the final `X.Y.Z`. If a
release is listed but its images, chart or app are missing, its build failed. A maintainer repairs
that same version, on `master`, with `gh workflow run release.yml -f tag=vX.Y.Z-rc.N`, which builds
the tag again and replaces what was published. Images it replaces keep their tag and get a new
digest.

Building the `web` image needs nothing but the clone. It takes the committed `beam-web/openapi.json`
from the build context rather than compiling the Rust workspace to generate it, so after changing the
API run `mise run codegen:openapi` first. The Matroska demuxer and the audio decoders are not
committed; two stages of the image build them
([ADR-0025](../architecture/decisions/ADR-0025-browser-matroska-playback.md),
[ADR-0027](../architecture/decisions/ADR-0027-browser-audio-decoders-and-drawn-subtitles.md)), and the
second downloads FFmpeg's source.

## Install a release

Each release after `v0.2.0-rc.2` has a `compose.yaml` attached that runs that release's published
images, by digest. It needs Docker or Podman with Compose, an OpenID Connect provider and a TLS
reverse proxy, and neither a checkout nor a build. Its source is
[`compose.release.yaml`](../../compose.release.yaml).

1. In a directory of its own, download it from the
   [release's page](https://github.com/justin13888/beam/releases), and
   [verify it](#verify-a-release).
2. Beside it, write `.env`. The file's own header has a full example. Compose names any of these
   that is missing, and starts nothing:

   | Setting | Value |
   |---|---|
   | `BEAM_URL` | The one address people open Beam at, such as `https://beam.example.com` |
   | `BEAM_MEDIA_DIR` | The directory your films and shows are in, mounted read-only |
   | `POSTGRES_PASSWORD` | A password of your own making: `openssl rand -hex 24` |
   | `BEAM_OIDC_ISSUER`, `BEAM_OIDC_CLIENT_ID` | Your identity provider, and the client you registered there, with the redirect URI `<BEAM_URL>/v1/auth/callback` |

   Most providers also need `BEAM_OIDC_CLIENT_SECRET`, and nobody is an admin until
   `BEAM_OIDC_ADMIN_CLAIM` says who is. `BEAM_PORT` (default `8080`) is the port on this host,
   `BEAM_STATE_DIR` a host directory in place of the `data` volume (writable by uid 1000). Any other
   `BEAM_*` setting of [`configuration.md`](configuration.md) goes in the same file.
3. `docker compose up -d`, or `podman compose up -d`.
4. Forward `BEAM_URL` from your TLS proxy to `127.0.0.1:8080`. That one port serves the web app and
   `/v1`, and never `/metrics` or `/openapi`. The proxy must append to `X-Forwarded-For`, as Caddy,
   nginx (`$proxy_add_x_forwarded_for`) and Traefik do: Beam takes its last address for the client.

Where SELinux is enforcing, as on Fedora and RHEL, a container may read a host directory only if it is
labelled for one, and a scan otherwise finds nothing and logs `Permission denied`. Label the library,
and `BEAM_STATE_DIR` if you set it, once: `chcon -R -t container_file_t /srv/media`.

To upgrade, [dump the database](backup-restore.md), replace `compose.yaml` with the new release's,
and run `up -d` again. `.env` and the volumes stay.

CI installs this file with [Pocket ID](https://pocket-id.org), a small identity provider, signs in,
plays a film and upgrades from the release before (`mise run release:install-test`). For Pocket ID,
create a client with the redirect URI above, put the users who administer Beam in a group
`beam-admin`, and set `BEAM_OIDC_ADMIN_CLAIM=groups`, `BEAM_OIDC_ADMIN_VALUE=beam-admin` and
`BEAM_OIDC_SCOPES="openid profile email groups"`.

## Verify a release

The release workflow signs each image, the Helm chart and every file attached to a release, starting
with the release after `v0.2.0-rc.2`. The signature says which workflow of which repository made
them, and from which branch, and there is no key to fetch. With the [GitHub CLI](https://cli.github.com), signed in:

```sh
gh attestation verify oci://ghcr.io/justin13888/beam-server:vX.Y.Z --repo justin13888/Beam \
  --signer-workflow justin13888/Beam/.github/workflows/release-build.yml \
  --source-ref refs/heads/master
```

It exits 0, and fails for anything else. The same command takes
`oci://ghcr.io/justin13888/beam-web:vX.Y.Z`, `oci://ghcr.io/justin13888/charts/beam:X.Y.Z`, or a
downloaded file such as `compose.yaml`. The images carry an SBOM and the record of their build
(`docker buildx imagetools inspect IMAGE --format '{{json .SBOM}}'`), and the chart an SBOM naming
the images it installs. The release workflow runs this check on the images before it moves `latest`
and `X.Y` to them.

## Changing the database password

The server refuses to start on a password that Beam's own examples have published, such as
`password` or `change_me`, on an installation that already exists as much as on a new one. A running
Postgres keeps the password it was created with, so change it there first, then in `.env`:

```sh
openssl rand -hex 24                                   # the new password
docker compose up -d postgres                          # or podman compose, throughout
docker compose exec postgres psql -U beam -d beam -c "ALTER ROLE beam WITH PASSWORD 'NEW_PASSWORD'"
# In .env, and in BEAM_DATABASE_URL too if you set one:
#   POSTGRES_PASSWORD=NEW_PASSWORD
docker compose up -d
```

`beam` is the role and database unless you set `POSTGRES_USER` and `POSTGRES_DB`. For a database
Compose does not run, change the role there, then the URL that `BEAM_DATABASE_URL` or the chart's
Secret holds. For a development stack, `mise run dev:up` does all of this, and drops the old
example's password and `BEAM_DATABASE_URL` from a `.env` that was copied from it.

## Compose topology

This is the stack of a checkout, which builds Beam from source: the way to develop it, or to run a
commit no release has. To run a release, [install it](#install-a-release) instead.

`compose.yaml` is the entry point and includes two files:

```yaml
include:
  - compose.dependencies.yaml
  - compose.beam.yaml
```

`podman compose up -d` (or `docker compose up -d`) brings up Postgres, the server, and
the web client — but deliberately **no identity provider**. Beam is bring-your-own-IdP (FR-101),
so that is the production shape: login stays disabled with a clear error until `BEAM_OIDC_*` point
at your own provider.

The bundled dev Dex sits behind the `dev-idp` compose profile and is opt-in. `mise run dev:up`
enables the profile and supplies the matching `BEAM_OIDC_*` wiring in one step; it is the
supported way to get a working login locally, and is for development only.

No container of the default stack can reach the container engine: Traefik, which reads the engine's
socket, sits behind the `traefik` profile. Turn it on with `COMPOSE_PROFILES=traefik` in `.env`, or
use a proxy of your own. `mise run dev:up` turns it on as well.

Each Beam container, here and in a release's file, has a read-only root filesystem, no capabilities,
`no-new-privileges`, and limits on memory (`BEAM_SERVER_MEMORY`, `BEAM_WEB_MEMORY`) and processes.
`check:compose-invariants` fails if any of it, or the absence of a default database password, is lost.

### Dependency services (`compose.dependencies.yaml`)

| Service | Role |
|---|---|
| `postgres` | Postgres 19, the sole datastore: catalog, sessions, enrichment state, admin logs. Healthchecked via `pg_isready`; data in the `postgres` named volume. Publishes its port (`POSTGRES_HOST_PORT`) on `127.0.0.1` only, for local tooling: the server reaches it over the compose network as `postgres:5432`. `check:compose-invariants` fails if the address is dropped. |
| `dex` | Dev-only OIDC IdP with static test users (`admin@beam.localhost` / `user@beam.localhost`, password `password`; see `dex/config.yaml`). Only `admin@` is in the `beam-admin` group, which `mise run dev:up` maps to admin via `BEAM_OIDC_ADMIN_CLAIM=groups`, so `user@` is a non-admin. **Opt-in**: it is gated behind the `dev-idp` compose profile and does not start with a bare `compose up`. Use `mise run dev:up`, which enables the profile and sets the matching `BEAM_OIDC_*`. Production deployments point `BEAM_OIDC_ISSUER` at a real IdP (Keycloak, Authentik, Authelia, or a hosted provider) instead. Listens on `5556` on both the host and the container; that port is part of the issuer string, which the browser reaches via the host mapping and the server via the compose alias, so it has no `*_HOST_PORT` override. |
| `traefik` | **Opt-in**, behind the `traefik` profile. TLS termination and `Host()`-rule routing (`server.beam.localhost` under `/v1` → server, `beam.localhost` → web; the server's `/metrics` and `/openapi` are never routed, and `check:compose-invariants` fails if the path restriction is dropped), HTTP→HTTPS redirect, HTTP/3, dashboard bound to loopback. The server router disables response buffering (`flushInterval: "-1"`) for low-latency media delivery. The bundled setup uses self-signed certs for `*.beam.localhost`; bring your own domain/certificate configuration for production. |

### Application services (`compose.beam.yaml`)

| Service | Role |
|---|---|
| `server` | The `beam-server` binary (built from `beam-server/Containerfile`): HTTP API, OIDC auth, in-process indexing/enrichment, direct-play streaming. Mounts the media library read-only (`:ro`, FR-202; `check:compose-invariants` fails if it is dropped) at `BEAM_VIDEO_DIR` and server-writable state at `BEAM_DATA_DIR` (host paths via `HOST_VIDEO_DIR`/`HOST_DATA_DIR`, or the `server_videos`/`server_data` named volumes by default). Publishes its port (`BEAM_SERVER_HOST_PORT`) on `127.0.0.1` only, so off-host clients reach it through a proxy, such as Traefik's `/v1` router; `check:compose-invariants` fails if the address is dropped. Healthchecked via `GET /v1/health`. Depends only on `postgres` — deliberately not on `dex`, because a `depends_on` naming a profile-gated service makes the profile-less project invalid outright; `mise run dev:up` sequences Dex first instead. |
| `web` | The `beam-web` SPA (built from `beam-web/Containerfile`, which generates the typed client from the `beam-web/openapi.json` supplied in the build context), served as static files by Caddy. Publishes its port (`WEB_HOST_PORT`) on `127.0.0.1` only, so off-host browsers reach it through a TLS proxy, such as Traefik; `check:compose-invariants` fails if the address is dropped. Depends on a healthy `server`. |

## Database migrations

`beam-server` applies pending migrations at startup (`BEAM_AUTO_MIGRATE`, default `true`), so a
container-only deployment needs no separate migration step. Every migrator serialises on a
Postgres advisory lock (`pg_advisory_xact_lock`, key `beam_migration::MIGRATION_LOCK_KEY`, held for
the duration of the batch, and taken before the batch reads or creates the migration ledger): if
two processes start against the same database at once -- an overlapping restart, a Kubernetes pod
replaced while its predecessor is still terminating, the CLI run beside a live server -- the second
waits, then finds nothing pending. The lock makes migrate-on-boot safe; it does not make Beam
multi-replica (the indexer is not leader-elected), so the supported topologies still run exactly
one server process. Set `BEAM_AUTO_MIGRATE=false` to manage schema out-of-band with the
`beam-migration` CLI, which reads `DATABASE_URL`. The server image ships it beside `beam-server`
(`podman run --rm -e DATABASE_URL=... <server image> beam-migration up`); from a source checkout,
`cargo run -p beam-migration -- <command>` runs the same thing. On Kubernetes the chart can run it
as a hook Job (see [Kubernetes (Helm)](#kubernetes-helm)).

Only two CLI commands are safe beside a running server:

- `beam-migration up` takes the same lock as the server, so it waits for a starting server's
  batch, or the server waits for it.
- `beam-migration status` only reads the ledger and creates nothing, so it is safe at any time.

`down`, `fresh`, `refresh` and `reset` are destructive, take no lock, and commit one migration at a
time: **stop the server first.** Run beside a live server they drop tables it is using, and on a
fresh database they can race a starting server's ledger creation. On Compose, `podman compose stop
server`; on Kubernetes, scale the Deployment to zero (see [Kubernetes (Helm)](#kubernetes-helm)).

Pending migrations apply all-or-nothing, at startup and through `beam-migration up` alike: they
run in one transaction, so if any migration in the batch fails, none of them is committed and the
server exits with the error. The database stays at the schema the previous release expects, so
rolling back to the previous image is safe after a failed upgrade. Only `up` is batched this way:
`beam-migration down`, `fresh`, `refresh` and `reset` still commit one migration at a time.

**After an upgrade that succeeded, rolling back means restoring a dump.** The previous image does not
know the migrations the new one applied: it refuses to start on that database, or with
`BEAM_AUTO_MIGRATE=false` runs against a schema it was not written for. `down` is a development
command and not a way back: it drops what the new release stored, and some migrations have already
dropped what the old one needs. So take a dump before every upgrade, and to go back, restore it into
an empty database and run the previous image on that
([`backup-restore.md`](backup-restore.md#restoring)). What was written since the dump is lost.

A migration a release has shipped never changes afterwards; a correction is a new migration. So every
database upgraded through any series of releases has the schema of a fresh one.
`check:migrations-immutable` holds the source to the latest release tag, and `rust:test:pg` upgrades a
stored `v0.2.0-rc.1` database with data in it ([`beam-migration`](../../beam-migration/README.md)).

## Deploying on a real server

These steps are for a checkout. A release's own file sets the addresses, ports and volumes itself.

1. Copy `.env.example` to `.env` and edit it (full variable reference:
   [`configuration.md`](configuration.md)). Run [`verify-config.sh`](../../verify-config.sh) to
   preflight the result before starting anything.
2. **Security**
   - Set `POSTGRES_PASSWORD` to the output of `openssl rand -hex 24`. It has no default, and a
     password from Beam's examples is [refused](#changing-the-database-password).
   - Set `BEAM_SERVER_URL` and `BEAM_WEB_URL` to your public HTTPS domains — not `localhost`.
     `C_STREAM_SERVER_URL`, a build argument of the web image, is what the *browser* uses to reach
     the API: leave it empty where the API is served on the web app's own host (a proxy routing
     `/v1` to the server), else set it to `BEAM_SERVER_URL`.
   - Terminate TLS in Traefik (or your own reverse proxy); never expose `beam-server` directly.
     The bundled compose files already keep to this: the server's, the web app's and Postgres's
     host ports are bound to `127.0.0.1`, and Traefik forwards only `/v1` to the server. A proxy of your own should route only `/v1` too.
     If TLS terminates in front of a plain-HTTP `BEAM_SERVER_URL`, the server refuses to start
     until you either use the public HTTPS URL or set `BEAM_COOKIE_SECURE` explicitly (see
     [`configuration.md`](configuration.md)).
   - Name your reverse proxy in `BEAM_TRUSTED_PROXIES` (its address or network as CIDR, e.g.
     `172.18.0.0/16` for a compose network), so sessions and the rate limiter see each client's
     own address rather than the proxy's. Left empty, every request is attributed to its socket
     peer -- the proxy -- and no `X-Forwarded-For` a client sends is ever believed.
   - Configure `BEAM_OIDC_ISSUER`/`BEAM_OIDC_CLIENT_ID`/`BEAM_OIDC_CLIENT_SECRET` against a real
     OIDC provider (one that supports FAPI 2.0 can take `BEAM_OIDC_CLIENT_KEY` in place of the
     secret, see [`configuration.md`](configuration.md)); register
     `<BEAM_SERVER_URL>/v1/auth/callback` as the redirect URI. Settle the issuer URL first: accounts are keyed by it, so changing it later gives every user a new, empty
     account. The server itself must reach the issuer, without a client certificate. Dex's
     static users are for local development only — never enable the `dev-idp` profile in
     production.
   - Grant admin via your IdP, not the server: configure the IdP to release a claim (e.g. a
     Keycloak group) and set `BEAM_OIDC_ADMIN_CLAIM` (e.g. `groups`) and, for a value/array match,
     `BEAM_OIDC_ADMIN_VALUE` (e.g. `beam-admin`). Admin is recomputed on every login — granting
     **and** revoking. Leaving `BEAM_OIDC_ADMIN_CLAIM` unset means nobody is admin.
3. **Storage**
   - `HOST_VIDEO_DIR` → your media library (mounted read-only).
   - `HOST_DATA_DIR` (backing `BEAM_DATA_DIR`) → server-owned state worth backing up, not a
     disposable cache. Scrub previews are most of it: 1-3 MB per hour of video, so roughly 2-6 GB
     for 1,000 two-hour films, beside an artwork cache of up to 1 GiB. None are made while less
     than `BEAM_TRICKPLAY_MIN_FREE_BYTES` (2 GiB) is free, and `BEAM_TRICKPLAY_ENABLED=false`
     turns them off.
   - Postgres data lives in the `postgres` named volume; point it at dependable storage and back
     it up with `pg_dump` on a schedule. [`backup-restore.md`](backup-restore.md) has the command
     and the restore runbook, which `mise run ops:backup-drill` proves.
4. **Metadata enrichment** — set `BEAM_TMDB_API_TOKEN` for TMDB-sourced enrichment; without it,
   TMDB-eligible titles are left un-enriched while AniList titles still enrich. Set
   `BEAM_TVDB_API_KEY` (and `BEAM_TVDB_PIN` for a user-supported key) for TheTVDB-sourced
   enrichment, asked after TMDB and AniList; without it TheTVDB is not asked.
5. **Operations** — set `BEAM_ENABLE_METRICS=true` for monitoring (Prometheus text exposition at
   `GET /metrics`, top-level and unauthenticated — scrape it over the internal network, e.g. as
   `server:8000` from a container on the compose network, and do not forward it through the
   reverse proxy; the bundled Traefik router forwards only `/v1`) and keep `RUST_LOG` at `info` or `warn`; structured logs
   back the admin log viewer.

   With `BEAM_ENABLE_METRICS=false` the route does **not** disappear: no recorder is installed, and
   `GET /metrics` answers `503` with an RFC 9457 problem document rather than `404`. The router's
   shape — and therefore the OpenAPI document it exports — must not depend on deployment
   configuration, or the description stops covering every deployment it claims to
   ([ADR-0010](../architecture/decisions/ADR-0010-openapi-3-2-kynos.md)). A scrape configuration
   that treats `503` as "target down" is reading it correctly; there is nothing to collect.
   `/metrics` is a described operation tagged `internal`, so it appears in the document and is
   deliberately outside the `/v1` client contract — keeping it out of the reverse proxy is still
   the control, since it carries no authentication of its own.

Then `podman compose up -d`, and verify: `https://<your-domain>/v1/health` returns OK, the web
app loads, login round-trips through your IdP, and an admin user can create a library pointing at
a path under `BEAM_VIDEO_DIR` and trigger a scan.

### Reaching it from outside

[The guide for operators](https://beam.justinchung.net/operate/remote-access/) compares a VPN, a public
address and a self-hosted tunnel, with a recipe for each. `scripts/remote-check.sh URL` checks a server from
where a viewer is, read-only: the certificate, client certificates, `/metrics`, the identity provider,
byte ranges, buffering, and the address Beam sees. `mise run docs:remote-recipes` runs the guide's own
configuration files in containers, and the check over each and over broken ones.

### Viewers far away

What slows a stream to another continent, or over a poor link, is mostly how the machine that sends it
behaves: the host of your reverse proxy, which ends the viewer's connection. These settings are that
host's, not Beam's: Beam sets no socket option, since the connection it could set one on is the proxy's
own, a few milliseconds long. [What each was measured to do](../testing.md#tcp-settings) is recorded
with the bench that measured it.

| Setting | Worth changing | Cost |
|---|---|---|
| `net.ipv4.tcp_congestion_control=bbr` | Yes, wherever viewers are remote. The default, `cubic`, takes every lost packet for a full link. | It takes more than its share of a full link from `cubic` senders, and sends again more of what is lost. |
| `net.ipv4.tcp_notsent_lowat=131072` | Yes, with HTTP/2. The proxy then holds little that it has not sent, so a seek while film is still arriving does not wait behind it. A browser that had already read ahead gained nothing. | The proxy wakes more often, and a nearby viewer on a fast line may get a little less speed. |
| `net.ipv4.tcp_wmem`, its third number | No, unless one viewer is to have more than about 80 Mbit/s at 200 ms, or as much more as they are nearer. The default is 4 MiB. | Memory for each connection, and without the setting above, slower seeks. |

Look at them first, then set them, as root, on the proxy's host. They hold for connections opened
afterwards.

```sh
sysctl net.ipv4.tcp_available_congestion_control net.ipv4.tcp_congestion_control \
  net.ipv4.tcp_notsent_lowat net.ipv4.tcp_wmem

echo tcp_bbr > /etc/modules-load.d/beam.conf
printf '%s\n' net.ipv4.tcp_congestion_control=bbr net.ipv4.tcp_notsent_lowat=131072 \
  > /etc/sysctl.d/90-beam.conf
modprobe tcp_bbr && sysctl --system
```

To check what a viewer's connection uses, run `ss -tin state established '( sport = :443 )'` on that
host while they watch: `bbr` or `cubic` begins the line, `rtt` is the distance in milliseconds, and
`retrans` counts what was lost. **A proxy in a container** has network settings of its own: it is given
the host's congestion control when it starts, but not the host's `tcp_notsent_lowat`. Give the proxy's
service that one in Compose, which needs no added capability:

```yaml
services:
  proxy:
    sysctls:
      net.ipv4.tcp_notsent_lowat: "131072"
```

**A proxy must not buffer.** One that collects a response before passing it on makes every seek fetch
film nobody watches, delays the first picture, and hides from Beam that the viewer has gone. Traefik
passes it on at once as `compose.beam.yaml` configures it (`flushInterval: -1`), unless its `buffering`
middleware is used. Caddy does for this kind of response unless `response_buffers` is set. nginx
buffers by default, on disk too: set `proxy_buffering off;` and
`proxy_http_version 1.1;` for `/v1`. A content delivery network in front is a proxy too, and may cache or
buffer whatever the one behind it does.

**A limited upload.** If your connection's upload is slower than everybody's films together, set
`BEAM_UPLOAD_LIMIT_KBPS` a little below it, so playback goes before downloads and users share it
fairly: [how](../architecture/streaming.md#upload-limits).

## Kubernetes (Helm)

`charts/beam` deploys Beam on Kubernetes 1.29 or later. The decisions behind its shape are in
[ADR-0018](../architecture/decisions/ADR-0018-kubernetes-helm-chart.md); `charts/beam/values.yaml`
documents every value, and `values.schema.json` rejects unknown ones.

Install it from the registry:

<!-- x-release-please-start-version -->

```sh
helm install beam oci://ghcr.io/justin13888/charts/beam --version 0.2.0-rc.4 \
  --namespace beam --create-namespace --values beam-values.yaml
```

<!-- x-release-please-end -->

**Name the version.** Without `--version`, Helm takes the newest *stable* chart and skips every
pre-release (`X.Y.Z-rc.N`), so it finds nothing while only release candidates are published.
`helm upgrade` needs it for the same reason, and Flux needs an exact `spec.chart.spec.version`.

| Object | Role |
|---|---|
| `Deployment` (server) | One `beam-server` pod, strategy `Recreate`. `replicaCount` is 1, or 0 to stop the server; the chart refuses anything above 1, because the indexer, enrichment worker and filesystem watcher run in-process without leader election, rate limits and the admin event stream are in memory, and the media-grant key is per process ([ADR-0018](../architecture/decisions/ADR-0018-kubernetes-helm-chart.md)). Non-root (the image's uid and gid 1000, fixed; extra gids through `server.podSecurityContext.supplementalGroups`), read-only root filesystem, all capabilities dropped, `RuntimeDefault` seccomp, no service-account token. `terminationGracePeriodSeconds` is `server.shutdownTimeoutSeconds` (`BEAM_SHUTDOWN_TIMEOUT_SECS`, default 30) plus 15, so a stopping server always finishes its drain before the kubelet's SIGKILL. |
| `Service` | `ClusterIP` on port 8000 by default. A `NodePort` or `LoadBalancer` type exposes the whole API port -- `/metrics` (with `metrics.enabled`) and `/openapi` included -- and lets clients bypass the ingress; `NOTES.txt` warns when it is set. |
| `PersistentVolumeClaim` | `/data` (`BEAM_DATA_DIR`), 10Gi `ReadWriteOnce` by default (see **Scrub previews** below for sizing), or `persistence.data.existingClaim`. Kept on uninstall (`helm.sh/resource-policy: keep`). `persistence.data.enabled: false` uses an `emptyDir`, lost whenever the pod is replaced. |
| `Secret` | Only for secrets given inline (`database.url`, `oidc.clientSecret`, `tmdb.apiToken`, `tvdb.apiKey` and `tvdb.pin`, `telemetry.url`); each also accepts an `existingSecret`. |
| `Ingress` | Optional. Routes `/v1` to the server and, with the web client enabled, `/` to it. `/metrics` and `/openapi` are never routed. |
| `Deployment` + `Service` (web) | Optional; see below. |
| `Job` (migration) | Optional (`migrations.job.enabled`): a `pre-install,pre-upgrade` hook running `beam-migration up`; see **Migrations** below. |
| `CronJob` + `PersistentVolumeClaim` (backup) | Optional (`backup.enabled`): `pg_dump --format=custom` of the server's database on `backup.schedule` to a kept claim, keeping the newest `backup.keep` dumps; see **Backups** below. |
| `PodDisruptionBudget` | Optional (`podDisruptionBudget.enabled`): `maxUnavailable: 0` for the server, so a node drain waits for you to move or stop it; a pod that is not Ready never blocks one. |
| `NetworkPolicy` | Optional (`networkPolicy.enabled`): the server takes its API port in and sends only DNS, PostgreSQL and HTTPS (the OIDC issuer and metadata providers) plus `networkPolicy.egress.extra`; the migration Job and the backup CronJob send DNS and PostgreSQL only; the web client sends nothing. Needs a CNI that enforces NetworkPolicy. |

With the defaults, the server, migration, backup and web client pods meet the **restricted** Pod Security
Standard. A library mounted as an inline `nfs` source needs a namespace at `baseline`, and a
`hostPath` library one at `privileged`; an NFS `PersistentVolume` with a claim keeps `restricted`.
The web client's pod needs a `beam-web` image built with #538 or later, which runs as uid 1000 on
port 8080. The modes are compared in
[ADR-0018](../architecture/decisions/ADR-0018-kubernetes-helm-chart.md).

**Database.** Postgres is external: set `database.url` or `database.existingSecret` (key
`existingSecretKey`, default `url`). The chart refuses to render with neither. Use the version
Compose and CI run (19); the database user needs `CREATE` in the database, because a migration
creates the `pg_trgm` extension (a trusted extension, so the owner does not need superuser).
[CloudNativePG](https://cloudnative-pg.io/) is the recommended way to run Postgres on the same
cluster. To have the server check the database's certificate, add `?sslmode=verify-full` to the URL,
and name the CA in `extraCA` if it is a private one.

**Identity provider.** Three things to settle before the first sign-in:

- **The server pod must reach the issuer**, not only the browser: it fetches
  `<oidc.issuer>/.well-known/openid-configuration` and the signing keys, and exchanges each
  sign-in's code there. It presents **no client certificate**, so an issuer behind an ingress that
  demands one must be exempt from that, or be reached by another route
  (see [mTLS](#requiring-client-certificates-mtls)). Check from the cluster:

  ```sh
  kubectl -n beam run issuer-check --rm -it --restart=Never --image=docker.io/curlimages/curl -- \
    -fsS https://idp.example.com/realms/beam/.well-known/openid-configuration
  ```

- **The issuer URL is final.** Accounts are keyed by issuer and subject, so a later change of
  `oidc.issuer` -- even to another name for the same provider -- gives every user a new, empty
  account. It must equal the `issuer` in the discovery document exactly.
- **The redirect URI** `<server.publicUrl>/v1/auth/callback` is registered there.

A provider that is down when the pod starts does not need a restart: discovery is retried in the
background, within a minute at most, and the provider's keys are read again hourly and whenever a
token names an unknown one. Where the cluster's DNS does not resolve the issuer's name, or resolves
it to an address pods cannot reach, `hostAliases` adds it to the pods' `/etc/hosts`.

**Private CA.** `extraCA.existingSecret` or `extraCA.existingConfigMap` names an existing object
holding PEM certificates under `extraCA.key` (default `ca.crt`):

```sh
kubectl -n beam create configmap private-ca --from-file=ca.crt=./my-ca.pem
```

```yaml
extraCA:
  existingConfigMap: private-ca
```

The server, the migration Job and the backup mount that one key, and trust it **beside** the public
CAs, for the identity provider and every other HTTPS request, and for PostgreSQL under
`sslmode=verify-ca` or `verify-full`. The backup's `pg_dump` trusts what its own image holds beside
it, and the default `postgres` image holds no public CAs. A certificate rotated in the Secret or
ConfigMap reaches the running pod; the identity provider's is read again at the next hourly
discovery.

**Outbound proxy.** `server.env` takes `HTTP_PROXY`, `HTTPS_PROXY`, `ALL_PROXY` and `NO_PROXY` (or
their lower-case forms) for the server's own HTTPS requests -- the identity provider, the metadata
providers and artwork. List what must be reached directly in `NO_PROXY`, an in-cluster identity
provider for one. PostgreSQL connections never use a proxy.

**Scrub previews.** Beam makes sheets of thumbnails from every video, in the background, under
`/data`. They take 1-3 MB per hour of video -- roughly 2-6 GB for 1,000 two-hour films, or 10-30 GB
for 10,000 hours of series -- and the artwork cache up to 1 GiB more, so size `persistence.data.size`
from your library; the default 10Gi suits up to about 2,000 hours. No more are made while the volume
has less than `trickplay.minFreeBytes` (2 GiB) free, and making them resumes once it has.
`trickplay.enabled: false` makes none.

**Backups.** `backup.enabled` adds a `CronJob` that dumps the database with `pg_dump` from the
`postgres` image (`backup.image`, default `19.0`; its major version must be at least the server's)
to a claim mounted at `/backups`, and keeps the newest `backup.keep` dumps. Leave it off where
Postgres is already backed up where it runs (CloudNativePG, a managed database). Under `helm --wait`
or Flux, on a StorageClass that binds on first use (k3s's default does), create the claim yourself
and name it in `backup.persistence.existingClaim`, or the install times out:
[installs that wait](backup-restore.md#taking-a-backup). Copying dumps
off the cluster, and restoring one, are in [`backup-restore.md`](backup-restore.md).

**TheTVDB.** `tvdb.apiKey` and `tvdb.pin`, or `tvdb.existingSecret` holding the key under
`existingSecretKey` (default `api-key`) and the PIN under `existingSecretPinKey` (default `pin`).
The PIN entry may be absent from an existing Secret -- a licensed project key has none -- and the
chart refuses a PIN without a key, or an inline value beside an `existingSecret`.

**Migrations.** The server migrates on boot under the advisory lock described in
[Database migrations](#database-migrations), so the old pod of a rollout, a rescheduled pod, and a
`beam-migration up` run by hand cannot race it. The startup probe allows five minutes for the server's own
database retry plus migrations before liveness takes over. `beam-migration up` and `status` are safe
beside the running pod; `down`, `fresh`, `refresh` and `reset` need the server stopped first --
`kubectl -n <namespace> scale deploy/<server deployment> --replicas=0` (`beam` for
`helm install beam`; the chart's full name otherwise), and pause any GitOps self-heal (Argo CD `selfHeal`, Flux
reconciliation) first so it does not scale the Deployment straight back to one. Scale it back to 1
afterwards. Under GitOps, setting the chart's `replicaCount: 0` and back to 1 does the same through
the release, with nothing to pause.

Migrations run in one of two modes:

- **On boot** (the default, `server.autoMigrate: true`): the server applies pending migrations at
  startup. With the `Recreate` strategy the old pod is gone first, so no server ever runs against a
  schema newer than it was built for.
- **As a hook Job** (`migrations.job.enabled: true`, usually with `server.autoMigrate: false`): a
  `pre-install,pre-upgrade` Helm hook Job runs `beam-migration up` from the server image, with the
  server's database Secret and the same non-root, read-only pod and container security settings.
  Helm waits for it (up to `--timeout`) before creating or rolling the Deployment; if it fails,
  the batch is rolled back, the release fails, and the old server keeps running on the schema it
  expects. A successful Job is deleted; a failed one stays for
  `kubectl -n <namespace> logs job/<full name>-migrate` -- the chart's full name plus `-migrate`, so
  `beam-migrate` for `helm install beam` and `prod-beam-migrate` for `helm install prod` -- until
  the next attempt replaces it. The Job requires
  `database.existingSecret`: a pre-install hook runs before the Secret the chart creates for an
  inline `database.url` exists, so the chart refuses that combination. On upgrade the migration
  runs while the old server is still serving, so this mode suits releases whose migrations the
  previous server tolerates; on-boot migration avoids that overlap. The Job runs under the
  namespace's default ServiceAccount unless `serviceAccount.create` is false, in which case it uses
  the named one -- a hook runs before the chart's own ServiceAccount exists -- and mounts no token
  either way. `migrations.job.backoffLimit` and `migrations.job.resources` tune it.

**Libraries.** Each entry in `libraries` names a Kubernetes volume source and is mounted read-only
at `/videos/<name>`, and the chart declares it to the server in `BEAM_LIBRARIES`, so Beam creates
the library `<name>` at that path at boot unless one is already stored there. Every source kind with a
`readOnly` field (`persistentVolumeClaim`, `nfs`, `csi`, `iscsi`, `rbd`, `cephfs`, ...) is forced to
`readOnly: true` as well, which also keeps the kubelet from applying the pod's `fsGroup` -- a
recursive `chgrp` -- to the media. `hostPath` and `image` sources, which have no such field and
which the kubelet never chowns, are accepted as they are, except that a `hostPath` always renders
`type: Directory` and any other `type` is refused: the default (`""`) skips the check and the
create types (`DirectoryOrCreate`, ...) would have the kubelet make an empty library out of a
mistyped path. An `image` source needs the `ImageVolume` feature: alpha in Kubernetes 1.31, beta
and on by default from 1.35, GA in 1.36, and a container runtime that supports it. Every other
kind (`emptyDir`,
`ephemeral`, `gitRepo`, `configMap`, `secret`, `projected`, `downwardAPI`, and the in-tree
`flocker`, `photonPersistentDisk` and `vsphereVolume`) is refused by the schema. `BEAM_VIDEO_DIR` (`/videos`) and `BEAM_DATA_DIR` (`/data`)
are fixed by the chart and cannot be overridden through `server.env`; nor can the watcher settings
the chart sets from `watch` and `scan` (below).

The pod reads media as uid 1000 and gid 1000 (the image's user, which owns `/data`; fixed by the
chart), plus any gids in `server.podSecurityContext.supplementalGroups`. Library media must be
readable by one of those or by everyone. A NAS export readable by a `media` group with gid 1500
needs `supplementalGroups: [1500]`; the chart never changes ownership on a library, so nothing
else can grant access.

A `hostPath` library may set `mountPropagation: HostToContainer`. Without it, a disk the host
mounts or remounts under the path after the pod started -- a USB drive, a NAS automount -- is
invisible to the pod, which keeps seeing the empty directory beneath it until it is restarted. It is
opt-in, accepted only on a `hostPath` library, and only in that mode: the schema refuses
`Bidirectional`, which would let the pod propagate mounts back onto the host.

**How quickly new files appear.** Between full rescans the indexer learns of library changes from
a filesystem watcher, and which kind depends on the filesystem behind each library:

- A local filesystem (a `hostPath` on the node's disk, a local or block-device PV such as `rbd`,
  `iscsi` or a cloud disk) gets native inotify events. A new file is picked up within
  `watch.debounceMs` (`BEAM_WATCH_DEBOUNCE_MS`, default 2000) of its last write, plus
  `scan.settleSeconds` (`BEAM_SCAN_SETTLE_SECS`, default 30) -- the window a file must go
  unwritten before it is hashed, so a file still being copied in is not read while partial.
- A network filesystem cannot deliver change events to a client: writes made by another machine
  never raise inotify in the pod. The volumes Kubernetes usually provides for an existing library
  are exactly these -- `nfs`, `cephfs`, SMB through a CSI driver, and anything FUSE-backed
  (rclone, s3fs, mergerfs) -- so Beam detects them and **polls** them instead, walking every polled
  library each `watch.pollIntervalSeconds` (`BEAM_WATCH_POLL_INTERVAL_SECS`, default 300). With the
  defaults a new file on network storage takes up to about five and a half minutes to appear.
  Lowering the interval makes it appear sooner at the cost of walking the whole library that often
  -- every directory listed and every file stat'ed over the network -- so for a large library keep
  it in minutes rather than seconds.

```yaml
watch:
  pollIntervalSeconds: 60   # network-storage libraries: new files within about 1.5 minutes
  debounceMs: 2000
scan:
  settleSeconds: 30
```

The `watcher` object in the admin status response (`GET /v1/admin/status`; the admin UI does not
display it yet) shows which mode each library is in: `native`, `polling` with a `poll_reason` of `network_filesystem`,
`watch_limit_reached` or `native_unavailable`, or `unwatched` when `BEAM_WATCH_ENABLED` is false.

**inotify limits.** A native watch costs one inotify watch per directory in the library, counted
against `fs.inotify.max_user_watches` -- a node-level kernel setting shared by every container on
that node running as the same uid (Beam runs as 1000, a common uid). When a library would exceed
it, Beam polls that library instead (`poll_reason: watch_limit_reached`, with
`watch_limit_reached` and the limit itself as `watch_limit_count` in the status). The setting is not
namespaced, so a pod's `securityContext.sysctls` cannot raise it; raise it on the nodes that may run
Beam -- in the node image or provisioning config (a file under `/etc/sysctl.d/`), through your
platform's node-tuning mechanism, or with a privileged DaemonSet that runs `sysctl -w` -- for example
`fs.inotify.max_user_watches=524288`. Each watch costs roughly 1 KiB of unswappable kernel memory.
Restart the Beam pod afterwards so it watches the library natively again. Libraries on network
storage are polled whatever the limit, so raising it only helps large local libraries.

**Probes.** Startup and readiness use `GET /v1/health`, which answers 503 while the database is
unreachable -- the pod leaves the Service until it recovers. Liveness is a TCP check, so a database
outage does not restart the server.

**Ingress and proxies.** `ingress.host` is required with `ingress.enabled`. With an ingress in front
of a `ClusterIP` Service the rate limiter keys on `X-Forwarded-For`; with a `NodePort` or
`LoadBalancer` Service, which clients can reach directly and forge the header through, it keys on
the peer address (`rateLimit.trustForwardedFor` overrides either default). Set
`server.publicUrl` to the origin clients use -- the OIDC redirect URI is derived from it. It has no
path: Beam is served at the root of its host.

The chart only knows about an ingress it created. **With a Traefik `IngressRoute`, a Gateway API
`HTTPRoute`, or any other route of your own** in front of the Service, leave `ingress.enabled` off
and set `rateLimit.trustForwardedFor: true`; otherwise every client shares the proxy's address, and
so one rate-limit budget -- a few sign-ins a minute for everyone -- and every session records it.
`NOTES.txt` warns when it finds neither. Set it only when nothing but that proxy can reach the
Service, which a NetworkPolicy can enforce (`networkPolicy.ingress.from`). Such a route must send
only `/v1` to the server, and stream response bodies rather than buffer them:

```yaml
apiVersion: gateway.networking.k8s.io/v1
kind: HTTPRoute
metadata:
  name: beam
  namespace: beam
spec:
  parentRefs:
    - name: public
      namespace: gateway
  hostnames: [beam.example.com]
  rules:
    - matches:
        - path: { type: PathPrefix, value: /v1 }
      backendRefs:
        - name: beam
          port: 8000
```

### Requiring client certificates (mTLS)

Beam does not terminate TLS, so an ingress that demands a client certificate needs nothing of the
server: the controller checks the certificate and forwards the request. With ingress-nginx, where
`beam/client-ca` is a Secret holding the CA that signs your devices' certificates under `ca.crt`:

```yaml
ingress:
  enabled: true
  className: nginx
  host: beam.example.com
  tls:
    secretName: beam-tls
  annotations:
    nginx.ingress.kubernetes.io/auth-tls-verify-client: "on"
    nginx.ingress.kubernetes.io/auth-tls-secret: beam/client-ca
```

With Traefik, a `TLSOption` carries the demand and an annotation applies it
(`<namespace>-<name>@kubernetescrd`):

```yaml
apiVersion: traefik.io/v1alpha1
kind: TLSOption
metadata:
  name: client-certs
  namespace: beam
spec:
  clientAuth:
    secretNames: [client-ca]
    clientAuthType: RequireAndVerifyClientCert
```

```yaml
ingress:
  enabled: true
  className: traefik
  host: beam.example.com
  tls:
    secretName: beam-tls
  annotations:
    traefik.ingress.kubernetes.io/router.entrypoints: websecure
    traefik.ingress.kubernetes.io/router.tls.options: beam-client-certs@kubernetescrd
```

Two consequences:

- **The issuer must answer the server pod without a client certificate.** The demand is per host,
  so an identity provider on a host of its own is unaffected. If it sits behind the same demand,
  exempt it, or give the pods a way around the ingress that keeps the issuer's name: `hostAliases`
  pointing the name at a second listener, for example. The kubelet's probes and an in-cluster
  Prometheus reach the pod directly, so they need no certificate either.
- **Every device needs a certificate installed**, for the browser and the apps alike. Signing in
  opens the identity provider's page and returns to `/v1/auth/callback` on Beam's own host, so that
  request presents the certificate as well.

### Network policy

`networkPolicy.enabled` lets the server out to DNS, PostgreSQL and TCP 443 anywhere, and nothing
else. An identity provider **in the same cluster** usually listens on another port, and a policy is
applied to the pod's address and port after the Service's are resolved -- so the port to allow is
the container's, not the Service's 443:

```yaml
networkPolicy:
  enabled: true
  egress:
    extra:
      - to:
          - namespaceSelector:
              matchLabels:
                kubernetes.io/metadata.name: keycloak
        ports:
          - port: 8443
            protocol: TCP
```

If the server reaches it by its public name through the cluster's own ingress, allow the ingress
controller's pods, on their container port, instead. A blocked issuer shows in the server's log as
a failing OIDC discovery, retried until it succeeds. An outbound proxy on a port other than 443
needs a rule there too.

### Web client, metrics and images

**Web client.** `web.enabled: true` serves the published `beam-web` image at `/`, beside the API's
`/v1`. It is off by default. The client calls the API on the origin its page was loaded from, so
the one image serves any host, and its Content-Security-Policy admits that origin alone. Only a
client served from another origin than the API needs an image of its own, built with
`--build-arg C_STREAM_SERVER_URL=<the API's origin>`; that origin is then baked into both the
bundle and the policy, and the server needs the client's as `server.webUrl`.

`BEAM_WEB_URL` -- where sign-in returns a browser to, and an origin the server accepts requests from
-- is `server.webUrl`, or `server.publicUrl` when that is empty, whether or not `web.enabled`.

**Metrics.** `metrics.enabled` sets `BEAM_ENABLE_METRICS` and adds `prometheus.io/*` annotations to
the pod for an in-cluster scraper. The Prometheus Operator (kube-prometheus-stack) ignores those
annotations; for it, three objects each sit behind their own flag, and the chart refuses any of them
without `metrics.enabled`:

| Flag | Object |
|---|---|
| `metrics.serviceMonitor.enabled` | A `ServiceMonitor` scraping `/metrics` through the server Service (`interval`, `scrapeTimeout`, `relabelings`, `metricRelabelings`). kube-prometheus-stack selects ServiceMonitors by its `release` label unless configured otherwise: set it in `metrics.serviceMonitor.labels`. |
| `metrics.prometheusRule.enabled` | A `PrometheusRule`: `BeamTargetDown` and `BeamDependencyDown` (critical); `BeamHighErrorRatio`, `BeamHighApiLatency`, `BeamDatabasePoolSaturated`, `BeamLibraryScanStale`, `BeamLibraryScanFailing`, `BeamWatcherErrors` and `BeamProviderFailing` (warning); `BeamWatcherPolling` (info). Thresholds are values beside the flag; `alertLabels` adds labels to every alert. Expressions select series by the `namespace` and `service` labels the ServiceMonitor gives them, so a Prometheus scraping Beam another way must attach the same two. |
| `metrics.grafanaDashboard.enabled` | A `ConfigMap` holding `charts/beam/dashboards/beam.json` (HTTP, streaming, database, indexing and watcher, enrichment, sign-in, process), labelled `grafana_dashboard: "1"` for the Grafana sidecar by default. |

The metric families these rely on are [NFR-408](../requirements/non-functional.md#nfr-4xx--operability).

**Images.** `image.tag` and `web.image.tag` default to `v<appVersion>`, the images the chart's own
release published, so a chart installed from a release needs neither. A chart taken from a checkout
of `master` between releases carries the last version, or before the first release one that was never
published, and its default leaves the pod in `ImagePullBackOff`: build and push
`beam-server/Containerfile` and set `image.repository` and `image.tag` to that image.

The chart is gated by `mise run helm:lint`, `helm:template` (kubeconform against Kubernetes 1.29 and
1.38), and `check:chart-invariants`, which asserts over the rendered manifests for every scenario in
`charts/beam/ci/` that the server has at most one `Recreate` replica (and that `replicaCount: 2`
is refused, pointing at ADR-0018), every pod running the server image meets the restricted Pod
Security Standard outside the library volumes a scenario chose, the PodDisruptionBudget and
NetworkPolicies render only when enabled and as described above, every `/videos` mount and its volume
source is read-only (or a `hostPath`/`image` source), `/data` is never a library, every container
is hardened, liveness does not probe `/v1/health`, the ingress routes the server only under `/v1`,
`X-Forwarded-For` is trusted by default only behind an ingress with a `ClusterIP` Service, and the
grace period outlasts `BEAM_SHUTDOWN_TIMEOUT_SECS`, the `watch` and `scan` values reach the env vars
they name, only a `hostPath` library that opts in carries `mountPropagation`, and the migration Job
renders only when enabled and shares the server's image, database Secret and security settings --
and that the chart refuses to render a library on a source it cannot make read-only, or with mount
propagation off a `hostPath` or in any mode but `HostToContainer`, the migration Job with an
inline `database.url`, two sources for `extraCA`, or a `server.publicUrl` with a path. An empty image
tag is `v<appVersion>`, and one that is set reaches the pod verbatim; `extraCA` and `hostAliases`
reach the server, migration and backup pods alike. It also asserts the `ServiceMonitor`, `PrometheusRule` and dashboard each
render only when enabled, that the chart's `version` and `appVersion` are `version.txt` (the one
version release-please writes), as is every version the documentation pins, and that the
[FluxCD](#fluxcd) example below installs exactly the
values in `charts/beam/ci/flux-values.yaml`; and it first runs `check:chart-rules`, which checks the
rendered rule with `promtool check rules` and runs the alert unit tests in
`charts/beam/ci/prometheusrule-test.yaml` with `promtool test rules`. All three run in
`mise run ci`, CI's `helm-chart` job, and the pre-push hook.

Rendering is not installing, so `mise run k8s:smoke` also puts the chart on a real Kubernetes API.
It builds `beam-server/Containerfile` locally, imports the image into a throwaway
[k3d](https://k3d.io) cluster (no registry), installs a Postgres and a Dex from
`charts/beam/k8s-smoke/` -- compose's dependency services as manifests -- and then the chart with
`charts/beam/ci/smoke-values.yaml`. Both serve TLS on certificates from a CA made for the run, which
nothing trusts but what `extraCA` reaches, so the run also proves a private-CA issuer and
`sslmode=verify-full` in the server, the migration Job and one backup Job. The values also cover
`hostAliases`, for the issuer's name; migrations in the hook Job with `server.autoMigrate: false`, the
API behind k3s's Traefik ingress on `http://localhost:8000`, and a `hostPath` library. It checks the
migration Job completed, runs the server end-to-end tests that hold against a deployed server through
the ingress ([testing](../testing.md#the-server-end-to-end-tier)), runs `helm upgrade` with a
changed pod annotation, checks the Deployment rolled to a new pod and serves sign-in again, and
deletes the cluster whatever happened. A failed migration Job fails `helm install`, and the task
prints its log. It writes its own kubeconfig and never touches `~/.kube/config`.

It needs a container runtime, `openssl`, an FFmpeg CLI with libx264, and the host ports 8000 and 5557 (the
smoke's Dex, beside a `dev:up` one on 5556), so it is outside `mise run ci` and the pre-push hook;
`.github/workflows/k8s-smoke.yml` runs it nightly and on demand. Under rootless podman, k3d needs
podman's API socket running (`systemctl --user start podman.socket`), and k3s needs the user's
systemd slice to delegate the `cpuset` cgroup controller, which a stock Fedora does not -- k3s then
exits with `failed to find cpuset cgroup (v2)`; run it under Docker there, or rely on the nightly job.

## FluxCD

Each release publishes the chart as an OCI artifact, `oci://ghcr.io/justin13888/charts/beam`, at
the release's version without the `v` (`X.Y.Z` for `vX.Y.Z`); its `version` and `appVersion` are
the release version, and its images are pushed before it. FluxCD installs it from two objects: a
`HelmRepository` of `type: oci` and a `HelmRelease`. They need Flux 2.3 or later
(`helm.toolkit.fluxcd.io/v2`).

The `HelmRepository` below pulls without credentials, so it needs the `charts/beam` package on
ghcr.io to be public. GitHub creates a package private on its first push, so after the first
release that publishes the chart, a maintainer sets its visibility to public once, under the
package's **Package settings**, **Danger Zone**, **Change visibility**; later releases keep it.
Until then, or to pull a private fork's chart, give the `HelmRepository` a `spec.secretRef` naming a
`kubernetes.io/dockerconfigjson` Secret holding a token with `read:packages`.

<!-- x-release-please-start-version -->

```yaml
apiVersion: source.toolkit.fluxcd.io/v1
kind: HelmRepository
metadata:
  name: beam
  namespace: beam
spec:
  type: oci
  url: oci://ghcr.io/justin13888/charts
  interval: 1h
---
apiVersion: helm.toolkit.fluxcd.io/v2
kind: HelmRelease
metadata:
  name: beam
  namespace: beam
spec:
  interval: 30m
  chart:
    spec:
      chart: beam
      version: "0.2.0-rc.4"
      sourceRef:
        kind: HelmRepository
        name: beam
  # Long enough for a first start that migrates the database (the startup
  # probe allows five minutes), or for the migration hook Job below.
  timeout: 10m
  values:
    image:
      tag: v0.2.0-rc.4
    server:
      publicUrl: https://beam.example.com
    database:
      existingSecret: beam-database
    oidc:
      issuer: https://idp.example.com/realms/beam
      clientId: beam
      existingSecret: beam-oidc
    libraries:
      - name: media
        volume:
          persistentVolumeClaim:
            claimName: beam-media
    ingress:
      enabled: true
      className: nginx
      host: beam.example.com
      tls:
        secretName: beam-tls
```

<!-- x-release-please-end -->

`spec.values` is `charts/beam/ci/flux-values.yaml`, which `helm:lint` and `helm:template` render
and `check:chart-invariants` holds equal to the block above, so the example cannot drift from what
the chart accepts. Before the release reconciles, create in the same namespace:

- `beam-database`, a Secret holding the PostgreSQL URL under `url` (see **Database** above);
- `beam-oidc`, a Secret holding the OIDC client secret under `client-secret`;
- `beam-media`, a claim on the existing media library (mounted read-only; see **Libraries**);
- `beam-tls`, the ingress certificate, or let cert-manager issue it.

Keep the Secrets out of the Git repository Flux reads, or encrypt them there (SOPS, Sealed Secrets).
Keep `spec.chart.spec.version` and `image.tag` on the same release, or leave `image.tag` out, and
the chart's version decides both (see **Images** above). Name the version exactly: a range such as
`0.x` never matches a pre-release.

**Migrations under Flux.** With the defaults the server migrates at boot, and nothing about Flux
changes that. With `migrations.job.enabled` the migration is a `pre-install,pre-upgrade` Helm hook,
and Flux's helm-controller runs Helm hooks exactly as `helm upgrade` does: the Job runs and must
succeed, within `spec.timeout`, before the Deployment changes. `spec.install.disableHooks` and
`spec.upgrade.disableHooks` must stay `false` (their default): with either set the Job never runs,
and the new server starts against a schema it was not built for. A failed hook fails the
reconciliation and leaves the old server running; `kubectl -n beam logs job/beam-migrate` shows why,
and `flux reconcile helmrelease beam -n beam` retries after the fix. To stop the server for a
`beam-migration down` or `fresh`, set `replicaCount: 0` in the release's values, or
`flux suspend helmrelease beam -n beam` before scaling the Deployment by hand and
`flux resume helmrelease beam -n beam` afterwards, so reconciliation does not scale it straight
back.
