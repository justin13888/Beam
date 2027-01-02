# Beam — Product Requirements

## Vision

**Your video, anywhere, securely.** Beam is a self-hosted media server for homes, home labs and small
teams. It indexes a read-only media library, enriches it with rich metadata, and serves it to its own
clients over a small, clean domain API, at home and away from it.

What Beam says about itself in public leads with what a reader can check: sign-in only through the
operator's own identity provider, no session in any URL, a library that is never written to, and original
quality. It makes no comparison with other products.

**The server does not transcode media.** Format
handling belongs to the client (the browser direct-plays the source format) and quality selection
belongs to the library (operators index additional pre-encoded file versions of the same title).
See [ADR-0004](../architecture/decisions/ADR-0004-never-transcode.md).

Beam ships three clients: the `beam-web` web application, the reference implementation of the domain
API; `beam-android`, a native Android client for phone and tablet; and `beam-apple`, a native
SwiftUI client for iOS, iPadOS and macOS. All three are built against the same domain API (see
NFR-6xx in `non-functional.md`). `beam-android` also runs on Android TV and Google TV, for signing in,
browsing, searching and watching with a remote, but only debug builds offer it to a television until
it has been tried on a real one. tvOS remains outstanding; see
[Out of scope](#out-of-scope-tracked-in-issues).

Native clients exist for a specific reason rather than as a matter of taste. Beam direct-plays, so
whether a title plays at all is decided by what the client can decode; a browser without an HEVC or
AV1 decoder simply fails on a file a phone would play in hardware. The logic that makes that
decision is shared across native clients by `beam-client-core`, a Rust crate consumed over UniFFI —
see [ADR-0012](../architecture/decisions/ADR-0012-native-client-rust-core.md).

## Personas

**Self-hoster / administrator** — runs the Beam server, typically on home-lab hardware. Owns the
media filesystem and the Beam data directory. Configures library root paths, triggers and monitors
scans, manages access (OIDC identity provider configuration, including the claim that grants admin —
`BEAM_OIDC_ADMIN_CLAIM`),
and triages enrichment or indexing failures. Interacts with Beam through the admin area of the web
client, server environment variables, and logs.

**End user / viewer** — a household or organization member who logs in via the configured identity
provider and consumes media: browses libraries, searches, views details, plays or downloads files,
and resumes partially watched content. Has no visibility into filesystem layout or server internals.

## The three delivery scenarios

Every piece of media Beam serves is delivered under exactly one of three scenarios. These are
first-class domain concepts — the domain model, API surface, and client UI are organized around them
([ADR-0004](../architecture/decisions/ADR-0004-never-transcode.md)).

| Scenario | Trigger condition | What the server does | What the client does |
|---|---|---|---|
| **Full download** | User explicitly requests a file for offline use | Serves the file's bytes as an `attachment` download over HTTP, honoring Range requests for resumable downloads | Issues a normal browser download; no player involved |
| **Direct-play streaming** | Common case: adequate bandwidth, user presses play | Serves the original file's bytes byte-for-byte over HTTP Range requests; no transcoding, remuxing, or format conversion | Player (Vidstack) requests byte ranges and decodes the source format natively in-browser |
| **Source selection (constrained bandwidth / high latency)** | User (or client) chooses a lower-quality existing version of the same title | Resolves the request against a different `files` row already indexed under the same `movie_entries`/`episode`; the "lower quality" stream is itself direct-play against a smaller pre-existing file | Presents a source-quality picker enumerating the available file versions and switches playback to the selected file |

Scenario (c) depends on the library already containing multiple indexed file versions of the same
logical title. Beam does not create those versions; it only lets the client choose among whatever
the operator has indexed. This is how Beam supports low-bandwidth delivery without a transcoder,
for movies and episodes alike: a second file for an episode attaches to the existing episode as
another source ([#142](https://github.com/justin13888/beam/issues/142)).

## What Beam delivers

- A single modular-monolith server binary (`beam-server`): HTTP API, OIDC auth, in-process indexing
  and enrichment, direct-play streaming
  ([ADR-0001](../architecture/decisions/ADR-0001-modular-monolith.md)).
- Two supported deployments of that one server process: Compose on a single host, and Kubernetes
  through the Helm chart in `charts/beam`
  ([ADR-0018](../architecture/decisions/ADR-0018-kubernetes-helm-chart.md)).
- A single OpenAPI-first REST API
  ([ADR-0010](../architecture/decisions/ADR-0010-openapi-3-2-kynos.md)),
  with real-time scan and enrichment progress over Server-Sent Events (SSE).
- OIDC-only authentication via the backend-for-frontend (BFF) pattern, with JIT user provisioning
  and admin-role determination from a configured ID-token claim
  (`BEAM_OIDC_ADMIN_CLAIM`/`BEAM_OIDC_ADMIN_VALUE`), recomputed on every login so the role is
  revoked as well as granted (FR-106,
  [ADR-0003](../architecture/decisions/ADR-0003-oidc-bff-auth.md)).
- Rich metadata enrichment (posters, backdrops, descriptions, ratings, genres, release dates,
  season/episode titles) via the `cameo` crate (TMDB, AniList and TheTVDB), run as an
  asynchronous background pipeline after indexing
  ([ADR-0006](../architecture/decisions/ADR-0006-cameo-enrichment.md)).
- A web client covering: OIDC login, library browsing, movie and show/season/episode detail pages,
  direct-play playback with a source-quality picker, resume playback with a continue-watching row,
  server-side instant search (Postgres `pg_trgm`), full-file download, and an admin area (library
  management, scan progress, enrichment status and manual re-enrich, log viewing).
- Watching a movie or an episode together from different places, in the web client: signed-in users of
  one server share play, pause and seek, each streaming their own file
  ([ADR-0028](../architecture/decisions/ADR-0028-watch-together.md)). Not guests without an account, and
  no voice, video or chat.
- In-process per-client token-bucket rate limiting on the OIDC login/callback and device-login
  endpoints and on the browse and people-search endpoints, tunable and switchable via
  `BEAM_RATE_LIMIT_*` (NFR-107). Streaming and download are deliberately excluded, because a player
  legitimately bursts range requests.
- Operator-tunable enrichment: batch size, interval, minimum match confidence and metadata
  language, via `BEAM_ENRICH_*` and `BEAM_METADATA_LANGUAGE`.
- A security posture in which no bearer or session tokens ever appear in a URL or query string, CSRF
  is defended via SameSite cookies plus Origin/Referer validation, and all admin-only mutations are
  gated by role, not merely by authentication. See `non-functional.md` NFR-1xx.

## Out of scope (tracked in issues)

- Transcoding and server-side remuxing. Neither is offered today
  ([ADR-0004](../architecture/decisions/ADR-0004-never-transcode.md)). Transcoding may become an option,
  off by default, for links that no existing version fits; no design is chosen
  ([#704](https://github.com/justin13888/beam/issues/704)).
- Remaining native client: the tvOS remainder of
  [#66](https://github.com/justin13888/beam/issues/66). Android mobile
  [#67](https://github.com/justin13888/beam/issues/67) and Apple iOS/macOS
  [#66](https://github.com/justin13888/beam/issues/66) have shipped. It inherits
  `beam-client-core` and signs in by the device authorization grant
  ([#151](https://github.com/justin13888/beam/issues/151)); it is further held back by
  `aarch64-apple-tvos` being a Tier 3 Rust target.
- Administration and downloads on a television, which the Android TV form factor leaves out
  ([#65](https://github.com/justin13888/beam/issues/65)).
- Browser playback reach beyond what the browser decodes natively: the rest of the
  [browser matrix](../browser-matrix.md), which so far covers Linux without a GPU
  ([#792](https://github.com/justin13888/beam/issues/792)), and TrueHD and DTS-HD
  sound, whose patent position is not clear
  ([ADR-0027](../architecture/decisions/ADR-0027-browser-audio-decoders-and-drawn-subtitles.md)).
  `beam-web` plays Matroska the browser cannot open ([ADR-0025](../architecture/decisions/ADR-0025-browser-matroska-playback.md)), decodes DTS and
  AC-3 where the browser does not, and draws ASS, PGS and VobSub subtitles.

## Non-goals

- Adaptive-bitrate streaming (HLS/DASH) — rejected, since packaging Beam's
  containers into segments is remuxing and independently indexed encodes cannot switch seamlessly
  ([ADR-0014](../architecture/decisions/ADR-0014-adaptive-streaming-rejected.md)).
- Non-Postgres storage backends.
- Full-text or fuzzy search beyond `pg_trgm` similarity matching.
- Watch-history analytics or recommendations. Opt-in, operator-local playback telemetry (FR-511)
  is not watch history: it keeps daily counts of failures, rebuffers and source switches by codec
  and client kind, with no user, file or title
  ([ADR-0019](../architecture/decisions/ADR-0019-telemetry-posture.md)).
- Syncing watch history with trackers (Trakt, AniList, SIMKL and the like), and importing it from
  another media server. Tracking belongs to Beam's sister project,
  [Stacks](https://github.com/justin13888/Stacks), and requests for either go there. Beam syncs
  with one Stacks server and nothing else: a user who linked their accounts has the same watched titles and
  resume positions on both ([ADR-0030](../architecture/decisions/ADR-0030-stacks-link.md)).
- A Jellyfin-compatible API. Jellyfin's clients put a long-lived access token in media URLs, which
  NFR-102 forbids. Beam's own clients use the domain API, and a player Beam does not drive gets a
  media grant for one file
  ([ADR-0022](../architecture/decisions/ADR-0022-signed-media-grants.md)).

## Cross-references

See `functional.md` for numbered, testable functional requirements (FR-1xx through FR-7xx) and
`non-functional.md` for cross-cutting quality attributes (NFR-1xx through NFR-6xx).
