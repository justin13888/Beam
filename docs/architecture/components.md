# Components

One section per crate/app in the workspace: what it owns, how its modules are laid out, the
boundaries it must respect, and how it is tested. System-level context lives in
[overview.md](overview.md); schema detail in [data-model.md](data-model.md); decision rationale in
the [ADRs](decisions/).

This page describes deployed components. The HTTP edge is Kynos, which replaced Salvo under
[ADR-0010](decisions/ADR-0010-openapi-3-2-kynos.md), whose Outcomes record each migration gate's
status. It is a `beam-server` dependency and
no other crate's.

## Server (`beam-server`)

The single deployable backend binary
([ADR-0001](decisions/ADR-0001-modular-monolith.md)). It owns:

- The HTTP API (Kynos) under `/v1`, REST/OpenAPI-only
  ([ADR-0010](decisions/ADR-0010-openapi-3-2-kynos.md)): media browse/search/detail,
  per-title watched state, continue-watching with server-side next-up, admin-gated library CRUD,
  operational logs, and an SSE endpoint for scan/enrichment progress. `create_router` is walked once to dispatch and once to emit
  the OpenAPI 3.2 document, so the served surface and its description cannot disagree; a router that
  cannot describe itself fails at startup rather than at a listener.
- Auth wiring: owns the OIDC BFF endpoints (`routes/auth.rs`) over `beam-auth`'s
  transport-independent client, stores and claim logic; sessions are Postgres-backed via `beam-auth`
  ([ADR-0005](decisions/ADR-0005-sessions-in-postgres.md)).
- Streaming: direct-play byte-serving over HTTP Range requests with ETag support; no transcoding
  ([ADR-0004](decisions/ADR-0004-never-transcode.md)). `/media/{id}/sources` reports the real
  probed codecs for each file version.
- Process wiring: constructs concrete implementations, spawns `beam-index`'s background indexing
  and enrichment workers in-process via `beam_index::runtime`, and applies `beam-migration`
  migrations at startup (`BEAM_AUTO_MIGRATE`, default true).

Configuration is env-driven via `confique` (`config.rs`), all variables `BEAM_`-prefixed — see
[../operations/configuration.md](../operations/configuration.md). Startup validates configuration
hard (e.g. a cookie-Secure misconfiguration is a startup error) and logs redact secrets.

### Module layout

- `routes/` — the HTTP layer, one module per resource plus the middleware, rate limiter and error
  family; `routes/mod.rs` lists the modules and is the whole route table as one value. Thin: parse
  the request, call a service trait, render the response. Kynos `Request`/`Response`/extractor
  types never leak past this layer. State arrives through `Inject<T>` rather than a run-time lookup,
  so a missing dependency is a compile error.
  `api_error.rs` holds the one RFC 9457 error family every operation renders through;
  `session_auth.rs` holds the session cookie's two schemes, `__Host-beam_session` and the
  plain-HTTP `beam_session` (ADR-0023), behind `SessionAuth` and `AdminAuth`, which both
  enforces and documents authentication.
- `services/` — the request-side business logic (`services/mod.rs` lists the modules), behind
  traits where a test needs a second implementation, over `beam-domain`'s repository traits
  otherwise. `telemetry/` builds, encodes (OTLP/HTTP JSON) and
  schedules the opt-in anonymous library report
  ([ADR-0019](decisions/ADR-0019-telemetry-posture.md)); it is concrete, its two boundaries -- the
  library shape and the outbound request -- being traits already. `playback_telemetry.rs` counts
  clients' playback reports as daily aggregates and serves the admin report (issue #143); concrete
  too, over the `PlaybackTelemetryRepository`, file, stream and `Clock` seams.
- `state.rs` — dependency-injection wiring. `AppServices` holds `Arc<dyn Trait>` for every
  service; this is the only place that constructs concrete (Postgres-backed) implementations.
- `config.rs`, `logging.rs` — configuration and tracing/log setup.
- `models/` — REST-facing DTOs, mapped from `beam-domain` types; API-shape-focused, no FFmpeg
  types.

**Testing:** subcutaneous end-to-end slices — build the real Kynos router with `AppServices` wired
to in-memory fakes and drive it with `kynos::test::TestClient` (`*_tests.rs` beside each route),
which dispatches in process without binding a port; error paths (missing files, unsatisfiable Range
headers, non-admin sessions) are codified by configuring fakes to fail. Zero external
infrastructure.

## Indexer (`beam-index`)

Owns everything that turns files on disk into catalog rows: scanning, change detection, technical
metadata probing, filename parsing, movie/show classification, and metadata enrichment. A
library-only crate — `beam-server` calls it in-process (there is no separate indexer process or
RPC boundary); `runtime.rs` exposes `spawn_background_indexing` and `spawn_enrichment_worker`.

### Module layout

- `probe/` — ffmpeg-next-based technical metadata extraction (resolution, codecs, duration, HDR/
  color info), plus the two decoders: `trickplay.rs` decodes keyframes into scrub-preview sheets
  under `BEAM_DATA_DIR/trickplay`, and `markers.rs` decodes the opening and ending of an
  episode's audio for skip-marker fingerprints. This is the only place in the workspace that
  calls FFmpeg, and all of it runs as background work, never to answer a request
  ([ADR-0004](decisions/ADR-0004-never-transcode.md)). The
  `vendored-ffmpeg` Cargo feature statically compiles FFmpeg for local dev
  ([ADR-0007](decisions/ADR-0007-vendored-ffmpeg-local-dev.md)).
- `services/` — `index.rs` (scan loop: WalkDir traversal, mtime/size/hash change detection,
  XXH3 content-hash dedup, movie-vs-episode classification, find-or-create by the title's identity
  key — never its enriched display title — with a once-per-process backfill of keys for titles
  that predate them and re-derivation of keys older rules derived, which every reclassifying path
  waits on, and retirement of titles left with no file row at the end of a healthy scan
  ([data model](data-model.md#title-identity-and-lifetime)); soft-deleting files the walk or the
  watcher no longer finds and purging them after the grace period, through the pure
  `plan_missing` (the rules are FR-211's); relinking a row to its content's new path, through the
  pure `content_matches` and `plan_content_moves` on a scan and `choose_relink_candidate` on a
  watcher event (the pairing rules are FR-221's, the state they leave is in
  [`files`](data-model.md#files)); reconciling a directory event's subtree, reading only the rows
  beneath it; and a non-fatal admin warning when two renditions of the same movie/episode have
  runtimes that diverge past `DivergencePolicy`'s relative+absolute thresholds, a likely
  misnamed/mismatched file);
  `index_order.rs` (the order a scan indexes new and changed files in: the pure `BrowseOrder` hands
  them out in rounds from their paths and sizes, and the scan's `BrowseQueue` reads where viewers
  are again before each round, through `WatchStateRepository::files_of_shows_being_watched`; the
  rules are FR-223's);
  `index_hints.rs` (reads the NFOs beside a video, finds or creates a title by the provider id
  they pin, re-pins the titles an NFO describes when its content changed since it was last
  applied, and carries NFO records across a relink, `carry_nfos_on_relink`; the rules are FR-219's,
  the limits on reading a hostile NFO are in [security.md](security.md), and the state is
  [`applied_nfos`](data-model.md#applied_nfos)) and `index_sidecars.rs` (records the
  text subtitles beside indexed videos as `sidecar_subtitles`, from the scan's walk and from
  watcher events), both child modules of `index.rs` (FR-219, FR-220). Both run inside the
  library's lock: a scan re-pins and reconciles subtitles as a phase of its job, after every file
  has been settled, hashed, probed and relinked (FR-221), so a moved video's subtitles are those
  beside its new path; the watcher reconciles a relinked video's subtitle rows, and the subtitles
  and NFOs beneath a directory event; and a watcher event for an NFO or a subtitle is handed back
  `Deferred` while the library is held, like any other (FR-218);
  `watcher.rs`
  (`FsWatcher` trait, production `NotifyFsWatcher` — inotify on Linux, with a manual-mode
  `notify::PollWatcher` for roots `filesystem_probe.rs` (`statfs(2)`) classifies as a network
  filesystem and for libraries demoted after hitting the inotify watch limit, polled by the runtime
  on the injected `Clock`; neither backend follows symlinks, and the scan walk does not either —
  plus `InMemoryFsWatcher` for tests. The native backend is built through the narrow
  `NativeWatcherFactory` seam so "no native watcher" and "watch limit at registration" are
  testable. `runtime.rs` calls the watcher on the blocking pool; registers every watch before the
  startup scan starts, and holds the poller until that scan finishes, so the startup scan is the
  one scan a library polled from startup gets (the poller's first snapshot hides earlier changes)
  and the background indexer schedules no single-library scan alongside it; scans a library once when it starts being polled
  after startup; and on each maintenance cycle unwatches libraries that no longer exist and
  re-registers any the watcher no longer holds, asking the watcher rather than remembering what it
  registered — the backstop to `LibraryWatches`, the `LibraryWatchHook` through which
  `beam-server`'s library service registers a library as soon as it is created (on a task of its
  own, so the request does not wait on the walk, and then runs the library's first scan) and
  unwatches it as soon as it is deleted (FR-213); the watcher keeps one registration per root, so a
  library re-created at a deleted one's root owns its events; `watch_status.rs` records each library's watch mode for the
  admin status); `scan.rs` (`ScanCoordinator`: one lock per library that every scan — startup,
  periodic, newly polled, a new library's first, administrator's — and every watcher reconcile takes, the latest
  `ScanJob` per library in memory, and a catalog gate the identity-key passes hold exclusively while
  every scan and reconcile holds it shared; a scan is `begin_scan` then `run_scan`, so the server
  answers before it runs; a reconcile never waits, but is handed back `Deferred` and retried by
  `runtime.rs` on the injected `Clock`; deleting a library retires it, so no scan or reconcile starts
  on it again, and fails its queued scan as cancelled at once — the retirement is a guard the library
  service commits only once the delete succeeds, so a failed delete gives the library back; a file is hashed only once it has gone
  `BEAM_SCAN_SETTLE_SECS` without a write; issue #181); `enrichment/` (queue-driven async worker with retry/backoff and
  candidate matching/scoring, honouring field locks and announcing each outcome; `control.rs` is
  the administrator's control of it -- the list by status, candidates, fix-match as an
  administrator's pin, locks and refreshes, issue #185); `media_info.rs`, `hash.rs`, `admin_log.rs`,
  `notification.rs` (the latter two back the admin log and SSE progress events). The clock and id
  seams are `beam-domain`'s (`beam_domain::services::Clock`, `IdGenerator`), not this crate's.
- `disc.rs` — reads a DVD or Blu-ray folder rip for its main title (FR-222, issue #234): the
  title set whose `VTS_nn_0.IFO` lasts longest, else the largest, and the longest `*.mpls` playlist
  whose clips are all present, else the largest clip, listing only `VIDEO_TS/` or a Blu-ray's
  `PLAYLIST/` and `STREAM/`. `read_source` joins the discs of a set of one film (`Disc 1`, `Disc 2`)
  into one run of parts in disc order. The walk reads a `VIDEO_TS/` or `BDMV/` folder whole through
  it rather than descending it, classification numbers a source's files as parts from it, every
  scan or reconcile that reads a disc re-derives the parts of its source and of every other disc of
  its set, and a watcher event anywhere in a disc reconciles the disc whole. Read-only, with no link
  followed: listed with `walkdir`, stat'ed with `StatCursor`, and read through
  `library_file`'s no-follow opener. Tested over `TempDir` discs of minimal IFOs and playlists
  (`disc_fixtures.rs`), with properties that the parsers stay in bounds on pointers near and past
  the end of their bytes.
- `providers/cameo.rs` — the `cameo`-backed `EnrichmentProvider` implementation hitting TMDB and
  AniList ([ADR-0006](decisions/ADR-0006-cameo-enrichment.md)); `providers/tvdb.rs` is TheTVDB's,
  and `providers/composite.rs` combines them behind the one `EnrichmentProvider` the worker
  holds. `providers/artwork.rs` and
  `providers/telemetry.rs` are the `reqwest` adapters for artwork fetching and for delivering the
  library report, each with its outbound request built by a pure, tested function.
- `repositories/` — the SeaORM-backed implementations of the `beam-domain` repository traits;
  `repositories/mod.rs` lists them.

**Testing:** FFmpeg is confined to `probe/`; every other module is tested with synthetic
metadata/filenames, `InMemory*` repositories, and `InMemoryFsWatcher::emit` — no real video files,
filesystem watches, or database.

## Auth (`beam-auth`)

Library crate owning authentication: the OIDC Authorization Code + PKCE flow (BFF pattern — see
[ADR-0003](decisions/ADR-0003-oidc-bff-auth.md) and [security.md](security.md)), the
Postgres-backed session store, the single-use pending-auth store for in-flight logins, and the
admin check, which reads the verified ID token's configured claim (`admin_claim.rs`) -- there is
no server-side allowlist. Users are provisioned JIT from the IdP on first login; there is no self-service
registration.

Feature-gated so consumers pull only what they need: `utils` (stores, models, repository traits),
`oidc` (real discovery/token exchange via `openidconnect` + `reqwest`, and the default), and
`test-utils` (`FakeOidcClient` and fakes, no HTTP client). There is no `server` feature: the HTTP
adapter for the flow moved to `beam-server/src/routes/auth.rs` with the Kynos migration, because
ADR-0010 requires the framework to stay in `beam-server`. What is left here is
transport-independent by construction — the crate has no web-framework dependency to gate. Layout
is `src/utils/` (`oidc.rs`, `oidc_config.rs`, `session_store.rs`, `pending_auth_store.rs`,
`admin_claim.rs`, `models.rs`, `repository.rs`).

**Testing:** the flow's own logic is tested here against `FakeOidcClient` and in-memory stores; the
full login/callback/logout round-trip is driven through the HTTP adapter in `beam-server` — no real
IdP, network, or database either way.

## Domain (`beam-domain`)

The framework-agnostic core: domain models, repository and provider traits, and pure utility
helpers. It never depends on a web framework (Kynos included), never builds SeaORM queries (trait
signatures only — query-building lives in `beam-index`/`beam-auth`), and never links FFmpeg or leaks
FFI types.
This crate is what lets services be tested purely against in-memory fakes.

### Module layout

- `models/` — plain domain structs (`models/mod.rs` lists them) with
  `#[cfg(feature = "entity")] impl From<beam_entity::X::Model>` conversions — the `entity` feature
  is optional so the crate compiles and tests without `beam-entity`. `sea-orm` itself is a
  non-optional dependency: the repository traits return its `DbErr`, and a few model conversions
  fail with it.
- `repositories/` — one trait per aggregate (`repositories/mod.rs` lists them), each with an
  `InMemory*` fake and a shared behavioural contract (`contract/`) the fake and the SQL
  implementation both bind; some also carry, behind `test-utils`, a `mockall` mock for strict
  contract tests.
- `services/` — the injected seams every crate shares: `Clock` (`RealClock`, `TestClock`) and
  `IdGenerator` (`UuidGenerator`, `SequentialIdGenerator`).
- `providers/` — `EnrichmentProvider`: search/get movie and show metadata by external ID, resolve
  image URLs. Ships `InMemoryEnrichmentProvider` (test-utils) and `NoopEnrichmentProvider` (a
  production-safe "not found" default). Concrete provider SDKs live in `beam-index`, never here.
- `utils/` — pure helpers: `hash.rs` (XXH3), `file.rs` (`FileType`), `identity.rs` (title identity
  keys), `filename.rs` (scene-filename title/year/episode/edition/part parsing of one stem),
  `media_path.rs` (`infer_media`: what a path relative to a library root is, folders included --
  season folders, absolute numbering -- versioned by `CLASSIFIER_VERSION`), `nfo.rs` (Kodi NFO
  parsing), `classification.rs` (`classify`: path inference refined by an NFO and container tags,
  keys always the path's), `sidecar.rs` (which video a subtitle file belongs to, and its language
  and flags), and `path_policy.rs`
  (`PathPolicy`: which paths are media, sidecars, a disc structure's candidate stream files,
  excluded or ignored, including the `BEAM_SCAN_IGNORE` globs; `disc_root` names the `VIDEO_TS/` or
  `BDMV/` folder a path is in). The scan and the watcher both decide through these (FR-204, FR-216,
  FR-222).

**Testing:** every trait is usable without a database or network; all fakes are gated
`#[cfg(any(test, feature = "test-utils"))]` so release builds never include test-only code.

## Persistence (`beam-entity` + `beam-migration`)

`beam-migration` is the source of truth for the database schema: every `sea-orm-migration`
migration in chronological order, defining the ENUM types, tables, indexes, and constraints that
exist in Postgres. `beam-entity` is a mirror — one SeaORM `DeriveEntityModel` struct per table,
updated to match the latest migration state. **`beam-entity` never drives schema changes; it
follows them.** Neither crate contains business logic; only repository implementations (in
`beam-index` and `beam-auth`) query through `beam-entity`. Column-level detail lives in
[data-model.md](data-model.md).

Conventions:

- Migrations: one file per change, named `m<YYYYMMDD>_<NNNNNN>_<description>.rs`, registered in
  order in `Migrator::migrations()`. Additive and ordered — never edit a landed migration. Every
  `up()` has a reversing `down()`, including custom Postgres ENUM types. Identifiers are
  `#[derive(DeriveIden)]` enums local to each migration file. `main.rs` is the standard
  `sea-orm-migration` CLI (`beam-migration up`/`down`/`status`, over `AllOrNothing<Migrator>`); in normal operation `beam-server`
  auto-applies migrations at startup. Both apply a pending batch through
  `beam_migration::up_all_or_nothing`, which runs it in one transaction so a failing migration
  commits none of the batch.
- Entities: one file per table, a `Model` with `DeriveEntityModel`, a `Relation` enum, and an
  `ActiveModelBehavior` impl; `src/lib.rs` re-exports each `Entity` under a short name. UUID
  primary keys are application-generated (a migration's own data backfill aside): most repositories call
  `Uuid::new_v4()` as they insert, and the paths whose ids a test asserts take an injected
  `beam_domain::services::IdGenerator` instead (the enrichment repository's rows, the indexer's
  scan jobs, the notification service's events). Postgres
  ENUM columns map to `DeriveActiveEnum` Rust enums. `beam-domain` converts from `beam-entity`
  models, never the reverse — `beam-entity` has no dependency on `beam-domain`.

**Testing:** these crates are pure data-shape/DDL layers; behavior is verified through the
repository implementations and the in-memory fakes that stand in for them.

## Web client (`beam-web`)

The reference client: a Vite + React 19 + TanStack Router single-page app styled with Tailwind 4
and shadcn/ui, talking exclusively to `beam-server`'s REST API. The typed client is generated from
the server's OpenAPI document via `openapi-typescript` into `src/api.gen.ts` and wrapped by
`openapi-fetch` in `src/lib/apiClient.ts`; TanStack Query handles caching/loading state. `mise run
codegen:openapi` exports `beam-web/openapi.json` from the Rust types, and CI and the Containerfile
regenerate the typed client from it (`mise run codegen:openapi:web` does only that step, from the
committed document). Every `/v1` list is read as the `{ items, page_info }` connection the server
sends. Titles and history grow by a page at a time (`components/ListStatus.tsx`), keeping what they
loaded when a page fails; the admin tables step through theirs, and keep the cursor each visited
page was fetched after (`src/lib/cursorPages.ts`), since those lists take only `first` and `after`.

- **Routes** (`src/routes/`, file-based via `createFileRoute`): `index.tsx` (home:
  continue watching, recently added, top rated, libraries), `history.tsx`, `libraries.index.tsx` / `libraries.$id.tsx` (browsing for everyone; adding,
  scanning and deleting a library, and every mention of it, for administrators alone),
  `media.$id.tsx` (detail, watched marks, one season's episodes at a time, player), `explore.tsx`
  (search), `admin.tsx` (the shell of the admin
  tabs, each a component in `components/admin/`: users, status, metadata correction, playback
  telemetry, the library report preview, logs), `profile.tsx`, `login.tsx` (a sign-in button that
  redirects to the server's OIDC start endpoint). Every page but `/login` has `requireSignIn`
  (`lib/routeGuards.ts`) as its guard and names the browser tab with `hooks/usePageTitle.ts`.
- **Admin events:** `hooks/useAdminEventStream.ts` holds the SSE stream open, reopens it with a
  growing wait where the browser gives up (any answer but a `200`), and has its reader re-read state
  whenever it opens, since the server replays nothing. The browser hides which answer it was, so a
  refused stream asks `GET /v1/me`, whose 401 ends the session like any other. Three things read it: the event feed over
  `GET /v1/admin/events`, the metadata tab, and `components/admin/libraryScans.ts`, which keeps each
  library's latest scan job current from `scan_progress` events. The kept events never include a
  scan's reports, so the feed reads the job of a scan it last saw running when the stream opens or
  the scan reports nothing for a minute, and drops its row once the scan is over. A library's own
  `last_scan_started_at` never says it is being scanned: a failed scan leaves it newer than the
  finish just as a running one does.
- **Auth:** `hooks/auth.tsx` is a thin context that calls `GET /v1/me` on mount and relies
  entirely on the httpOnly session cookie — client-side JS never reads, stores, or sends any
  token. `localStorage` holds only the signed-in user's id, by which open tabs hear of each other's
  sign-ins and sign-outs. `lib/apiClient.ts` reports every 401 there, which ends the session in the
  app at once.
- **One viewer at a time:** `components/App.tsx` mounts no page until `GET /v1/me` has answered, and
  shows a server that cannot answer as unreachable rather than as signed out. When the viewer
  changes it unmounts every page, clears the query cache, and gives the next one a new router over
  the same browser history, whose guards send a signed-out visitor to `/login?redirect=…` and back.
- **Themes:** `styles.css` declares one set of colour tokens for light and dark, and components use
  nothing else; `theme.test.ts` holds both sets to WCAG AA and rejects a palette colour in a
  component. `lib/theme.ts` applies the choice made in the navigation drawer, or the device's. The
  published image's CSP allows no inline script, so the device's theme is applied by a media query
  until the app has started.
- **Player:** built on Vidstack (`components/VideoPlayer.tsx`) with a source-quality picker across
  a title's file versions, resume-from-position, and periodic progress beacons
  (`usePlaybackBeacon`). Transport is plain HTTP Range requests against the streaming route — no
  manifests, since the server never transcodes
  ([ADR-0004](decisions/ADR-0004-never-transcode.md)); artwork loads from Beam's own
  `/v1/artwork` route, never from a provider CDN
  ([ADR-0015](decisions/ADR-0015-artwork-served-by-beam.md)), which is why an `<img src>` is
  resolved against the API origin rather than the app's.
- **Tooling:** Biome (repo-root `biome.json`) is the sole lint/format tool.

**Testing:** vitest + MSW (`src/test/`) + Testing Library in jsdom — the REST boundary is mocked,
so the suite runs with zero backend, mirroring the Rust side's zero-infrastructure rule.

## Client core (`beam-client-core`)

The logic every native client would otherwise reimplement, owned once in Rust and exposed to
Kotlin and Swift over UniFFI 0.33 —
[ADR-0012](decisions/ADR-0012-native-client-rust-core.md). It deliberately depends on none of
`beam-domain`, `beam-index`, or `beam-server`: `beam-domain` takes a non-optional `sea-orm`
dependency and would drag a Postgres driver into an Android `.so`, and `beam-index` links FFmpeg,
which does not cross-compile to Android.

- **Generated REST client** (`api/openapi.json` → `$OUT_DIR` via the `spargen` build dependency in `build.rs`):
  every operation in the document, never hand-written. spargen reads OpenAPI 3.2 natively, so this
  side of the contract needed no work when the server moved to Kynos. The document is exported from
  `beam-server`'s own declarations by `mise run codegen:openapi` (which writes both copies) or
  `codegen:openapi:core` (which writes this one); `codegen:openapi:check` diffs both, so the native
  client's contract cannot drift from the server's.
- **`capability.rs`** — the reason a native client exists. Matches each source against a
  `DeviceProfile` built from `MediaCodecList`, and returns a per-source verdict (hardware,
  software, or unplayable with a reason) plus a ranking. Unplayable sources are returned with
  their reason rather than hidden, because under direct play
  ([ADR-0004](decisions/ADR-0004-never-transcode.md)) that is a permanent property the viewer may
  need to act on.
- **`tls.rs`** — builds every connection on rustls's `aws-lc-rs` provider, which offers the
  post-quantum hybrid `X25519MLKEM768` first and P-384 beside it, and meets a server that has only
  `X25519` or P-256 one round trip later
  ([what it covers](security.md#transport-trust-on-the-native-clients)), and implements
  trust-on-first-use. The public
  trust store is consulted first and its acceptance is final; only on failure is a user-accepted
  certificate considered, and only when the whole-certificate SHA-256 matches, the SANs cover the
  host, and it has not expired.
- **`transport.rs`** — attaches the `__Host-beam_session` cookie below the generated code, as a spargen
  middleware, and notices a mid-session 401 in one place rather than at every call site.
- **`progress/`, `paging.rs`, `session.rs`, `servers.rs`, `catalog/`** — the 15-second
  progress throttle with a durable retry queue, Relay cursor state, the auth state machine, the
  multi-server registry, and the mapping from generated wire types to the vocabulary a UI renders
  (`catalog/{media,library,watching,admin}.rs`, one file per API resource).
  Which episode plays next is the server's `next_episode_id`, not worked out in the core, and a
  continue-watching or history row is drawn from its own display fields with no lookup per row.
  `CursorPager` is exported as an object, so a platform pages a list through it rather than
  keeping its own cursor loop.
- **`timeline.rs`, `resolution.rs`** — the arithmetic that carries a position across the parts
  of a multi-part source, and the one rule that names a resolution (keyed on width, so a 1920x804
  scope rip is `1080p`). The constants a platform needs to agree with the core -- the progress
  interval, the telemetry batch size, the session cookie name -- and `BeamError.is_retryable` are
  exported alongside them, so no client restates them.
- **`download/`** — what an offline download is, for every client: the plan (every part of the
  title's source and each subtitle file beside one, from the server's download route), the record
  with its display fields and a local artwork path, the six states, and progress, which is `None`
  until a total is known. Records are kept per server through `KeyValueStore`, so they render
  offline and signed out; the platform transfers what the plan names and reports each item back.
  The same record is what plays offline: when a title's sources cannot be listed,
  `playback_plan` answers every part of the download holding the file, in order, with its
  subtitle files, and `downloaded_playback_plan` answers that with no session and no server.

- **`ffi/`** — the UniFFI surface, a façade over the modules above. `BeamClient` lives in
  `ffi/mod.rs` with the server registry, sign-in and the shared request plumbing; each resource
  has its own exported `impl` block in `ffi/{playback,catalog,progress,telemetry,download,admin}.rs`. The
  failures every request can have are documented once, on `BeamClient`.

**Testing:** all pure or against an `InMemoryKeyValueStore`. Certificates in the TLS
tests are generated with `rcgen` rather than hand-built, so they cannot disagree with reality.

## Android client (`beam-android`)

A Compose app for phone and tablet, on top of `beam-client-core`. Multi-module with convention
plugins in `build-logic/`: `core/{model,ffi,designsystem,ui,media,testing}` and
`feature/{auth,home,libraries,explore,detail,player,downloads,history,settings,admin}`.

- **`core:ffi`** owns the generated UniFFI Kotlin and loads the `.so`. The server-facing calls
  sit behind Kotlin repository interfaces, so a screen's tests swap the network for a fake; what
  the core decides locally -- cursor paging, whether an error is retryable, the part timeline, the
  resolution label -- is called directly, and the JVM tests run it against the host build of the
  core (`beam.android.nativecore`), never a Kotlin copy of it.
- **Navigation** is Navigation 3: the back stack is ordinary observable state, so the tabs, the
  detail pages and the player share one history. Destinations are typed keys carrying their own
  arguments, so a navigation call cannot lose or misspell one. On an expanded window Material 3
  adaptive's `ListDetailSceneStrategy` lays a library beside the libraries list, and watch history
  or the administrative area beside settings, from that same back stack (`Destination.detailOf`
  says which destination is the detail of which tab), so a fold or resize re-lays the history
  rather than losing a pane. The catalog grid counts its columns by the width class of the room it
  is given, and the player splits around the fold in the tabletop posture.
- **`core:media`** owns Media3. Playback and the API client are handed the same credential and
  trust decision by the core, because a mismatch surfaces as apparently corrupt media rather than
  as an auth error. Downloads go through Media3's `DownloadManager` so their bytes land in a cache
  ExoPlayer reads directly; the records the downloads screen renders are the core's
  (`download/`), and Media3 only transfers the items each record's plan names. The
  player's upstream is a read-only `CacheDataSource` over that cache,
  so a cached span is read from disk and streaming writes nothing to it. Each part of the core's
  playback plan that has a completed download plays from the URL its download was fetched from,
  the key its bytes are cached under. Where the core cannot plan at all -- signed out, or the
  session expired -- a completed download plays from the core's plan of its record, every part
  with the subtitle files that were downloaded; while one of its parts is missing, the file asked
  for plays alone. A subtitle file the player cannot draw is listed as unsupported.
- **Auth** opens the system browser in a Custom Tab on a phone, where passkeys work, and is opened
  again by `net.justinchung.beam://sign-in` with a code the core exchanges for the session
  ([ADR-0024](decisions/ADR-0024-system-browser-sign-in.md)). A server trusted by its certificate's
  fingerprint, a server too old for that, or a device with no browser that supports Custom Tabs uses an in-app
  WebView instead, and the app lifts the session cookie out of it. Every way offers a secondary **Sign in with a code** that runs the device authorization grant — the
  screen shows the user code and the verification address while the core polls. Where there is no
  usable browser (`FEATURE_LEANBACK`, or no WebView installed) the device grant is the default, and
  the WebView the fallback when the server answers `501` because the IdP does not offer the grant.
  A poll that fails retryably (a retryable server error, a rate limit, a transport error) is
  retried at the current interval, or after `Retry-After`; only a refusal, an expiry or an
  invalid flow ends it. See NFR-605 and
  [ADR-0017](decisions/ADR-0017-device-authorization-grant.md).
- **`core:designsystem`** is the only place a colour or a text size is defined: the Material 3
  colour schemes and type scale, and the few tokens with no Material role (`BeamVideoColors`,
  `BeamTextStyles`, `BeamSizes`, `BeamAlpha`), plus the loading, empty and error state views every
  screen uses. Beam's own lint (`beam-android/lint`) fails the build on a `Color(...)`, a named
  `Color.*` constant or a literal `.sp` anywhere else, beside its rule against hard-coded text.
- **On a television** (`FEATURE_LEANBACK`, read once by `BeamTheme` into `LocalIsTelevision`) the
  same app, screens and view models are driven by a remote's arrows and centre button. The tabs are
  a rail on the left, content stays inside the overscan margin, a library or a settings page opens
  over its list rather than beside it, and the focused control wears Material 3's focus ring.
  `core:ui`'s `RemoteFocus.kt` decides where the remote starts on each screen: on the first thing
  worth pressing once that has loaded, unless the viewer has already moved. A text field opens the
  keyboard for the centre button only (`RemoteTextInput`). In the player `PlayerRemote.kt` maps the
  keys, media keys included, and leaving the app pauses, so there is no picture-in-picture.
  Downloads, administration and the colour setting are not offered there.

  The launcher entry that makes a television list the app is in `app/src/debug` alone, so no
  release build has it until the app has been tried on a real television
  ([#65](https://github.com/justin13888/beam/issues/65)). `TelevisionReleaseTest` holds that.

**Testing:** JVM tests plus Roborazzi screenshot references, run under Robolectric. No emulator
runs in CI.

## Apple client (`beam-apple`)

SwiftUI apps for iOS/iPadOS and macOS on top of `beam-client-core`, generated into an Xcode project
by XcodeGen from a committed `project.yml` -- [ADR-0013](decisions/ADR-0013-apple-client-two-engines.md).
One SwiftPM package, `BeamKit`, holds everything: `BeamCoreBindings` (the generated UniFFI Swift,
alone in its own target so it can build in Swift 5 language mode), `BeamFFI`, `BeamModel`,
`BeamCore`, `BeamDesignSystem`, `BeamUI`, `BeamPlayback`, `BeamTesting`, ten `Features/*` targets
and `BeamAppShell`.

- **`BeamFFI`** is the only target that constructs a `BeamClient`. It implements the core's
  `KeyValueStore` over the Keychain and its `PlatformTls` over `SecTrust`, so an authority installed on
  the device is trusted as Safari trusts it (it offers no client certificate yet). It flattens
  `BeamError` into the four questions a screen asks, and builds the `DeviceProfile`. That last file is the consequential one: `supportedContainers` is
  AVFoundation's set **union the core's own `probeContainers()`**, which is the single line that
  makes the Matroska engine visible to source selection.
- **Two playback engines**, behind one `PlaybackEngine` protocol. `AVPlayerEngine` wherever
  AVFoundation can open the container -- it brings PiP, AirPlay and the system transport, and takes
  the session cookie through `AVURLAssetHTTPCookiesKey` and the trust decision through
  `AVAssetResourceLoaderDelegate`. `SampleBufferEngine` for Matroska and WebM, which AVFoundation
  cannot open at all: the core demuxes, Swift builds `CMSampleBuffer`s, and VideoToolbox decodes in
  hardware. `EngineSelector` is the one place the choice is made. `PlaybackActivity` gives both the
  same account of what they are doing: the first frame shown, and a stall told apart from the waits
  that a start, a resume or a seek causes.
- **The core decides, the app carries out.** `PlayerModel` plays the core's plan: a film in parts is
  one timeline over several files, the subtitle files beside the media are drawn over the picture,
  and progress is reported against the file playing, at the core's interval. `RebufferMonitor` judges
  when stalling is sustained, and the core picks the smaller file to switch to. Where Play starts is
  the core's `startPositionSecs`. `CertificateTrustEvaluator` keeps only what needs the platform:
  the host the exception is pinned to, asking the system first, and the credential.
- **What outlives a screen** belongs to `BeamAppShell`. `AppModel` follows the core's observer, so a
  session that expires or is revoked returns the viewer to sign-in, and to where they were once they
  are back. `ProgressFlusher` drains progress for every signed-in server, waiting as long as the core
  asks between drains.
- **Playback telemetry** goes through the core, which sends nothing unless the operator has turned it
  on. The app names its client kind at start-up, and `TelemetryRecorder` counts starts, failures,
  stalls and source switches. The admin screen shows an operator the totals.
- **Liquid Glass** is applied as a system: related controls share a `GlassEffectContainer` so they
  merge and separate in motion, artwork sits under glass rather than being tinted by it, and colours
  are expressed against the system palette so the material keeps adapting.
- **Auth** opens the system browser through `ASWebAuthenticationSession`, where passkeys work, and
  hands the link it comes back with to the core, which exchanges its code for the session
  ([ADR-0024](decisions/ADR-0024-system-browser-sign-in.md)). A server trusted by its certificate's
  fingerprint, or too old for that, uses a `WKWebView` instead: it accepts the certificate the viewer
  accepted, by the core's rule, and the app lifts the session cookie out of it. The server's device authorization
  grant ([ADR-0017](decisions/ADR-0017-device-authorization-grant.md)) is offered beside both: the
  core runs the polling loop, and `DeviceCodeView` needs neither a browser nor a web view, so a
  future tvOS client can use it as it is. The cookie's domain is checked against the server's host,
  so a cookie set by an identity provider in the redirect chain is never mistaken for the server's.
- **Removing a server**, from the sign-in screen or from Settings, forgets its session and its accepted
  certificates in the core and deletes its downloads.
- **Downloads** are the core's records (`download/`), transferred by one background `URLSession` that
  carries on while the app is suspended. `DownloadCoordinator` fetches each part and subtitle file a
  record's plan names and reports what became of it. At launch it takes up the transfers still running.
  A pause or a failure leaves its resume data on disk beside the file, and resuming continues from
  that, or makes a new request with the server's current session where it cannot. `BeamAppDelegate`
  owns the coordinator and passes on the events iOS wakes the app for. A download plays offline from
  the core's plan of its record, every part in order. Downloaded SubRip and WebVTT files are drawn
  from disk, and styled ones, which the player cannot draw, are listed as unsupported.

**Testing:** hermetic tests under swift-testing, run on macOS and the iOS simulator, plus
light-mode snapshot references on one pinned simulator. tvOS is not shipped: `aarch64-apple-tvos` is
a Tier 3 Rust target. Sign-in is no longer what blocks it -- tvOS has no web view to lift a cookie
from, but the server's device authorization grant
([ADR-0017](decisions/ADR-0017-device-authorization-grant.md)) is what a tvOS client would sign in
with.

## Docs site (`beam-docs`)

The user- and operator-facing documentation **site**: a marketing landing page plus end-user and
operator guides, built with Astro + Starlight and deployed to Cloudflare Pages via `wrangler` at
<https://beam.justinchung.net>. It is deliberately separate from the root `docs/` tree, which is
the engineering source of truth for contributors and agents; `beam-docs` is polished public-facing
content and must not substitute for keeping root `docs/` accurate.

The division is by *kind of fact*, not by topic. **Task knowledge** — how a person installs Beam,
adds a library, signs in, plays or downloads something, or interprets an error — is written out in
full on the site and has no counterpart in this tree. **Contract facts** — environment variable
names, defaults and semantics, the data model, the API surface, requirement numbers, ADR rationale
— have their single source of truth here, and the site links to them rather than restating them.
The one deliberate exception is the short list of variables an operator cannot boot without, which
the install guide names inline (names and purpose only, never defaults) beneath a link to
[`operations/configuration.md`](../operations/configuration.md).

The site serves a custom Astro landing page at `/` (`src/pages/index.astro`, outside the Starlight
collection) and Starlight docs for every other route, grouped as Start here / Using Beam / Running
Beam / Reference / Help — the middle two map to the two personas in
[`../requirements/product.md`](../requirements/product.md). The error reference
(`reference/errors`) is the only page coupled to server behavior: it carries one section per
problem `type` the server can emit, and each `type` URI is a fragment addressing that section.
**A change to any error enum is not complete until both [`api.md`](api.md)'s error bullet and that
page are updated** — and `routes/taxonomy_tests.rs` now fails the build when the page and the
`#[problem(type = ...)]` attributes describe different sets, so this is a check rather than a
convention. The four enums this paragraph used to name were replaced by a per-operation family in
the Kynos migration; the test is what stops that list going stale again.

Content lives under `src/content/docs/` (Starlight collection schema in `src/content.config.ts`,
stock `docsSchema()` with no extension); the sidebar is declared explicitly in `astro.config.mjs`
rather than autogenerated, so the whole information architecture is reviewable in one place.
Tailwind styles only the pages under `src/pages/`, reaching them through
`src/layouts/LandingLayout.astro` — the single module that imports `src/styles/landing.css`. That
import site *is* the isolation mechanism: Astro does not link a stylesheet into pages that never
import it, so Tailwind's Preflight cannot reach Starlight's theme and no
`@astrojs/starlight-tailwind` shim is needed.

Biome lints and formats the site's `.ts` files, but deliberately **not** its `.astro` files: Biome
parses only an `.astro` file's frontmatter script, so it reports every component import and prop as
unused and offers to remove the imports — which the `--write` pre-commit hook would act on. Still
true as of 2.5.11: adding `beam-docs/src/**/*.astro` to `biome.json` reports `noUnusedImports`
against the `Seo`, `SiteHeader` and `SiteFooter` imports, all marked fixable. Re-test by adding
that glob and running `mise run ts:check`; the exclusion can go when that comes back clean.
`astro check` (`bun run typecheck`) validates content; there is no separate test suite, and
`mise run docs:build` is the only gate that meaningfully exercises the site. On a
published release, `release-build.yml` builds the site from the tag, uploads `dist` to the Pages
project's production branch (`dist/client` when it repairs a release whose tag still builds with the
Cloudflare adapter), and then checks the live privacy page with
`mise run docs:check-live`; [ADR-0009](decisions/ADR-0009-release-engineering.md) has the detail,
including what happens without the Cloudflare secrets. Both the deploy job and CI's docs build check
out full git history because Starlight's `lastUpdated` reads it and renders wrong dates rather than
failing on a shallow clone.
