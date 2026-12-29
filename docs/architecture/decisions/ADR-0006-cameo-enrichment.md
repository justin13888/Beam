# ADR-0006: cameo-based metadata enrichment via a provider-agnostic trait

## Status

Accepted.

## Context

The indexer previously created movies/shows title-only, parsed from filenames via a bare `SxxEyy`
regex plus a parent-directory-name heuristic. A `MetadataProvider` trait existed in `beam-domain`,
but it was pure dead scaffolding: zero production implementations, never wired into any service.
Every metadata column (`year`, `description`, `poster_url`, ratings, `tmdb_id`, etc.) stayed NULL
forever, and the `genres`/`movie_genres`/`show_genres` tables were never populated, because nothing
ever wrote to them. This left Beam's catalog looking like a flat file listing rather than a real
media library, which was a core product gap, not a cosmetic one.

## Decision

We added a hand-rolled scene-filename parser (title + year extraction, stripping resolution/codec/
release-group noise) replacing the bare `SxxEyy` regex, feeding a background enrichment pipeline that
runs strictly after scan/classify completes (never blocking indexing). The pipeline queries TMDB
(optional API key) and AniList (keyless, always available) through the `cameo` crate — a unified Rust
SDK for both providers, from the same author as Beam — behind a provider-agnostic
`EnrichmentProvider` trait that replaced the dead `MetadataProvider` scaffold. Tests never touch the
network: an in-memory fake `EnrichmentProvider` drives all pipeline tests. Enrichment attempts are
tracked per-title in the `metadata_enrichment` queue/status table with retry/backoff, and the
previously-dead genre tables are populated as a direct result. Poster/backdrop URLs are stored as
the provider URLs enrichment found, and are never served to a client: Beam fetches and serves the
images itself (see ADR-0015, which supersedes ADR-0008).
Re-enrichment of a title is available as a user-triggerable admin action.

## Consequences

**Positive:**
- Turns Beam's catalog from title-only rows into an actually-populated media library (posters,
  descriptions, ratings, genres, air dates) without the server needing its own metadata-matching
  logic — that logic lives in `cameo`, a maintained dependency rather than bespoke code.
- Enrichment running strictly post-scan, asynchronously, means a large library scan is never slowed
  down by network calls to TMDB/AniList, and a provider outage cannot block indexing.
- The `EnrichmentProvider` trait plus an in-memory fake keeps the enrichment pipeline's tests fully
  offline, consistent with the project's zero-infrastructure testing requirement.
- AniList's keyless availability means enrichment works out of the box for anime-heavy libraries
  without any operator configuration; TMDB is a strict quality improvement for operators who supply a
  key, not a hard requirement.

**Negative / accepted cost:**
- Enrichment is inherently best-effort and asynchronous: newly-scanned titles are briefly visible in
  the catalog with only filename-derived metadata before enrichment catches up, which is a real,
  user-visible (if short-lived) state the UI needs to represent (e.g. a "pending enrichment"
  indicator).
- Scene-filename parsing and provider matching (title/year fuzzy matching against TMDB/AniList
  search results) is inherently heuristic and will occasionally mismatch or fail to match, especially
  for obscure titles, non-English releases, or unusually-formatted filenames — the retry/backoff and
  admin re-enrich action exist specifically because this is expected to happen, not as a
  belt-and-suspenders extra.
- Poster/backdrop rendering once depended on TMDB/AniList's CDNs being reachable from the end
  user's browser, and leaked the viewing user's IP to those third parties on every render. That was
  an accepted, documented tradeoff rather than an oversight, and ADR-0015 has since removed it: the
  server fetches each image once and serves it from its own cache.
- `cameo`'s `cache` feature (a bundled-SQLite response cache) is disabled, discovered while wiring
  the adapter: its `rusqlite` dependency hard-pins `libsqlite3-sys` to a version range that conflicts
  with the one `sea-orm-migration`'s CLI tooling pulls in transitively via `sqlx-sqlite` (always
  compiled in, regardless of Beam's postgres-only `sea-orm` feature selection) — two crates cannot
  link the same native `sqlite3` library at two different versions in one binary. Every enrichment
  request hits TMDB/AniList directly rather than a local cache; the worker's own attempt/backoff
  schedule (`EnrichmentPolicy`) plus cameo's built-in per-provider rate limiting (TMDB 40 req/10s,
  AniList 90/min, with automatic retry) absorb the resulting extra request volume. Revisit if a
  future cameo release decouples the cache feature's sqlite version, or if sea-orm-migration's CLI
  dependency stops requiring every sqlx backend.
- Beam uses cameo 0.5.0. TheTVDB (issue #267) was not in cameo when Beam added it, so Beam wrote its
  own v4 client. cameo 0.5.0 has one, and Beam now makes every TheTVDB request through it (issue
  #723): the login, the token renewal, the pacing, the retries and the paging are cameo's. A thin
  adapter (`providers/tvdb.rs`) stays behind the same `EnrichmentProvider` trait, and a composite
  (`providers/composite.rs`) asks it after TMDB and AniList. TheTVDB is deliberately **not** registered
  with the facade, because the facade's unified models carry neither its content ratings, nor its
  ids on other providers, nor an episode's absolute number, which are what Beam asks TheTVDB for.
  Once the unified models carry all three, the adapter and the composite can go.
- A title's content rating is the one its provider lists for the operator's country
  (`BEAM_CONTENT_RATING_COUNTRY`, default `US`), else the US one, else none (issue #723). "Not rated"
  labels (`NR`, `UR`) count as none. For TMDB the ratings come in the same request as the details, so
  they cost no extra call; that request is made on cameo's `TmdbClient`, because the facade cannot
  ask for them. AniList reports no ratings, so an anime matched there stays unrated, and hidden from
  a user under a maximum rating.
- Credits come from TMDB and, since issue #723, AniList, both through the facade. An AniList title's
  cast is its Japanese voices, which is all cameo asks AniList for.
