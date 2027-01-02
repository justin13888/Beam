# Data Model

The schema below reflects `beam-entity/src/*.rs` and the migration history in
`beam-migration/src/`. Migrations apply automatically at startup when `BEAM_AUTO_MIGRATE` is set
(the default); the `beam-migration` CLI (`up`/`down`/`status`) is available for operator-managed
migration instead.

Conventions: primary keys are `UUID` (application-generated v4, except where noted), timestamps are
`TIMESTAMPTZ`, and foreign keys cascade on delete unless noted otherwise.

## Identity / session tables

### `users`
The account record. Identity is OIDC-only; no password or other end-user credential is stored. See
[ADR-0003](decisions/ADR-0003-oidc-bff-auth.md).

| Column | Type | Nullable | Notes |
|---|---|---|---|
| `id` | UUID | no | PK |
| `oidc_issuer` | TEXT | no | OIDC `iss` claim |
| `oidc_subject` | TEXT | no | OIDC `sub` claim |
| `email` | TEXT | yes | OIDC `email` claim; informational/display only, never identity (and no longer used for admin) |
| `display_name` | TEXT | no | OIDC `name` claim, falling back to `preferred_username`; refreshed on login |
| `avatar_url` | TEXT | yes | OIDC `picture` claim; refreshed on login |
| `is_admin` | BOOLEAN | no | default `false`; recomputed from the configured ID-token claim (`BEAM_OIDC_ADMIN_CLAIM`) at every login — grants and revokes — never trusted as durable state alone; see `security.md` |
| `disabled` | BOOLEAN | no | default `false`; Beam's own moderation switch, set by an administrator and never asserted by the IdP: disabling revokes the account's sessions and refuses every later sign-in, browser or device, until it is re-enabled |
| `created_at` | TIMESTAMPTZ | no | |
| `updated_at` | TIMESTAMPTZ | no | |

Unique constraint: `(oidc_issuer, oidc_subject)` — the JIT-provisioning lookup key.

### `sessions`
Cookie-backed sessions with hash-at-rest credentials and two-tier expiry. See
[ADR-0005](decisions/ADR-0005-sessions-in-postgres.md).

| Column | Type | Nullable | Notes |
|---|---|---|---|
| `id` | UUID | no | PK; stable internal identifier for listing/revoking a session without re-exposing its credential |
| `user_id` | UUID | no | FK → `users.id`, `ON DELETE CASCADE` |
| `token_hash` | TEXT | no | unique; SHA-256 of the opaque session token — the raw token is never stored, only ever held by the client as the `beam_session` cookie |
| `device_hash` | TEXT | no | best-effort device fingerprint |
| `name` | TEXT | no | what the session list calls the device: made from the `User-Agent` at sign-in, then the user's to change. The `User-Agent` is not stored. `Unknown device` for a session from before the column |
| `provider_session` | TEXT | yes | hash of the issuer and the IdP's `sid` for the sign-in, by which a back-channel logout finds it; indexed. Null where the IdP named none |
| `ip` | TEXT | no | best-effort, for user/admin visibility only, not an auth decision input |
| `created_at` | TIMESTAMPTZ | no | |
| `last_active` | TIMESTAMPTZ | no | updated as activity slides the idle expiry forward |
| `idle_expires_at` | TIMESTAMPTZ | no | sliding idle expiry; extended on activity (`BEAM_SESSION_IDLE_DAYS`) |
| `absolute_expires_at` | TIMESTAMPTZ | no | hard ceiling the slide never extends past (`BEAM_SESSION_MAX_DAYS`) |

Indexes: unique on `token_hash` (lookup is always by hash of the presented cookie value); `user_id`
(list/revoke all sessions for a user); `idle_expires_at` (cheap sweep of expired rows). Rows past
either expiry are swept whenever a new session is created
([ADR-0005](decisions/ADR-0005-sessions-in-postgres.md)); reads filter on both regardless.

### `pending_auths`
A single-use OIDC authorization round-trip record, created when the login redirect is issued and
consumed atomically (a `state` value can be exchanged at most once) when the callback arrives.
Expired rows are swept whenever a new login starts.

| Column | Type | Nullable | Notes |
|---|---|---|---|
| `state` | TEXT | no | PK; the OIDC `state` value |
| `nonce` | TEXT | no | |
| `pkce_verifier` | TEXT | no | |
| `redirect_path` | TEXT | yes | post-login destination; sanitized to same-origin-relative before storage |
| `app_challenge` | TEXT | yes | set when an app began the login: its verifier's `S256` challenge |
| `created_at` | TIMESTAMPTZ | no | |
| `expires_at` | TIMESTAMPTZ | no | indexed, for sweeping abandoned logins |

### `app_logins`
An app's sign-in through the system browser, after the identity provider has vouched for the user
and before the app has its session (FR-113,
[ADR-0024](decisions/ADR-0024-system-browser-sign-in.md)). One sign-in is two rows in turn: the
confirmation page's ticket, then the app's code. Each is deleted by the request that presents it.

| Column | Type | Nullable | Notes |
|---|---|---|---|
| `secret_hash` | TEXT | no | PK; SHA-256 of the ticket or the code, neither of which is stored |
| `confirmed` | BOOLEAN | no | false for a ticket, true for a code; neither is accepted as the other |
| `user_id` | UUID | no | FK to `users` |
| `app_challenge` | TEXT | no | the challenge the app's verifier must match |
| `provider_session` | TEXT | yes | as `sessions.provider_session`, for the session the code is exchanged for |
| `created_at` | TIMESTAMPTZ | no | |
| `expires_at` | TIMESTAMPTZ | no | ten minutes after creation for a ticket, one for a code |

### `device_auths`
An in-flight OAuth 2.0 device authorization grant (FR-111,
[ADR-0017](decisions/ADR-0017-device-authorization-grant.md)): created by `POST /v1/auth/device`,
polled through `POST /v1/auth/device/token`, and deleted when the flow ends (approved, denied, or
expired). Expired rows are swept whenever a new flow starts.

| Column | Type | Nullable | Notes |
|---|---|---|---|
| `handle_hash` | TEXT | no | PK; SHA-256 of the opaque device handle the client polls with — the handle itself is never stored |
| `device_code` | TEXT | no | the IdP's device code; server-side only, never sent to the client |
| `user_code` | TEXT | no | the code the user enters at the IdP |
| `verification_uri` | TEXT | no | |
| `verification_uri_complete` | TEXT | yes | the verification URI with the code filled in, when the IdP offers one |
| `interval_secs` | INTEGER | no | minimum seconds between polls; grows by 5 on every `slow_down` |
| `next_poll_at` | TIMESTAMPTZ | no | earliest instant the next poll may reach the IdP; moved by a conditional `UPDATE`, so concurrent polls claim a flow once |
| `created_at` | TIMESTAMPTZ | no | |
| `expires_at` | TIMESTAMPTZ | no | indexed, for the sweep; at most 30 minutes after creation |

## Library / catalog tables

### `libraries`
A configured library root.

| Column | Type | Nullable | Notes |
|---|---|---|---|
| `id` | UUID | no | PK |
| `name` | TEXT | no | |
| `description` | TEXT | yes | |
| `root_path` | TEXT | no | unique |
| `created_at` | TIMESTAMPTZ | no | |
| `updated_at` | TIMESTAMPTZ | no | |
| `last_scan_started_at` | TIMESTAMPTZ | yes | |
| `last_scan_finished_at` | TIMESTAMPTZ | yes | |
| `last_scan_file_count` | INTEGER | yes | |

### `movies`
Canonical movie title record — one row per distinct film, independent of how many library entries or
files represent it. Nullable metadata columns are populated by the enrichment worker post-scan
([ADR-0006](decisions/ADR-0006-cameo-enrichment.md)); NULL until enriched.

| Column | Type | Nullable | Notes |
|---|---|---|---|
| `id` | UUID | no | PK |
| `title` | TEXT | no | the **display** title: the filename parse until enrichment replaces it with the provider's. Never used to find the movie |
| `identity_key` | TEXT | yes | unique — what the indexer matches a file to this movie by; see *Title identity* below. NULL only on a row that predates the column and could not be backfilled |
| `identity_key_version` | SMALLINT | no | default `0`: the version of the classification rules (`beam_domain::utils::media_path::CLASSIFIER_VERSION`) that derived `identity_key`. A key an older version derived is re-derived from the title's files (*Rekey* below); `0` marks keys stored before versions existed |
| `pinned_ref` | TEXT | yes | unique — the provider id an NFO beside the media pins the movie to, as `"provider:id"` (`tmdb:603`, `imdb:tt0133093`; `beam_domain::models::pin::ProviderPin`). A file whose NFO names it joins this movie before any key is consulted, and enrichment fetches the movie by it (issue #184). Never written by enrichment; NULL when the movie is not pinned |
| `pin_source` | TEXT | yes | who set `pinned_ref`: `nfo` or `admin` (a `CHECK` holds it to these, and to being NULL exactly when `pinned_ref` is). An NFO never replaces an `admin` pin (FR-312) |
| `title_localized` | TEXT | yes | |
| `description` | TEXT | yes | |
| `year` | INTEGER | yes | |
| `release_date` | DATE | yes | |
| `runtime_mins` | INTEGER | yes | |
| `poster_url` | TEXT | yes | the **provider** URL enrichment found. Never served to a client: the artwork endpoint resolves a title to it, fetches it once and serves the bytes — see [ADR-0015](decisions/ADR-0015-artwork-served-by-beam.md) |
| `backdrop_url` | TEXT | yes | as `poster_url` |
| `tmdb_id` | INTEGER | yes | unique |
| `imdb_id` | TEXT | yes | unique |
| `tvdb_id` | INTEGER | yes | unique |
| `anilist_id` | INTEGER | yes | unique — AniList's numeric media ID |
| `rating_tmdb` | FLOAT | yes | |
| `rating_imdb` | FLOAT | yes | |
| `content_rating` | TEXT | yes | the provider's certification (`PG-13`), 1-32 characters (`movies_content_rating_length`), a recognised one in its canonical spelling (`beam_domain::models::access`). Written by enrichment on every match, NULL when the provider reports none; compared against a user's maximum content rating (issue #263). it is the one of `BEAM_CONTENT_RATING_COUNTRY`, else the US one, among those TMDB or TheTVDB lists per country (`choose_certification`, issue #723); AniList reports none |
| `created_at` | TIMESTAMPTZ | no | |
| `updated_at` | TIMESTAMPTZ | no | |

A trigram GIN index on `title` (via the `pg_trgm` extension) backs catalog search; `shows.title`
has the same. `idx_movies_title_sort` on `(lower(title), id)` serves the default browse order and
`idx_movies_added_sort` on `(created_at, id)` the `date_added` one: each branch of the catalogue
query orders and seeks on exactly those columns, so it reads the index in order. Unfiltered or
filtered only by kind, it stops at the page size; with a selective genre, search or minimum-rating
filter it may read up to the whole index before the page fills, so that page is bounded by the
catalogue rather than the page size. `idx_shows_title_sort` and `idx_shows_added_sort` are the same
on `shows`. Year, rating and runtime sorts have no index.

### `shows`
Canonical show/series record, analogous to `movies`: `id` (PK), `title`, `identity_key` (unique,
nullable — as for movies), `identity_key_version` (as for movies), `pinned_ref` (unique, nullable —
as for movies, pinned by a `tvshow.nfo`), `pin_source` (as for movies), `title_localized`, `description`, `year`, `poster_url`,
`backdrop_url`, `tmdb_id`/`imdb_id`/`tvdb_id`/`anilist_id` (each unique, nullable),
`rating_tmdb` (REAL, nullable — the provider rating on the same 0-10 scale as
`movies.rating_tmdb`; added by `m20261003_000001_catalogue_browse` and filled on a show's next
enrichment), `content_rating` (TEXT, nullable -- as `movies.content_rating`, a TV certification
such as `TV-14`; `shows_content_rating_length`), `created_at`, `updated_at`.

### Title identity and lifetime

A movie or show has two names (FR-214, FR-215;
[#183](https://github.com/justin13888/beam/issues/183)). `title` is what users see, and enrichment
overwrites it with the provider's spelling. `identity_key` is what the indexer finds the title by,
and nothing but the indexer's own backfill and rekey (below) ever writes it after insert: enrichment's `UPDATE` does
not name the column. It is `beam_domain::utils::identity::title_identity_key` of the filename
parse — NFKD-decomposed, every combining mark in the Combining Diacritical Marks block
(U+0300–U+036F: Latin, Greek and Cyrillic accents alike) dropped, apostrophes (`'` and `’`) elided
so a scene name's `Greys` is the folder's `Grey's`, other punctuation dropped, lowercased,
`&` read as `and`, and recomposed (NFC) — followed by `|` and the parsed year (empty when there is
none). Every combining mark outside that block is kept: a kana voicing mark or an Indic vowel sign
is part of its letter, so `かぎ` and `かき`, or `दिल` and `दल`, stay two titles. The fold is by block,
not by language, so it also merges letters some languages treat as distinct — Cyrillic `й`/`и`,
`ї`/`і`, `ў`/`у`, Latin `ñ`/`n`, `ä`/`a` — and `Мой` and `Мои` of one year are one title. That is
the accepted cost of `Amélie` and `Amelie` being one (decision D183-6 on
[#214](https://github.com/justin13888/beam/pull/214)). A movie is keyed by its filename (with its folder's year, or its
folder's title for a noise-only name), a show by its series folder: the parent of a season folder
(or the season folder's own leading text, for a season pack; a multi-season pack's range of
seasons ends the title it names, and a folder that is only a range is a pack inside the series
folder above it), else the episode file's parent folder
unless the filename names another show, else the filename
(`beam_domain::utils::media_path::infer_media`, FR-204). Builds before
[#182](https://github.com/justin13888/beam/issues/182) took the immediate parent, so a
`Show/Season 01/` layout keyed a show as `season 01|`; the first scan under the current rules
reclassifies those files onto the correctly keyed show (see `classifier_version` under `files`) and
the emptied husk is retired below. The identity backfill never keys such a husk — a show every one
of whose files the old parent-folder rule names after a season folder — since holding its files'
key, the husk would capture the series' files instead. A show with no file row is keyed from its
stored title like any fileless title, and retired as one. A husk is recognised by its files' paths
or its stored key, never by the display title, which enrichment may have replaced. The year is part of the key, so a remake is a separate title.

**Find-or-create** is one `INSERT ... ON CONFLICT (identity_key) DO NOTHING` followed by a read by
key, against the unique index `idx_movies_identity_key` / `idx_shows_identity_key`. There is no
lookup by display title, and two files of one new title indexed at once — a scan and the watcher —
resolve to one row rather than racing a SELECT against an INSERT. A NULL key is never matched.

**Backfill.** Rows that predate the column have a NULL key, and it cannot be computed in SQL: their
`title` may already be the provider's. On the first `scan_all_libraries` in a process the indexer
derives each such title's key from the paths of all its file rows — soft-deleted ones included, so a
title whose files are away at upgrade is still keyed by them — with the same function classification
uses. Every file agreeing sets it; only a title with no file row that parses as its kind (a movie
filename for a movie, an episode path for a show) takes the key of its stored title and year. Titles are keyed oldest first (`created_at`, then `id`), so of two duplicates the
display-title lookup created, the original takes the key. Files that disagree (two films once merged
under one title) or a key another row already holds (the later duplicate) leave the key NULL and are
named in an admin-log warning; such a row stays listed but is never matched again. A backfill that
fails is logged, reported in the admin log and retried, and holds reclassification (below); the
scan itself goes ahead.

**Rekey.** A change to the path inference or the title fold changes the key a title's files
derive: #183 keyed `Grey's Anatomy` as `grey s anatomy|`, and the current fold keys its files
`greys anatomy|`. Left alone, the next file would create a second title beside the enriched one.
So each key carries `identity_key_version`, and right after the backfill the indexer re-derives
every key older than `CLASSIFIER_VERSION` (`LocalIndexService::rekey_stale_titles`), before any
file is reclassified. The two passes run once per process, under one lock
(`LocalIndexService::identity_passes_done`), asked first by every path that reclassifies:
`scan_all_libraries`, the administrator's `scan_library`, and a watcher event for a known file
that awaits reclassification (probed, and classified by an older version); an event for any other
file does not ask, so a failing pass is not retried on every event. A caller arriving while they
run waits for them. Until both have succeeded, a file row an older
version classified is not reclassified — it keeps its title and its version — while new and changed
files are indexed as usual; a failed pass is logged, reported in an admin-log warning, and retried
by the next caller. Reclassifying before the rekey would find no title by the file's new key,
create one, and leave the enriched title with no file for orphan cleanup to retire. The new key is
the one the title's present files derive, by the backfill's derivation; with no present file, the
one all its file rows derive. A free key is written in place (`rekey`), so the title keeps its id,
enrichment, genres, provider ids and manual match. A key another title holds means the current
rules read the two as one title: the one with provider ids survives (else the older), takes the
key, and receives the other's files — its entries found or created on the survivor per library and
edition, its episodes per season and number, so both shows' files of one episode become sources
of one episode — and the other, now keyless and fileless, is deleted by the scan's orphan cleanup.
What an administrator set on the retired title goes with its files (issue #185): its
administrator's pin moves to the survivor, which is queued to be fetched by it, unless the survivor
has an administrator's pin of its own — then the survivor's stands and an admin-log warning names
the one dropped — and its locked fields join the survivor's.
A movie a merge keeps, or one rekeyed in place, is also retitled to the title its files now spell
(`MovieRepository::retitle_from`, compare-and-set on the old title) when its display title is still
the one older rules spelled -- it keys to the key it had -- and no provider matched it and no
administrator locked its title. `CLASSIFIER_VERSION` 3 is such a change
([#233](https://github.com/justin13888/beam/issues/233)): the parts of `Movie (2019) - CD1.avi` and
`- CD2.avi` were two films keyed `movie cd1|2019` and `movie cd2|2019`; both now key `movie|2019`,
so they merge into one movie titled `Movie`, every file keeping its row (and its playback progress),
and the reclassification that follows records each file's `part_number`.
A show whose stored key's title part is a season-folder name (`season 05|`) is released (key set to
NULL) instead, as the
backfill leaves one keyless. A title whose files derive no key of its kind keeps its key and
version and is looked at again on the next start; one whose files derive several keeps its key and
is named in an admin-log warning. Two titles whose provider ids name different entries -- both
matched, and disagreeing on an id both carry or sharing none -- are never merged
([#233](https://github.com/justin13888/beam/issues/233) review): the stale one keeps its key and
version, its files are stamped with the current version as they are classified (so
reclassification does not move them onto the other title), and an admin-log warning names the
pair at every process start until it is settled. Correcting either title's match to the other's
entry settles it, and the next process start merges the two; if the holder is retired instead, the
next process start gives the held title its key in place. Either way each file of the settled title takes the
part the current rules read from its name -- not the part stored on it, which a held file never had
read. Rekeys and merges are listed in an admin-log entry.

**Live titles.** A title is *live* while at least one file behind it is present
(`missing_since IS NULL`): for a movie, through `movie_entries`; for a show, through `seasons` and
`episodes`. The `CatalogRepository` — browse and search — lists only live titles, with the check
an `EXISTS` inside each branch of its one statement. Detail reads by id do not filter, so
a bookmark or continue-watching tile still resolves while its file is away.

**Retirement.** A scan whose walk read the whole tree finishes by deleting orphans:
`movie_entries` (and `episodes`) no `files` row references, then `seasons` with no episodes, then
`movies` and `shows` with no child left. Entries, episodes, movies and shows go only if created
before the scan started, which protects a title the watcher is creating concurrently. It does not
protect a title that was already orphaned when the scan started: one the watcher is attaching a new
file to can still be deleted under it, and that file drops out of the index until the next scan
re-indexes it. `seasons` has
no `created_at`, so an empty season goes whenever the scan finds it — including one the watcher has
just created and not yet given its first episode. That episode's insert then fails on the missing
season, the watcher logs a warning (not an admin-log entry) for that file, and the next scan
indexes it. A soft-deleted file row still counts, so a title goes only once its last file is
purged. `library_movies` / `library_shows`, `metadata_enrichment` and the genre links go by
`ON DELETE CASCADE`. The scan's completion entry counts them as `titles_removed`.

### `library_movies` / `library_shows`
Many-to-many junctions linking a `libraries` row to the `movies`/`shows` rows discovered within it
(a title can appear across more than one configured library root).

| Table | Columns (composite PK) | FKs |
|---|---|---|
| `library_movies` | `library_id`, `movie_id` | both `ON DELETE CASCADE` |
| `library_shows` | `library_id`, `show_id` | both `ON DELETE CASCADE` |

Each has a secondary index on the non-library side (`movie_id` / `show_id`) for reverse lookups.

These links are what per-user access reads (issue #263): a user granted some libraries sees a
title when one of its links names one of them.

### `user_access_policies` / `user_library_access`
What an administrator restricted a user to (issue #263). A user with no `user_access_policies` row
is unrestricted -- every library, no ceiling -- as every user was before the tables existed, and
lifting every restriction deletes the row and the user's grants rather than storing an
unrestricted one.

`user_access_policies`: `user_id` (PK, FK `users`, cascade), `all_libraries` (BOOLEAN, not null --
every library, those created later included, or only the granted ones), `max_content_rating`
(TEXT, nullable -- the highest age band of `beam_domain::models::access::ContentRating` the user
may see, held to its names by `user_access_policies_max_content_rating`; NULL for no ceiling),
`updated_at`.

`user_library_access`: `user_id` (FK `users`, cascade), `library_id` (FK `libraries`, cascade),
composite PK -- one row per library granted to a user whose policy does not cover every library.
`idx_user_library_access_library_id` serves the library's cascade. A policy is replaced in one
transaction and read in one statement, so a reader never sees half of two policies.

### `user_language_preferences`
The audio and subtitle languages one user prefers (issue #264), which name each source's default
tracks in `GET /v1/media/{id}/sources`. A user with no row has the defaults -- no preferred
language, forced subtitles only -- so nothing was backfilled.

`user_id` (PK, FK `users`, cascade), `audio_languages` and `subtitle_languages` (TEXT[], not null
-- ISO 639-2/B codes, most preferred first, at most 16, each three lowercase letters, held there by
`user_language_preferences_audio_languages` and `user_language_preferences_subtitle_languages`),
`subtitle_mode` (TEXT, not null -- `off`, `forced_only` or `on`, held there by
`user_language_preferences_subtitle_mode`), `updated_at`. Replaced whole by one upsert on
`user_id`.

### `movie_entries`
A specific *edition* of a movie within a library — e.g. a theatrical cut vs. a director's cut, each
potentially backed by its own file(s).

| Column | Type | Nullable | Notes |
|---|---|---|---|
| `id` | UUID | no | PK |
| `library_id` | UUID | no | FK → `libraries.id`, cascade |
| `movie_id` | UUID | no | FK → `movies.id`, cascade |
| `edition` | TEXT | yes | e.g. `"Director's Cut"`; NULL for the default edition |
| `created_at` | TIMESTAMPTZ | no | |

Unique index `idx_movie_entries_unique` on `(library_id, movie_id, edition)` `NULLS NOT DISTINCT` —
at most one entry per edition per library, per movie, the default (NULL) edition included. Every
copy of one edition -- and every part of a copy split across files (`files.part_number`) -- is
another `files` row of its one entry. The indexer finds or creates an entry
with one `INSERT ... ON CONFLICT (library_id, movie_id, edition) DO NOTHING` and a read-back
(`MovieRepository::find_or_create_entry`). Before
[#182](https://github.com/justin13888/beam/issues/182) the index let any number of NULL-edition
entries coexist and the indexer created one per file; migration `m20260929_000001_classifier_v2`
merged those into the oldest of each group, repointing their files. Indexes on `library_id` and
`movie_id` individually.

### `seasons` / `episodes`
Standard show hierarchy.

`seasons`: `id` (PK), `show_id` (FK → `shows.id`, cascade), `season_number` (INTEGER, not null),
`poster_url` (TEXT, nullable), `first_aired` (DATE, nullable), `last_aired` (DATE, nullable). Unique
index on `(show_id, season_number)`; index on `show_id`.

`episodes`: `id` (PK), `season_id` (FK → `seasons.id`, cascade), `episode_number` (INTEGER, not
null), `title` (TEXT, not null — the text after the episode marker at index time, else
`Episode N`; refined by enrichment), `description` (TEXT, nullable), `air_date` (DATE, nullable —
set at index time for a date-based episode), `runtime_mins` (INTEGER,
nullable), `thumbnail_url` (TEXT, nullable), `numbering` (TEXT, not null, default `standard` — how
the number of the file that created the row was written: `standard`, `daily` or `absolute`, a
`CHECK` holding it to those), `absolute_number` (INTEGER, nullable, positive — the running number an
absolutely numbered file gave the episode), `absolute_season_number` (INTEGER, nullable — the season
that file was indexed into, set exactly when `absolute_number` is, a `CHECK` holding the two
together), `created_at` (TIMESTAMPTZ, not null). Unique index on `(season_id, episode_number)`;
index on `season_id`; partial index on `absolute_number` where set.

An absolutely numbered file (`Show - 030`) is indexed as episode 30 of season 1 (or of its season
folder). Once the show is matched, enrichment re-homes the row to the season and episode the
provider's absolute order puts 30 at, merging it into a row already there (its files and watch
state with it), and the row keeps `absolute_number` and `absolute_season_number`, so a rescan of the
file finds it there rather than making a new row at 30 (issue #334). The lookup is by the pair: a
bare `03` in `Season 1/` and in `Season 2/` is two episodes. Rows indexed before these columns
existed are all `standard`; an absolutely numbered file that a rescan finds on a `standard` row with
no running number upgrades it to `absolute`, so enrichment re-homes it.

## Media-file tables

### `files`
One physical file on disk. This is what makes multi-version delivery (scenario (c) in
`streaming.md`) possible: a single logical title can have many `files` rows, each a distinct
quality/edition/language rip.

| Column | Type | Nullable | Notes |
|---|---|---|---|
| `id` | UUID | no | PK |
| `movie_entry_id` | UUID | yes | FK → `movie_entries.id`, cascade — polymorphic target 1 |
| `episode_id` | UUID | yes | FK → `episodes.id`, cascade — polymorphic target 2 |
| `library_id` | UUID | no | FK → `libraries.id`, cascade |
| `file_path` | TEXT | no | absolute path under the library root |
| `file_size` | BIGINT | no | |
| `mime_type` | TEXT | yes | |
| `hash_xxh3` | BIGINT | no | content hash used for change detection and dedup |
| `duration_secs` | DOUBLE PRECISION | yes | NULL until a probe succeeds, and after one when the container states no duration; cleared (with `mime_type`, `container_format`, `container_tags` and the file's `media_streams`) when changed content fails its probe |
| `container_format` | TEXT | yes | FFmpeg's name for the container, set by every successful probe; the indexer probes a row with neither this nor `duration_secs` again on every visit |
| `language` | TEXT | yes | primary audio/release language tag |
| `quality` | TEXT | yes | e.g. `"1080p"` — the human label the client's source picker displays |
| `release_group` | TEXT | yes | |
| `scanned_at` | TIMESTAMPTZ | no | |
| `updated_at` | TIMESTAMPTZ | no | |
| `file_status` | ENUM (`file_status`) | no | `known` \| `changed` \| `unknown` \| `queued`; default `known`. `queued` is a file a scan has found and not yet indexed (FR-208): its row holds its path and `file_size`, with `hash_xxh3` and `classifier_version` `0` and no probe results, and indexing it fills in the same row |
| `mtime` | TIMESTAMPTZ | yes | filesystem mtime; cheap change-detection gate (with `file_size`) before an XXH3 rehash. The column keeps whole microseconds and a filesystem reports nanoseconds, so the indexer brings a file's mtime to the stored precision (`beam_domain::models::file::mtime_as_stored`) before comparing it with its row ([#229](https://github.com/justin13888/beam/issues/229)); NULL rows are treated as "suspected changed" |
| `inode` | BIGINT | yes | the file's inode (its 64 bits, as `hash_xxh3`'s) when last recorded; with `ctime`, what a rename or a replace always changes, so a path whose inode or ctime is not its row's is hashed even when `file_size` and `mtime` match -- a same-size, same-mtime swap or rotation ([#228](https://github.com/justin13888/beam/issues/228)). NULL off Unix, and for rows recorded before `m20261007_000001_files_change_identity`; the next scan that finds such a file at its `file_size` and `mtime` records both without hashing it. Never compared for a library whose root is on a network or FUSE filesystem (the watcher's classification), whose inode numbers may change between scans: there only `ctime` is |
| `ctime` | TIMESTAMPTZ | yes | the file's change time when last recorded, at `mtime`'s stored precision; set by the kernel on every rename and write, and never kept by a copy tool -- except where the filesystem has no change time of its own: sshfs and rclone mounts report `ctime` equal to `mtime`, as do NFS exports of a FUSE filesystem, so on them a same-size swap whose copy kept its mtimes is not detected. A `CHECK` (`chk_files_identity_whole`) holds `inode` and `ctime` NULL or set together |
| `missing_since` | TIMESTAMPTZ | yes | soft-delete stamp: NULL while the file is on disk; the instant the indexer first found it gone otherwise (FR-211) |
| `last_episode_number` | INTEGER | yes | the last episode of a multi-episode file (`S01E01E02`); the file's `episode_id` is its first. A `CHECK` (`files_last_episode_requires_episode`) allows it only alongside `episode_id` |
| `part_number` | INTEGER | yes | which part of a movie split across files the file is (`Movie (2019) - CD2.avi` is `2`, [#233](https://github.com/justin13888/beam/issues/233)), or -- for a stream file of a DVD or Blu-ray folder rip -- its place in the disc's main title -- or, for a disc of a set of one film, in the set's discs' main titles in disc order -- read from the disc's IFOs or playlists, kept by a rekey, which reads no disc, and re-derived whenever a scan or a watcher event reads the disc ([#234](https://github.com/justin13888/beam/issues/234)); NULL for a whole file, and for a disc whose main title is one file. Every part of one edition is a file of its one entry, and the parts of an entry in one folder (or one whole set of discs, `source_rank::stack_keys`) are one source played in this order when they run 1..n with no gap or repeat, else each file is a source of its own (`beam_domain::utils::source_rank::stack_parts`). A `CHECK` (`files_part_number_requires_movie`) allows it only alongside `movie_entry_id`, and never below 1 |
| `classifier_version` | SMALLINT | no | default `0`: the version of the classification rules (`beam_domain::utils::media_path::CLASSIFIER_VERSION`) that decided `movie_entry_id`/`episode_id`. A scan reclassifies a probed row with an older version from its path, the NFOs beside it and its `container_tags`, keeping its id, hash and probe results; `0` marks rows classified before versions existed and rows never probed |
| `container_tags` | JSONB | yes | the file-level container tags classification reads (`title`, `show`, `season`, `episode`, `year`; `beam_domain::utils::classification::ContainerTags`) as the last successful probe read them, `title` and `show` each cut to at most 512 bytes (`MAX_TAG_VALUE_BYTES`) on a character boundary. Set with the other probe results, cleared with them when changed content fails its probe; NULL while the file has no successful probe, or had it before this column existed. A `CHECK` (`files_container_tags_object`) holds it to a JSON object. A reclassification reads it instead of probing again, so a file placed by its tags keeps its place (FR-219) |

**CHECK constraint** (table-level): exactly one of `movie_entry_id` / `episode_id` is set — *unless*
`file_status` is `unknown` (a file the indexer found but could not classify) or `queued` (one it has
not indexed yet), in which case both must be NULL. This is the load-bearing polymorphic-association invariant for the media graph.

**Unique index** on `file_path` (`idx_files_path_unique`): one row per path, whatever its hash. The
same content hash can legitimately appear at more than one path (hardlinks, duplicates) — that is
what duplicate detection reads — but a path is one file. Before issue #181 the only uniqueness was
`(hash_xxh3, file_path)`, and two tasks reconciling one library at once could each insert a row for
one path. Migration `m20261001_000001_files_unique_path` merged the rows a path already had,
keeping — in order — a present row before a missing one, a `known` row before any other status, the
row with the most playback progress, the most recently updated, then the lowest id; each user's
most recently updated progress on the path moved to the kept row, and the other rows were deleted
with their streams. `down()` restores the old index but not the merged rows. Other indexes:
`movie_entry_id`, `episode_id`, `library_id`, `hash_xxh3`.

**Soft delete** (FR-211): the indexer never deletes a `files` row on first sight. A file the scan's
walk or the watcher finds gone is stamped `missing_since`; a row with a stamp is *missing*. Every
read outside the indexer — browse, search, detail sources, streaming, continue-watching, the admin
file count — goes through `FileRepository`'s *visible* reads, which filter `missing_since IS NULL`.
The indexer's *reconcile* reads (`find_by_path`, `find_all_by_library_including_missing`) see
missing rows, so a path that comes back clears the stamp on the same row and keeps its id. The stamp
is written once: marking an already-missing row keeps the first instant, because the grace period
runs from when the file was first found gone. `purge_missing` is the only delete, it removes only
rows that are already missing, and a scan calls it only for rows its walk could vouch for (no walk
error above them, and not refused by the empty-root guard) once they have been missing for
`BEAM_MISSING_FILE_GRACE_DAYS`. The `ON DELETE CASCADE` foreign key from `media_streams`, and the
`ON DELETE SET NULL` one from `watch_state.last_file_id`, therefore fire only on that purge; a
user's resume point belongs to the title and survives even that. A *title* whose every file is missing is hidden from browse and search
by the liveness check above, and retired once its last file is purged.

**Relink** (FR-221): a row follows its file's content within its library — through a move or a
rename, two files swapping names, a rotation, or a rename onto the path of a row already missing. A
path whose content hash (never the unhashed `0`) and `file_size` match a row of the same library
whose own content has left its `file_path` is that row. `FileRepository::relink` takes every such
move of one scan at once, in one transaction: it rewrites `file_path`, `file_size`, `mtime`, `inode` and `ctime` and
clears `missing_since`, so `id`, and with it `watch_state.last_file_id`, `movie_entry_id`/`episode_id` and
`media_streams`, is kept, and the file is not probed or classified again. Because
`idx_files_path_unique` is checked per statement, each relinked row first steps aside to
`<old path>.beam-relinking-<id>` and only then takes its new path, so rows can trade paths and the
index holds at the end; a path held by a row outside the call still fails the index and rolls the
whole call back. A row whose path a relink takes and whose content is nowhere is *displaced*: it
keeps its id and is stamped missing (a first stamp is kept) at `<old path>.beam-displaced-<id>` —
`displaced_path` — a name no scan indexes, having no video extension, and no other row can hold. It
can still be relinked by content, and is purged after the grace period like any missing row; a move
of such a row is reported from the path it was displaced from (`displaced_from`, the inverse), since
the displaced name never existed on disk. The
watcher's candidates come from `find_by_library_and_hash_including_missing`, a reconcile read
served by `idx_files_hash` and scoped to one library: a movie entry belongs to its library, so a
file moved to another library is that library's new file. A row whose file is still at its path is
never a candidate — the new path is a copy, and gets a row of its own. Ties between identical
copies are broken by `WatchStateRepository::last_played_at`, the latest `last_played_at` of the
`watch_state` rows whose last report named the file. The same read declines a replace-by-rename: a relink that would
displace a played row for a row never played is not made, so the path keeps its row, with its new
content read as a change, and the other row is paired elsewhere or marked missing. The rows beneath a directory a watcher event names come from
`find_beneath_including_missing`: one `LIKE` on `file_path` scoped to the library, with the
directory's own `\`, `%` and `_` escaped and a trailing separator, so `S1` never matches `S10`.

### `media_streams`
One row per elementary stream (video/audio/subtitle track) within a `files` row, populated by
`beam-index`'s ffmpeg-based probing at index time.

| Column | Type | Nullable | Notes |
|---|---|---|---|
| `id` | UUID | no | PK |
| `file_id` | UUID | no | FK → `files.id`, cascade |
| `stream_index` | INTEGER | no | container stream index |
| `stream_type` | ENUM (`stream_type`) | no | `video` \| `audio` \| `subtitle` |
| `codec` | TEXT | no | FFmpeg's own codec name, lower case (`"h264"`, `"hevc"`, `"eac3"`, `"truehd"`, `"subrip"`, `"hdmv_pgs_subtitle"`) — never an FFI type; see [ADR-0004](decisions/ADR-0004-never-transcode.md). Rows written before migration `m20261008_000001_tracks_subtitles` held FFmpeg's codec id `Debug` name (`H264`) or the prober's display name (`SubRip`); the migration renamed them ([#189](https://github.com/justin13888/beam/issues/189)) |
| `language` | TEXT | yes | |
| `title` | TEXT | yes | |
| `is_default` | BOOLEAN | no | default `false` |
| `is_forced` | BOOLEAN | no | default `false` |
| `is_hearing_impaired` | BOOLEAN | no | default `false`; the SDH/CC disposition, subtitle only. `false` on a row written before [#189](https://github.com/justin13888/beam/issues/189) until its file is probed again |
| `width` / `height` | INTEGER | yes | video only |
| `frame_rate` | DOUBLE PRECISION | yes | video only |
| `bit_rate` | BIGINT | yes | |
| `color_space` / `color_range` / `hdr_format` | TEXT | yes | video only |
| `channels` | INTEGER | yes | audio only |
| `sample_rate` | INTEGER | yes | audio only |
| `channel_layout` | TEXT | yes | audio only |

Unique index on `(file_id, stream_index)`. Indexes on `file_id`, `stream_type`, `language`,
and `(stream_type, language, file_id)` for the browse language filters (issue #752).

### `sidecar_subtitles`
A text subtitle file beside an indexed video, recorded as a subtitle of that video (issue #184). A
table of its own rather than `media_streams` rows (decision D184-1 on PR #225): `stream_index` is
the container's own index, unique per file and replaced wholesale when a changed file is re-probed,
and every current reader of `media_streams` describes what is inside the container. Written by the
scan and the watcher from what a subtitle's filename says; the file itself is only ever stat-ed by
the indexer. `GET /v1/media/{id}/sources` lists each row as a subtitle track of its video, and the
subtitle routes read the file to serve it, as stored or as WebVTT
([ADR-0020](decisions/ADR-0020-text-subtitle-delivery.md)); a row whose video is missing is not
served. Its `format` maps to the FFmpeg codec name `media_streams.codec` uses: `srt` → `subrip`,
`vtt` → `webvtt`, `ass` → `ass`, `ssa` → `ssa`.

| Column | Type | Nullable | Notes |
|---|---|---|---|
| `id` | UUID | no | PK |
| `file_id` | UUID | no | FK → `files.id`, cascade — the video the subtitle belongs to |
| `library_id` | UUID | no | FK → `libraries.id`, cascade |
| `path` | TEXT | no | unique (`sidecar_subtitles_path_unique`) — the subtitle file; upserted by it |
| `format` | TEXT | no | `srt` \| `vtt` \| `ass` \| `ssa` (a `CHECK`); image formats are not indexed (ADR-0004) |
| `language` | TEXT | yes | ISO 639-2/B, as FFmpeg writes a Matroska track's language |
| `title` | TEXT | yes | what else the name carries (`Commentary`, a BCP 47 region such as `pt-BR`) |
| `is_forced` / `is_sdh` / `is_default` | BOOLEAN | no | default `false` |
| `size_bytes` | BIGINT | no | `CHECK (size_bytes >= 0)`; with `mtime`, what a scan compares to skip an unchanged subtitle |
| `mtime` | TIMESTAMPTZ | yes | whole microseconds, as `files.mtime`: the indexer compares a subtitle's mtime with its row at that precision (`mtime_as_stored`, [#229](https://github.com/justin13888/beam/issues/229)) |
| `created_at` / `updated_at` | TIMESTAMPTZ | no | |

Indexes on `file_id`, `library_id` and `(language, file_id)`, the last for the browse subtitle
language filter (issue #752). A row no scan finds any more, or whose video is no longer
indexed, is deleted outright: nothing references it. Purging a video's `files` row takes its
subtitles with it.

### `file_chapters`
A video file's chapters as its container lists them (issue #265), written whole -- in one
transaction, deleted and reinserted -- each time the file is probed; a changed file whose probe
fails is left with none. `GET /v1/media/{id}/sources` lists them on the file's source and part, and
reads the recap, intro, credits and preview markers from their titles
(`beam_domain::models::chapter::markers_from_chapters`) for every kind `file_markers` keeps none
of. A file indexed before this table has none until its next probe.

| Column | Type | Nullable | Notes |
|---|---|---|---|
| `file_id` | UUID | no | PK (with `chapter_index`); FK → `files.id`, cascade |
| `chapter_index` | INTEGER | no | PK; the chapter's position among the file's, from 0 (`CHECK >= 0`) |
| `start_ms` / `end_ms` | BIGINT | no | milliseconds from the file's start; `CHECK (start_ms >= 0 AND end_ms >= start_ms)` (`file_chapters_span`) |
| `title` | TEXT | yes | the chapter's own title |

### `file_markers`
The skip markers Beam keeps for a video file (issue #332), at most one of each kind: an
administrator's (`PUT /v1/admin/files/{file_id}/markers/{kind}`), or one the background marker
worker (`beam-server/src/services/markers.rs`) detected in the audio the file shares with other
episodes of its season. A kept marker overrides the chapter-named one of its kind
(`beam_domain::models::chapter::resolve_markers`). An administrator's replaces a detected one of
its kind, and no detection replaces it; a detection replaces the file's detected rows in one
transaction, inserting with `ON CONFLICT (file_id, kind) DO NOTHING`.

| Column | Type | Nullable | Notes |
|---|---|---|---|
| `file_id` | UUID | no | PK (with `kind`); FK → `files.id`, cascade |
| `kind` | TEXT | no | PK; `recap` \| `intro` \| `credits` \| `preview` (`file_markers_kind`) |
| `start_ms` / `end_ms` | BIGINT | no | milliseconds from the file's start; `CHECK (start_ms >= 0 AND end_ms > start_ms)` (`file_markers_span`) |
| `source` | TEXT | no | `admin` \| `detected` (`file_markers_source`) |

### `file_marker_detections`
The version of each episode file the marker worker last listened to (issue #332), recorded even when
it found nothing -- or found no audio that decodes -- so a file is decoded again only once its
`files.hash_xxh3` changes. A file that could not be read, or whose season has no other episode
file to compare it with yet, has no row and is tried again on the next pass.

| Column | Type | Nullable | Notes |
|---|---|---|---|
| `file_id` | UUID | no | PK; FK → `files.id`, cascade |
| `file_hash` | BIGINT | no | the `files.hash_xxh3` bits the worker heard |
| `detected_at` | TIMESTAMPTZ | no | |

### `file_trickplay`
What Beam made of one video file's scrub-preview sheets (issue #265), for the content it made them
from. Written by the background trickplay worker (`beam-server/src/services/trickplay.rs`), which
makes the sheets of every present, classified file with a duration whose record is missing or names
another `file_hash` -- one file at a time -- under `BEAM_DATA_DIR/trickplay/{file_id}/{hash}/`, never
beside the library's files (FR-202). Read by the sources route, which offers `trickplay` only when
`file_hash` is the file's current `hash_xxh3`, and by `GET /v1/files/{file_id}/trickplay/{sheet}`.

| Column | Type | Nullable | Notes |
|---|---|---|---|
| `file_id` | UUID | no | PK; FK → `files.id`, cascade -- the sheets' folder is swept once the row is gone |
| `file_hash` | BIGINT | no | the `files.hash_xxh3` bits the sheets were made from |
| `interval_ms` / `tile_width` / `tile_height` / `columns` / `rows` / `tile_count` | INTEGER | yes | the layout; all set and positive, or all `NULL` for a file that gave no sheets -- no video stream, or frames that do not decode -- which is not tried again until its content changes (`file_trickplay_layout`) |
| `generated_at` | TIMESTAMPTZ | no | |

### `applied_nfos`
What each NFO beside the media held when the indexer last applied it (issue #184, FR-219). An NFO
is re-applied exactly when its size or content hash differs from its row, never by comparing its
modification time with a scan's. Classification records the NFOs it reads for a new file; a scan
and a watcher event record the ones they re-apply.

| Column | Type | Nullable | Notes |
|---|---|---|---|
| `id` | UUID | no | PK |
| `library_id` | UUID | no | FK → `libraries.id`, cascade |
| `path` | TEXT | no | unique (`applied_nfos_path_unique`) — the NFO; recorded by it |
| `size_bytes` | BIGINT | no | `CHECK (size_bytes >= 0)` |
| `content_hash` | TEXT | no | XXH3-128 of the NFO's bytes, as hex — tells one version of the file from the next |
| `change_stamp` | TEXT | yes | the NFO's size, modification and change times as a stat reported them; a scan that finds the same stamp does not read the NFO again. NULL where the platform has no change time, or when the NFO was written within two seconds of being read |
| `created_at` / `updated_at` | TIMESTAMPTZ | no | |

Index on `library_id`. The row of an NFO no scan finds any more, or that the watcher reports
removed, is deleted outright.

### `watch_state`
A user's watched state per title (issue #188): one row per (user, movie) or (user, episode) the user
has played or marked, whichever of the title's files they played.

| Column | Type | Nullable | Notes |
|---|---|---|---|
| `id` | UUID | no | PK |
| `user_id` | UUID | no | FK → `users.id`, cascade |
| `movie_id` | UUID | yes | FK → `movies.id`, cascade |
| `episode_id` | UUID | yes | FK → `episodes.id`, cascade |
| `show_id` | UUID | yes | FK → `shows.id`, cascade; the episode's show, denormalised so a show's rows are read, dismissed and collapsed without a join |
| `last_file_id` | UUID | yes | FK → `files.id`, `ON DELETE SET NULL`; the file the last report named, which a client resumes on while it is present |
| `position_secs` | DOUBLE PRECISION | no | default `0`; where to resume. `CHECK` finite and `>= 0` |
| `duration_secs` | DOUBLE PRECISION | yes | the duration the position was measured against. `CHECK` finite and `> 0` |
| `completed` | BOOLEAN | no | default `false`; played. Sticky: a report never clears it, only marking the title unwatched (which deletes the row) |
| `play_count` | INTEGER | no | default `0`, `CHECK >= 0`; one per watch to the end or mark |
| `last_played_at` | TIMESTAMPTZ | no | stamped from the injected clock |
| `dismissed_at` | TIMESTAMPTZ | yes | when the user removed the title from continue-watching |

`CHECK ((movie_id IS NULL) <> (episode_id IS NULL))` and `CHECK ((episode_id IS NULL) = (show_id IS
NULL))`. Unique indexes on `(user_id, movie_id)` and `(user_id, episode_id)` -- the conflict targets
of the upserts -- and indexes on `(user_id, last_played_at DESC, id DESC)` for
history's keyset pages and `(user_id, show_id)`.

A report reaching 95% of the duration (`COMPLETED_THRESHOLD`) sets `completed`, puts the position
back to `0` and counts a play -- unless the row already sat played at `0`, so a player reporting
past the end repeatedly counts once. A report short of the end moves the position and leaves
`completed` alone, so a rewind is a rewatch. Marking a season or show watched writes one row per
episode it has then; a later episode has none.

Continue-watching groups a user's rows by `(movie_id, show_id)` -- a movie, or all of one show's
episodes -- and keeps a group played after its last dismissal (`max(last_played_at) >
max(dismissed_at)`) that is a show, or a movie with a position. A show's row is the episode
`beam_domain::utils::next_up` picks from the show's outline, and a title with no present file to
play is skipped, as is a show whose viewer is caught up. The groups are read newest
`(max(last_played_at), coalesce(movie_id, show_id))` first, 100 at a time, each page seeking past
the last group read rather than skipping an offset; each page's rows and outlines are read in one
query per kind (`WatchStateRepository::find_for_movies` and `find_for_shows`,
`ShowRepository::episode_outlines`), and a request examines at most 1,000 groups. History lists
every row, and skips (but counts) one whose title has no present file. Purging a file keeps the
rows that last played it, without it; deleting a movie or episode takes its rows, so a merge of
two titles by the indexer first carries the retired title's rows onto the kept one
(`WatchStateRepository::carry`), folding a user's two rows into one -- the newer row's position
and file, played if either was, the plays of both. Migration
`m20261011_000001_watch_state` built this table from `playback_progress` (one row per user and
file), merging each user's rows per title -- the newest row's position (clamped to its duration),
duration and file, a tie going to the larger file id, played if any row was, a play per played row
-- playing the rest of the run of each finished multi-episode file as a report now does, and
dropping rows of files that belonged to no title.

### `playback_start_counts` / `playback_rebuffer_counts` / `playback_switch_counts`
Operator-local playback telemetry (issue #143, [ADR-0019](decisions/ADR-0019-telemetry-posture.md)):
daily counters, never events. No column references a user, a file or a title, so there are no
foreign keys and nothing here is a viewing record; the server resolves a reported file to these
dimensions and discards its id before writing.

| Table | Primary key (every column `TEXT NOT NULL` except `day DATE`) | Counters (`BIGINT NOT NULL CHECK (>= 0)`) |
|---|---|---|
| `playback_start_counts` | `day, client_kind, outcome, reason, stage, container, video_codec, audio_codec, height_class` | `count` |
| `playback_rebuffer_counts` | `day, client_kind, container, video_codec, height_class, bitrate_class` | `events`, `total_ms`, and one per duration bucket: `lt_1s`, `s1_3`, `s3_10`, `s10_30`, `ge_30s` |
| `playback_switch_counts` | `day, client_kind, trigger, from_height_class, to_height_class` | `count` |

Absent values are sentinels, not `NULL` (`none` for a stream the file lacks or a start that did not
fail, `unknown` for one the prober could not name), because the key columns are the `ON CONFLICT`
target every write increments through. `playback_start_counts` also checks that `outcome =
'started'` exactly when `reason` and `stage` are `none`. `day` leads every key, which serves both
the report's date range and the daily retention prune (`DELETE ... WHERE day < cutoff`). The
vocabularies themselves are not `CHECK`ed: a new client kind is a code change, not a migration.
A reported batch is written in one transaction, as at most one multi-row upsert per table adding
the batch's tally (`count = count + excluded.count`), so a batch is counted whole or not at all and
its rows are locked in key order.

## Enrichment tables

### `genres` / `movie_genres` / `show_genres`
Populated by the enrichment worker.

`genres`: `id` (PK), `name` (TEXT, unique, not null), `slug` (TEXT, unique, not null).

`movie_genres`: composite PK `(movie_id, genre_id)`, both FKs cascade; index on `genre_id`.

`show_genres`: composite PK `(show_id, genre_id)`, both FKs cascade; index on `genre_id`.

### `people` / `credits`
Populated by the enrichment worker from the matched provider's credits (issue #261), TMDB's or AniList's:
the top 50 of the cast by billing order and the crew in a fixed set of key jobs (director, writers,
producers, composer, cinematographer, editor, and AniList's names for the same places: original
creator, series composition, character design and so on). An AniList title's cast is its Japanese
voices, the only ones cameo asks AniList for. TheTVDB titles get none. A title's credits are replaced whole on each
enrichment that reports them; one whose credits lookup failed keeps the ones it had.

`people`: `id` (PK), `external_ref` (TEXT, unique, not null -- the provider's id for the person,
e.g. `tmdb:287` or `anilist:staff:95061`, so one person is one row however many titles credit them), `name` (TEXT, not null),
`profile_url` (TEXT, the provider's portrait, served through the artwork route), `created_at`,
`updated_at`. GIN trigram index `idx_people_name_trgm` on `name`, for people search's `ILIKE`.

`credits`: `id` (PK), `person_id` (FK `people`, cascade), `movie_id` / `show_id` (FKs, cascade;
exactly one set, `credits_one_title`), `kind` (`cast` or `crew`), `character` and `billing_order`
(cast only, `billing_order >= 0`), `job` (not null for crew) and `department` (crew only); the
`credits_cast_columns` / `credits_crew_columns` checks hold each kind to its own columns. Indexes on
`person_id`, `movie_id` and `show_id`.

### `collections` / `collection_movies`
Populated by the enrichment worker from a matched movie's provider collection (issue #262): today
TMDB's `belongs_to_collection`, such as a franchise. A movie's membership is replaced on each
enrichment of it -- a match reporting no collection takes it out of the one it was in -- and one
whose membership failed to store keeps the one it had.

`collections`: `id` (PK), `external_ref` (TEXT, unique, not null -- the provider's id for the
collection, e.g. `tmdb:2344`, so every movie the provider puts in it joins one row), `name` (TEXT,
not null), `poster_url` / `backdrop_url` (TEXT, the provider's art, served through the artwork
route), `created_at`, `updated_at`. A collection no movie is in any more keeps its row but is
neither listed nor served.

`collection_movies`: `movie_id` (PK, FK `movies`, cascade -- so a movie is in at most one
collection), `collection_id` (FK `collections`, cascade). Index on `collection_id`.

### `metadata_enrichment`
Per-title enrichment queue and status, mirroring `files`' dual-nullable-FK polymorphism (one row per
movie *or* show, never both, never neither).

| Column | Type | Nullable | Notes |
|---|---|---|---|
| `id` | UUID | no | PK |
| `movie_id` | UUID | yes | FK → `movies.id`, cascade — polymorphic target 1 |
| `show_id` | UUID | yes | FK → `shows.id`, cascade — polymorphic target 2 |
| `status` | ENUM (`enrichment_status`) | no | `pending` \| `enriched` \| `unmatched` \| `failed`; default `pending` |
| `attempts` | INTEGER | no | default `0`; incremented on each transient-failure retry |
| `next_attempt_at` | TIMESTAMPTZ | yes | backoff scheduling; NULL when not awaiting retry |
| `enriched_at` | TIMESTAMPTZ | yes | set when `status` becomes `enriched` |
| `match_confidence` | REAL | yes | matcher score (0.0–1.0) for the accepted match |
| `matched_ref` | TEXT | yes | canonical `"provider:id"` string, e.g. `"tmdb:603"` |
| `force_refresh` | BOOLEAN | no | default `false`; set by the re-enrich admin action, cleared once processed |
| `last_error` | TEXT | yes | most recent failure/unmatched detail, for admin triage |
| `locked_fields` | TEXT[] | no | default `'{}'`; the fields an administrator locked, which enrichment leaves as they are (issue #185): `title`, `original_title`, `description`, `year`, `release_date`, `runtime`, `poster`, `backdrop`, `rating`, `genres` -- a `CHECK` (`<@`) holds it to these. External ids are never lockable: they are the match |
| `created_at` | TIMESTAMPTZ | no | |
| `updated_at` | TIMESTAMPTZ | no | when the row last changed: queued, attempted, or locked -- the admin list's order |

**CHECK constraint:** exactly one of `movie_id` / `show_id` is set. Unique indexes on `movie_id` and
on `show_id` guarantee at most one enrichment row per title — a rescan or refresh updates the
existing row, and multiple files mapping to the same title share one row, and they are the
conflict target of the lock upsert. Composite index on `(status, next_attempt_at)` for the
worker's due-row poll, and `idx_metadata_enrichment_list` on `(status, updated_at DESC, id DESC)`
and `idx_metadata_enrichment_recent` on `(updated_at DESC, id DESC)` for the admin list, filtered
by status and not (FR-303).

A lock changes what the next pass writes, not whether one runs: a locked column is left out of
the title's `UPDATE`, and locked `genres` leave the genre links alone. An administrator's
fix-match is not stored here but as the title's pin (`pinned_ref`, `pin_source = 'admin'`), which
the worker fetches by.

## Admin / log tables

### `admin_logs`
Operational event log surfaced in the admin area.

| Column | Type | Nullable | Notes |
|---|---|---|---|
| `id` | UUID | no | PK, default `gen_random_uuid()` |
| `level` | ENUM (`admin_log_level`) | no | `info` \| `warning` \| `error` |
| `category` | ENUM (`admin_log_category`) | no | `library_scan` \| `system` \| `auth` \| `enrichment` |
| `message` | TEXT | no | |
| `details` | JSONB | yes | |
| `created_at` | TIMESTAMPTZ | no | default `now()` |

Indexes: `created_at DESC` (recent-first admin log view), `level`.

### `upload_limits`
The upload limits an administrator set ([streaming.md](streaming.md#upload-limits)). One row at most:
no row means the server's configuration decides, and clearing the limits deletes it.

| Column | Type | Nullable | Notes |
|---|---|---|---|
| `id` | SMALLINT | no | PK; a `CHECK` holds it to `1`, so there is never a second row |
| `server_kbps` | INTEGER | yes | every stream and download together, in kilobits per second; NULL is no limit |
| `per_user_kbps` | INTEGER | yes | each user's streams and downloads together, in the same unit; NULL is no limit |
| `updated_at` | TIMESTAMPTZ | no | |

**CHECK constraints:** each limit is between 500 and 100000000.

### `title_reports`
What users reported wrong with a title (FR-617). A row is one open report: closing it deletes it.

| Column | Type | Nullable | Notes |
|---|---|---|---|
| `id` | UUID | no | PK |
| `user_id` | UUID | no | FK -> `users.id`, ON DELETE CASCADE |
| `movie_id` | UUID | yes | FK -> `movies.id`, ON DELETE CASCADE |
| `show_id` | UUID | yes | FK -> `shows.id`, ON DELETE CASCADE |
| `reason` | TEXT | no | `wrong_title` \| `wrong_details` \| `playback_problem` \| `audio_or_subtitles` \| `other` |
| `note` | TEXT | yes | at most 1000 characters |
| `reported_at` | TIMESTAMPTZ | no | when it was last filed |

**CHECK constraints:** exactly one of `movie_id` and `show_id` is set; `reason` is one of those
listed; the note's length.

Indexes: unique on `(user_id, movie_id, reason)` and on `(user_id, show_id, reason)`, which filing
again upserts on; `(reported_at DESC, id DESC)` for the administrator's pages; `movie_id` and
`show_id` for the cascades. A report goes with its title, so one of two titles a scan merges loses
its reports.

### `link_nonces`
The nonces that the linked Stacks server's signed requests have spent
([ADR-0030](decisions/ADR-0030-stacks-link.md)). Kept here and not in memory, so that a request
cannot be replayed across a restart.

| Column | Type | Nullable | Notes |
|---|---|---|---|
| `fingerprint` | TEXT | no | PK with `nonce`; the key fingerprint of the server that signed |
| `nonce` | TEXT | no | |
| `keep_until` | TIMESTAMPTZ | no | when the request is refused for its age instead, and the row may go |

Index: `keep_until`, for deleting the rows that have passed it, once a minute. Only a request whose
signatures and body were verified adds a row.

### `stacks_pairings`
The link each user has begun and not completed
([#725](https://github.com/justin13888/beam/issues/725)). At most one, and it goes with the session.

| Column | Type | Nullable | Notes |
|---|---|---|---|
| `user_id` | UUID | no | PK, FK → `users.id` CASCADE |
| `session_id` | UUID | no | FK → `sessions.id` CASCADE; the only session that can complete it |
| `code_hash` | TEXT | no | unique; SHA-256 of the code, in hex |
| `expires_at` | TIMESTAMPTZ | no | ten minutes after the code was made, and again after it was spent |
| `link_id` | UUID | yes | unique; the link Stacks spent the code for, pending from then on |
| `account_id`, `account_name` | TEXT | yes | the Stacks account; a CHECK has both set with `link_id` or none |

### `stacks_links`
The links between users' accounts and accounts on the connected Stacks server. A row outlives its link only
until Stacks has heard that it ended.

| Column | Type | Nullable | Notes |
|---|---|---|---|
| `id` | UUID | no | PK; the link's id in both servers |
| `user_id` | UUID | no | FK → `users.id` CASCADE |
| `account_id`, `account_name` | TEXT | no | the Stacks account's id, opaque here, and its name when it was linked |
| `linked_at` | TIMESTAMPTZ | yes | NULL for one that ended while it was pending |
| `ended_at` | TIMESTAMPTZ | yes | NULL while active; a CHECK has at least one of the two set |

Indexes: unique on `user_id` and on `account_id` where `ended_at IS NULL`, so an account on either side has one
active link.

### `stacks_outbox` / `stacks_title_changes` / `stacks_seen_events` / `stacks_asked_titles`
What keeps a linked user's watched titles and resume positions the same on both servers
([#726](https://github.com/justin13888/beam/issues/726),
[#727](https://github.com/justin13888/beam/issues/727)). Every row belongs to a link (`link_id`, FK →
`stacks_links.id` CASCADE), so a user without one has none. A title is a `movie_id` or an `episode_id`,
exactly one by a CHECK, and its rows go with it (CASCADE).

**`stacks_outbox`**: the changes Stacks has yet to hear of, deleted once it has.

| Column | Type | Nullable | Notes |
|---|---|---|---|
| `seq` | BIGINT | no | PK, identity; the order they are sent in |
| `id` | UUID | no | unique; the event's id, the same each time it is sent |
| `movie_id`, `episode_id`, `show_id` | UUID | yes | the title; `show_id` with an episode only |
| `at` | TIMESTAMPTZ | no | when it changed |
| `is_play` | BOOLEAN | no | played |
| `is_progress` | BOOLEAN | no | default `false`; its resume position changed. Never with `is_play`; with neither, the title was unwatched |
| `watched_at` | TIMESTAMPTZ | yes | when it was played; NULL when that is not known, as for a mark by hand |
| `by_hand` | BOOLEAN | no | default `false` |
| `plays` | INTEGER | yes | `CHECK > 0`; the title's total, as a new link sends it. NULL for one play |
| `position_ms` | BIGINT | yes | `CHECK > 0`; where the title was stopped, in `file_id`. NULL when the position was cleared |
| `duration_ms` | BIGINT | yes | `CHECK > 0`; the length `position_ms` was measured against |
| `file_id` | UUID | yes | FK → `files.id`, `ON DELETE SET NULL` |
| `not_before` | TIMESTAMPTZ | yes | set for a position and nothing else, by a CHECK: when it may be sent |

One position waits per title. A new one takes the old one's place, under an id of its own, and its
`not_before`; the first waits 30 seconds (`POSITION_INTERVAL`). Handing a position out to be sent moves its
`not_before` 30 seconds on. So a title being played is sent at most that often, a later report never puts it
off, and the place where it was stopped is sent in the end.

**`stacks_title_changes`**: `changed_at`, when the title was last watched or unwatched, and `cleared_at`, when
its resume position was last cleared, unique per link and title. At least one is set. They outlive the
`watch_state` row, so an older play or position that arrives late does not undo an unwatching or a clearing.
When a position was reached is the row's `last_played_at`.

**`stacks_seen_events`** (PK `(link_id, event_id)`): the events of Stacks that were dealt with.

**`stacks_asked_titles`**: the titles both servers have compared, unique per link and title, with the
external ids each had then (`named`). A title without a row, or with other ids now, is asked for. That
covers every way a title is added, matched or merged, without any of them knowing of Stacks.

A change to `watch_state` and its rows here are one transaction, which first locks the user's row
(`FOR NO KEY UPDATE`). So no play falls between a new link's history and its first event, and a change made
here and one that arrives are never decided on the same old state. Making a link writes one outbox row for
each watched title and then one for each position, so a restart does not lose the first merge. Links made
before positions were synced have none of those: the migration that added them
(`m20270102_000002_stacks_positions`) empties `stacks_asked_titles` instead, and comparing every title again
exchanges them both ways. Where the indexer merges two titles,
`WatchStateRepository::carry` moves these rows with the watched state, and has the title that stays asked
for again, because Stacks may never have heard of the other's history. A merge changes every user's rows, so
it first locks all users with a link.

Both sides' changes meet in `beam_domain::models::watch_sync::SyncedTitle`: a play that is not older than the
last unwatching counts, and an unwatching that is newer than the last change forgets the title. A whole
history, as a first link sends it, is taken only by a server where the title is not watched: added to
another, the same plays could count twice. A position is taken only when it is newer than everything done to
the title here, and finishing or unwatching a title clears an older one. When the two compare a title and
Stacks still has a position that is older than its clearing here, Beam tells it of the clearing.

Stacks is told a position in the whole title, with the title's length, and answers in the same terms
(`beam-server/src/services/stacks_link/positions.rs`); for a movie in parts, Beam converts it from and to one
part. One that arrives is placed in a source whose length differs by at most 5% of the longer, the last
played if it fits and else the closest, and no further than its end. If no source fits, it is from another cut
and is dropped.

## Invariants

- **Files dual-FK CHECK:** a `files` row has `movie_entry_id` XOR `episode_id` set, unless
  `file_status` is `unknown` or `queued`, in which case both are NULL — enforced at the database level, not just
  in application code.
- **Enrichment dual-FK CHECK:** `metadata_enrichment` has `movie_id` XOR `show_id` set, always (no
  "unknown" escape hatch — a queue row is only ever created for a title that already exists).
- **One file per `file_path`:** a path is one row, whatever its content, while the same hash may sit
  at many paths. The indexer also serialises every scan and watcher reconcile of a library, so it
  never races itself to the insert.
- **One entry per `(library_id, movie_id, edition)`:** editions are a per-library, per-movie
  namespace.
- **The primary source is ranked, not stored:** which of a movie's or an episode's files plays by
  default is decided when read (`beam_domain::utils::source_rank`) -- the default edition, then the
  tallest picture, the highest video bit rate, the largest file, the lowest file id -- so no row can
  hold a stale choice. `files.is_primary` and `movie_entries.is_primary`, which the indexer wrote
  `true` to every row of and nothing read, were dropped for it
  ([#189](https://github.com/justin13888/beam/issues/189)). The parts of a movie split across
  files (`files.part_number`) in one entry and one folder are one source, stacked when read
  (`stack_parts`) and ranked by the first part's picture and all the parts' size
  ([#233](https://github.com/justin13888/beam/issues/233)).
- **One title per pin:** `movies.pinned_ref` and `shows.pinned_ref` are unique, so a provider id an
  NFO names pins at most one movie and one show.
- **One sidecar subtitle per path:** `sidecar_subtitles.path` is unique.
- **One applied-NFO record per path:** `applied_nfos.path` is unique.
- **One season per `(show_id, season_number)`, one episode per `(season_id, episode_number)`:**
  prevents duplicate rows on rescans.
- **`users` identity is `(oidc_issuer, oidc_subject)`, not a password:** no end-user credential is
  stored in Postgres at all; `beam-server` never sees or stores a password.
- **`sessions.token_hash` is the only session-lookup key,** and it is a hash — a Postgres dump or
  backup leak does not by itself expose valid sessions.
- **Read-only media filesystem:** not a table-level constraint, but a whole-system invariant that
  bounds what `files.file_path` can ever be used for — read access only, never write. See
  `security.md`.
