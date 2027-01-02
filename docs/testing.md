# Testing

## The zero-dependency mandate

`AGENTS.md` (checked into the repo root, symlinked as `CLAUDE.md`) states the project's testing
mandate directly:

> The whole strategy rests on one invariant: **`cargo test --workspace` passes with zero
> infrastructure** -- no Postgres, no Docker Compose, no network (NFR-201).

This is restated as a normative requirement in `docs/requirements/non-functional.md` (NFR-201): the
full Rust workspace suite passes with zero external infrastructure running — no Postgres, Docker
Compose, or network access. It is a hard architectural invariant, enforced by construction (trait
boundaries at every external dependency) rather than by discipline alone, and it is what keeps the
suite fast enough to run on every save and every push without a compose stack.

## How the mandate is achieved

**Trait-based abstraction and dependency injection.** Every external boundary — database access
(`beam-entity`), filesystem I/O, and external network calls (the OIDC provider, TMDB/AniList via
`cameo`) — is abstracted behind a Rust trait (NFR-202). Services and handlers receive their
dependencies as `Arc<dyn Trait>` or generic bounds, never a concrete infrastructure type. The
service layer has no knowledge of web-framework request/response types (see
`docs/architecture/overview.md`), so it can be exercised directly in tests without a running HTTP
stack.

**Fakes over mocks.** For complex, stateful dependencies — a media/library repository, a session
store — the project prefers a robust, stateful `InMemory*` struct over a mocking framework
(NFR-203). These fakes hold real state across calls within a test, so a test can insert a record
through one trait method and assert its presence through another, exercising real state-machine
behavior rather than a canned sequence of expectations. `mockall` is reserved for simple, strict
contract verification — asserting that a method was called with specific arguments a specific
number of times — not for simulating multi-step state transitions.

**Subcutaneous end-to-end tests.** Core request-handling flows are tested by instantiating the real
in-process router/service graph with fakes wired in at the trait boundaries, then driving it with
programmatic HTTP requests through `kynos::test::TestClient` — which dispatches in process, without
binding a port — and asserting on both the HTTP response and the resulting state mutation
(NFR-204). This style — real routing, real
handler code, real service logic, fake infrastructure below the trait line — is deliberately
favored over deep unit-level mocking because it exercises the composition of components the way
production traffic does, while remaining hermetic. OIDC login/callback/logout, media
browse/detail/sources, library CRUD, search,
playback-position updates, streaming Range handling, and admin actions are all covered this way.

**Edge cases as tests, not manual QA.** Any scenario that would otherwise require manual
verification — a missing file, a corrupted or unreadable media entry, a database-call failure, an
expired session, an unauthorized admin action — is codified as a unit test by configuring the
relevant injected trait to return the corresponding `Result::Err` (NFR-205). If a bug class can be
reached by making a fake return `Err` instead of `Ok`, it belongs in the test suite.

**Test data builders.** Domain entity test data is constructed via builder patterns and shared
fixture helpers under the `test-utils` feature (NFR-207), rather than ad hoc struct literals
duplicated across test files. `ServerConfig` implements `Default` derived from its own
`#[config(default = ...)]` attributes, so a test writes only the fields it cares about
(`ServerConfig { video_dir, ..Default::default() }`) and adding a configuration field does not
touch a single test.

**Shared repository contracts.** Each repository/store trait has one behavioural contract, written
purely against the trait, and instantiated over every implementation of it — the in-memory double
(hermetic, always run) and the SQL implementation against a real Postgres (`pg-integration`). This
is the one legitimate exception to "never test the double": the same assertions constrain both, so
a divergence between the fake and production fails instead of drifting. Writing the first two of
these immediately found two such divergences — an in-memory session store that listed expired
sessions the SQL one filtered out, and one that echoed the caller's `created_at` back instead of
stamping its own. The contracts live beside the traits they constrain, in
`beam-domain/src/repositories/contract/` and `beam-auth/src/utils/contract/`, one file per
contract.

**Time is injected, never slept through.** Every store and service that stamps or compares a
timestamp takes a `Clock` (`beam-domain/src/services/clock.rs`). One trait covers both time bases:
wall-clock `now()` for persisted rows and rescan cadence, monotonic `monotonic()` for elapsed
intervals in the rate limiter. A test advances a `TestClock`; nothing in the suite sleeps. That is
what makes a 14-day session idle-expiry or a one-hour rescan interval testable at all.

All Rust tests are inline `#[cfg(test)]` modules or sibling `*_tests.rs` files, run via `mise run
rust:test`, which wraps `cargo test --workspace` and vendors FFmpeg on hosts without the system
development libraries (see
[ADR-0007](architecture/decisions/ADR-0007-vendored-ffmpeg-local-dev.md)). `beam-entity` and
`beam-migration` have no unit tests by design: they are pure data-shape/DDL layers with no
business logic.

## Web test stack

`beam-web` uses:

- **Vitest** as the test runner (`beam-web/vitest.config.ts`, jsdom environment).
- **Testing Library** (`@testing-library/react`, `@testing-library/user-event`,
  `@testing-library/jest-dom`) for component-level rendering and interaction assertions.
- **MSW** (Mock Service Worker) to intercept HTTP calls at the network layer, so component and hook
  tests exercise real client code (the generated `openapi-fetch` client) against a programmable
  fake HTTP layer rather than a real backend — the frontend equivalent of the Rust trait-fake
  pattern. Shared handlers live in `beam-web/src/test/`.

Coverage spans the pure modules (`src/hooks`, `src/lib`), the components, and the route components,
which are exercised through the shared harness in `beam-web/src/test/harness.tsx`. `renderRoute`
mounts the **generated route tree** over `createMemoryHistory` with a real `AuthProvider` and
`QueryClientProvider`, so `beforeLoad` guards, `validateSearch` parsers, loaders and
`errorComponent` wiring all execute. Requests are asserted as sent (`src/test/requests.ts`
records each one the moment it is handed to `fetch`, as the client built it) rather than against a mocked client's call arguments, and every
handler and factory is typed against `components["schemas"]` from the generated client.

Because a route is not on screen until the auth check and the page's own query have both
round-tripped through MSW, waits are slow under host load. Testing Library's `asyncUtilTimeout` is
15s (`src/test/setup.ts`), and vitest's `testTimeout` and `hookTimeout` are 30s
(`vitest.config.ts`). The second must stay above the first: at vitest's 5s default a loaded run
killed tests before their own waits could expire, and a different handful failed each time (#480).
A genuine break still fails fast, at the 15s wait.

Nothing mocks `@tanstack/react-router` or `@/lib/apiClient`. Two collaborators are still
substituted, both for environment reasons rather than convenience: Vidstack's `<MediaPlayer>`,
which needs a real media element (its own logic is extracted into `playerHandlers` and tested
directly), and `useAdminEventStream`, which needs `EventSource` (tested on its own).

Getting there required a production fix worth recording: `openapi-fetch` captures `globalThis.fetch`
when the module is first imported, which is before any test interceptor installs itself — so MSW
could never see a request the app made, and that is *why* every test had mocked the client away.
`apiClient` now resolves `fetch` per call.

`ts:typecheck` and `ts:test` both run in `mise run ci` and in CI's
`ts-typecheck` and `ts-test` jobs; `ts-test` runs `ts:coverage`, which enforces the threshold below.
`ts:typecheck` regenerates the gitignored `api.gen.ts` from the committed `openapi.json` first (see
[architecture/api.md](architecture/api.md#openapi-docs-and-codegen)), so the doubles are checked
against the contract the server serves. Biome (`ts:check`) excludes the generated file.

### The demuxer the web client runs

`beam-demux` is tested as Rust, in `cargo test --workspace`: against committed Matroska files, with
the repackaged timestamps of a film with reordered frames held to what `ffprobe` reported for it. What
that cannot see is whether it still builds for a browser, and whether `beam-web` can drive the result.
`mise run check:demux-wasm` does both, over the same files, and is in `mise run ci`; `ts:test` leaves
its one test file out, so that the web suite needs no Rust toolchain. The same task builds the audio
decoders (`mise run audio:wasm`) and has them decode a DTS and an AC-3 file to a tone of the right
pitch. `playback.ts` is tested in jsdom against a fake Media Source and a fake demuxer, and against the real ones only in the browser tier.

## What a real test asserts

A line-coverage percentage says a line executed. It says nothing about whether anything *checked*
what the line did. The patterns below all produce coverage and prove nothing; each was found in this
repository and removed, and `AGENTS.md` states them as rules for new code.

- **Testing the double.** A test whose subject is an `InMemory*`, `Fake*`, `Stub*`, `Noop*`, `Mock*`
  or `TestClock` asserts the behaviour of scaffolding. Configuring `InMemoryPathValidator` to return
  "path escapes root" and then asserting that error comes back is a tautology -- it says nothing
  about `OsPathValidator`, which does the real containment check. The legitimate form is a **shared
  contract test** run over both the fake and the real implementation, so one suite constrains both.
- **Restating a constant.** Asserting that a declared default equals itself, or that a body which is
  literally `Ok(())` is `is_ok()`.
- **Mirroring the implementation.** A test that is a second hand-maintained copy of a table in the
  source drifts in lockstep with it. Derive one from the other, or assert the invariant connecting
  them.
- **Mocking away the subject.** A test that mocks the module it is named for is not a test of that
  module.
- **Sleeping for ordering.** A real `sleep` to force two timestamps apart is flaky under load and
  hides the `Clock` seam that already exists.

## Mutation testing

Coverage tells you where a test *cannot* help -- uncovered code. Mutation testing tells you where
coverage lied: it changes the program in small, plausible ways (a comparison flipped, a branch
deleted, a return value replaced with a default) and reports which changes the suite failed to
notice. A mutant that survives at 100% line coverage is, by definition, an assertion gap.

The project uses [cargo-mutants](https://mutants.rs), pinned in `mise.toml`, configured in
`.cargo/mutants.toml` (that exact path -- a `mutants.toml` at the repository root is silently
ignored).

**Feature selection matters more than it looks.** cargo-mutants builds each package on its own, so
the feature name it is given has to be unqualified and valid for every mutated package -- a
workspace-qualified `beam-index/vendored-ffmpeg` fails the baseline build for a package that does
not depend on beam-index. Every mutated crate therefore declares a `mutation-testing`
feature naming the set that compiles *all* of its `cfg`-gated production paths, and
`BEAM_MUTANTS_FEATURES` passes that one name. Each crate also declares `mutation-testing-prebuilt`,
the same set linking the per-host FFmpeg (ADR-0007). It is the default wherever
`BEAM_CARGO_FEATURES` selects `prebuilt-ffmpeg`, so scratch copies never compile FFmpeg themselves. Without it, mutants in (for example)
`cfg(feature = "entity")` code come back MISSED because the build never compiled them -- a result
that says nothing about the tests.

**It is advisory and never a merge gate.** `.github/workflows/mutants.yml` runs it over the changed
code on every pull request and over the whole workspace weekly, in `MUTANTS_SHARDS` slices, both `continue-on-error`;
`ci-ok` does not depend on either. A surviving mutant is a prompt to improve the code, not a broken
build.

### Resolving a surviving mutant

The order matters, and it is deliberately not "write a test":

1. **Is the branch reachable and meaningful?** If not, delete it. Dead defensive code is the most
   common cause of a survivor, and deleting it is strictly better than testing it.
2. **Can a type remove the check?** A `-> u32 with 0` survivor on a limit or an offset usually wants
   a `NonZeroU32` or a newtype. Making the illegal state unrepresentable removes the mutant *and*
   the class of bug, where a test only detects one instance of it.
3. **Is it real, load-bearing behaviour?** Then write the test.
4. **Is the mutant genuinely equivalent** -- indistinguishable in observable behaviour? Mark it
   `#[mutants::skip]` with a comment explaining *why it is equivalent*, not that it is hard to test,
   and record it in ADR-0011's decision log so the exemptions stay countable and reviewable.

Between mutation runs (which cost hours) use coverage as the cheap proxy (which costs minutes): run
`mise run rust:coverage:report` and watch the **region** column. If a batch of new tests does not
move it, those tests are re-covering already-covered lines and will not kill anything -- a free early
exit from a bad approach.

### Test doubles must be marked `#[mutants::skip]`

cargo-mutants decides what to leave alone by looking for the *literal* attribute `#[cfg(test)]`.
Against `#[cfg(any(test, feature = "test-utils"))]` its parse of the nested meta fails, it takes the
error branch, and the item is **not** excluded. Because the `test` arm of that cfg is active under
`cargo test`, the resulting mutants compile and run: they are viable, they fill the report with
survivors that describe scaffolding, and the ones that do get killed inflate the caught rate with
kills that prove nothing about the product.

A name-based `exclude_re` cannot fix this safely -- the doubles are interleaved with real logic in
the same files, and this workspace has had un-gated production types whose names begin with
`InMemory`. Silently exempting real code is the one failure mode a mutation setup must not have.

So the exclusion is explicit: test-utils-gated code lives in a single `pub mod in_memory` (or
`fake`, or `test_utils`) block carrying `#[mutants::skip]` immediately above the `cfg` attribute, and
is re-exported at the module root where callers need the original path. `use` items are exempt --
attribute macros are not accepted on them, and re-exports generate no mutants.
`mise run check:mutants-skip-fakes` enforces this, runs in `mise run ci`, and is in the `pre-push`
hook.

### The recorded baseline

Measured on the tree that introduced this loop, except `beam-client-core`, which joined it later
(#360). The first number is what the suite scored before any hardening; the second is after one pass
per crate.

| Crate | Mutants | Survivors before | Survivors after |
|---|---|---|---|
| `beam-domain` | 94 | 21 | 0 |
| `beam-auth` | 149 | 52 | 0 |
| `beam-server` | 392 | 17 | 0 |
| `beam-index` | 704 | 13 | 0 |
| `beam-client-core` | 722 | 92 | 2 |

`beam-client-core`'s survivors after its pass are defects whose fix changes behaviour, so they are
filed rather than tested around: #398 (a server reached by IP address cannot be pinned) and #400
(`tls::describe` reads the wall clock itself). A crate whose doubles are `cfg(test)` alone, as
`beam-client-core`'s are, still defines an empty `mutation-testing` feature, because the
`rust:mutants*` tasks build every crate with that name.

A second pass (issue #527) took the two areas the first left most exposed, once the scheduled run
could report them again. Measured on master at `f745efd7`, then on the hardened branch; "streaming"
is the byte-delivery path -- `routes/stream.rs`, `services/stream_cache.rs`,
`services/media_grant.rs` and `services/sources.rs` in `beam-server`.

| Scope | Mutants | Survivors before | Timeouts before | Survivors after |
|---|---|---|---|---|
| `beam-auth` | 161 | 16 | 0 | 0 |
| `beam-server` streaming | 187 | 15 | 1 | 0 |

Thirteen of `beam-auth`'s were `SqlDeviceAuthStore` arithmetic that only the opt-in pg tier
exercised -- mutation runs never execute it -- so they are now `MockDatabase` assertions on the
bound parameters. The streaming survivors were all real behaviour with no test: the `If-Range`
validator, a grant's lifetime, which probed rates a track reports, and which source a multi-part
movie's end is judged in. None was deleted or skipped. The one timeout was the 60-second limit,
not a hang: see `rust:mutants:shard`'s comment in `mise.toml`.

Roughly a fifth of all mutants are `unviable` (the mutated program does not compile), which is
normal and not a signal about the tests.

### Running it

```
mise run rust:mutants:list                     # free: how many mutants, and where
mise run rust:mutants:crate beam-domain        # the loop; --iterate for later passes
mise run rust:mutants:diff                     # just what this branch changed
mise run rust:mutants:shard 0/32               # one slice of the full run
```

`mutants.out/` holds the results: `missed.txt` is the work queue, `caught.txt` the wins,
`timeout.txt` either a genuinely unbounded loop the mutation exposed or a broken timeout setting
(resolve these first -- a bad timeout corrupts every other result), and `outcomes.json` the
machine-readable form, with the exact source change for each mutant under `diff/`.

### The Android client

The Android modules use [PIT](https://pitest.org) through the Android fork of the Gradle plugin,
pinned in `beam-android/gradle/libs.versions.toml` and configured once in the `beam.android.pitest`
convention plugin, which the app, `:core:ffi`, `:core:media` and every `:feature:*` module apply.
That plugin is where the exclusions live: UniFFI's generated bindings, Hilt and Dagger output, and
`:core:testing`'s fakes -- the Kotlin counterpart of marking test doubles `#[mutants::skip]`.

`mise run android:mutants` runs `pitestDebug` in every one of those modules and writes each report
under the module's `build/reports/pitest/`. It is advisory on exactly the terms above: outside
`mise run ci`, and run by the `Mutants (Android)` job in `.github/workflows/mutants.yml` on the
schedule and on dispatch, `continue-on-error`. It does not run on pull requests, because PIT has no
free equivalent of `cargo mutants --in-diff` and a PR run would mutate every module each time. The
resolution order for a survivor is the same as for a Rust one.

## Hostile-input parsers and fuzzing

Every parser that reads bytes someone else controls -- NFO files, DVD IFOs and Blu-ray MPLS
playlists, subtitle files and their names, which anyone who can write to a library root controls,
and the client's `Range` field -- carries `proptest` invariants in the default `cargo test` run
(#522): it never panics, what it returns is bounded by what it read, and its largest accepted
input in its costliest shapes is read to an end. `Range` is parsed by Kynos, so its property drives
the stream route itself (`beam-server/src/routes/stream_tests.rs`).

The same entry points are `cargo-fuzz` targets under `fuzz/`, a workspace of its own because
libFuzzer needs a nightly toolchain, so `cargo test --workspace` never builds it:

```
mise run rust:fuzz                     # every target, 10 minutes each
mise run rust:fuzz nfo --seconds 60    # one target
```

Like mutation testing it is advisory and outside `mise run ci`. A crash or a hang (an input over
10 seconds) leaves its input under `fuzz/artifacts/<target>/`; the fix lands with a regression test
beside the parser, not in the fuzz crate.

## The `pg-integration` tier

The hermetic suite covers "the business logic behaves correctly given any trait response". It cannot
cover "the SQL we generate means what we think it means", because the fakes and the real repositories
only have to agree on the trait signature.

Two mechanisms close that:

- **`sea_orm::MockDatabase`** asserts the SQL a repository actually generates -- which column a
  filter binds and to what value, sort direction, pagination numbers, the `ON CONFLICT` target and
  its update list -- with no database running. Hermetic, and part of the default suite
  (`beam-index/src/repositories/sql_shape/`, one file per repository, over the helpers in
  `sql_shape_tests.rs`). These assert *properties*, never a
  full statement string: pinning the whole generated SQL is a second copy of the query builder's
  output, which fails on harmless formatting changes and catches nothing a property does not.
- **The `pg-integration` cargo feature** runs the shared behavioural contract against a real
  Postgres, and covers what only a real engine can answer: `ON CONFLICT` atomicity under
  concurrency, foreign keys and unique indexes, `DELETE ... RETURNING` single-use semantics,
  `pg_trgm`, index usage, migration up/down, and that a pending migration batch applies
  all-or-nothing, and that a stored release's database upgrades to the schema of a fresh one
  (`beam-migration/tests/pg_integration.rs`).

`MockDatabase` required one structural change: enabling sea-orm's `mock` feature removes `Clone`
from `DatabaseConnection` for the whole build graph, so every repository now holds an
`Arc<DatabaseConnection>` and the pool is wrapped once at the process entry point. That is a better
shape anyway — one pool handle, shared explicitly, rather than an enum cloned per repository.

`pg-integration` is **off by default**. `cargo test --workspace`, `mise run rust:test`,
`mise run rust:coverage`, `mise run ci` and the `pre-push` hook must never enable it -- NFR-201 is
unconditional. Run it deliberately:

```
docker compose -f compose.dependencies.yaml up -d
export POSTGRES_PASSWORD=$(grep ^POSTGRES_PASSWORD .env | cut -d= -f2-)
BEAM_TEST_DATABASE_URL=postgres://beam:$POSTGRES_PASSWORD@localhost:5432/beam mise run rust:test:pg
```

With the variable unset the tier fails loudly rather than skipping: a tier that silently passes
when it did not run is worse than one that does not run. The harness lives in `beam-test-support`,
a crate that is a dev-dependency of the crates owning repositories and of `beam-migration`, and is
depended on by nothing in production; with the feature off it compiles to an empty library.

**Every SQL store binds its contract.** Each of the 26 `*_contract!` macros a SQL implementation
exists for is instantiated twice -- over the in-memory double, and over the SQL store in a
`tests/pg_integration/` file of `beam-index` or `beam-auth`. Such a file can be a few dozen lines: a fixture, a `setup`, and the
macro call, which expands to the contract's whole test list (`library.rs`, for one, is six tests).
Short is not thin; a file that binds no contract is. Checked in issue #527: the tier ran 319 tests
green (beam-index 256, beam-auth 45, beam-migration 18).

**What the tier has already caught.** `files.file_status` is a Postgres `enum` type while
`beam_entity::files::Model` declared the field as a bare `String`. sea-orm bound the parameter as
`text`, which Postgres refuses to assign to an enum column, so **every file insert and update
failed at runtime** — while every hermetic test passed, because neither an in-memory `HashMap` nor
`MockDatabase` type-checks a parameter. The entity now models it as a `DeriveActiveEnum`.

## The browser end-to-end tier

Every tier above stops at a seam: the web suite at MSW, the Rust suite at the trait line, the
`pg-integration` tier at the database. None of them shows that the pieces agree with each other once
they are deployed together -- that the cookie the callback sets is the one the SPA's requests carry,
that a scan of a real file yields a title the search finds, that the bytes the stream endpoint
serves are ones a browser decodes. `beam-web/e2e/` is the one suite that asks.

It is a Playwright suite (`beam-web/playwright.config.ts`) driving a real Chromium through the core
loop, serially, against the composed Postgres, Dex and beam-server stack:

1. **OIDC login** through Dex's own login form as the static admin, ending on the SPA with a session
   `GET /v1/me` reports as admin.
2. **Admin scan** -- add a library at the server's `BEAM_VIDEO_DIR`, start a scan, and wait for the
   fixture to appear in the library's file list.
3. **Browse and search** -- the title appears on Explore, a matching query finds it, a non-matching
   one does not.
4. **Direct play** -- the player fetches the original file from the stream endpoint and the
   `<video>` element's clock advances, which only a decoded stream does.

All four steps run (`beam-web/e2e/core-loop.e2e.ts`).

`beam-web/e2e/playback.e2e.ts` then asks what jsdom, having no media element, cannot: that a movie
resumes where it was paused, that changing version goes on from the same moment, that a position
survives leaving the page, and that a series opened from Continue Watching plays into its next
episode with its speed, captions and fullscreen, or waits to be asked when autoplay is off.

`beam-web/e2e/matroska.e2e.ts` plays Matroska through the page's own demuxer
([ADR-0025](architecture/decisions/ADR-0025-browser-matroska-playback.md)). It makes Chromium refuse
Matroska and WebM, so every file takes that path: H.264 with AAC and VP9 with Opus, seeking both
ways, changing audio track (told apart by pitch), a subtitle inside the file, a film long enough to
show that the buffer stays bounded, and a truncated one. It also plays a film whose only sound is DTS and
AC-3, and times the moment the sound changes pitch against the film's clock after a seek, a pause and
at another speed. Styled and picture subtitles are compared with pictures FFmpeg rendered of the same
files, and hostile ones must leave the film playing and the page answering. Those subtitles are
committed, with the script that wrote them (`beam-web/e2e/subtitles/make.py`). Any
Content-Security-Policy violation fails the test it happens in.

The fixtures are generated per run, not committed: short H.264/AAC MP4s -- one title for the core
loop, a movie in two versions, and two episodes with a subtitle file each -- and the Matroska films,
written into the
library volume by a one-shot service in `beam-web/e2e/compose.e2e.yaml`. It runs an image of its
own, `beam-web/e2e/Containerfile.fixtures`, since the server's has no `ffmpeg` program. The server still mounts the library
read-only (FR-202).

`mise run ts:e2e` is the entry point. It builds the server image, runs the stack as its own compose
project (`beam-e2e`) from empty volumes, takes the OIDC wiring from `dev:up` rather than restating
it, runs the suite, prints the server and IdP logs if anything failed, and tears everything down.
It needs a container runtime, so like `rust:test:pg` it is outside `mise run ci` and the pre-push
hook (NFR-201); CI runs it in the `web-e2e` job, which `ci-ok` requires.

Two gaps are deliberate:

- **The SPA is served by Vite, not the `web` image.** That image's build runs `codegen:openapi` and
  `tsc`, which could not pass until [#146](https://github.com/justin13888/beam/issues/146)
  regenerated beam-web against the OpenAPI 3.2 contract. The bundle is the same `vite build`
  output, under the image's Content-Security-Policy, which `vite.config.ts` reads from the
  `Caddyfile`; what the suite does not exercise is the rest of the image's Caddy configuration.
  Switching to the `web` service is now possible and not yet done.
- **One browser engine.** Chromium only. Which files each browser opens by itself is measured apart
  from this suite, in the [browser matrix](browser-matrix.md). For repackaged Matroska, **Safari,
  Firefox and HEVC in any browser are unverified**: the code asks each browser what it decodes, but
  only Chromium on Linux, with H.264 and VP9, has been seen to play it. The same goes for the sound
  the page decodes and the subtitles it draws: no phone, tablet or television has been tried, nor how
  much battery either uses, nor a commercial disc's own DTS, PGS or VobSub.

## The server end-to-end tier

The browser tier proves the pieces agree for one fixture and one scan. It does not watch the
database reconcile as a library changes under a running server -- which is most of what an
operator's library does -- and it reaches the server only through an SPA that lags the `/v1`
contract. `beam-server/tests/e2e_server.rs` is the tier that does.

Each test starts the `beam-server` binary -- the process an operator runs, which reads its
environment, migrates and starts the background indexer -- over a real Postgres database of its own
and a real Dex, signs in through Dex's own login form, and drives the frozen `/v1` contract with the
generated client in `beam-client-core`, the one the native apps link. A response the document does
not describe therefore fails to decode here exactly as it would on a phone. Only the byte-range
media endpoints, which the generated client deliberately omits, are requested raw.

What it covers, file by file under `beam-server/tests/e2e_server/`:

- **`sign_in.rs`** -- the RFC 8628 device grant a native client uses and the browser's
  Authorization Code + PKCE flow, both through Dex; admin rights from the IdP's claim alone.
- **`catalog.rs`** -- add a library, scan it, browse, search, detail and sources, and stream by
  range, byte for byte; library roots outside the video directory or overlapping another refused;
  a viewer restricted to one library through the SQL access filter; and a
  collection round-tripped through its SQL store.
- **`scan.rs`** -- a scan is a `202` job polled to its end, a concurrent one is a `409`, and a user
  outside Dex's admin group is refused one.
- **`reconciliation.rs`** -- the filesystem changes under the server and both the API and the
  database follow: add, delete (soft-deleted for a grace period, then purged), rename, move and a
  same-size swap that keep each file's id and progress, an emptied root, a root that disappears and
  returns, and links that are never followed.
- **`metadata.rs`** -- NFO pins and container tags, multi-part stacking, and a dated folder with
  `Disc N` subfolders.
- **`playback.rs`** -- progress and continue-watching, watched state, resume across sources,
  next-up and last-part completion, and subtitle delivery including SubRip to WebVTT.
- **`admin.rs`** -- fix-match and field locks, and the admin guards on them.
- **`people.rs`** -- people search and a person's filmography over the SQL people store: by any
  part of the name, paged, with `%` matched literally, and filtered by the caller's access.
- **`artwork.rs`** -- a poster served from the artwork cache under `BEAM_DATA_DIR`, revalidated by
  its `ETag`, a narrower size made once and cached beside it, and the art of a hidden title a `404`.
- **`trickplay.rs`** -- the background worker's sheets of a real video, named by its sources,
  served as JPEGs with a validator, and written under the data directory alone.
- **`operations.rs`** -- `/metrics` under `BEAM_ENABLE_METRICS`, the search limit under
  `BEAM_RATE_LIMIT_*` with and without `BEAM_TRUSTED_PROXIES`, and the admin event stream reporting
  a real scan.
- **`preferences.rs`** -- language preferences stored per viewer and choosing the subtitle track
  `GET /v1/media/{id}/sources` starts on.
- **`download.rs`** -- download as an attachment, whole, from an offset, as a suffix, resumed only
  on its current validator, and refused outside the caller's libraries.
- **`scale.rs`** -- `scan_at_scale` (#523): a library of about 13,000 entries that mirror
  real-world mess, built by `scripts/gen-media-corpus.sh` and scanned from its creation and again
  unchanged. The generator is seeded, so every run scans the same tree, and it prints what a scan
  of it must report, counted as it writes each file: indexed files, files by classification
  (movie, episode, neither), broken files, and titles by kind. The case asserts the server agrees
  file for file and title for title, that both scans finish within a bound, that resident memory
  (`process_resident_memory_bytes` from `/metrics`) stays within a bound of where it started and
  flat across the rescan, that no request is answered with a `5xx`, and that the server's log
  holds no panic. A file whose probe fails belongs to no title, so the broken files count as
  neither movie nor episode. The rescan expects the invalid-UTF-8 files relinked rather than
  unchanged until #541 is fixed. The corpus covers movies in nine containers and two codec families with
  sidecars and extras, multi-part movies, season- and absolutely-numbered series, files in a
  season folder that name no episode, DVD and Blu-ray structures, empty, truncated, corrupted,
  garbage and sparse files, Unicode and invalid-UTF-8 names, deep trees, NAS housekeeping folders,
  and symbolic links that loop, dangle or escape. Every video is a hard link to one of a few
  one-second sources in the corpus's own hidden `.sources/` folder, so the tree costs about 2 MB.
  `scripts/gen-media-corpus.sh -s SEED -n SCALE OUT` builds one by hand. The case is not
  `#[ignore]`d: it runs in the tier's full run, and so in every required `server-e2e` CI job,
  which it lengthens by about eight minutes, because a case run only by name is one nothing runs.

**The source media is never written (FR-202).** The library is a `FixtureLibrary`
(`beam-test-support/src/e2e/library.rs`): every directory, file and link in it is recorded as the
test writes it -- bytes by SHA-256, modification times, link targets -- the tree is sealed read-only
(`0555`/`0444`) while the server runs, the closest a test process gets to the deployment's `:ro`
mount, and every test ends by walking the tree and comparing it with that record. A sidecar, a lock
file, a rename or a touched timestamp fails the test that caused it.

The fixture media is rendered per run by the FFmpeg CLI -- synthetic `testsrc2` video and a `sine`
tone, single-threaded and bit-exact -- so nothing is committed and two videos that differ only in a
tag of the same length are the same size, which the same-size swap needs. The committed probe
fixtures in `beam-index/tests/fixtures` are reused as they are.

`mise run e2e:server` is the entry point. It composes Postgres and Dex from
`compose.dependencies.yaml` as their own compose project (`beam-e2e-server`), from empty volumes,
runs the suite, and tears both down; `mise run e2e:server reconciliation` runs the tests whose names
contain that word. It needs a container runtime and an FFmpeg CLI with libx264, so like
`rust:test:pg` it is outside `mise run ci` and the pre-push hook (NFR-201), and it compiles to
nothing unless the `e2e-server` feature is on. CI runs it in the `server-e2e` job, which `ci-ok`
requires. Dex's static client registers only `http://localhost:8000/v1/auth/callback`, so the
browser sign-in test takes port 8000, and a `dev:up` Dex on 5556 has to be stopped first.

The tier also has a **deployed mode**, for the server a deployment runs rather than one it starts.
With `BEAM_E2E_SERVER_URL` set, a test attaches to that server; `BEAM_E2E_LIBRARY_DIR` is a host
directory the server also sees, as the library `BEAM_E2E_LIBRARY` names, and each test's fixture
tree is a directory of its own inside it. The server, its database and its settings are the
deployment's and are shared by every test, so a test that sets the server's environment, restarts
it, reads its log or data directory, or queries its database panics in this mode rather than
passing untested, and only tests whose assertions hold on a server earlier tests have used run this
way. `mise run k8s:smoke` uses it to run a named handful -- browser and device sign-in, a refused
scan, language preferences over SQL, and a ranged download -- through the ingress of the Helm chart
installed into k3d, before and after a `helm upgrade`
([deployment](operations/deployment.md#kubernetes-helm)). The chart declares that library at boot,
and every test's library would sit inside it, so the first test of a process deletes it.

Two gaps are deliberate:

- **No metadata provider is reached.** Enrichment would fetch from TMDB or AniList over the
  internet and rename fixture titles to whatever a provider matched, and neither provider's address
  is configurable. The tier proves what the server decides before any fetch -- an NFO's pin, a
  fixed match pinned over it (with TMDB configured behind an HTTPS proxy nothing listens on, so the
  queued fetch fails at once), the refusals, field locks -- and the fetch itself stays with the
  hermetic suite's programmable provider fake.
- **No filesystem watcher.** The server runs with `BEAM_WATCH_ENABLED=false` and every change is
  observed through an explicit scan, so a test waits on a job the server reports rather than on a
  debounce timer it cannot see.

## The load and soak tier

Every tier above proves an answer is right for one caller. None watches the server under
contention: streams, scans and the database pool competing for the same process, or the process
over half an hour. `mise run perf:server` does, and holds it to the bounds NFR-308 records
(`docs/requirements/non-functional.md`) -- the task reads that table, so the requirement is the
only copy of each number.

`scripts/perf/run.sh` composes Postgres and Dex as their own project (`beam-perf`), from empty
volumes, and runs the release `beam-server` on the host over them with `/metrics` on and the rate
limiter, the watcher and AniList off -- the limiter would answer one address's load with `429`s,
and AniList would put the internet in the measurement. The library is the `gen-media-corpus.sh`
tree `scan_at_scale` uses beside one two-minute 720p film, both built once under `target/perf/`.
k6 (pinned on the task) then runs, from `scripts/perf/`:

- **`setup.js`** -- creates both libraries and waits out their first scans. It enforces nothing.
- **`load.js`** -- three minutes of all four workloads at once: 16 viewers seeking through the film
  in bursts of 256 KiB ranges and reading on from where they land; browse pages and searches at
  20 a second while the corpus rescans every file (`run.sh` moves their modification times first,
  so NFR-306 skips none); device sign-ins through Dex's real pages, each followed by session use
  and a sign-out the next request must see; and progress reports at 20 a second with the
  continue-watching shelf read beside them.
- **`soak.js`** -- the same workloads at a lighter rate for 30 minutes, a rescan every five, and
  a sampler reading `/metrics` every 15 s: resident memory and open file descriptors must stay within
  NFR-308's growth bounds, no pool acquire may time out, and the pool must never be sampled past its
  bound in use.

Every request is checked against the contract as well as timed, and a wrong answer fails the run
as surely as a slow one. `mise run perf:server load` runs the load profile alone,
`BEAM_PERF_LOAD_DURATION` and `BEAM_PERF_SOAK_DURATION` shorten a look, and
`BEAM_PERF_INJECT_STALL_MS` stops the server for that many milliseconds of every 250 while the
scenarios run -- the slowdown that proves the bounds bite.

The bounds are about twice a baseline measured on one host, recorded beside each with the load
that host was under, so they catch a server that got twice as slow, not one that got a little
slower. That is the trade the tier makes to stay green on a shared machine. It needs a container
runtime, an FFmpeg CLI and Dex's port 5556, and it is only meaningful on a host whose capacity is
known, so it sits outside `ci` (NFR-201) and, unlike `e2e:server`, no CI job runs it.

## The browser matrix

`mise run browser:matrix` plays a short file of every container, video codec and audio codec Beam
meets in the current Chrome and Firefox, and writes [`browser-matrix.md`](browser-matrix.md), which
says how each answer is reached and how to measure a browser on another machine. It reports and judges
nothing, and needs a container runtime, so it is outside `ci` and no CI job runs it. It fails only
when a browser gives no result or plays no file at all. The probe has no tests of its own.

## The long-distance tier

The tiers above reach the server over a loopback, where every stream starts at once. `mise run
perf:network` plays one two-minute film (720p, a steady 3 Mbit/s, two seconds between keyframes) over
simulated networks, from MP4 and from the same encoding in Matroska, and prints what a viewer waits
for. It reports and judges nothing, so it is outside `ci` and no CI job runs it.

`scripts/netbench/run.sh` builds both images and composes the root stack as its own project
(`beam-netbench`) behind Traefik. `shape.sh` puts netem on what the proxy sends its clients, with these
numbers from `profiles.json`:

| Network | Stands for | Round trip | Speed | Loss | Queue |
|---|---|---|---|---|---|
| `nearby` | the same country, a cable line | 20 ms | 100 Mbit/s | none | 100 ms |
| `continent` | another continent, a good line | 200 ms | 25 Mbit/s | 0.1% | 100 ms |
| `mobile` | a phone away from home | 80 ms | 12 Mbit/s | 0.5% | 300 ms |
| `hotel` | crowded hotel Wi-Fi | 120 ms | 5 Mbit/s | 2% | 200 ms |

Losses are independent of each other, and the round trip never varies: a real link has bursts of both.
The whole round trip is spent on the way to the client, and only its speed is limited.

- **`verify`** runs first, and alone when asked for: over each network a plain download has to be
  answered after three round trips and at no more than the network's speed, or, where nothing is
  lost, at 80% of it at least. An unshaped connection fails all four.
- **`web`** (the default) plays in the Chromium of beam-web's own Playwright release, in a container
  beside the proxy, over HTTP/2 and then HTTP/1.1. Matroska goes through beam-web's demuxer, whatever
  that Chromium would open itself.
- **`android`** plays in the debug app on an emulator (`NetworkBench.kt`). It needs what `android:e2e`
  needs, and `mise run android:sdk` first.
- **`tcp`** compares [TCP settings](#tcp-settings), in a virtual machine. It needs only `/dev/kvm`.

In each play the title is opened, watched for 20 seconds, sought to 1:30 and watched for 20 more. *First
picture* is from opening the title in the browser, which plays as soon as it can, and from pressing play
in the app. *After a seek* is until a picture from there. A *stall* in the browser is over a quarter of
a second without a new picture; in the app it is the player running out of film.
`BEAM_NETBENCH_PROFILES`, `BEAM_NETBENCH_REPEATS` and the others `run.sh` lists narrow a run or repeat it.

### What was measured

These are first figures, not a clean baseline: the host was shared, ran short of memory at times that
evening, and its memory was not sampled while the films played. Repeat them before comparing against them.

On 2026-12-28, in the Chromium of Playwright 1.66.1, on a host with 14 CPUs (AMD Ryzen 7 7800X3D) and
Linux 7.3.11, whose load was under 5. Three plays each, in seconds: the median, then the lowest and
highest, which is how far one run is from the next.

| Network | Protocol | Container | First picture | After a seek | Stalls | Stalled |
|---|---|---|---|---|---|---|
| nearby | h2 | mp4 | 0.33 (0.25-0.40) | 0.12 (0.11-0.12) | 0 (0-0) | 0.00 (0.00-0.00) |
| nearby | h2 | mkv | 0.49 (0.48-0.56) | 0.26 (0.23-0.33) | 0 (0-0) | 0.00 (0.00-0.00) |
| nearby | http/1.1 | mp4 | 0.29 (0.25-0.35) | 0.18 (0.11-0.36) | 0 (0-0) | 0.00 (0.00-0.00) |
| nearby | http/1.1 | mkv | 0.55 (0.47-0.64) | 0.23 (0.22-0.23) | 0 (0-0) | 0.00 (0.00-0.00) |
| continent | h2 | mp4 | 1.37 (1.34-1.45) | 0.46 (0.36-0.52) | 0 (0-0) | 0.00 (0.00-0.00) |
| continent | h2 | mkv | 2.54 (2.53-2.57) | 1.50 (1.02-1.70) | 1 (1-2) | 0.45 (0.37-0.83) |

The rest was measured on 2026-12-29 at `3c3ebdb3`, on the same host at a load of about 2, three plays each:

| Network | Protocol | Container | First picture | After a seek | Stalls | Stalled |
|---|---|---|---|---|---|---|
| continent | h2 | mp4 | 1.37 (1.35-1.42) | 0.55 (0.40-1.49) | 0 (0-0) | 0.00 (0.00-0.00) |
| continent | h2 | mkv | 2.65 (2.60-2.75) | 1.12 (1.07-1.63) | 1 (1-1) | 0.45 (0.28-0.48) |
| continent | http/1.1 | mp4 | 1.41 (1.36-1.45) | 0.75 (0.73-0.77) | 1 (0-1) | 0.30 (0.00-0.67) |
| continent | http/1.1 | mkv | 5.17 (2.56-5.64) | 1.10 (1.06-1.48) | 2 (2-3) | 0.73 (0.69-2.82) |
| mobile | h2 | mp4 | 0.84 (0.83-0.85) | 0.56 (0.46-0.65) | 0 (0-0) | 0.00 (0.00-0.00) |
| mobile | h2 | mkv | 1.91 (1.73-2.08) | 1.01 (1.00-1.19) | 1 (1-1) | 0.52 (0.38-0.52) |
| mobile | http/1.1 | mp4 | 0.74 (0.73-0.74) | 0.45 (0.42-0.69) | 0 (0-0) | 0.00 (0.00-0.00) |
| mobile | http/1.1 | mkv | 2.05 (1.94-2.38) | 1.10 (1.06-1.97) | 4 (1-4) | 1.48 (0.48-2.13) |
| hotel | h2 | mp4 | 1.66 (1.26-1.71) | 5.76 (4.24-6.70) | 1 (0-3) | 0.27 (0.00-2.93) |
| hotel | h2 | mkv | 3.50 (2.93-3.91) | 2.46 (1.87-3.22) | 14 (10-16) | 8.34 (7.62-10.75) |
| hotel | http/1.1 | mp4 | 1.53 (1.29-1.63) | 3.47 (1.12-5.28) | 3 (0-5) | 1.18 (0.00-2.98) |
| hotel | http/1.1 | mkv | 3.00 (2.95-3.90) | 2.15 (1.98-2.51) | 10 (4-11) | 5.97 (1.96-8.13) |

On `hotel` a connection carries about 1 Mbit/s of the film's 3 (see [TCP settings](#tcp-settings)), so it
has to stall whatever the client does.

### The Matroska reader

On 2026-12-29, on that host at a load under 3, three plays each: the reader that waited for one request
after another, and the one that asks ahead
([ADR-0025](architecture/decisions/ADR-0025-browser-matroska-playback.md), D695-1). Both hold sixty
seconds.

| Network | Protocol | Requests | First picture | After a seek | Stalls | Stalled |
|---|---|---|---|---|---|---|
| continent | h2 | one at a time | 2.77 (2.70-2.86) | 1.15 (1.13-1.27) | 2 (1-2) | 0.83 (0.32-0.87) |
| continent | h2 | ahead | 2.62 (2.52-2.68) | 0.09 (0.07-0.11) | 0 (0-0) | 0.00 (0.00-0.00) |
| continent | http/1.1 | one at a time | 2.57 (2.57-2.58) | 1.44 (1.10-1.67) | 2 (2-2) | 0.87 (0.85-1.08) |
| continent | http/1.1 | ahead | 2.57 (2.56-2.59) | 2.33 (0.19-3.12) | 0 (0-0) | 0.00 (0.00-0.00) |
| mobile | h2 | one at a time | 1.78 (1.75-1.80) | 1.27 (0.88-1.40) | 2 (1-2) | 0.87 (0.82-0.95) |
| mobile | h2 | ahead | 1.80 (1.76-1.83) | 1.51 (1.10-2.08) | 0 (0-1) | 0.00 (0.00-0.33) |
| mobile | http/1.1 | one at a time | 1.75 (1.74-1.76) | 0.91 (0.88-1.66) | 2 (2-2) | 0.82 (0.80-0.82) |
| mobile | http/1.1 | ahead | 1.76 (1.74-1.76) | 1.70 (1.38-1.72) | 0 (0-0) | 0.00 (0.00-0.00) |
| hotel | h2 | one at a time | 2.92 (2.78-3.96) | 2.69 (2.29-2.98) | 9 (9-16) | 5.41 (5.04-9.96) |
| hotel | h2 | ahead | 2.97 (2.78-3.49) | 3.46 (2.52-4.69) | 3 (3-11) | 1.92 (1.78-5.15) |
| hotel | http/1.1 | one at a time | 2.75 (2.69-3.34) | 2.16 (1.80-2.36) | 3 (3-6) | 1.73 (1.25-3.15) |
| hotel | http/1.1 | ahead | 2.84 (2.84-2.84) | 3.63 (3.55-4.32) | 1 (1-2) | 1.03 (0.90-1.40) |

A seek takes up to a second and a half longer while the link is full, since what the proxy has already
sent arrives first.

### Choosing by link speed

On 2026-12-29, on that host at a load under 2, three plays each over HTTP/2: the browser client before
it timed the link ([#695](https://github.com/justin13888/beam/issues/695)) and after. The film is the MP4
at 3 Mbit/s with a second version at 0.5 Mbit/s added by hand, so the better one needs 3.9 Mbit/s.
`slow` is not in `profiles.json`: 80 ms, 2.5 Mbit/s, 0.5% loss and a queue of 300 ms.

| Network | Client | Measured | First picture | After a seek | Stalls | Stalled |
|---|---|---|---|---|---|---|
| slow | before | | 1.56 (1.55-1.78) | 23.61 (20.19-25.13) | 4 (4-5) | 14.19 (13.99-14.56) |
| slow | after | 2.5 Mbit/s | 2.38 (2.35-4.85) | 10.77 (10.66-13.10) | 0 (0-0) | 0.00 (0.00-0.00) |
| mobile | before | | 0.73 (0.71-0.73) | 0.61 (0.41-0.99) | 0 (0-1) | 0.00 (0.00-1.88) |
| mobile | after | 12.2-12.3 Mbit/s | 1.75 (1.74-1.77) | 0.55 (0.42-0.64) | 0 (0-0) | 0.00 (0.00-0.00) |
| hotel | before | | 1.28 (1.27-1.28) | 8.19 (4.38-10.53) | 0 (0-0) | 0.00 (0.00-0.00) |
| hotel | after | 4.4-4.8 Mbit/s | 2.44 (2.02-4.70) | 6.12 (4.29-6.68) | 1 (0-1) | 0.60 (0.00-0.68) |

On `slow` the old client began the better version, stalled, and stepped down. The new one began the
lighter. Where the link carries the better version, timing it only costs: about a second before the
first picture, once in ten minutes for each network and only for a title with several versions. On
`hotel` the reading leaves little to spare, and the film still stalled there.

### Player buffers

The same evening and film, with the reader that asks ahead, holding thirty and sixty seconds:

| Network | Protocol | Held | First picture | After a seek | Stalls | Stalled |
|---|---|---|---|---|---|---|
| continent | h2 | 30 s | 2.52 (2.52-2.94) | 1.29 (1.26-1.34) | 0 (0-0) | 0.00 (0.00-0.00) |
| continent | h2 | 60 s | 2.62 (2.52-2.68) | 0.09 (0.07-0.11) | 0 (0-0) | 0.00 (0.00-0.00) |
| continent | http/1.1 | 30 s | 2.68 (2.56-2.82) | 1.27 (1.26-1.91) | 0 (0-0) | 0.00 (0.00-0.00) |
| continent | http/1.1 | 60 s | 2.57 (2.56-2.59) | 2.33 (0.19-3.12) | 0 (0-0) | 0.00 (0.00-0.00) |
| mobile | h2 | 30 s | 1.75 (1.74-1.81) | 1.21 (1.13-1.30) | 0 (0-0) | 0.00 (0.00-0.00) |
| mobile | h2 | 60 s | 1.80 (1.76-1.83) | 1.51 (1.10-2.08) | 0 (0-1) | 0.00 (0.00-0.33) |
| mobile | http/1.1 | 30 s | 1.77 (1.74-1.86) | 0.96 (0.93-1.01) | 0 (0-0) | 0.00 (0.00-0.00) |
| mobile | http/1.1 | 60 s | 1.76 (1.74-1.76) | 1.70 (1.38-1.72) | 0 (0-0) | 0.00 (0.00-0.00) |
| hotel | h2 | 30 s | 3.35 (2.73-3.36) | 3.43 (3.19-3.46) | 2 (2-4) | 1.13 (1.12-1.62) |
| hotel | h2 | 60 s | 2.97 (2.78-3.49) | 3.46 (2.52-4.69) | 3 (3-11) | 1.92 (1.78-5.15) |
| hotel | http/1.1 | 30 s | 3.49 (2.75-4.32) | 2.73 (2.65-3.48) | 2 (2-3) | 1.18 (0.98-1.18) |
| hotel | http/1.1 | 60 s | 2.84 (2.84-2.84) | 3.63 (3.55-4.32) | 1 (1-2) | 1.03 (0.90-1.40) |

Neither stalls where the link carries the film. With thirty the buffer is more often full by the seek, and
the link idle when it comes. Sixty was chosen all the same, for what a steady network does not show:
it is how long the picture goes on after a connection drops. The seek is the price.

Memory was measured with two minutes of 1080p at a steady 40 Mbit/s, in Matroska over `nearby`: what
the browser's container held outside of files, sampled each second, three plays each. A browser with
nothing open held about 190 MiB. The peak was 663 MiB (660-731) before this change and 628 MiB (625-685)
after it, so holding more seconds of an ordinary film
costs no more memory on a heavy one: there the bound in bytes decides, and 128 MiB are 27 seconds.

**Not measured:** the buffers and memory of the Android and Apple players, which follow the same rule
(`capability/buffering.rs`).

In the debug app on the `medium_phone` emulator (Android 17, software decoding), on the same host at a
load of 10, one play each, so with no spread. The host was out of memory about ten minutes earlier,
during a run that was thrown away; it had 17 GB available a few minutes before this one:

| Network | Container | First picture | After a seek | Stalls | Stalled |
|---|---|---|---|---|---|
| continent | mp4 | 2.83 | 1.89 | 0 | 0.00 |
| continent | mkv | 2.71 | 5.80 | 0 | 0.00 |

**Not measured:** `nearby`, `mobile` and `hotel` in the app, HTTP/1.1 there, and any real phone.

### TCP settings

`mise run perf:network tcp`, on that host the same evening and also without its memory sampled, Linux 7.3.11 in the virtual machine, five connections each:
the Mbit/s that arrived in the first eight seconds, and the seconds from a seek on the same connection to
its first byte. The median, and then the lowest and highest. *Unsent* is `tcp_notsent_lowat` and *buffer*
the third number of `tcp_wmem`, 4 MiB unless given. `fast` is 300 Mbit/s at 200 ms, without loss.

| Network | Sender | Mbit/s | Seconds to seek |
|---|---|---|---|
| nearby | cubic (default) | 94.61 (94.42-94.63) | 0.22 (0.22-0.23) |
| nearby | cubic, unsent 128 KiB | 94.46 (94.44-94.62) | 0.10 (0.06-0.12) |
| nearby | cubic, buffer 32 MiB | 94.51 (93.68-94.60) | 0.29 (0.16-0.50) |
| nearby | BBR | 93.37 (86.96-94.38) | 0.23 (0.23-0.26) |
| nearby | BBR, unsent 128 KiB | 86.11 (77.29-92.44) | 0.03 (0.03-0.03) |
| nearby | BBR, unsent 128 KiB, buffer 32 MiB | 92.76 (92.52-94.40) | 0.04 (0.03-0.05) |
| continent | cubic (default) | 14.08 (8.20-14.44) | 2.96 (2.62-5.31) |
| continent | cubic, unsent 128 KiB | 13.26 (4.53-14.69) | 0.29 (0.24-0.32) |
| continent | cubic, buffer 32 MiB | 10.67 (2.35-14.94) | 9.83 (0.90-15.00) |
| continent | BBR | 18.28 (17.51-18.78) | 0.93 (0.74-1.16) |
| continent | BBR, unsent 128 KiB | 18.24 (16.10-18.89) | 0.24 (0.23-0.42) |
| continent | BBR, unsent 128 KiB, buffer 32 MiB | 17.60 (15.13-19.68) | 0.27 (0.23-0.48) |
| mobile | cubic (default) | 3.77 (1.83-6.29) | 2.78 (0.77-4.88) |
| mobile | cubic, unsent 128 KiB | 4.22 (3.37-6.17) | 0.34 (0.22-0.41) |
| mobile | cubic, buffer 32 MiB | 2.77 (1.91-5.12) | 1.16 (0.31-4.44) |
| mobile | BBR | 10.34 (9.62-10.95) | 1.71 (1.51-1.90) |
| mobile | BBR, unsent 128 KiB | 7.88 (7.17-9.84) | 0.15 (0.14-0.18) |
| mobile | BBR, unsent 128 KiB, buffer 32 MiB | 10.91 (9.61-11.07) | 0.13 (0.13-0.19) |
| hotel | cubic (default) | 1.33 (0.84-1.82) | 3.53 (1.25-7.63) |
| hotel | cubic, unsent 128 KiB | 1.08 (0.62-2.17) | 0.83 (0.62-1.53) |
| hotel | cubic, buffer 32 MiB | 1.07 (0.86-1.16) | 2.66 (2.06-8.10) |
| hotel | BBR | 4.48 (4.42-4.49) | 2.73 (2.58-2.91) |
| hotel | BBR, unsent 128 KiB | 4.43 (4.31-4.55) | 0.25 (0.24-0.31) |
| hotel | BBR, unsent 128 KiB, buffer 32 MiB | 4.54 (4.43-4.58) | 0.29 (0.25-0.37) |
| fast | cubic (default) | 82.73 (81.14-83.37) | 0.20 (0.20-0.21) |
| fast | cubic, unsent 128 KiB | 82.41 (80.11-82.82) | 0.20 (0.20-0.21) |
| fast | cubic, buffer 32 MiB | 200.16 (191.08-206.98) | 0.57 (0.20-0.81) |
| fast | BBR | 82.93 (82.26-83.34) | 0.20 (0.20-0.20) |
| fast | BBR, unsent 128 KiB | 76.31 (68.72-84.43) | 0.20 (0.20-0.21) |
| fast | BBR, unsent 128 KiB, buffer 32 MiB | 154.34 (129.22-180.65) | 0.33 (0.20-0.60) |

BBR kept about three times the speed of `cubic` over the two networks that lose the most, and 30% more
over `continent`. A limit on what is unsent brought a seek on a shared connection, up to 3.5 seconds at
the median without it, under one second everywhere, and with BBR to about two round trips. A larger buffer helped only `fast`, where 4 MiB is a ceiling of
83 Mbit/s, and made seeks slower elsewhere.

The browser was tried with one of these settings on one network: `tcp_notsent_lowat=131072` at the
proxy, `continent`, HTTP/2, one play each. It took 0.36 seconds to a picture after a seek from MP4 and
1.74 from Matroska, against 0.46 (0.36-0.52) and 1.50 (1.02-1.70) without: no difference that one play
can show. The table's sender always has film queued when the seek comes; a browser that has read far
enough ahead leaves none, which may be why. BBR was not tried in the browser, because the host has no such module loaded.

[`deployment.md`](operations/deployment.md#viewers-far-away) has what to set. Beam itself sets no socket
option: these belong to the connection the viewer has, which ends at the proxy.

## The Android end-to-end tier

The Android suite runs on the JVM: Robolectric and Roborazzi render every screen against the
`:core:testing` fakes, so no automated test there signs in to a real server, plays a real file through
Media3, or watches the app leave and come back. `beam-android/app/src/androidTest/` is the tier that
does. The real app -- its Hilt graph, its Rust core, its player -- runs on an emulator against two real
`beam-server`s, Postgres and Dex. Compose UI test drives the app's own screens, and UiAutomator drives
what belongs to the system: leaving for the home screen and coming back. The device's shell cuts and
restores the network.

`JourneysTest` runs five journeys, in order:

1. **Device-code sign-in** -- type the server's address, accept its self-signed certificate at the
   trust-on-first-use prompt, choose "Sign in with a code", and approve the code the screen shows at
   Dex's own HTTP forms as the static admin. Signed in is the catalog arriving, which the server
   serves only to a session.
2. **Browse** -- Libraries, the library, the title's card, its detail page.
3. **Play, seek, background, resume** -- play, pause, skip forward twice, leave
   for the home screen and come back. The player must be where it was left, and the server's
   continue-watching shelf must hold that position, read by a second sign-in of the same person. So a
   broken progress report fails the journey, which a check of the player alone would miss.
4. **Download and play offline** -- download the title, wait for it under Downloads, cut every
   network until the stack is out of reach, and play it from Downloads until the position moves.
5. **Two servers** -- add a second server from Settings and sign in there as the viewer, see only its
   catalog, switch back to the first and then to the second again, and see only each one's catalog.

A sixth journey lives in an APK of its own, `beam-android/testing/certificates`, because it kills the
app and has to outlive it (#562). Its server's certificate, and its Dex's, come from a private authority
the script generates for the run, and its terminator's *default* TLS options refuse a client without a
certificate from that authority -- default, since a client that connects by address sends no server
name to choose options by. The APK makes itself the device's owner to put the authority and two client
keys, RSA and elliptic-curve, in Android's own store, and gives the device up afterwards. UiAutomator
then connects, picks the RSA certificate in Android's real picker for the app and again for Chrome,
signs in at Dex in Chrome, presses Continue on the server's confirmation page and is returned to the
app (ADR-0024), sees the poster, plays, downloads, kills the app and starts it again, takes the certificate
away, reads the message about it, and picks the other one in Settings. What it cannot show is a key
held in a phone's secure hardware, or a person installing the files through Android's settings.

Each step's screenshot is written to `beam-android/app/build/outputs/e2e-screens/`, named for its
journey and step (`3-resume-05-sought.png`), for the UX review. They are taken by the device's shell
user, so they show the system UI too.

`scripts/android-e2e.sh` builds the stack. It renders the fixture media with the FFmpeg CLI and
composes Postgres, Dex and a TLS terminator from `beam-android/e2e/` as their own project
(`beam-android-e2e`), from empty volumes. Then it starts two host-run servers, each over a database of
its own with its own declared library, and waits until each has indexed its library. The emulator
reaches its host on `10.0.2.2`, and Android refuses cleartext HTTP to anything but loopback, so the
servers and Dex are reached through Traefik with a certificate the script signs itself for that
address. That is also what a LAN server presents, so the trust prompt in journey 1 is the real one.
The tests' own HTTP client trusts that one certificate by its fingerprint and nothing else.

`mise run android:e2e` is the entry point. It uses the device adb already has, or boots the
`medium_phone` AVD that `android:avd` creates, headless, and shuts it down afterwards. `mise run
android:e2e dev.beam.android.e2e.JourneysTest#j3_playSeekBackgroundResume` runs one journey, signing
in first if it has to, and `mise run android:e2e
dev.beam.android.testing.certificates.PrivateServerJourneyTest` runs the sixth alone. The tier needs KVM, a container runtime, an FFmpeg CLI with libx264 and Dex's
port 5556. Like `e2e:server` it is therefore outside `mise run ci` and the pre-push hook (NFR-201).
Compiling the journeys needs none of that, so `android:test`, which `ci` runs, compiles them
(`:app:compileDebugAndroidTestKotlin`, `:testing:certificates:compileDebugKotlin`): a product change that renames a string or content
description the journeys name through `R` fails `ci` rather than the next nightly run.
`.github/workflows/android-e2e.yml` runs it nightly on a KVM-enabled runner, booting the device with
an emulator runner action. It is not a merge gate.

On Android 17 the app asks for the local network permission before it first connects, which
`10.0.2.2` needs ([#552](https://github.com/justin13888/beam/issues/552)); the journeys allow it
through UiAutomator, at sign-in or, opened signed in without it, at launch. So the default
`medium_phone` AVD, at API 37, takes that path, and the nightly job's API 36 device the one where
nothing is asked.

The tier found three defects on its first runs. The first, that the app could not reach a
local-network server on Android 17, is fixed as above. The second, that the client core rejected
every MP4 and Matroska file the server had probed because it matched FFmpeg's demuxer list
(`mov,mp4,m4a,3gp,3g2,mj2`) against single container names
([#554](https://github.com/justin13888/beam/issues/554)), is fixed too, so the fixtures are MP4.
The third, that a cold start with a stored session opened on sign-in because the shell picked its
start destination before the session was read
([#553](https://github.com/justin13888/beam/issues/553)), is also fixed. Each journey launches the
app afresh over the session the first one stored, and fails if it meets sign-in instead of home.

Every journey turns on software decoding in Settings first, as a viewer with no hardware decoder
would: an emulator has none, and without it every title reads as unavailable.

### A server that accepts only the post-quantum key exchange

`mise run android:hybrid` measures what `docs/architecture/security.md` says about a server that accepts
no key exchange but `X25519MLKEM768` ([#620](https://github.com/justin13888/beam/issues/620)). The app's
player and downloads use the platform's TLS and its sign-in page the WebView's, so the answer belongs to
the device: boot an emulator of the version in question first, and the task uses it. It puts server A
behind a terminator limited to that exchange and stops unless the terminator accepts a client that
offers it and refuses one that offers only `X25519` or only `P-256`. Then it runs the sign-in, playback and download
journeys, and prints the Android and WebView versions, the requests that got through the terminator by
user agent, and the handshakes that failed there. On a version without the hybrid the last two journeys
fail, which is the result.

The sign-in journey approves a device code, which goes through the client core, and only passes the
sign-in page on its way. So a line for the WebView (`; wv)`) shows that its handshake succeeds, and
signing in on the page itself is done by hand: with `BEAM_ANDROID_E2E_HOLD=1` the stack stays up
afterwards. Dex there is `dex.beam.localhost:8446`, whose certificate the run's private authority
(`app/build/e2e-stack/private/ca.pem`) signed, so install that authority on the emulator first. The task
needs openssl 3.5 or later besides what `android:e2e` needs.

### The release build in the background

After an app leaves the screen Android caches its process and asks it to trim its memory, which
WebView's library answers from inside that process once a sign-in has used it
([#606](https://github.com/justin13888/beam/issues/606)). The journeys above drive the debug build and
barely leave the foreground, so `mise run android:release:background` is a check of its own. It
installs the shrunk release build as `android:release:smoke` does, starts the stack above, and signs
in to it in the system browser with a client certificate, with a device code, and part-way, choosing the
code and never approving it. After each it goes to the launcher, asks for that trim, and holds the
app to one process for 200 seconds, which `BEAM_ANDROID_BACKGROUND_SECONDS` changes. It needs a booted
device, and is outside `ci` for the reasons `android:e2e` is. That the browser is destroyed with its
screen is `SignInWebViewReleaseTest`'s to show, on the JVM.

The device to run it on is the default `medium_phone` AVD. Its image emulates 16 KB pages on x86_64,
where a kernel older than `android16-6.12-2026-06` converts the shared part of the resident total in
`/proc/<pid>/statm` twice, and so reports more shared than resident memory. WebView 141 to 154
aborts on that when it measures the process on the trim, which it does in any app that has used a
WebView, even one since destroyed; WebView 155 reports nothing instead. `BeamApplication` therefore
withholds the trim while its own count is impossible, and that image is where the check shows it. A
phone, a 4 KB image, or a 16 KB device that counts correctly runs the same check with the trim
passed on as usual, and the script says which of the two it is running.

Two gaps are deliberate:

- **One device profile.** The journeys run on the phone AVD, so the tablet's adaptive layout --
  the navigation rail in place of the bar -- is not driven on a device. `BEAM_ANDROID_E2E_AVD=medium_tablet`
  points a local run at the tablet AVD.
- **The emulator's decoders.** The fixture is H.264/AAC, which every emulator image decodes in
  software. Whether a real device's HEVC, AV1 or HDR decoder behaves as it advertises is still the
  hardware gap below.

### Android TV

The television form factor ([#65](https://github.com/justin13888/beam/issues/65)) is tested on the
JVM, by pressing a remote's keys. `BeamAppTelevisionTest` drives the whole app over the fakes on a
960x540dp screen of a device that reports `FEATURE_LEANBACK`, and asserts what the remote is on;
`PlayerRemoteTest` does the same for the player and `RemoteFocusTest` for a screen that is still
loading. A test of this kind has to leave touch mode before its activity opens, or no button takes
focus.

`mise run android:avd:tv` creates a television emulator to look at it on. Nothing automated runs
there, and no real television has been tried, so what a set does with overscan, its own remote,
its decoders or its keyboard is not verified. The launcher entry stays out of release builds until
it is, and `TelevisionReleaseTest` fails if it gets into one.

## The Android performance tier

No tier above measures how fast the app is. The release build ships a baseline profile, so a
viewer's first start and first scroll run code compiled ahead of time rather than in the
interpreter, and macrobenchmarks time both against NFR-309's budgets
([#535](https://github.com/justin13888/beam/issues/535)). Three modules sit beside `:app`:

- **`:benchmark:journeys`** -- what the viewer does: start the app, sign in, open a library and
  fling its grid to the end and back. It drives the release app from a process of its own through
  UiAutomator, finds each control by the app's own string resources, and approves the device
  code at Dex's HTTP forms through `:testing:dex`, the same `DexBrowser` the e2e journeys use.
- **`:baselineprofile`** -- the generators, a cold start and the browse journey. `mise run
  android:baselineprofile` runs them and writes the profile to
  `beam-android/app/src/release/generated/baselineProfiles/`, which is committed. `android:release`
  fails when that profile does not cover the app's start or the library grid, or when the bundle
  or the APK does not carry a profile.
- **`:benchmark`** -- cold startup with `StartupTimingMetric`, with the profile and with no
  compilation for comparison, and the grid's frames with `FrameTimingMetric`. Both use the
  profile in `Require` mode, so a build without one fails rather than timing the interpreter.
  `mise run android:benchmark` runs them and then reads NFR-309's table, the only copy of each
  budget, and fails when the run's `benchmarkData.json` misses one.

Both tasks use `scripts/android-e2e.sh`'s stack. The script runs with `--profile` or
`--benchmark`, which adds a catalogue of one-second titles to server A's library so the grid
scrolls, and leaves the device's animations on. They therefore need everything the end-to-end
tier needs, and until #552 is fixed an API 36 device as well. Like `perf:server`, a budget only
means something on the host it was measured on, so both tasks sit outside `ci`. `android:test`
compiles the two test modules, so a change to the API they call -- Macrobenchmark, UiAutomator,
`:testing:dex` -- fails `ci`. A renamed string resource does not: the test APK has no `R` of the
app's, so the journeys look each label up by its name at run time, and a rename fails only on the
emulator, at the first step that needs it, naming the resource it could not find.

## Contract testing

Clients are generated from the server's OpenAPI document, so the generator's output is what checks
that call sites match the spec. Around that, each way the contract could drift has its own guard:

- **The router and the spec cannot disagree.** Kynos derives dispatch and description from one
  walk of `create_router`, and `Router::build` refuses a router it cannot describe, so the process
  fails at startup rather than serving an undescribed operation. `routes/contract_tests.rs` asserts
  what that construction does not: that the router describes itself with no violations, and that
  the set of operations it describes equals the set in the committed `beam-web/openapi.json`, so a
  route added or removed without regenerating the clients fails a test rather than silently
  changing the contract ([ADR-0010](architecture/decisions/ADR-0010-openapi-3-2-kynos.md)).

  The metrics label is the matched operation's `paths` key, which Kynos hands to the observer, so
  it is bounded by the number of declared operations and there is no second copy of the route table
  to drift.
- **Test doubles can drift from the spec.** Mocked responses written as bare object literals are
  checked by nothing. The web suite's MSW handlers and factories are typed against
  `components["schemas"]` from the generated client, so a response shape that no longer matches the
  spec fails type-checking. This caught a stale field the first time it was applied. A status code
  is not a type, so `tsc` cannot check it: the default handlers' statuses are read off the
  document instead.
- **The spec itself could change without anyone noticing.** Both committed copies —
  `beam-web/openapi.json` and `beam-client-core/api/openapi.json` — are diffed by
  `mise run codegen:openapi:check` (part of `mise run ci`), which fails when either differs from
  what the router emits, so a wire change is a reviewable diff and `beam-client-core` cannot keep
  generating a client for a server that no longer exists.
- **A consistent spec is not the same as an unchanged one.** `codegen:openapi:check` proves the
  committed document is the one the router emits, not that the document is coherent.
  `routes/conventions_tests.rs` walks it for the `/v1` wire conventions (`docs/architecture/api.md`)
  with no exception list, and proves each rule can fire by running it over a small document built
  to violate it.

## What the hermetic layer deliberately does not cover

Some integrations cannot be exercised without a real external system. The strategy is to test
everything up to the trait boundary hermetically, and validate the real round-trip separately:

- **OIDC ↔ IdP round-trip.** The `beam-auth` client logic is unit-tested exhaustively against a
  `FakeOidcClient` — authorization URL construction, PKCE handling, callback/token exchange, JIT
  user provisioning, admin-claim evaluation. The real browser-driven Authorization Code + PKCE
  flow is exercised against the opt-in Dex (`mise run dev:up`). `mise run dev:verify-oidc`
  smoke-tests the wiring that flow depends on — that one issuer string resolves identically from
  inside the server container and from the host, and that the profile-less stack starts no IdP.
  It needs a container runtime, so like `rust:test:pg` it sits outside `ci` (NFR-201). The
  flow itself, through Dex's real login form, is driven by the browser end-to-end tier below.
- **Real `cameo` → TMDB/AniList network calls.** The enrichment pipeline is unit-tested against its
  provider trait with a programmable fake, covering success, partial failure, retry/backoff, and
  missing-API-key behavior. Real network calls are only exercised by running the server against
  real credentials.
- **Semantics only a real Postgres has** -- `pg_trgm` similarity ranking, actual index usage, and
  migration up/down behaviour. These are covered, but by the opt-in `pg-integration` tier rather
  than the hermetic suite; see "The `pg-integration` tier" below. What remains outside every
  automated suite is the behaviour of a *specific production* database: its data volume, its
  planner statistics, and its version-specific quirks.

- **Hardware video decoding.** `beam-client-core`'s capability matching is table-tested against
  synthetic `DeviceProfile`s, and the Android suite runs on the JVM; only the nightly Android
  end-to-end tier decodes a frame, in an emulator's software decoder. Whether a device's HEVC, AV1, HDR or passthrough audio decoder behaves as its
  `MediaCodecList` entry advertises can only be established on real hardware. This is the sharpest
  edge of the boundary: under direct play ([ADR-0004](architecture/decisions/ADR-0004-never-transcode.md))
  a wrong capability verdict is the difference between a title playing and a green screen, and the
  emulator has software decoders only.
- **The Android UI on a device.** Robolectric renders real pixels on the JVM, which is enough to
  catch a layout or colour regression, but not to catch a surface-lifecycle bug, a
  picture-in-picture transition, or a media session that misbehaves against a real notification
  shade. The Android end-to-end tier covers the core journeys on an emulator, but only nightly,
  and it does not open the notification shade or enter picture-in-picture.
- **The Apple sample-buffer engine on real hardware.** `beam-apple`'s `SampleBufferEngine` demuxes
  Matroska in the core and feeds VideoToolbox itself ([ADR-0013](architecture/decisions/ADR-0013-apple-client-two-engines.md)),
  so it owns A/V synchronisation, seek accuracy and decoder configuration that `AVPlayer` would
  otherwise own. The suite covers the parts that can be: the demuxer against committed real
  Matroska files, and `avcC`/`hvcC` parsing against the records those files actually carry. What no
  simulator can establish is whether a hardware decoder, driven by buffers we built, stays in step
  with its audio over an hour -- the same edge as Android's, arrived at from the other side.
- **A real connection that comes and goes.** Recovery, metered detection and the change from one network
  to another ([#695](https://github.com/justin13888/beam/issues/695)) are tested with injected networks
  and failures; `beam-web/e2e/playback.e2e.ts` takes Chromium offline and back. Not tried: a phone
  walking from Wi-Fi to cellular, a real metered connection, focus on a television, `AVPlayer` opening a
  film again after its connection died, how much AVFoundation reads of a file it only prepares, and
  AirPlay or Cast through a dropped connection. No part of it has run on an Android or Apple device or
  simulator, and `navigator.connection`, by which the web client knows a metered connection, exists in
  Chromium alone.
- **Dark mode in the Apple snapshot tier.** The references are light mode only, because
  `glassEffect` does not render its material offscreen and resolves content colours against the
  light appearance regardless of the host's `overrideUserInterfaceStyle`. A recorded dark reference
  would be black text on a black ground -- a picture of a renderer limitation that would then pass
  forever whether or not dark mode worked. Dark mode is checked on a device.
- **The collection and people pages in the native apps.** They are tested on the JVM, by
  screen tests over the fakes, and by the Apple model tests on a simulator. No phone, tablet,
  television, iPhone, iPad or Mac has been used to try them, so scrolling through a long cast,
  portraits from a real provider and the remote's path between the rows are not verified.

This is a deliberate, accepted boundary: the unit suite guarantees "business logic behaves
correctly given any trait response"; only a real system can guarantee "the real external system
behaves the way our fakes assume."

## Coverage & CI gates

| Suite | Tool | Threshold | Enforced by |
|---|---|---|---|
| Rust workspace | `cargo-llvm-cov` | lines 81%, regions 81%, functions 73% | the `rust:coverage` task in `mise.toml`, run by the `rust-test` job in `.github/workflows/ci.yml` |
| Web (`beam-web`) | `@vitest/coverage-v8` | lines 79%, functions 72%, branches 70%, statements 76% | `coverage.thresholds` in `beam-web/vitest.config.ts`, through the `ts:coverage` task the `ts-test` job runs (see "Web test stack") |
| Android (`beam-android`) | JUnit + Robolectric | no percentage gate; the suite must pass | the `android:test` task in `mise.toml`, run by the `android-test` job |
| Android screenshots | Roborazzi | every reference must match | the `android:screenshot` task, run by the `android-screenshot` job |
| Apple (`beam-apple`) | swift-testing | no percentage gate; the suite must pass on macOS and the iOS simulator | the `apple:test` task in `mise.toml`, run by the `apple` job |
| Apple snapshots | swift-snapshot-testing | every reference must match, on one pinned simulator and Xcode | the `apple:snapshot` task, run by the `apple` job |

**Regions, not branches.** `cargo-llvm-cov`'s `--branch` requires
`-Z coverage-options=branch` and therefore a nightly toolchain, and
`rust-toolchain.toml` selects stable. LLVM *regions* are a superset of branches -- every match
arm and every `&&` / `||` short-circuit carries its own counter -- so `--fail-under-regions` is the
honest stable-toolchain branch gate, and it is the number that tracks mutation score. Measure with
`mise run rust:coverage:report`, which prints the per-file Regions / Functions / Lines table without
enforcing anything.

`beam-client-core` is part of the Rust workspace and counts towards the gate above, with one
exclusion: spargen's generated client is emitted into `OUT_DIR` and is excluded by
`--ignore-filename-regex`, since it is a generator's output rather than hand-written logic. The
crate's own logic — capability matching, up-next, paging, the progress throttle — is pure and
exhaustively table-testable, so it raises the workspace number rather than straining the gate.

The Android suite has no percentage threshold, deliberately. A Compose codebase is mostly
declarative UI, and a line-coverage denominator counting every composable rewards tests that
instantiate screens without asserting anything about them. The gate is that the behavioural tests
and the screenshot references both pass; screenshot diffs upload as CI artifacts on failure,
because a failed screenshot check without the diff tells a reviewer only that something moved.

**The screen matrix.** Every feature screen has references for the loading, empty, error and
content states its state model can express, recorded by a `*ScreenshotTest` beside the screen
through `ScreenshotMatrix` in `core/testing`. Each state is built from the `Fixtures` builders, and
an error's message comes from the production mapping (`BeamException.toFailure()`), never from a
live server. Four axes could multiply every state -- phone or tablet, light or dark, font scale 1.0
or 2.0, left to right or the `ar-XB` right-to-left pseudo-locale -- and the matrix is pruned by one
rule:

- every state is recorded once at the baseline: phone, light, 1.0, left to right;
- the content state is recorded again on each axis moved on its own: dark, tablet, 2.0, `ar-XB`.

Loading, empty and error are design-system views a screen places, and how they react to an axis
the design system's own references already show; content is where a screen's own layout lives, so
it is where an axis can break something the baseline does not show. Moving one axis at a time keeps
every diff attributable to the axis that caused it. A screen with no such state -- downloads, read
from the device, cannot fail to load -- declares only the states it has. Both devices are mdpi, so a
1dp change is a 1px change: moving one list's padding by 1dp fails every one of its content
references. Each case runs in UTC, so a date on screen does not depend on the host's zone.
Two more devices sit outside the shared variants, for the screens laid out for them alone: a phone
held sideways and a foldable half-open in the tabletop posture, which the player records. The
list-detail layouts belong to the app's navigation host rather than any feature, so their tablet
references are recorded by `BeamAppListDetailTest` in the app module, which drives the real
activity at the matrix's tablet and phone sizes.

`mise run android:play:assets` takes the Play listing's images from the running app: the
icon, the feature graphic, and phone, 7-inch, 10-inch and foldable screenshots. It drives the app on
the emulator over the stack `android:e2e` uses, with a library of Blender's open movies
(`beam-android/e2e/store`) in place of the generated fixtures, and one emulator resized for each kind
of device. The images go to the fastlane metadata with `play-assets.json`, which names the commit
they were taken of and each file's hash. So it refuses to run unless the working tree is clean and
`HEAD` is on `origin/master`; `BEAM_PLAY_ASSETS_PREVIEW=1` lifts that and writes to
`beam-android/app/build/outputs/play-assets/`. An emulator has no hardware decoder, so the run
reports its decoders as hardware ones, as a phone's are; otherwise every title page would carry the
software-decoding warning. Like `android:e2e` it is outside `ci`, and it asserts nothing about the
app. Neither fastlane nor Gradle Play Publisher has a foldable type, so those are uploaded by hand.
The task holds each image to Play's rules before it writes any, and `PlayAssetsTest` fails where the
committed images are not exactly the ones the manifest lists. Nothing fails when a screen changes after its picture was taken: the manifest's commit
says how old the set is, so take it again before a release that changes how the app looks.

Run locally with `mise run rust:coverage`, `mise run ts:coverage`, `mise run android:test` and
`mise run android:screenshot`. Both use the same commands CI
does, and the Rust one vendors FFmpeg by default on hosts without the system development libraries
(see `BEAM_CARGO_FEATURES` in `mise.toml` and
[ADR-0007](architecture/decisions/ADR-0007-vendored-ffmpeg-local-dev.md)). Reports are CI artifacts;
the threshold flags are the actual gate — there is no external coverage service.

`coverage.include` counts every matching source file in the denominator, not just the files a test
imports, so these numbers describe the whole SPA rather than the tested slice of it.

**Ratchet, don't relax.** Raise thresholds as the suites mature; never lower them to make a PR
pass. If a PR fails the coverage gate, add the missing tests (or isolate genuinely untestable
code). Threshold changes are a deliberate, reviewed decision tied to an actual improvement in the
suite.

A line-coverage percentage says a line executed; it says nothing about assertion quality, and
nothing about the integrations deliberately excluded from the hermetic layer above. Treat the gate
as a floor against undertested code, not as validation of the real external round-trips -- assertion
quality is what the mutation-testing loop measures, and the real round-trips are what the
`pg-integration` tier and the two end-to-end tiers cover.
