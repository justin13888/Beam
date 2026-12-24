# ADR-0018: Kubernetes through a single-replica Helm chart

## Status

Accepted. Settles [#76](https://github.com/justin13888/beam/issues/76). Builds on
[ADR-0001](ADR-0001-modular-monolith.md), whose modular monolith it deploys unchanged, and on
[ADR-0009](ADR-0009-release-engineering.md), whose release train now versions the chart.

## Context

Compose on one host was the only supported deployment, and #76 recorded Kubernetes as a long-term
aspiration with two prerequisites: published container images, and "a story for the migrate-on-boot
single-writer assumption". #72 shipped the images. The second prerequisite is the substance.

`beam-server` applies pending migrations at startup, and nothing coordinated two processes doing so
against one database. On Kubernetes two processes overlap routinely -- a rollout, a pod rescheduled
while its predecessor is still terminating, an operator running `beam-migration up` beside a live
pod -- and two migrators that both read an empty ledger both run the same DDL; the loser exits with a
duplicate-object error.

Migrations are not the only single-writer assumption. The background indexer and the enrichment
worker run in-process with no leader election, and the rate limiter's buckets and the admin event
stream live in memory. A second replica would double every scan and enrichment pass and split that
state, whatever the migrator did.

## Decision

**Migrations serialise on a Postgres advisory lock.** `up_all_or_nothing` -- the one path every
migrator takes (startup, the CLI, the `pg-integration` tier) -- takes
`pg_advisory_xact_lock(MIGRATION_LOCK_KEY)` inside its batch transaction before reading the ledger.
A second migrator waits, then reads what the first committed and finds nothing pending. The lock is
transaction-scoped, so a migrator that dies cannot leave it held. Nothing runs DDL before the lock:
sea-orm's ledger `CREATE TABLE IF NOT EXISTS` is not safe against a concurrent creator (the second
fails with a unique violation on `pg_type`), so the server's startup count of pending migrations is
read inside the locked batch (`beam_migration::apply_pending`), and `beam-migration status` reads the
ledger read-only instead of creating it. This is what makes migrate-on-boot safe on Kubernetes, and
it is covered by deterministic `pg-integration` tests that fail without it: two migrators racing,
and the server's exact startup sequence starting beside an in-flight `beam-migration up` on a fresh
database. Only `up` and `status` are safe beside a running server: `down`, `fresh`, `refresh` and
`reset` keep sea-orm's per-migration transactions and take no lock, so they are documented as
server-stopped operations (on Kubernetes, scale the Deployment to zero and pause GitOps self-heal).

**The chart runs at most one server replica, with the Recreate strategy.** Scaling out is
unsupported, not merely untested: Beam is one process by design, and each of these breaks with a
second one --

- *In-process rate limits.* The limiter's buckets live in the process's memory, so two replicas
  each grant the full budget and a client gets twice the limit by being load-balanced.
- *A per-process grant key.* The media-grant signing key is generated at startup and never leaves
  the process ([ADR-0022](ADR-0022-signed-media-grants.md)): a grant one replica signs is rejected
  by the other, so playback fails whenever a stream's requests land on a different pod.
- *The filesystem watcher, indexer and enrichment worker.* All run in-process with no leader
  election, so a second replica watches, scans and enriches every library again, racing the first
  on the same rows. The admin event stream is in memory too, so an admin sees only one replica's
  events.

`replicaCount` accepts 1 (the default) and 0 -- a stopped server, for the server-stopped migration
commands below, without pausing GitOps self-heal. The chart refuses anything above 1 at render time
with a message pointing here; the schema admits the larger integers only so that the refusal can
carry the reason rather than a bare bound. Recreate means the old pod is gone before the new one
starts, so two indexers never overlap and a `ReadWriteOnce` data volume is never wanted by two
pods. Horizontal scaling waits for leader election of the background work (after #181's scan
serialisation), a shared grant key, and shared rate-limit and event state; it is not a chart
setting.

**Postgres is external.** The chart takes `database.url` (stored in a Secret it creates) or
`database.existingSecret`, and refuses to render with neither. Running a database well is the job of
an operator such as CloudNativePG, not of an application chart.

**Libraries are read-only by construction.** Each entry in `libraries` is any Kubernetes volume
source, mounted at `/videos/<name>` with `readOnly: true`. Every source kind with a `readOnly` field
(`persistentVolumeClaim`, `nfs`, `csi`, `iscsi`, `rbd`, ...) is forced to `readOnly: true` as well --
which is also what keeps the kubelet from applying the pod's `fsGroup`, a recursive `chgrp`, to the
media. The schema admits only those kinds plus `hostPath` and `image`, which have no such field and
which the kubelet never chowns; empty or generated volumes (`emptyDir`, `ephemeral`, `gitRepo`,
`configMap`, ...) and in-tree kinds with no read-only guarantee are refused. A `hostPath` is pinned
to `type: Directory`: the default `""` skips the check, and the create types would have the kubelet
make an empty, root-owned library out of a mistyped path for Beam to index as empty. `image` sources
need a cluster with the `ImageVolume` feature (1.31+ behind the gate, on by default from 1.35).
`BEAM_VIDEO_DIR` and `BEAM_DATA_DIR` are fixed, not values, so no
override can move a library outside `/videos` or the state onto a library. This is FR-202's promise,
kept on Kubernetes the way `check:compose-invariants` keeps it on Compose.

**Media volume modes.** Three shapes cover the deployments the chart is written for, and they differ
in which Pod Security Standard the namespace can enforce:

| Mode | `volume` | Read-only by | Pod Security |
|---|---|---|---|
| PVC (recommended) | `persistentVolumeClaim: {claimName: ...}`, bound to any PV -- NFS, SMB/CSI, Ceph, a local PV | the chart forcing `readOnly: true` on the claim | restricted |
| NFS, inline | `nfs: {server: ..., path: ...}` | the chart forcing `readOnly: true` on the source | baseline (restricted admits no inline `nfs`) |
| hostPath | `hostPath: {path: ...}`, pinned to `type: Directory` | the `readOnly` mount; the source has no flag | privileged (baseline forbids `hostPath`) |

An NFS export can be had under the restricted profile by declaring it as an NFS
`PersistentVolume` with a claim, which the PVC mode then mounts; the inline form saves the two
objects at the cost of the profile. A `hostPath` is the single-node shape (k3s on the NAS itself);
it needs a namespace labelled `pod-security.kubernetes.io/enforce: privileged`, and
`mountPropagation: HostToContainer` (opt-in, `hostPath` only) for disks the host mounts after the
pod started. Network filesystems are polled rather than watched (`watch.pollIntervalSeconds`).
`check:chart-invariants` holds the server pod to the restricted profile everywhere except a library
volume of the kind the scenario chose.

**Probes follow what each can fix.** A startup probe on `/v1/health` allows five minutes for the
server's own database retry plus migrations. Readiness is `/v1/health`, which answers 503 while the
database is down, taking the pod out of the Service. Liveness is a TCP check: `/v1/health` there
would turn a database outage into a restart loop that fixes nothing.

**The server pod runs as the image's user, and media access is widened by group.** uid and gid
are the image's 1000, fixed: the image owns `/data` as 1000, and the read-only root filesystem and
`fsGroup: 1000` assume it. Library media must therefore be readable by uid 1000, gid 1000, a
supplemental group, or other. `server.podSecurityContext.supplementalGroups` (a list of gids; gid 0
refused) is the one knob -- an environment fact like a NAS `media` group, not a behaviour switch.
Exposing `runAsUser`/`runAsGroup` was rejected: a different uid could not write `/data` without a
`fsGroup` rewrite that the chart's `OnRootMismatch` policy and the image's ownership do not
promise. `check:chart-invariants` asserts the uid/gid and that the configured groups render.

**The server pod is hardened by default, to the restricted Pod Security Standard.** Non-root (the
image's uid 1000), read-only root filesystem with an `emptyDir` at `/tmp` for scratch, every
capability dropped, no privilege escalation, `RuntimeDefault` seccomp, and no service-account token
-- Beam never calls the Kubernetes API. The migration Job's pod is the same. With the defaults, both
pass a namespace enforcing `restricted`, and `check:chart-invariants` evaluates the profile over
every rendered pod. The optional web client's pod meets it too, with no exception: the `beam-web`
image runs Caddy as uid 1000 on port 8080 with every capability dropped, its `caddy` binary
stripped of the file capability the official image gives it, which a non-root exec under
`no_new_privs` would refuse (#538). Every credential -- the database URL, the OIDC client secret, the TMDB token, the
TheTVDB key and PIN, the telemetry URL -- can come from an `existingSecret` instead of a value, and
the chart creates no Secret when all of them do. Requests and limits are set for every container.
The server's termination grace period is
derived from `server.shutdownTimeoutSeconds` (`BEAM_SHUTDOWN_TIMEOUT_SECS`) plus a margin, so the
server's own drain always finishes before the kubelet's SIGKILL.

**The ingress exposes the API only.** `/v1` routes to the server and, when the web client is
enabled, `/` to it. `/metrics` and the `/openapi` docs are never routed; `metrics.enabled` annotates
the pod for an in-cluster scraper instead. With an ingress in front of a `ClusterIP` Service, the
rate limiter trusts `X-Forwarded-For` by default, since every peer is the ingress controller. A
`NodePort` or `LoadBalancer` Service lets clients reach the server directly -- `/metrics` and
`/openapi` included -- and forge that header, so there the default is not to trust it.

**Disruption budget and network policy are opt-in.** `podDisruptionBudget.enabled` renders
`maxUnavailable: 0` -- with one replica, the only budget that protects anything -- so a node drain
waits for an operator to move or stop the server rather than cutting streams off; a pod that is not
Ready never blocks a drain (`unhealthyPodEvictionPolicy: AlwaysAllow`). It is off by default because
a drain that waits on a human is a choice an operator makes for their cluster.
`networkPolicy.enabled` renders one policy per pod: the server takes its API port in, from
`networkPolicy.ingress.from` or any source, and sends only DNS, PostgreSQL
(`egress.database.to`/`port`) and HTTPS (`egress.httpsPorts` to `egress.httpsTo`), plus
`egress.extra`. NetworkPolicy has no hostname rules, so the OIDC issuer and the metadata providers
are reached through `httpsTo`, every address by default, for an operator to narrow to an egress
proxy. The migration Job gets DNS and PostgreSQL only; the web client gets its port in and nothing
out. Both are off by default because they only mean something on a CNI that enforces them and with
peers only the operator knows.

**The web client is opt-in, and the published image serves any host.** `beam-web` calls the API on
the origin its page was loaded from unless a build argument names another, and the ingress serves
both on one host, so `web.enabled` needs no image of the operator's own. (Amended by #563: the image
used to bake in `http://localhost:8000`, so `web.enabled` required one built for the deployment.)

**A private CA is one value, trusted beside the public ones.** `extraCA` names a Secret or ConfigMap
key, mounted read-only into the server, migration and backup pods. It is additive because one
process talks to both a private identity provider and public metadata providers, and it covers
PostgreSQL as well as HTTPS because a cluster with a private CA usually signs both with it. The
chart maps it onto the variables the libraries already read (`SSL_CERT_FILE` with `SSL_CERT_DIR`,
`PGSSLROOTCERT`) rather than onto a Beam setting, so there is no trust configuration of Beam's own to
keep right. `hostAliases` and the proxy variables cover the other two ways a cluster stands between
the pod and its identity provider. (#563)

**The chart is versioned with the product.** `charts/beam/Chart.yaml`'s `version` and `appVersion`
are release-please extra-files, and `image.tag` and `web.image.tag` default to `v<appVersion>`, so a
chart and its images move together. So are the documents that pin a version
(`docs/operations/deployment.md`, `ci/flux-values.yaml`, the user guide's Kubernetes page), and
`check:chart-invariants` holds every marked line to `version.txt`. (Amended by #563: until a release
was near, an empty tag was refused, because no `v<appVersion>` image existed (#447).)

**Three gates, over rendered output.** `helm:lint` (strict, schema included), `helm:template`
(kubeconform `-strict` against the oldest supported and a current Kubernetes), and
`check:chart-invariants`, which asserts the decisions above over what the chart renders for every
scenario in `charts/beam/ci/`. All three run in `mise run ci`, CI's `helm-chart` job, and the
pre-push hook.

## Consequences

- Kubernetes is a supported topology, with the same single-server shape as Compose. Nothing in
  `beam-server` changed except the migration lock, which Compose deployments get too.
- The advisory-lock key shares Postgres's one advisory-lock keyspace with anything else on that
  database. It is a documented constant and must never change: two releases that disagree on it
  would not exclude each other during an upgrade.
- An upgrade has a short outage while the old pod stops and the new one starts. That is the price of
  Recreate, and the same outage a Compose `up -d` has.
- A chart installed from a checkout between releases defaults to an image tag that may not exist yet;
  the operator sets `image.repository` and `image.tag` to an image they built.

Deferred, each a follow-up rather than part of this decision: Gateway API `HTTPRoute` alongside `Ingress`; a local kind + Skaffold
development loop (scope the issue's owner added; the user guide ships an example Argo CD
`Application` for the chart, but no dev-loop tooling); and multi-replica operation, which needs
leader election first.
