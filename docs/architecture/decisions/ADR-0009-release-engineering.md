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

**[vibe-check](https://github.com/getkono/vibe-check) runs the checks it matches.** (Amended — issue
#548.) One CI job, `vibe-check`, replaces the eleven that ran formatting, clippy, `cargo-deny`, Biome,
the lockfile, OpenAPI drift and the static invariant scripts. `vibe-check.toml` lists its checks, and
`ci-ok` requires the job like any other. A check moved only where vibe-check is at least as strict as
the job it replaced:

- **Built in:** `rust.fmt`, `rust.clippy`, `rust.deny`, `rust.advisories`, `js.install` and `js.biome`.
  vibe-check owns these command lines, the second exception to the rule above. The mise tasks
  (`rust:fmt`, `rust:clippy`, `rust:deny`, `ts:check`) remain what `mise run ci` runs. Tool versions
  cannot drift: `cargo-deny` comes from `mise.toml`'s pin and Biome from `package.json`'s.
  `rust.advisories` is not baselined, so an advisory the base branch already has still blocks.
- **The repository's own gates:** each `[[repo.command]]` names a mise task, so its command is still
  defined once. A new check that is static, or that only runs cargo, is added this way, provided a
  filter in the job's `if:` matches every file it reads. Otherwise a change to such a file skips the
  check while `CI` stays green. A check no filter can cover gets a job of its own without an `if:`,
  as `file-size` has.

These stay jobs of their own, because vibe-check would be weaker, or costlier for the same result:

- `commits`: `repo.commits` accepts git's own revert messages, which `convco check` refuses, and
  nothing in vibe-check reads the pull request title.
- `rust-test`: vibe-check gates line coverage only, not regions and functions.
- `file-size` and `migrations-immutable` run on every change, while `vibe-check` is path-filtered so
  that a docs-only change does not compile the server.
- `helm-chart` downloads Kubernetes schemas, which would let a network failure block every Rust or
  web change.
- The TypeScript type check, tests and builds, the docs build, the Postgres and end-to-end tiers,
  and the Android and Apple jobs: vibe-check has no equivalent check.

**CodeQL scans from a workflow, the compiled languages weekly.** (Added — issue #732.)
`.github/workflows/codeql.yml` replaces GitHub's default setup, which guesses how to build a project
and guessed wrong for the Apple and Android clients. JavaScript/TypeScript and the workflows are
scanned on every pull request and every push to `master`. Rust, Kotlin and Swift are scanned on
Wednesdays at 08:15 UTC and by hand (`gh workflow run codeql.yml`), because they are slow and macOS
runners are scarce. Kotlin and Swift are built by `android:build` and `apple:build`, which build the
client core first. The cost is that a flaw in one of those three languages can be on `master` for up
to a week before a scan reports it. It is not a merge gate: `ci-ok` does not depend on it. It saves no
caches. Default setup must stay off (Settings → Advanced Security → CodeQL analysis), because GitHub
rejects a workflow's results while it is on.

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
`ghcr.io/justin13888/beam-web` (tagged `vX.Y.Z`, `X.Y`, and `latest`), attaches `compose.yaml`, `openapi.json`,
`beam-web-dist.tar.gz`, and `SHA256SUMS`, and deploys the docs site.

**Releases are candidates until the series is left.** (Amended — issue #564.) The `"."` package in
`release-please-config.json` sets `"versioning": "prerelease"`, `"prerelease": true` and
`"prerelease-type": "rc.1"`, so the first release after `0.1.0` is `v0.2.0-rc.1`, a GitHub
pre-release, and each release pull request merged after it is `rc.2`, `rc.3` and so on. A candidate's
images are tagged `vX.Y.Z-rc.N` alone: `X.Y` and `latest` belong to final releases. Leaving the
series is one commit, typed `build(release)` so that release-please counts it, that sets
`"prerelease": false`; the pending release pull request then proposes `v0.2.0`. Setting it back to
`true` starts the next series. Never put `release-as` in the configuration: it is not consumed by
the release it names, so every later pull request would propose that same version again.

**A release is rehearsed before it is cut, and repaired without spending a version.** (Amended —
issue #564.) Everything a release builds and publishes is one reusable workflow,
`release-build.yml`, with two callers. Neither copies a job of the other's, so what is rehearsed is
what runs.

- `release-rehearsal.yml` runs it with `publish: false` on every pull request that touches the
  release path, and by hand (`gh workflow run release-rehearsal.yml -f version=0.2.0`). It builds all
  four images, prints the tags they would get, packages the chart, builds the APK and the bundle,
  and, where the signing secrets exist, signs them and prints the certificate. It uploads neither
  signed file: anyone can download an artifact of a public repository, and a rehearsal may build
  unmerged code. Its token can only read, and GitHub gives a fork's pull request no secret, so a
  fork's build is unsigned. The version is the release pull request's own there, and otherwise the
  next candidate after `version.txt`, written into the files `release-please-config.json` lists by
  `release:apply-version`.
- `release.yml` runs it with `publish: true` when release-please cuts a release, and again for a
  release whose build failed: `gh workflow run release.yml -f tag=v0.2.0-rc.1`, on `master`. Only
  the workflow files come from `master`. The source, its mise tasks and the composite actions in
  `.github/actions` come from the tag, so a defect in any of those needs a new version. A repair
  replaces whatever the first attempt published. Repairing a release that is no longer the newest
  leaves `latest`, `X.Y`, the docs site and Play's internal track where they are. For a transient
  failure, such as a registry timeout, re-running the failed jobs of the original run is enough for
  7 days, as long as no newer release exists. After 7 days the artifacts its jobs hand to each other
  have expired, and the repair above is the way. Once a newer release exists, always use the repair,
  even within the 7 days: re-running failed jobs reuses what the original run's `plan` job decided
  when this release was still the newest, and so can move those four back to it. The repair decides
  again.

What a rehearsal cannot show is the registry, Play or Cloudflare accepting an upload, or Sigstore
accepting the keyless signature (below).

**A release is signed with the workflow's own identity.** (Added — issue #713.) `release-build.yml`
attests both images, the Helm chart and every release asset with `actions/attest`: GitHub vouches to
Sigstore for the workflow that is running, and the signature records it in a public log. There is no
signing key to hold, rotate or lose, and what a user checks is which workflow of which repository made
the file ([how](../../operations/deployment.md#verify-a-release)), and that it ran from `master`: the
workflow's name alone would also match a branch that had edited it. Only the three jobs that sign hold
the identity. The others, the one that builds the images among them, hand on files and can only read.
The images also carry the SBOM and the
build record buildx makes, and the chart an SBOM naming the images it installs. The release verifies
its own signatures, by the command users are given, before `X.Y` and `latest` move to the images.
Reproducible builds are not claimed.

A rehearsal must not have that identity, or unmerged code could sign as Beam. It joins its images in a
registry on the runner, signs them with a key it makes and throws away, and checks that they verify
against that key and no other. The first use of the keyless path is therefore a release's own, and a
failure there leaves `latest` where it was.

**What a release is made from is pinned.** (Added — issue #713.) Every action is pinned to a commit and
every image to a digest, with its version in a comment or tag beside it, and `check:pins` refuses one
that is not. Dependabot proposes newer ones. FFmpeg's source is held to a committed checksum, which
the build checks.

**A release is installed before it is trusted.** (Added — issue #713.) Each release attaches
`compose.yaml`, made from `compose.release.yaml` and naming that release's images by digest. The
`install` job installs it in an empty directory as an operator would, with Pocket ID as the identity
provider, signs in, plays a film, and upgrades to it from the previous release. A rehearsal does the
same with its own images. It runs after publishing, so its failure means a release to replace, not one
that was held back.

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
`cargo run --example export_openapi`. CI and the release workflow now run `mise run codegen:openapi` before
building. The cost is that a bare `podman compose build web` requires that task first; the image
fails with an explicit message when the spec is absent.

Bumping `[workspace.package].version` invalidates every `beam-*` entry in `Cargo.lock`, and
release-please's `simple` strategy has no Cargo updater. `release.yml` therefore refreshes the
lockfile on the release branch, and vibe-check's `rust-lockfile` command is the tripwire if that ever
regresses. The alternative — release-please's `cargo-workspace` plugin — updates `Cargo.lock` for
you but produces per-crate tags, contradicting the single-version decision above.

`ci-ok` is the only status check branch protection should require. Path-filtered jobs report as
"skipped", and GitHub counts a skipped required check as passing, so requiring the individual jobs
would let a Rust-only pull request merge without the TypeScript jobs having run. `ci-ok` fails
unless every job either succeeded or was skipped.

**Only `master` saves Actions caches; pull requests restore them.** (Added 2026-12-28.) GitHub lets a
run read caches from its own ref and from `master` only, and evicts the least recently used past
10 GB per repository. While every pull request saved its own, one could fill the store with entries
no other could read, and every branch built cold. So a job that adds a cache saves it only when
`github.ref` is `refs/heads/master`, and `ci.yml` never cancels a `master` run. Jobs that
build much the same things share one entry with one writer, because `master`'s own caches have to
fit the 10 GB as well. `vibe-check`'s action follows the rule through
`cache.save-dependencies` in `vibe-check.toml`. The exceptions are small or rarely rebuilt entries,
such as FFmpeg's. The cost is that a pull request changing what a cache is keyed
on rebuilds it on every push until it merges.

**One prerequisite must be configured by a repository admin**, or the release train does not run:
**a GitHub App** installed on this repository only, with `contents: write` and
`pull-requests: write`, its client ID in the `RELEASE_APP_CLIENT_ID` variable and its private key in
the `RELEASE_APP_PRIVATE_KEY` secret. (Changed 2026-12-27; this was the `RELEASE_PLEASE_TOKEN` PAT.)
Pull requests created with the default `GITHUB_TOKEN` do not trigger workflows, so one opened that
way would show zero status checks and branch protection would block its merge. The `Cargo.lock` sync
push needs the app for the same reason. While `RELEASE_APP_CLIENT_ID` is unset, the workflow opens
and refreshes no release pull request, and says so in a warning annotation and a job-summary line;
the run still succeeds. Tagging and releasing use `GITHUB_TOKEN` in a separate job, so a bad app key
fails the release pull request but not the publishing of a release already tagged.

No bootstrap tag is needed. (Corrected — issue #564; this ADR used to ask for a `v0.1.0` tag.)
release-please takes its baseline version from `.release-please-manifest.json`. A `v0.1.0` tag on a
recent commit would do harm: the commits before it would count as released, and be missing from the
first changelog and from the version bump it derives.

A release branch release-please opened before a change to `release-please-config.json`
(`release-please--branches--master--components--beam`) carries what the old configuration
proposed; delete it so the next run regenerates it from scratch under the new one.

Optionally, `CLOUDFLARE_API_TOKEN` and `CLOUDFLARE_ACCOUNT_ID` enable the docs deploy. Cloudflare
Pages' Git integration triggers only on branch pushes, never on tags or Releases, so a released docs
site has to be pushed with `wrangler`. (Amended — issue #616.) A release without either secret
deploys nothing, and says so in a warning annotation and a job-summary line naming what is missing;
the release itself still succeeds. The deploy goes to the Pages project's production branch, which
it reads from Cloudflare: wrangler's own guess, made from a checked-out tag, is a preview. After a
deploy, `mise run docs:check-live` fails the release's "Check the live privacy page" job unless the
live site serves the privacy policy Google Play's listing links to. A rehearsal does neither.

**Android release signing and Play delivery are optional too.** (Amended — issue #528.) Every
release attaches the Android APK, the App Bundle (`beam-vX.Y.Z.aab`), the R8 mapping
(`beam-vX.Y.Z-android-mapping.txt`) and the native debug symbols for `libbeam_client_core`
(`beam-vX.Y.Z-android-native-debug-symbols.zip`). Play vitals is the app's only crash reporting
(ADR-0019), and the bundle carries the mapping and the symbols in its own metadata, so a bundle
uploaded to Play symbolicates its crashes and ANRs with nothing else uploaded. Without the secrets
below the APK and bundle are unsigned, exactly as `ci` builds them; a release meant for Play needs:

- **`ANDROID_KEYSTORE_BASE64`** — the signing keystore, base64-encoded (`base64 -w0 beam.jks`).
  The workflow decodes it into the runner's temporary directory; Gradle takes it only as a path.
  (Corrected — issue #564.) This key signs the APK on the GitHub Release, so it is the app's signing
  key and not only the upload key. Enrol the same key as the **app signing key** in Play App Signing
  ("use your own key", exported with the PEPK tool the Console offers). With a key Google generates,
  Play re-signs the app, and neither the Play build nor the GitHub APK can update the other. Losing
  the key means every sideloaded install has to be reinstalled.
- **`ANDROID_KEYSTORE_PASSWORD`**, **`ANDROID_KEY_ALIAS`**, **`ANDROID_KEY_PASSWORD`** — the
  keystore's password, and the alias and password of the key inside it.
- **`PLAY_SERVICE_ACCOUNT_JSON`** (optional) — the JSON key of a Google Cloud service account
  invited to the Play Console with release permission for the app. With it and the four above, the
  release workflow runs `android:publish:internal`, which uploads that same signed bundle to the
  `internal` track with the version's `changelogs/<versionCode>.txt` as its release notes, then the
  store listing text, icon, feature graphic and phone and tablet screenshots, all from `beam-android/fastlane/metadata/android/en-US/`
  (the account therefore also needs the Console's store-presence permission). Every release runs
  `android:play:stage` first, with or without this secret, which lists exactly those files and
  writes the notes from `CHANGELOG.md` where they were not committed. Play's API cannot create an
  app, so the first bundle is uploaded by hand in the Play Console; every release after it is
  uploaded by the workflow.
- **`PLAY_RELEASE_STATUS`** (optional) — a repository variable, not a secret: `COMPLETED`, the
  default, or `DRAFT`. While the app itself is a draft in the Console, Play refuses a completed
  release, so set it to `DRAFT` (`gh variable set PLAY_RELEASE_STATUS --body DRAFT`) and delete it
  once the app is published.

**The Android `versionCode` is derived from the version.** (Amended — issue #564.) It is
`major * 1000000 + minor * 10000 + patch * 100 + n`, where `n` is the candidate's number, 1 to 98, or
99 for a final release: `0.1.0` is 10099, `0.2.0-rc.1` is 20001 and `0.2.0` is 20099. Android and Play
order builds by this code alone, so each candidate needs its own, below the final release it leads
to. Any other suffix, and a minor or patch above 99, fails the build. A code Play already has is
skipped rather than refused, which is what lets a repair upload again.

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
