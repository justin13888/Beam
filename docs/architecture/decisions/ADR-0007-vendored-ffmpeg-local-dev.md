# ADR-0007: Vendored FFmpeg feature for local dev/test only

## Status

Accepted.

## Context

`cargo test --workspace` links `ffmpeg-next`, which requires system FFmpeg *development* libraries
(the `.pc` pkg-config files and headers) to build against — not just the FFmpeg runtime. Many hosts,
particularly immutable-OS setups like Fedora Silverblue, don't ship these development packages by
default even when the FFmpeg runtime itself is present, which means a plain `git clone && cargo test`
fails on a meaningful fraction of contributor machines. CI works around this by compiling
FFmpeg 8.0 from source and exporting `PKG_CONFIG_PATH` — which works, but is slow and
does nothing for a developer's local machine, where the same friction remains. ADR-0004 confined
`ffmpeg-next` usage to `beam-index` alone, which narrowed the problem but didn't
remove it: `beam-index`'s tests (and any workspace-wide `cargo test`) still need something to link
against.

## Decision

We added a `vendored-ffmpeg` Cargo feature to `beam-index`, using `ffmpeg-sys-next`'s `build` +
`static` features to statically compile a plain FFmpeg from source as part of the build. This
vendored build is deliberately non-GPL, LGPL-only — no `libx264`, `libx265`, or other
proprietary/copyleft-triggering codec libraries — since it only needs to back the *probing* path
(reading container/stream metadata), which relies on FFmpeg's native decoders, not its encoders or
GPL-licensed codec libraries. This feature is strictly a local-dev/test convenience: container
images and CI continue to dynamically link a system-provided FFmpeg.

## Consequences

**Positive:**
- `cargo test --workspace` becomes hermetic and works out of the box on hosts without system FFmpeg
  dev packages, directly fixing the Fedora Silverblue-class friction this ADR is written to solve.
- Because the vendored build is LGPL-only with no proprietary codec libraries, it introduces no new
  licensing obligations for a developer's local throwaway test binary.
- Confining this to a feature flag (opt-in) rather than the default keeps normal builds unaffected
  for contributors who already have system FFmpeg dev libraries installed and would rather not pay a
  static-compile cost on every clean build.

**Negative / accepted cost:**
- The first build with `vendored-ffmpeg` enabled compiles FFmpeg from source, which is slow (minutes,
  not seconds) — mitigated by normal Cargo build-artifact caching across subsequent builds, but a real
  cost on a clean checkout or CI cache miss.
- `ffmpeg-sys-next`'s build script fetches that source with a `git clone` from GitHub into each
  fresh build directory, so every new worktree or cleaned `target/` once needed the network, and one
  dropped connection failed the build. Mitigated (#281): `mise run deps:ffmpeg-source`, which every
  Rust task depends on, fetches the branch once per host into a cache with retries, and a git
  `url.insteadOf` rewrite in `mise.toml`'s `[env]` points the build script's clone at it. The
  compile itself was still repeated per build directory, and often twice within one: see the
  amendment below.
- Static-linking FFmpeg into a *distributed* artifact (a container image, a release binary) has
  different licensing implications than a developer's local test binary — specifically, this ADR does
  **not** extend to container images or CI, which deliberately keep dynamically linking a
  system-provided FFmpeg for licensing and image-size reasons. This is a considered boundary, not an
  oversight: mixing the two build modes inconsistently across environments is an accepted complexity
  in exchange for keeping distributed artifacts on the simpler, well-understood dynamic-linking
  licensing story.
- A vendored, LGPL-only FFmpeg build supports a strict subset of the codecs a full system FFmpeg
  build might (no proprietary codec libraries), which is sufficient for `beam-index`'s probing
  use case (which relies on natively-supported decoders) but would not be sufficient if some future
  use case needed encoding via a licensed codec library locally.

## Amendment: one FFmpeg build per host (2026-11-20, issue #478)

The `build` feature compiles FFmpeg inside its build script's `OUT_DIR`, which is private to one
target directory and one build-script hash. `bindgen` is a build-dependency of `ffmpeg-sys-next`
only, so any change in host-side feature unification between cargo invocations -- another `-p`
selection, `--all-targets` -- re-hashes it, gives the build script a new `OUT_DIR`, and compiles
FFmpeg from scratch: about 1 GB and several minutes per copy, through a `configure` whose thousands
of probes sccache cannot cache. One host with nine worktrees held fifteen such copies.

The local default is now a second feature, `prebuilt-ffmpeg`, which enables `ffmpeg-next/static`
without `build`. `mise run deps:ffmpeg-build`, which every Rust task depends on, compiles FFmpeg once
per host into `BEAM_FFMPEG_CACHE`, keyed by the `ffmpeg-sys-next` version Cargo.lock resolves, the
source mirror's commit, the feature set and the host triple. It drives `ffmpeg-sys-next`'s own
build script, with the feature set `vendored-ffmpeg` gives it, so the FFmpeg is the same LGPL-only
static build this ADR chose and no configure flag is restated. `ffmpeg-sys-next` then finds it
through pkg-config (`PKG_CONFIG_PATH`, set by `mise.toml` only when `prebuilt-ffmpeg` is selected),
so the FFmpeg no longer depends on `OUT_DIR`, the `bindgen` hash or the package selection. That is
also what lets `rust:clippy:affected` and `rust:test:affected` scope cargo to the packages a change
affects (ADR-0009) without rebuilding FFmpeg for each new selection.

`vendored-ffmpeg` keeps working unchanged. `mutation-testing` still uses it, which is what CI's
mutants job builds. A host that links `prebuilt-ffmpeg` builds the `mutation-testing-prebuilt`
twin instead, so cargo-mutants' scratch copies link the per-host FFmpeg too rather than each
compiling their own. CI and container images are unaffected: they set
`BEAM_CARGO_FEATURES=""` and link the system FFmpeg, and both `deps:ffmpeg-*` tasks are no-ops there.

The same change makes Rust compiles cacheable across worktrees: `mise.toml` exports
`SCCACHE_BASEDIRS` with the checkout root (so `target/`, `OUT_DIR` and the crate paths hash the same
in every worktree) and the cargo home, and the Rust tasks `mise run ci` and CI run set
`CARGO_INCREMENTAL=0`, because sccache refuses incremental compiles. The host's sccache setup itself
stays outside the repository; see `docs/operations/configuration.md`.

Nested checkouts inherit the enclosing checkout's default. mise loads every `mise.toml` from the
filesystem root down, so a worktree nested inside another checkout (as `.claude/worktrees/*` is)
reads that checkout's `[env]` first, and `BEAM_CARGO_FEATURES`'s `env.` template -- which exists so
an explicit caller value wins -- then keeps the outer checkout's value rather than applying its own
default. Two consequences follow while the outer checkout and a nested one disagree. A nested
checkout of this change under an older outer checkout resolves `vendored-ffmpeg`, so its gates run
the old path unless `BEAM_CARGO_FEATURES` is exported explicitly. A nested checkout of an older
branch under an outer checkout that carries this change resolves `prebuilt-ffmpeg`, a feature its
own `Cargo.toml` lacks, and every Rust task in it fails until it merges this change (or exports
`BEAM_CARGO_FEATURES=beam-index/vendored-ffmpeg,beam-server/vendored-ffmpeg`). Branches in flight
when this lands should therefore merge the default branch before their next Rust task; once both
sides carry this change they agree and the inheritance is invisible.

## Amendment: the image ships a minimal FFmpeg, built by one script (2026-12-28, issue #713)

The server image and CI used to link a general FFmpeg: every demuxer and decoder, GPL encoders
(`libx264`, `libx265`) and others, their Debian packages, and the `ffmpeg` program. Beam only reads
media, so all of that was size and attack surface.

`scripts/build-ffmpeg.sh` now builds the one FFmpeg that the image ships and that CI's system-FFmpeg
jobs test against. It holds the demuxers, decoders and parsers that probing, scrub previews and
intro detection use, the one image encoder previews are written with, and nothing else: no other
encoder, no muxer, filter, device, network protocol or program. It is LGPL, and the image still
links it dynamically. The script refuses a source archive whose SHA-256 is not the one it names,
and the image build fails if an encoder library is present. The server image went from 256 MB to
159 MB (amd64, unpacked).

A codec missing from the script is a file Beam cannot index. `beam-index/tests/fixtures/formats` holds
a sample of every extension Beam claims to index, which the tests probe, preview and listen to with
whichever FFmpeg they link, this one in CI. Add to the script before adding a format.

The local default is unchanged: `prebuilt-ffmpeg` still links the fuller static build, so a gap
between the two shows only in CI, or by building with the script and `BEAM_CARGO_FEATURES=""`. CI
steps that make media with the `ffmpeg` program install the distribution's.
