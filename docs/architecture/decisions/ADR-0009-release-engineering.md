# ADR-0009: One command source of truth, one product version, one release train

## Status

Accepted.

## Context

Beam's automation had three sources of truth for "what a check is". `.github/workflows/rust.yml`,
`.github/workflows/typescript.yml`, and `.github/workflows/lint.yml` hardcoded commands inline;
`lefthook.yml` restated them with different flags (`cargo clippy-local` locally versus `cargo clippy
--workspace` in CI); and `AGENTS.md` restated them again in prose. They drifted, as duplicated
configuration always does: Bun was pinned to `latest` in CI but `1.3` in the container images, and
the container images built FFmpeg 8.0 while `ffmpeg-next` and CI had moved to 8.1.

Versioning had no source of truth at all. Six crates each declared `version = "0.1.0"`
independently, the root `package.json` said `0.0.1`, `beam-docs` said `0.0.1`, and `beam-web` had no
version field. Nothing kept them in step and nothing said which one described "Beam".

There were no tags, no `CHANGELOG.md`, and no published images. Every deployment built both
Containerfiles from source, including compiling FFmpeg — the single largest deployment-friction item
([#72](https://github.com/justin13888/beam/issues/72)).

## Decision

**`mise.toml` is the single source of truth for tools and commands.** Every check has exactly one
definition, as a mise task. CI (`.github/workflows/ci.yml`) and the git hooks (`hk.pkl`) both invoke
`mise run <task>`; neither restates a command. Adding a check means adding a task. Rust is the one
deliberate exception: `rust-toolchain.toml` selects the toolchain (latest stable), because rustup and rust-analyzer already
honor it and duplicating it in `mise.toml` would recreate the very drift this ADR removes.

**`hk` runs the git hooks.** `pre-commit` is staged-file-scoped and auto-fixing; `commit-msg` runs
`convco` so that non-Conventional Commits are rejected at authorship; `pre-push` approximates CI,
omitting only coverage instrumentation and container builds. (Amended — issue #478 — `pre-push`
now compiles nothing, and `mise run ci` at the head being merged is the gate. Branches are pushed
after every commit, so a whole-workspace `cargo clippy` and `cargo test` on every push repeated the
full gates many times for one change, and a merge push re-ran them on a head `ci` had already
passed. `pre-push` keeps only static checks that read files and finish in seconds: commit messages,
the hook environment probe, `rustfmt` over the pushed `.rs` files, the lockfile, the FFmpeg pin,
the compose and chart invariants, the mutants-skip guard and the file-size gate. Clippy, the Rust
tests, `cargo-deny` (whose advisory database can fail a push for an advisory published since,
whatever the push changed), and the TypeScript, docs, Android and Apple suites are `ci`'s alone.
`rust:clippy:affected` and `rust:test:affected` -- which `scripts/affected-rust-packages.sh` scopes
to the owning workspace members and their reverse dependencies, `--workspace` only when
`Cargo.lock`, the root `Cargo.toml`, `rust-toolchain.toml`, `clippy.toml` or `.cargo/**` changed --
and `ts:test:related` remain as quick local checks no hook runs. `mise run ci` together with CI's
`ci-ok` remains the gate before a merge, and is unchanged.)

**Conventional Commits are enforced, and drive versioning.** `convco` lints — at commit time, over
the commit range on a pull request, and against the pull request title, since a squash merge lands
that title as the commit release-please parses. `convco` does not generate the changelog;
release-please does, from the same commits.

**Beam has one product version.** `[workspace.package].version` in the root `Cargo.toml` is
inherited by every workspace crate (six when this was written, eight now); the three `package.json` versions, `version.txt`, and the Helm chart's
`version` and `appVersion` (`charts/beam/Chart.yaml`) move in lockstep.
One tag, `vX.Y.Z`; one GitHub Release; one `CHANGELOG.md`. This is honest about what Beam is: a
server binary and a web image built from the same commit. No crate is published to crates.io, so
per-crate versions would carry no information.

**release-please runs the release train.** It keeps a `chore: release vX.Y.Z` pull request open on
`master`, and merging it tags the commit and creates the Release. That Release publishes multi-arch
`linux/amd64` + `linux/arm64` images to `ghcr.io/justin13888/beam-server` and
`ghcr.io/justin13888/beam-web` (tagged `vX.Y.Z`, `X.Y`, and `latest`), attaches `openapi.json`,
`beam-web-dist.tar.gz`, and `SHA256SUMS`, and deploys the docs site.

**Beam stays on `0.x` until leaving it is decided.** (Amended — issue #427.) Beam is pre-alpha and
its migrations may be destructive, so a `1.0.0` would promise a stability it does not have. The
`"."` package in `release-please-config.json` sets `bump-minor-pre-major` and
`bump-patch-for-minor-pre-major`: below `1.0.0`, a breaking change (`feat!`, `fix!`, or a
`BREAKING CHANGE:` footer) bumps the minor version and a `feat` bumps the patch version, so no
commit can carry the version to `1.0.0` on its own. Without them, the first `!` commit on `master`
made the pending release pull request propose `1.0.0`. Leaving `0.x` is a deliberate decision,
recorded by amending this ADR: it is made by landing a commit with a `Release-As: 1.0.0` footer,
and once the version is `1.0.0` or above both settings stop applying and ordinary semantic
versioning resumes.

## Consequences

Container images are built on **native** runners (`ubuntu-latest` and `ubuntu-24.04-arm`) rather
than under QEMU, because `beam-server` compiles FFmpeg from source and emulated arm64 would take
hours. This depends on the repository being public, where arm64 runners are free.

`beam-web/openapi.json` is a **build-context input**, not something the image generates. The web
image previously compiled FFmpeg and the entire Rust workspace across four stages purely to run
`cargo run --example export_openapi`. CI and `release.yml` now run `mise run codegen:openapi` before
building. The cost is that a bare `podman compose build web` requires that task first; the image
fails with an explicit message when the spec is absent.

Bumping `[workspace.package].version` invalidates every `beam-*` entry in `Cargo.lock`, and
release-please's `simple` strategy has no Cargo updater. `release.yml` therefore refreshes the
lockfile on the release branch, and the `rust-lockfile` CI job is the tripwire if that ever
regresses. The alternative — release-please's `cargo-workspace` plugin — updates `Cargo.lock` for
you but produces per-crate tags, contradicting the single-version decision above.

`ci-ok` is the only status check branch protection should require. Path-filtered jobs report as
"skipped", and GitHub counts a skipped required check as passing, so requiring the individual jobs
would let a Rust-only pull request merge without the TypeScript jobs having run. `ci-ok` fails
unless every job either succeeded or was skipped.

**Two prerequisites must be configured by a repository admin**, or the release train does not run:

- **`RELEASE_PLEASE_TOKEN`** — a fine-grained PAT with `contents: write` and `pull-requests: write`.
  Pull requests created with the default `GITHUB_TOKEN` do not trigger workflows, so without this
  the release pull request shows zero status checks and branch protection blocks its merge. The
  `Cargo.lock` sync push needs it for the same reason.
- **A bootstrap tag** matching `.release-please-manifest.json` (`v0.1.0`), so release-please has a
  baseline rather than walking the entire history.

A release branch release-please opened before a change to `release-please-config.json`
(`release-please--branches--master--components--beam`) carries what the old configuration
proposed; delete it so the next run regenerates it from scratch under the new one.

Optionally, `CLOUDFLARE_API_TOKEN` and `CLOUDFLARE_ACCOUNT_ID` enable the docs deploy. Cloudflare
Pages' Git integration triggers only on branch pushes, never on tags or Releases, so a released docs
site has to be pushed with `wrangler`; the job skips silently until those secrets exist.

**Android release signing and Play delivery are optional too.** (Amended — issue #528.) Every
release attaches the Android APK, the App Bundle (`beam-vX.Y.Z.aab`), the R8 mapping
(`beam-vX.Y.Z-android-mapping.txt`) and the native debug symbols for `libbeam_client_core`
(`beam-vX.Y.Z-android-native-debug-symbols.zip`). Play vitals is the app's only crash reporting
(ADR-0019), and the bundle carries the mapping and the symbols in its own metadata, so a bundle
uploaded to Play symbolicates its crashes and ANRs with nothing else uploaded. Without the secrets
below the APK and bundle are unsigned, exactly as `ci` builds them; a release meant for Play needs:

- **`ANDROID_KEYSTORE_BASE64`** — the upload keystore, base64-encoded (`base64 -w0 upload.jks`).
  The workflow decodes it into the runner's temporary directory; Gradle takes it only as a path.
- **`ANDROID_KEYSTORE_PASSWORD`**, **`ANDROID_KEY_ALIAS`**, **`ANDROID_KEY_PASSWORD`** — the
  keystore's password, and the alias and password of the upload key inside it.
- **`PLAY_SERVICE_ACCOUNT_JSON`** (optional) — the JSON key of a Google Cloud service account
  invited to the Play Console with release permission for the app. With it and the four above, the
  release workflow runs `android:publish:internal`, which uploads that same signed bundle to the
  `internal` track with the version's `changelogs/<versionCode>.txt` as its release notes, then the
  store listing text and screenshots, all from `beam-android/fastlane/metadata/android/en-US/`
  (the account therefore also needs the Console's store-presence permission). Every release runs
  `android:play:stage` first, with or without this secret, which lists exactly those files and
  writes the notes from `CHANGELOG.md` where they were not committed. Play's API cannot create an
  app, so the first bundle is uploaded by hand in the Play Console; every release after it is
  uploaded by the workflow.

The four signing values reach Gradle as `BEAM_ANDROID_KEYSTORE` (a path),
`BEAM_ANDROID_KEYSTORE_PASSWORD`, `BEAM_ANDROID_KEY_ALIAS` and `BEAM_ANDROID_KEY_PASSWORD`, from the
environment or from Gradle properties of the same names. All four or none: a partial set fails the
build rather than producing an unsigned bundle Play then refuses. `android:release:smoke` proves the
path without any secret: it signs with a throwaway key, checks the bundle's signer and symbols, has
bundletool produce the split APKs a connected device would be served, installs them and launches the
app.

The `cargo t-local` / `clippy-local` / `build-local` aliases are gone with `.cargo/config.toml`: they
hardcoded a third copy of the vendored-FFmpeg feature list. `BEAM_CARGO_FEATURES` in `mise.toml` is
now the only place it appears.

Contributors now need `mise` (and, for the vendored-FFmpeg build, `nasm`). `mise install && mise run
setup` replaces the previous rustup/bun/`lefthook install` sequence. (Amended 2026-09-27 — see issue
#178 — mise now provides `nasm` too, and every task provisions what it needs on first use: the JS
tasks install `node_modules` through `deps:js`, and the Android tasks install the pinned SDK and NDK
through `android:sdk` into a mise-owned `ANDROID_SDK_ROOT`. Beyond `mise`, a contributor needs only
rustup, plus Xcode on macOS for the Apple client, so a fresh macOS or Linux checkout passes the
`pre-push` hook with no other setup. Amended again — issue #201 — the `pre-commit` biome step runs
through `mise run ts:biome` too, so a fresh checkout's first JS commit installs `node_modules`
rather than failing, and `deps:js` names its freshness stamp after the resolved Bun version so a
Bun upgrade reinstalls. Amended again — issue #204 — every hook step runs with `GIT_DIR` and
`GIT_WORK_TREE` removed from its environment. Git exports `GIT_DIR` to hooks in a linked worktree
and `hk` adds `GIT_WORK_TREE`; left in place they reached cargo build scripts, and the `git clone`
in the vendored FFmpeg build failed on a fresh worktree's first push. `check:hook-git-env`, part of
`mise run ci`, drives the hook under that environment to keep it so.) Existing clones must delete the
stale lefthook shims in `.git/hooks/`: `hk` installs via git's `hook.*` config on git 2.54+ rather
than by writing hook files, so the old shims would otherwise keep running alongside it.

`pre-push` gates each step on a glob over the files being pushed, so what it costs depends on how
`hk` builds that file set. (Amended — issue #282.) For a branch the remote does not have yet, `hk`
1.57.0 diffs against `default_branch`, and against the empty tree when that ref does not resolve --
which hands every tracked file to every step, and turns a one-line change into a full Rust, Android
and Apple build. Two things led there, and only one is fixable in `hk.pkl`:

- `default_branch` was the local `master`, which nothing fetches, so a long-lived clone or a linked
  worktree diffed against a stale base and picked up everything merged since. It is now
  `origin/master`, the base `commits:check` already measures from.
- A push to a URL (`git push https://github.com/justin13888/Beam.git HEAD:refs/heads/x`) makes git
  pass the URL where the remote name goes, and `hk` then looks for `refs/remotes/<the URL>/master`,
  which never exists. No `hk` setting changes that. **Push by remote name**; where SSH is
  unavailable, set `remote.origin.pushurl` to the HTTPS URL and keep pushing to `origin`.
