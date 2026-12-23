# ADR-0010: REST/OpenAPI 3.2 on Kynos

## Status

Accepted, and implemented. Supersedes ADR-0002 while retaining its REST-only decision. Kynos 0.1.0
replaced Salvo in [#118](https://github.com/justin13888/beam/issues/118) and is the deployed HTTP
runtime; the version in use is the `kynos` requirement in the workspace `Cargo.toml` (0.6 at the
time of writing). "Outcomes" below records the readiness gates' status, what shipped, and where it
differed from the decision text, which is left as written. The gate-by-gate readiness contract this
decision referred to lived in `docs/architecture/kynos-migration-readiness.md` until its live status
was folded in here; git history keeps the original.

## Context

ADR-0002 removed Beam's parallel GraphQL API because the server and its controlled clients were
maintaining two schemas, two generated clients, and two authorization paths without gaining a
needed query capability. The remaining REST implementation still has avoidable duplication:
runtime routes, endpoint annotations, response rendering, and OpenAPI metadata can disagree.
Salvo types also reach into `beam-auth`, API DTOs, tests, and server startup.

The current and planned clients have finite, shared read facades:

| Facade | Shared client need |
|---|---|
| Identity | Current user and session management |
| Discovery | Media summaries with typed search, filters, sorting, and pagination |
| Detail | Movie/show metadata, with unbounded children exposed as paginated subresources |
| Playback | Source capabilities, direct play, download, progress, and history |
| Administration | Libraries, users, status, logs, and background-work state |
| Live state | One-way scan and enrichment events |

Android, Apple, TV, mobile, and web clients differ in presentation, codec support, and device
authentication. None needs client-selected traversal of the domain graph. Beam's expected traffic
also does not make GraphQL performance an architectural concern.

OpenAPI 3.2 can describe sequential media, including `text/event-stream`, through `itemSchema` and
can describe JSON encoded in an SSE event's `data` field through `contentMediaType` and
`contentSchema`. Existing client tooling does not yet implement all of that model, but Beam controls
`spargen` and can carry a fork of the TypeScript tooling.

Kynos is the intended replacement for Salvo, but it is still under development. Adopting it before
its contract, streaming, and test facilities are complete would move missing framework behavior
into Beam and defeat the purpose of the migration.

## Decision

Beam will expose one REST API under `/v1`, described by one OpenAPI 3.2 document.

- Collections return purpose-built summaries; resource endpoints return canonical details;
  unbounded relationships use paginated subresources.
- Filtering, sorting, and pagination use finite typed parameters. Beam will not grow a generic
  `fields`, `include`, or `expand` query language.
- GraphQL is not part of the architecture. A future exception requires a new ADR demonstrating a
  runtime-variable, multi-relationship read that otherwise requires client-specific endpoints or
  dependent request chains. Such an exception is read-only; mutations, authentication, files, and
  events remain REST.
- Scan and enrichment events remain SSE because the channel is one-way. The OpenAPI 3.2 response
  describes the SSE envelope and the JSON event payload, and generated clients expose a typed
  asynchronous event sequence.
- Kynos will replace Salvo only after every mandatory item in the readiness specification is
  implemented and verified at a pinned Kynos revision.
- Kynos owns the HTTP runtime and contract derivation, but its types remain in `beam-server`'s HTTP
  adapter. `beam-auth`, services, repositories, and domain crates remain framework-independent.
- The browser toolchain will use a fork of the `openapi-ts/openapi-typescript` repository first.
  Beam will pin and validate that fork before proposing its OpenAPI 3.2/SSE changes upstream.
  Beam returns to upstream releases only after those changes are released.
- `spargen` must independently support the same OpenAPI 3.2 and typed-SSE fixtures before a native
  Rust-core client depends on the new contract.

The Kynos migration preserves `/v1`. Correcting documented status codes, response schemas, security
metadata, and SSE metadata does not justify a second API version.

## Consequences

Beam retains one API style and gains a single source for routing, runtime types, and OpenAPI. SSE
remains code-generated rather than a permanent handwritten exception. Kynos becomes intentional
high coupling at the HTTP edge, but does not enter the domain or service layers.

The intentional cost is a document only 3.2-aware tooling can read. `spargen` was already
3.2-aware; the browser toolchain was not, and still is not. Beam absorbed that by standing
`beam-web` down rather than by blocking the server — see "Outcomes".

## Outcomes

What shipped, and where it differs from the decision above.

| Readiness gate | Status |
|---|---|
| Contract and OpenAPI 3.2 | Met: `routes::create_router` is the one declaration; `Router::build` dispatches from it and `Router::openapi_as(SpecVersion::V3_2)` describes it, and `build` refuses a router it cannot describe |
| HTTP runtime | Met: state arrives through `Inject<T>`, so a missing dependency is a compile error rather than a run-time `500` |
| Server-Sent Events | Met: `Sse<S>` describes the stream with `itemSchema` and its `data` with `contentMediaType`/`contentSchema`, and authenticates before the stream is committed |
| Ranged media delivery | Met: both file operations, and their `HEAD`s, are served by Kynos's `Served` engine over a `ByteSource`; the per-request media type ([getkono/kynos#1115](https://github.com/getkono/kynos/issues/1115)) closed with Kynos 0.5.0 |
| Cookies, rate limiting, and testing | Met, differently: Beam supplies the token bucket through Kynos's `RateLimitPolicy` seam (below), and the conformance test checks the operation set against the committed contract (below) |
| Browser toolchain | Met for the document, not for SSE: `openapi-typescript` reads 3.2 once `@redocly/openapi-core` is at 1.34.22, with no fork; it does not model `itemSchema`, so there is no typed subscription |
| `spargen` | Met: `beam-client-core` generates its client with the `spargen` its `Cargo.toml` names (0.6 at the time of writing) |
| Coupling boundary | Met: `kynos` is a dependency of `beam-server` alone, and `beam-auth` has no transport feature left |

- **Kynos arrived as a crates.io release, not a pinned revision.** The decision text required a
  pinned Kynos revision because Kynos was pre-release when this was written. 0.1.0 published, so the
  dependency is a version requirement like any other and the pin is moot. That is now the standing
  policy for both first-party tools: Beam tracks `kynos` and `spargen` as crates.io version
  requirements, not git revisions. A gap still goes upstream first, but Beam consumes the fix from a
  release rather than pinning the revision that carries it -- a git pin takes an unreviewed slice of
  upstream `master` along with the one fix, which is how a dependency stops being a decision.
- **`/metrics` is described, not hidden.** Under Salvo it was a plain handler `merge_router` could
  not see, so it stayed out of the spec by accident of the framework. Kynos routes and describes
  from one declaration, and the only ways to keep it out are the `unchecked` feature — which stamps
  the *whole* document non-authoritative to hide one path — or a second listener on its own port.
  It carries an `internal` tag instead, which satisfies the readiness contract's requirement that
  internal routes be explicitly marked. It also answers `503` when `BEAM_ENABLE_METRICS=false`
  rather than 404ing, because the router's shape — and therefore the exported description — must not
  depend on deployment configuration.
- **Beam kept its own rate-limit algorithm.** Kynos's shipped limiter reads `SystemTime::now()`
  inline with no clock seam, and `beam_domain::services::Clock` is the workspace's canonical time
  seam. Beam implements Kynos's `RateLimitPolicy` — the seam provided for exactly this — over its
  existing token bucket. The framework owns the rendering: a `429` is an RFC 9457 problem document
  with `X-RateLimit-Limit`/`-Remaining`/`-Reset`.
- **One error envelope, not three.** Kynos renders every failure, its own extractor rejections
  included, as an RFC 9457 problem document, and offers no hook for a second shape. The four error
  enums rendering three body shapes recorded in
  [#123](https://github.com/justin13888/beam/issues/123) collapsed into one family, and several
  statuses that existed only at run time — the same-origin `403`, `Set-Cookie` on the auth
  operations, the SSE `200`'s content type — now appear in the document.
- **The browser fork turned out to be a dependency bump.** `openapi-typescript` 7.13.0 cannot read a
  3.2 document at all: it delegates to `@redocly/openapi-core` 1.34.8, whose `detectSpec` knows only
  3.0 and 3.1. `beam-web` was stood down, its `ts:typecheck`/`ts:test` gates off, until
  [#146](https://github.com/justin13888/beam/issues/146): Redocly 1.34.22 accepts 3.2, inside
  `openapi-typescript`'s own `^1.34.6` range, so a root `overrides` floor was enough to regenerate
  the client and restore the gates without a fork. Redocly reads 3.2 as 3.1, so the SSE
  `itemSchema` stays unmodelled in the TypeScript types.
- **`/v1` is preserved in path and method; names are not.** Every operation the Salvo server served
  is served, with two `HEAD` operations added for ranged delivery. Operation IDs and schema keys
  were renamed (`getAdminEvents`, `MediaMetadata`), so generated clients are regenerated rather than
  kept. Correcting the description was the point; renaming its keys is the accepted cost.
- **The router/document conformance test changed subject.** `routes/contract_tests.rs` parsed
  Salvo's router `Debug` output to prove the route table and the merged document agreed, because
  under Salvo they were two passes. Kynos derives both from one walk of `create_router`, so that
  comparison could no longer fail and was deleted. What replaced it in the same file is not a
  tautology: it asserts that the router describes itself with no violations, and that the set of
  operations it describes equals the one the committed contract (`beam-web/openapi.json`) was
  generated from, so a route added without regenerating the clients fails a test.
- **Route tags are the route's own.** Kynos 0.1 accepted a route-level `tag = ...` and dropped it
  (getkono/kynos#94), so tags were first declared on group scopes; Kynos 0.2 applies the route's
  tag, so `/v1` is mounted flat and a `Group` exists only where operations share an interceptor.
- **A file outside its library root is not a `403`.** It answers exactly as a file missing from
  disk -- `404` `source-file-missing` -- so the response does not reveal that the path exists (see
  `security.md`).
- **Kynos supplies more of the edge than planned.** `Docs::scalar()` serves the UI at `/openapi`
  and the document at `/api-doc/openapi.json` (both described as operations), `Cors` is a Kynos
  interceptor, `TrustedProxies` a dispatch-time policy and `Shutdown::signals()` registers the OS
  signals. Beam keeps the same-origin CSRF interceptor and the Prometheus recorder.
