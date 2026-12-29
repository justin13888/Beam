# ADR-0021: The /v1 wire contract is frozen; a breaking change goes to /v2

## Status

Accepted. Closes the freeze [#190](https://github.com/justin13888/beam/issues/190) set out to make.
Its last item, which waited on a spargen release, landed in
[#300](https://github.com/justin13888/beam/issues/300) before the freeze shipped.
Builds on [ADR-0010](ADR-0010-openapi-3-2-kynos.md) and [ADR-0012](ADR-0012-native-client-rust-core.md).

## Context

Every client Beam has -- `beam-web`, `beam-client-core` and the Android and Apple apps above it --
is generated from one OpenAPI document. Until #190 that document was consistent by habit: lists
were bare arrays in some places and connections in others, offsets in some and cursors in others,
`H264` beside `next_up`, epoch integers beside RFC 3339 strings, a `duration` in seconds beside a
`runtime` in minutes, and `info.version` a literal `1.0.0` that named no release. Each shape a
document gets wrong is a shape every generated client inherits, and a native app on a phone cannot
be upgraded in step with the server it talks to.

## Decision

**`/v1` is frozen.** A change that would break a client generated from the current document -- a
removed or renamed operation, field or enum value, a type narrowed, a status or problem type a
client relies on changed -- is made under `/v2`, never by editing `/v1` in place. Adding is not
breaking: a new operation, a new optional field, a new list's connection, a new problem type on an
existing status, a new enum value, a new kind in a tagged union.

**A client tolerates a value it was not built with.** This rule was settled before the first release
([#561](https://github.com/justin13888/beam/issues/561)), because an installed app cannot be taught
it later. `beam-client-core` generates its client with every string enum and every tagged union open
(`beam-client-core/build.rs`), so an unlisted value decodes into a catch-all that keeps its
spelling. What the app does with one is decided once, in the core, by what the value is for:

| The value | What the client does |
|---|---|
| Names something the viewer reads (a log level, an enrichment status, a size range, a subtitle mode) | It reaches the app as `Unknown`, or as the server spelled it, and the row is shown. |
| Decides how something behaves (a scan's state, a subtitle's origin, a marker's kind) | It is worked out from the fields beside it, or left out where nothing beside it tells. The file still plays. |
| Is a kind of title (`media_type`, `kind`) | The title is left out of lists; opening it directly is a `Protocol` error naming the kind. |
| Is part of a set the client writes back whole (locked fields, the subtitle mode) | It is sent back as it was read. A write never erases a value the app could not show. |
| Is a problem `type` | The error is classified by its status, and carries the `type` as sent. |

So a new value must be one an older client can skip without being wrong. A value whose
misunderstanding would harm a viewer is a new field or a `/v2` route, not a new value.

**One exception, made once.** The watchlist and favourites -- `GET /v1/watchlist`,
`GET /v1/favourites`, the `PUT` and `DELETE` on each, and `in_watchlist` and `in_favourites` in
`UserTitleState` and `UserGroupState` -- were removed from `/v1` in place
([#723](https://github.com/justin13888/Beam/issues/723)), with every saved entry. Beam should not
store preferences of its own beyond what playback needs, and carrying two unused lists behind a
`/v2` would have kept them for as long as `/v1` is served. The maintainer accepted the break because
Beam was still a release candidate and no Beam app called the operations. Neither will be true again:
this sets no precedent once 0.2.0 is stable, and a break after that goes to `/v2`.

**The conventions are executable.** `beam-server/src/routes/conventions_tests.rs` walks the exported
document and fails on any violation, with no exception list -- a schema that cannot comply is
changed, not waived: R1 (`snake_case` enum values and consts), R2 (no `Dto`/`Response` names), R2b
(no two enums with one value set), R3 (no bare-array response; every list is a `*Connection`), R4
(identifiers are UUIDs), R5 (`*_at` instants, `format: date` days, no epochs), R6 (measured numbers
name their unit), R8 (`info.version` is the release), R9 (no single-key `oneOf` or `anyOf`
wrapper: `MediaMetadata` carries a `media_type` tag beside its fields) and R10 (a `409` or `422`
names its problem type, Kynos's own body rejection aside). `docs/architecture/api.md` describes
them; the test is the contract.

**`info.version` is the release, not the contract.** It is `CARGO_PKG_VERSION`, so the document a
release ships names that release, and the release workflow regenerates both committed copies on the
release pull request. The contract's version is the path prefix.

## Consequences

- A `/v1` client keeps working against every later server: the freeze is what makes an installed
  Android build safe to leave alone.
- A breaking need costs a `/v2` route (or tree), served beside `/v1` until no supported client
  calls the old one. That cost is the point; it is what keeps "small" breaks from accumulating.
- A new list starts life as a connection, and may start unpaged (`items` is everything,
  `page_info` one complete page) and page later without a break.
- An enum added to the contract is open without anyone choosing it. The test
  `every_enum_in_the_contract_decodes_a_value_it_does_not_list` fails until it is listed there,
  which is the prompt to decide what its unknown value does.
- The rules guard the document Beam emits, not Kynos or spargen: a gap in either is fixed upstream
  (CLAUDE.md rule 3).
