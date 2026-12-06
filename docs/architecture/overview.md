# Architecture Overview

Beam is a single self-hosted server (`beam-server`) fronted by a web client (`beam-web`). It reads a
read-only media library from the local filesystem, indexes it, enriches it with metadata from
external providers, authenticates users against an external OIDC identity provider, and serves both
a REST API and direct media byte streams. It persists all of its own state — catalog, sessions,
enrichment queue — in a single Postgres database. See `docs/requirements/product.md` for the
product-level framing this architecture serves.

The HTTP edge is Kynos, which replaced Salvo under
[ADR-0010](decisions/ADR-0010-openapi-3-2-kynos.md), whose Outcomes record each migration gate's
status. It is confined to `beam-server`.

## System context

```mermaid
C4Context
    Person(user, "End user", "Browses and plays media via beam-web")
    Person(admin, "Administrator", "Manages libraries, users, and enrichment via the admin area")
    System(beam, "beam-server", "Modular monolith: HTTP API, auth, indexing, streaming, enrichment")
    System_Ext(idp, "OIDC Identity Provider", "Dex (dev) / any OIDC-compliant IdP (prod)")
    System_Ext(tmdb, "TMDB API", "Movie/show metadata, posters, ratings (optional API key)")
    System_Ext(anilist, "AniList API", "Anime metadata (keyless)")
    System_Ext(tvdb, "TheTVDB API", "Series and movie metadata (asked only when an API key is set)")
    SystemDb_Ext(pg, "PostgreSQL", "Catalog, sessions, enrichment queue, admin logs")
    System_Ext(fs, "Media filesystem", "Read-only library root(s) mounted into the server")

    Rel(user, beam, "HTTPS (browser)")
    Rel(admin, beam, "HTTPS (browser, admin area)")
    Rel(beam, idp, "Authorization Code + PKCE, OIDC discovery")
    Rel(beam, tmdb, "Metadata search/lookup (background enrichment worker)")
    Rel(beam, anilist, "Metadata search/lookup (background enrichment worker)")
    Rel(beam, tvdb, "Metadata search/lookup (background enrichment worker)")
    Rel(beam, pg, "SQL (sea-orm)")
    Rel(beam, fs, "Read-only scan + byte-range reads")
```

Read direction matters: `beam-server` never writes to the media filesystem. It writes only to
Postgres and to its own data directory (`BEAM_DATA_DIR`; `/data` in the container image) — never
transcoded media, since none is ever produced (see `streaming.md`). This read-only boundary is a
deliberate security invariant — see `security.md`.

## Container view

There is exactly one deployable backend container: `beam-server`. It is a modular monolith —
internally decomposed into well-bounded library crates, but built and deployed as one binary and one
process, a deliberate scale-appropriate choice
([ADR-0001](decisions/ADR-0001-modular-monolith.md)).

```
┌─────────────────────────────────────────────────────────────────────────┐
│ beam-server (binary crate)                                                │
│                                                                           │
│  HTTP layer (Kynos): REST handlers, OpenAPI 3.2 derivation, SSE           │
│  routes, session/CSRF interceptors, OpenAPI docs UI (Scalar)              │
│                                                                           │
│  ┌────────────┐  ┌────────────┐  ┌────────────┐  ┌─────────────────┐    │
│  │ beam-auth  │  │ beam-index │  │ beam-domain│  │ beam-entity /    │    │
│  │ (lib)      │  │ (lib)      │  │ (lib)      │  │ beam-migration   │    │
│  │ OIDC/BFF,  │  │ scan,      │  │ domain     │  │ sea-orm models   │    │
│  │ sessions   │  │ classify,  │  │ types,     │  │ + schema         │    │
│  │            │  │ enrich     │  │ traits     │  │ migrations       │    │
│  └────────────┘  └────────────┘  └────────────┘  └─────────────────┘    │
└─────────────────────────────────────────────────────────────────────────┘
           │                                              │
           ▼                                              ▼
      PostgreSQL                                   Media filesystem (RO)
```

`beam-client-core` and `beam-android` are deliberately absent from that diagram: neither is linked
into the server binary or its container. They are built and shipped separately, and consume
`beam-server` only across the same public REST API a browser does.

All configuration is environment-driven via `BEAM_*` variables (see
`../operations/configuration.md`). On startup, `beam-server` applies pending database migrations
when `BEAM_AUTO_MIGRATE` is set (the default); operators who prefer manual control disable it and
run the `beam-migration` CLI instead.

## Components

Per-crate detail lives in [components.md](components.md); the one-paragraph map:

**beam-server** (binary crate)
The single deployable process. Owns the HTTP server (Kynos) and wires together the OpenAPI REST API,
session/auth interceptors, the admin SSE event stream, the byte-range streaming handlers, the OIDC
BFF endpoints, and the in-process indexing and enrichment background workers. Holds the top-level
dependency-injection wiring: it constructs concrete Postgres-backed repositories and hands them to
services as `Arc<dyn Trait>`, and is the only crate allowed to know about HTTP request/response
types — Kynos is a `beam-server` dependency and nothing else's. Does
**not** link `ffmpeg-next` — see [ADR-0004](decisions/ADR-0004-never-transcode.md).

**beam-domain**
Framework-agnostic core: catalog domain types (movie, show, episode, file, media stream; the user
and session types are `beam-auth`'s), repository and provider traits (`EnrichmentProvider`), the
shared `Clock` and `IdGenerator` seams, and pure domain logic. No dependency on Kynos or
`ffmpeg-next`, and it builds no SQL: `sea-orm` is a dependency only because the repository traits
return its `DbErr` -- that isolation is what makes the service layer testable without
infrastructure. Codecs are plain strings/enums, never FFI types.

**beam-entity**
sea-orm entity models mapping 1:1 to Postgres tables. Pure data-shape layer with no business logic,
consumed by the concrete repository implementations that satisfy `beam-domain`'s traits.

**beam-migration**
sea-orm-migration schema history, applied automatically at startup (gated by `BEAM_AUTO_MIGRATE`)
or manually via its CLI. See `data-model.md`.

**beam-auth** (library crate)
Implements the OIDC Authorization Code + PKCE flow (via the `openidconnect` crate), JIT user
provisioning keyed by `(issuer, subject)`, admin-role resolution from a configured ID-token claim
(`BEAM_OIDC_ADMIN_CLAIM`, issue #85), and the `SessionStore` trait with its Postgres-backed
implementation. Transport-independent: the HTTP adapter for the flow lives in `beam-server`
(`routes/auth.rs`), which is what let this crate drop its framework dependency entirely. See
[ADR-0003](decisions/ADR-0003-oidc-bff-auth.md) and
[ADR-0005](decisions/ADR-0005-sessions-in-postgres.md).

**beam-index** (library crate)
Owns library scanning, change detection (size/mtime/inode+ctime/XXH3 hash), classification of each file from its
path (the pure rules live in `beam-domain`'s `utils::media_path` and `utils::path_policy`), and the async metadata enrichment pipeline built on the `cameo` crate (TMDB + AniList) and its
own TheTVDB adapter. The only crate in the workspace that calls `ffmpeg-next`, and only in
background work, never to answer a request: reading technical stream metadata at index time,
decoding keyframes into scrub-preview (trickplay) sheets, and decoding episode audio for
skip-marker detection. See
[ADR-0006](decisions/ADR-0006-cameo-enrichment.md) and
[ADR-0007](decisions/ADR-0007-vendored-ffmpeg-local-dev.md).

**beam-web**
TypeScript/React single-page web client — the reference client of the domain API. Consumes the REST
API through a generated `openapi-fetch` client (see `api.md`), authenticates via the BFF session
cookie, and plays media with a client-side player (Vidstack) issuing HTTP Range requests directly
against `beam-server`.

**beam-client-core** (library crate)
The logic every native client would otherwise reimplement: the generated REST client, auth state,
TLS trust decisions, codec capability matching, source selection, up-next resolution, the progress
throttle and its retry queue, and cursor paging. Exposed to Kotlin and Swift over UniFFI. Depends
on none of `beam-domain`, `beam-index`, or `beam-server` — see
[ADR-0012](decisions/ADR-0012-native-client-rust-core.md). Not linked into `beam-server`; it is
built for the clients only.

**beam-android**
Kotlin/Compose client for Android phones and tablets, built on `beam-client-core`. Playback is
Media3. Its `core:ffi` module owns the generated bindings and loads the native library; the
server-facing calls sit behind Kotlin repository interfaces, while what the core decides locally
(cursor paging, retryability, the part timeline, the resolution label) is called directly.

**beam-apple**
SwiftUI client for iOS/iPadOS and macOS, built on `beam-client-core`. Playback runs through two
engines behind one seam: `AVPlayer` wherever AVFoundation can open the container, and a
sample-buffer engine over the core's own Matroska demuxer where it cannot — see
[ADR-0013](decisions/ADR-0013-apple-client-two-engines.md).

**beam-docs**
Astro/Starlight site publishing Beam's public landing page and its end-user and operator
documentation, deployed at <https://beam.justinchung.net> (distinct from this `docs/` tree, which
targets engineers working on the codebase itself — see [`components.md`](components.md) for the
division of responsibility).

## Deployment scale and non-goals

Beam targets a single self-hosted instance per household or small organization, typically on
home-lab-class hardware (NAS, mini-PC, small VM). Internal modularity (trait boundaries, in-memory
fakes, crate separation) is preserved so a future split into separate processes remains possible
without a rewrite — see [ADR-0001](decisions/ADR-0001-modular-monolith.md) for the full rationale.

- Distributed deployment: deferred. Kubernetes is supported through the Helm chart in
  `charts/beam`, but with the same single server process as Compose
  ([ADR-0018](decisions/ADR-0018-kubernetes-helm-chart.md)); more than one replica needs leader
  election for the in-process indexer first.
- Remaining native clients: Android TV [#65](https://github.com/justin13888/beam/issues/65) and
  tvOS (the remainder of [#66](https://github.com/justin13888/beam/issues/66)) are deferred under
  [#78](https://github.com/justin13888/beam/issues/78); both inherit `beam-client-core`. Neither
  platform has a web view to lift a session cookie from, and neither needs one any more: the server
  mints a session through the OAuth 2.0 device authorization grant wherever the IdP offers it
  (FR-111, [ADR-0017](decisions/ADR-0017-device-authorization-grant.md)). Android mobile
  [#67](https://github.com/justin13888/beam/issues/67) and Apple iOS/macOS
  [#66](https://github.com/justin13888/beam/issues/66) have shipped.
- Adaptive-bitrate streaming (HLS/DASH): rejected, not deferred — see
  [ADR-0014](decisions/ADR-0014-adaptive-streaming-rejected.md) and `streaming.md`.
