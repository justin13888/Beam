# Beam — Non-Functional Requirements

Requirements use RFC 2119 keywords (MUST, MUST NOT, SHOULD, SHOULD NOT, MAY) to indicate normative
strength. See `product.md` for narrative context and `functional.md` for numbered functional
requirements (referenced below as FR-xxx).

## NFR-1xx — Security

- **NFR-101**: The server MUST support exactly one authentication mechanism for users: OIDC via
  the backend-for-frontend pattern (FR-101–FR-111,
  [ADR-0003](../architecture/decisions/ADR-0003-oidc-bff-auth.md)). No alternate auth mechanism
  (password, API key, bearer token issued to the browser) is offered as a login path. The device
  authorization grant (FR-111) is not an alternate mechanism: it is the same OIDC identity, verified
  by the server, minting the same session. The connected Stacks server's signature (FR-618) is not a
  login path either: it is accepted on the peer operations alone and opens no session.
- **NFR-102**: No bearer token, session token, or other credential MUST ever appear in a URL, query
  string, or Referer-visible location, for any endpoint including streaming and download (FR-504).
  The one exception is a media grant (FR-504), which names one file, expires within hours, and
  authenticates nothing but that file's streaming and download endpoints. (Amended for
  [#461](https://github.com/justin13888/beam/issues/461); see
  [ADR-0022](../architecture/decisions/ADR-0022-signed-media-grants.md).)
- **NFR-103**: The session cookie MUST be `httpOnly` and `SameSite=Lax` (FR-103). The web application
  MUST NOT persist any authentication-relevant value in `localStorage`, `sessionStorage`, or a
  non-httpOnly cookie. A likely cookie-`Secure` misconfiguration (e.g., `BEAM_COOKIE_SECURE=false`
  against an HTTPS deployment) is a startup error: the server refuses to start rather than serving
  with an insecure session cookie.
- **NFR-104**: All state-mutating requests (non-GET methods) MUST be validated against the `Origin`
  and/or `Referer` header by the server, in addition to `SameSite=Lax` cookie behavior, as defense in
  depth against CSRF. A mutating request whose `Origin` (or, absent that, `Referer`) is present and
  does not match an allowed origin, or cannot be parsed, MUST be rejected. A mutating request
  carrying *neither* header MUST be allowed: browsers always send `Origin` on a non-GET request, so
  its absence marks a non-browser client (a native app sends neither), and `SameSite=Lax` is what
  keeps the cookie off a cross-site browser request. (Amended for
  [#151](https://github.com/justin13888/beam/issues/151) to state the rule as implemented; see
  [ADR-0017](../architecture/decisions/ADR-0017-device-authorization-grant.md) D151-4.)
- **NFR-105**: Every admin-only mutation (library CRUD, rescan trigger, re-enrich trigger, log
  access) MUST be authorized against the admin role at the server, independent of any client-side UI
  gating (FR-601–FR-607). Authentication alone MUST NOT be treated as sufficient authorization.
- **NFR-106**: The server's indexer and streaming/download paths MUST treat configured library root
  paths as read-only. The server process SHOULD run with filesystem permissions that make write
  access to library roots impossible, not merely avoided by convention (FR-202).
- **NFR-107**: Authentication-related endpoints (login initiation, callback, device login) SHOULD
  be subject to rate limiting or an equivalent abuse-resistance mechanism. Enforced since
  [#69](https://github.com/justin13888/beam/issues/69) via in-process token buckets on the auth
  endpoints (`/v1/auth/login`, `/v1/auth/callback`, `/v1/auth/device`, `/v1/auth/app/confirm`,
  `/v1/auth/app/token`), on device-login polls
  (`/v1/auth/device/token`, a class of its own because a waiting device polls every few seconds),
  and on the browse and search endpoints (`GET /v1/media`, `GET /v1/people`, which share one
  budget), keyed per client IP. Each device login is additionally paced by its own poll interval,
  so no client can reach the IdP through Beam faster than RFC 8628 allows. Streaming and download paths are deliberately excluded (a player legitimately
  bursts range requests); what limits them is bytes, not requests (FR-519). Tunable and switchable via the `BEAM_RATE_LIMIT_*` variables.
- **NFR-108**: The domain API MUST NOT expose raw filesystem paths, database primary keys of internal
  infrastructure tables, or other implementation details capable of enabling path traversal or
  infrastructure-probing, in any unauthenticated or ordinary client-facing response, including the
  `detail` of a problem response (FR-407). The AdminAuth-gated operational surface is exempt: admin
  events, the admin event stream and the admin log MAY carry a configured library root path, because
  the operator reading them is the only party who can act on a bad root and already holds every
  privilege the disclosure would grant. Process logs are not a client-facing response and are
  likewise unrestricted — a failure that must stay path-free in its error message is expected to put
  the path in a structured `tracing` field at the failing site.
  A client-facing listing that has to name a file's location reports it relative to the file's
  library root (`LibraryFile.path` in `getLibraryFiles`), never as the absolute path it is stored
  under.

## NFR-2xx — Testability

- **NFR-201**: The full Rust workspace test suite MUST pass via `cargo test --workspace` with zero
  external infrastructure running — no Postgres, Docker Compose, or network access is required for
  any unit or subcutaneous test to pass.
- **NFR-202**: Every external boundary (database access via `beam-entity`, filesystem I/O, OIDC
  provider calls, TMDB/AniList calls via `cameo`, TheTVDB calls) MUST be abstracted behind a Rust
  trait, with an in-memory or fake implementation available for tests.
- **NFR-203**: Complex stateful external dependencies (e.g., a media repository, a session store)
  SHOULD be tested against a stateful `InMemory*` fake rather than a mocking framework. `mockall`
  SHOULD be reserved for simple, strict contract verification.
- **NFR-204**: Core request-handling flows (auth, library CRUD, search, playback position updates,
  admin actions) MUST have at least one subcutaneous end-to-end test that instantiates the
  application router with in-memory implementations and drives it through the active framework's
  in-process test client, asserting on both the HTTP response and the resulting state mutation.
  The browser end-to-end tier (`mise run ts:e2e`, see [testing.md](../testing.md)) drives the
  same core loop through a real browser against the composed stack; it complements these tests
  and does not replace them.
- **NFR-205**: Edge cases that would otherwise require manual verification (missing file, corrupted
  or unreadable media entry, database-call failure, expired session, unauthorized admin action) MUST
  be codified as unit tests by configuring the relevant injected trait to return the corresponding
  `Result::Err`.
- **NFR-206**: Rust workspace coverage SHOULD be maintained at or above 70% of lines, and web
  (`beam-web`) coverage at or above 60% of lines, measured and enforced in CI; these are floors,
  and the enforced thresholds are the ratcheted values in the `rust:coverage` task (`mise.toml`) and
  `beam-web/vitest.config.ts`, which sit above them. Rust MUST additionally
  gate region and function coverage; regions stand in for branches, whose measurement requires a
  nightly toolchain the project does not use. Thresholds are calibrated below the measured value and
  ratcheted upward; a threshold MUST NOT be lowered to make a failing pull request pass.
- **NFR-207**: Domain entity test data MUST be constructed via shared builder patterns exposed under
  the `test-utils` feature, rather than duplicated ad hoc struct literals across test files.
- **NFR-209**: A test MUST NOT take a test double as its subject. Asserting the behaviour of an
  `InMemory*`, `Fake*`, `Stub*`, `Noop*`, `Mock*` or `TestClock` verifies scaffolding, not the
  product. Where a fake and a real implementation share a trait, both MUST be verified by the same
  shared contract test.
- **NFR-210**: Mutation testing (`cargo-mutants` for the Rust workspace, PIT for the Android client)
  MUST be available as a project task and run in CI as an advisory, non-blocking signal. A surviving mutant MUST be resolved by removing the redundant
  branch, or by making the illegal state unrepresentable, in preference to adding a test; an
  exemption MUST be recorded with a justification of why the mutant is behaviourally equivalent.
- **NFR-211**: Test doubles gated on `feature = "test-utils"` MUST be excluded from mutation
  explicitly, and that exclusion MUST be enforced by an automated check rather than by convention.
- **NFR-212**: Repository implementations MUST have their generated SQL verified without external
  infrastructure. Behaviour that only a real Postgres can exhibit (trigram similarity, index usage,
  migration up/down) MUST be covered by a tier that is disabled by default, so NFR-201 holds
  unconditionally.
- **NFR-213**: Every route registered on the HTTP router MUST appear exactly once in the generated
  OpenAPI document, and vice versa, verified by an automated test. Web test doubles MUST be typed
  against the generated client so a response shape cannot drift from the specification unnoticed.
- **NFR-214**: Code whose behaviour depends on the passage of time MUST read it from an injected
  clock rather than from the wall clock directly. A test MUST NOT use a real sleep to order two
  events or to reach an expiry; it MUST advance the injected clock. This is what makes
  session TTLs, rescan cadence, debounce windows and rate-limit refill assertable at all, and it
  removes the class of failure where a test passes or fails according to machine load.
- **NFR-208**: CI MUST enforce, on every pull request: `cargo fmt --check`, `cargo clippy --workspace
  --all-targets -- -D warnings`, the full Rust test suite, and the TypeScript `ts:check` and
  `ts:typecheck` tasks (covering lint/typecheck for `beam-web`/`beam-docs`).

## NFR-3xx — Performance

- **NFR-301**: Search (FR-404) MUST be executed as a server-side Postgres query using `pg_trgm`
  similarity. The server MUST NOT implement search by loading the full title set into application
  memory and filtering in application code, regardless of library size. Browse and search MUST
  also sort and page in the database: one page costs one ordered, limited query plus a fixed
  number of reads by id. An unfiltered or kind-only page in the default `title` order or in
  `date_added` order, first or after a cursor, MUST be read through an ordered index scan that
  stops at the page size, never a read of every title; the `pg-integration` tier pins this with
  `EXPLAIN` on a seeded catalogue. A `genre`, `query`, `min_rating`, `year`, `year_from`,
  `year_to`, `audio_language` or `subtitle_language` filter MUST also be answerable through an index on what it compares, and each such
  page MUST be planned for its own filter values, so a filter that admits fewer titles than a page
  starts from those titles rather than walking the sort index to its end; the same tier pins it
  with `EXPLAIN ANALYZE`, counting the title rows such a page reads
  ([#247](https://github.com/justin13888/beam/issues/247)). A filter most titles pass still walks
  the sort index, stopping once the page fills. The `year`, `rating` and `runtime` sorts are
  deliberately unindexed and do sort every matching title in the database; a `relevance` sort
  sorts every title its `query` matches
  ([#187](https://github.com/justin13888/beam/issues/187)).
- **NFR-302**: Metadata enrichment (FR-301–FR-309) MUST run asynchronously relative to request
  handling and library scanning, and MUST NOT hold a scan or an HTTP request open while waiting on an
  external TMDB/AniList call.
- **NFR-303**: Streaming and download responses (FR-501, FR-502) MUST be served by streaming file
  bytes from disk to the HTTP response incrementally, never by reading an entire media file into
  memory first.
- **NFR-304**: Streaming and download endpoints MUST support HTTP Range requests (`Range`,
  `Content-Range`, `Accept-Ranges`) so that seeking and resumable downloads do not require
  re-transferring previously-sent bytes.
- **NFR-305**: Streaming and download endpoints SHOULD support conditional requests via `ETag` and/or
  `Last-Modified`/`If-Modified-Since`, allowing clients and intermediary caches to avoid re-fetching
  unchanged byte ranges.
- **NFR-306**: Library scanning (FR-201–FR-210) MUST detect already-indexed, unchanged files via
  modification-time comparison and MUST skip re-processing them, so that repeated scans of a large,
  mostly-unchanged library remain fast.
- **NFR-307**: Scan and enrichment progress (FR-208, FR-309) MUST be reported over SSE rather than
  client-side polling, avoiding repeated request/response overhead during long-running operations.
- **NFR-308**: Under concurrent load and a 30-minute soak, the server MUST stay within the bounds
  below ([#524](https://github.com/justin13888/beam/issues/524)). `mise run perf:server` measures
  them (`scripts/perf/`): k6 drives range streams with seek storms, browse and search while the
  ~13,000-entry `gen-media-corpus.sh` library rescans, device sign-in and sign-out churn, and
  continue-watching progress writes against the release `beam-server` over a composed Postgres and
  Dex -- a three-minute `load` profile, then the same workloads at a lighter rate for 30 minutes
  while `/metrics` is sampled every 15 s. The task reads this table and fails when a bound is
  missed; there is no second copy. Latencies are p95 of the requests each workload makes to Beam
  (Dex's own pages excluded). Growth compares the median of the soak's last minute of samples
  with the first minute after its warm-up (a sixth of the soak, at most five minutes). The task
  runs outside `ci`: a bound means something only on a host whose capacity is known, so
  re-measure the baseline before holding a different host to it. The same goes for the reference
  host when other work saturates it: the task prints the host's CPU pressure beside each profile,
  and a run where runnable tasks waited for a CPU most of the time (2026-12-21: 82% of the minute,
  swap in heavy use) misses every latency bound several times over, measuring the host's other
  work rather than Beam.

  Each latency bound is twice its baseline, rounded up to 10 ms. A load baseline is the worst p95
  of three runs and a soak baseline that of one, all on 2026-12-12 on the reference host -- 16
  CPUs and 91 GiB, shared with other builds -- at a 1-minute load average of 33-61 while the load
  profile ran and between 61 and 2 across the soak. A count whose baseline is zero is bounded at
  zero. Growth was negative across the baseline soak (memory and descriptors ended below where
  they stood once warm), so twice it bounds nothing: resident memory takes the 64 MiB the
  `scan_at_scale` case already allows a rescan, and descriptors 16, the swing the baseline
  soak itself showed between samples.

  | Bound | Limit | Baseline | What it bounds |
  |---|---|---|---|
  | `load_stream_seek_p95_ms` | 60 | 28.3 | a 256 KiB range after a seek, 16 viewers seeking at once |
  | `load_browse_p95_ms` | 120 | 57.3 | a browse page, during the rescan |
  | `load_search_p95_ms` | 140 | 68.0 | a search page, during the rescan |
  | `load_auth_p95_ms` | 190 | 90.4 | Beam's side of a device sign-in, session use and sign-out |
  | `load_progress_p95_ms` | 230 | 114.8 | a progress report |
  | `soak_stream_seek_p95_ms` | 30 | 14.8 | as `load_stream_seek_p95_ms`, over the soak |
  | `soak_browse_p95_ms` | 70 | 30.8 | as `load_browse_p95_ms`, over the soak |
  | `soak_search_p95_ms` | 90 | 41.2 | as `load_search_p95_ms`, over the soak |
  | `soak_auth_p95_ms` | 130 | 63.7 | as `load_auth_p95_ms`, over the soak |
  | `soak_progress_p95_ms` | 190 | 93.1 | as `load_progress_p95_ms`, over the soak |
  | `soak_rss_growth_mib` | 64 | -73.0 | resident memory growth across the soak, MiB |
  | `soak_fd_growth` | 16 | -16 | open file descriptor growth across the soak |
  | `soak_db_pool_in_use_peak_pct` | 50 | 25 | the most of the pool any sample found in use, percent |
  | `soak_db_acquire_timeouts` | 0 | 0 | database pool acquires that timed out |
  | `failed_checks_pct` | 0 | 0 | requests answered other than as the contract says, percent |
  | `dropped_iterations` | 0 | 0 | arrivals a scenario could not start for want of a free user |
- **NFR-309**: The Android release build MUST ship a baseline profile generated from its startup
  and browse journeys, and cold startup and library-grid scrolling MUST stay within the budgets
  below ([#535](https://github.com/justin13888/beam/issues/535)). `mise run android:baselineprofile`
  regenerates the committed profile (`beam-android/baselineprofile`). `android:release` fails when
  that profile does not cover the app's start and the library grid, or when the bundle or the APK
  carries no profile. `mise run android:benchmark` runs the macrobenchmarks
  (`beam-android/benchmark`) on the release app as R8 shrinks it, with the profile. They run on an
  emulator signed in to the stack `android:e2e` starts, with 60 one-second titles added to its
  library. The task reads this table and fails when a budget is missed; there is no second copy.
  Each row names the test, the metric and the statistic it bounds in the run's
  `benchmarkData.json`. Cold startup is process start to the first frame, which is home with a
  stored session and sign-in without one. The baseline predates the fix for
  [#553](https://github.com/justin13888/beam/issues/553), so every start in it landed on sign-in.
  A frame's duration is the CPU time it took to produce, and its overrun is
  how far it missed its deadline, negative when it made it. A scroll iteration flings the grid to
  its end and back, about 450 frames.

  Each budget is twice its baseline, rounded up to 10 ms. A baseline is the worst of three runs, on
  2026-12-23 on NFR-308's reference host at a 1-minute load average of 28-47. The device was an
  API 36 `google_apis` x86_64 emulator with 4 cores, booted headless with `-gpu guest`, so the
  guest renders in software. API 36 because the API 37 AVD cannot reach the stack until
  [#552](https://github.com/justin13888/beam/issues/552) is fixed.

  These are the host's numbers as much as the app's. Software rendering under that load puts a
  median frame above 100 ms, and the startup medians vary more between runs than the profile
  changes them: with the profile they ranged from 916 to 2,157 ms, and with no compilation from
  1,094 to 2,483 ms. So the budgets catch an app that got twice as slow on this host, not one that
  got a little slower. Re-measure the baselines before holding another host, or a hardware GPU, to
  them, as NFR-308 says of its bounds.

  | Bound | Test | Metric | Statistic | Limit | Baseline | What it bounds |
  |---|---|---|---|---|---|---|
  | `startup_cold_ttid_median_ms` | `coldStartBaselineProfile` | `timeToInitialDisplayMs` | `median` | 4320 | 2156.7 | cold start to the first frame, with the profile |
  | `scroll_frame_duration_p50_ms` | `scrollLibraryGridBaselineProfile` | `frameDurationCpuMs` | `P50` | 260 | 127.0 | the median frame's CPU time, flinging the library grid |
  | `scroll_frame_duration_p90_ms` | `scrollLibraryGridBaselineProfile` | `frameDurationCpuMs` | `P90` | 600 | 299.2 | the 90th percentile frame's, over the same flings |
  | `scroll_frame_overrun_p90_ms` | `scrollLibraryGridBaselineProfile` | `frameOverrunMs` | `P90` | 830 | 413.4 | how late the 90th percentile frame was, over the same flings |

## NFR-4xx — Operability

- **NFR-401**: Beam MUST be deployable as a single binary (`beam-server`), with indexing, enrichment,
  and API serving running in-process
  ([ADR-0001](../architecture/decisions/ADR-0001-modular-monolith.md)). Database migrations apply
  automatically at startup (`BEAM_AUTO_MIGRATE`, default `true`), so no separate migration step is
  required to deploy. Concurrent migrators against one database MUST serialise (a Postgres advisory
  lock held for the batch, taken before any ledger read or DDL), so overlapping processes never race
  the same migration or the ledger's creation.
- **NFR-402**: All environment-specific configuration MUST be configurable via `BEAM_`-prefixed
  environment variables (e.g., `BEAM_VIDEO_DIR`, `BEAM_DATA_DIR`, `BEAM_DATABASE_URL`,
  `BEAM_OIDC_ISSUER`, `BEAM_OIDC_ADMIN_CLAIM`, `BEAM_TMDB_API_TOKEN`), with sensible behavior (per
  FR-307) when optional variables are absent. See `../operations/configuration.md`.
- **NFR-403**: The server MUST emit structured logs (machine-parseable, e.g. JSON or key-value
  fields) for scan lifecycle events, enrichment lifecycle events, authentication events, and
  admin-mutating actions. The admin log viewer (FR-604, FR-605) does not read these process logs: it
  reads the `admin_logs` table, which the server writes explicitly for the events an administrator
  reviews.
- **NFR-404**: Real-time progress surfaces (scan, enrichment) MUST be implemented via Server-Sent
  Events rather than WebSockets or GraphQL subscriptions, consistent with the REST-only API
  ([ADR-0010](../architecture/decisions/ADR-0010-openapi-3-2-kynos.md)).
- **NFR-405**: The server MUST expose a single OpenAPI specification describing its full REST API
  surface, from which the TypeScript client types consumed by `beam-web` are generated, keeping the
  client and server contract in sync without hand-maintained duplicate type definitions.
- **NFR-406**: Local development dependencies (Postgres, Dex) MUST be runnable via
  `compose.dependencies.yaml`, with the dev-only identity provider gated behind the `dev-idp`
  compose profile so it is absent from the default stack (FR-110). No external service dependency
  may be added there without a corresponding in-memory trait implementation for the test suite
  (NFR-604). The Traefik proxy that file also runs is a reverse proxy in front of Beam, not a
  service Beam's code calls, so it needs no such implementation.
- **NFR-407**: Beam MUST be deployable on Kubernetes through the Helm chart in `charts/beam`, as
  exactly one server replica against an external Postgres, with every media library mounted
  read-only (FR-202) and a liveness probe that does not depend on the database. These properties are
  asserted over the rendered chart by `check:chart-invariants`
  ([ADR-0018](../architecture/decisions/ADR-0018-kubernetes-helm-chart.md)).
- **NFR-408**: With `BEAM_ENABLE_METRICS` on, `GET /metrics` MUST expose, in the Prometheus text
  format and each with HELP text, at least the metric families below with the labels named. Every
  `*_seconds` histogram MUST render as a bucketed histogram, never a summary, so it aggregates across
  pods and feeds `histogram_quantile`. Every label value MUST come from a bounded set: a route
  template rather than a path, a library id rather than a filesystem path. Removing or renaming a
  family, or a label on one, is a change to this requirement. `beam-server/src/metrics.rs`
  (`DESCRIPTIONS`) is the server's list; its tests fail on a metric emitted without a description,
  and on any metric the Helm chart's alerts or dashboard query that the server does not describe.

  | Area | Families (labels) |
  |---|---|
  | HTTP | `beam_http_requests_total` (`method`, `route`, `status`); `beam_http_request_duration_seconds` (`method`, `route`); `beam_http_requests_in_flight`; `beam_http_response_disconnects_total`, `beam_http_response_delivery_seconds` (`method`, `route`); `beam_rate_limited_total` (`route_class`) |
  | Streaming | `beam_stream_bytes_total`, `beam_streams_active`, `beam_stream_aborted_total` (`endpoint`: `stream`, `download`) |
  | Upload limits | `beam_upload_limit_bytes_per_second` (`scope`: `server`, `user`); `beam_upload_limited_bytes_total`, `beam_upload_wait_seconds` (`endpoint`) |
  | Database | `beam_db_pool_connections` (`state`: `idle`, `in_use`); `beam_db_pool_max`; `beam_db_acquire_duration_seconds`; `beam_db_errors_total` (`kind`) |
  | Health and build | `beam_dependency_up` (`dependency`); `beam_build_info` (`version`, `commit`) |
  | Indexing and watcher | `beam_scan_duration_seconds` (`library`, `trigger`); `beam_scan_last_success_timestamp_seconds`, `beam_scan_failures_total`, `beam_scan_in_progress`, `beam_library_files` (`library`); `beam_index_files_processed_total` (`result`); `beam_index_divergence_warnings_total`; `beam_watcher_events_total` (`library`, `kind`); `beam_watcher_errors_total` (`library`); `beam_watcher_mode` (`library`, `mode`: `native`, `poll`); `beam_watcher_pending_paths`; `beam_watcher_deferred_paths` |
  | Enrichment | `beam_provider_requests_total` (`provider`, `result`); `beam_provider_request_duration_seconds`, `beam_provider_rate_limited_total` (`provider`); `beam_enrichment_outcomes_total` (`outcome`); `beam_enrichment_pending`; `beam_trickplay_pending`; `beam_trickplay_failures_total` |
  | Sign-in | `beam_auth_logins_total` (`flow`, `result`); `beam_session_store_errors_total` |
  | Process | `process_cpu_seconds_total`, `process_resident_memory_bytes`, `process_open_fds`, `process_max_fds`, `process_threads`, `process_start_time_seconds` |

  The Helm chart ships a ServiceMonitor, a PrometheusRule and a Grafana dashboard over these
  families, each behind its own flag under `metrics`; `check:chart-rules` runs `promtool check rules`
  on the rendered rule, and `promtool test rules` on the unit tests in
  `charts/beam/ci/prometheusrule-test.yaml`, which state when each alert fires and when it stays silent.

## NFR-5xx — Privacy

- **NFR-501**: No third party may observe which viewer requests which title's artwork. Artwork is
  fetched from the provider by the server and served from its own cache, so a viewer's client never
  connects to TMDB, AniList or TheTVDB
  ([ADR-0015](../architecture/decisions/ADR-0015-artwork-served-by-beam.md), FR-310). This replaces
  the opposite tradeoff, recorded in
  [ADR-0008](../architecture/decisions/ADR-0008-image-cdn-direct.md) and revisited in
  [#70](https://github.com/justin13888/beam/issues/70).
- **NFR-502**: The server MUST NOT forward any first-party session cookie, auth header, or other
  Beam-specific credential to TMDB/AniList/TheTVDB — when resolving enrichment data, and when
  fetching an image for the artwork cache. The outbound artwork and TheTVDB clients are built with no
  cookie jar, so there is nowhere for a session cookie to be attached from even by accident.
- **NFR-503**: The server MUST NOT send usage or library data anywhere unless the operator names a
  destination (`BEAM_TELEMETRY_URL`); there is no default collector. What it then sends MUST be
  aggregate only -- counts, codec and container distributions, size ranges, the server version --
  with every count reported as a coarse range, never exactly. It MUST contain no identifier: no
  title, path, library or user name, file hash, or identifier of the server, its users or its
  install. Reports are not guaranteed unlinkable: a stable, distinctive shape may still let a
  collector correlate one server's reports. Playback progress and history never leave the server
  ([ADR-0019](../architecture/decisions/ADR-0019-telemetry-posture.md)). Playback telemetry
  (FR-511) is off by default and never leaves the server either: it MUST be kept only as daily
  counts per coarse dimension, with no user, session, file or title identifier and no time finer
  than the UTC day, and MUST NOT be added to the outbound library report. The release check (FR-614)
  is off by default too, and its request MUST say nothing about the server, its version included.

## NFR-6xx — Extensibility

- **NFR-601**: The domain API MUST express itself entirely in domain terms (title id, file id,
  season/episode id, user id) and MUST NOT require a client to know or construct filesystem paths,
  internal database row identifiers unrelated to the domain, or web-framework-specific conventions,
  so that a native client (see [#78](https://github.com/justin13888/beam/issues/78)) can consume the
  same API. This holds for the catalog, playback and administrative surfaces. An administrative view
  that *displays* a configured library root is not a client constructing one, and is permitted under
  the operational exemption in NFR-108. Authentication needs the IdP to offer the device
  authorization grant on platforms with no browser — see NFR-605.
- **NFR-605**: A native client MUST be able to authenticate without a browser wherever the
  configured IdP offers the OAuth 2.0 device authorization grant (FR-111,
  [ADR-0017](../architecture/decisions/ADR-0017-device-authorization-grant.md)). The server mints the same opaque `beam_session` credential it gives a
  browser, and the client presents it as that cookie; no client holds an IdP token. On a phone
  `beam-android` signs in through the system browser (FR-113), or in an in-app WebView it lifts the
  cookie out of where that is not possible, and offers device sign-in as a secondary action; without a usable browser it signs in this way first and falls back to the
  WebView when the server answers `501` (the IdP does not offer the grant); `beam-apple` signs in
  through the system browser too, or in a `WKWebView` for a server that is too old or trusted by a pinned
  certificate, and has no device sign-in. The browser redirect stays same-origin only — `sanitize_redirect_path` accepts only
  relative paths, so the IdP never redirects to a custom scheme;
  only the server's own confirmation does, to one constant address. On a platform with **no web view
  at all** (tvOS, Android TV — [#66](https://github.com/justin13888/beam/issues/66),
  [#65](https://github.com/justin13888/beam/issues/65)) the device grant is the only way in, so
  those clients depend on an IdP that offers it; the server no longer blocks them. See
  [ADR-0012](../architecture/decisions/ADR-0012-native-client-rust-core.md) and
  [ADR-0013](../architecture/decisions/ADR-0013-apple-client-two-engines.md).
- **NFR-602**: Business logic in the service layer MUST remain isolated from web-framework types
  (HTTP requests/responses/extractors); such logic MUST be reachable and testable without going
  through an HTTP layer, preserving the option of a non-HTTP transport without a rewrite.
- **NFR-603**: The three delivery scenarios (FR-501–FR-506) MUST be modeled as domain concepts
  independent of any particular client's UI, so that a future client can implement its own source
  picker or download UI against the same underlying API contract.
- **NFR-604**: Introducing a new external service dependency into `compose.dependencies.yaml` MUST
  NOT occur without first providing an in-memory trait implementation usable by the test suite, so
  that future extensions do not erode zero-dependency testability (NFR-201).
