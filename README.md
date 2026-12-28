# beam

> NOTE: Beam is pre-alpha. Expect breaking changes (including destructive database migrations)
> on-and-off given time, ahead of a first alpha release for testing and feedback.

Beam is a media server for streaming your own video library to a variety of devices -- built for
home labs and small setups that want something modern, straightforward, and actively developed.

Beam deliberately **never transcodes on the fly**. Instead of live remuxing/transcoding, it
serves pre-existing files directly (byte-range HTTP streaming) and, where a title has multiple
encoded versions, lets the client pick among them for constrained-bandwidth playback. See
[`docs/architecture/streaming.md`](docs/architecture/streaming.md) and
[ADR-0004](docs/architecture/decisions/ADR-0004-never-transcode.md) for the rationale.

## Motivation

Beam originally started as a project to surpass the limitations of Jellyfin, a popular open-source media server. Jellyfin is a great project, but we need a more modern, straightforward solution that is as easy to use but more feature-rich and actively developed.

## Clients

*Every client is native and uses the public API contracts as source-of-truth.*

- [ ] Web
- [x] Swift (iOS/macOS)
- [x] Kotlin (Android)
- [ ] GTK (Linux)

Not in scope currently: Native Windows client (see [#64](https://github.com/justin13888/Beam/issues/64))

## Architecture

Beam is a modular monolith: one Rust binary handles the HTTP API, OIDC auth, in-process media
indexing (scanning, filesystem watching, metadata enrichment), and direct-play streaming, backed
by Postgres. See [`docs/`](docs/) for the full ratified architecture -- start with
[`docs/architecture/overview.md`](docs/architecture/overview.md) and
[`docs/requirements/product.md`](docs/requirements/product.md) -- and each crate's own README for
its specific responsibilities:

- [`beam-server`](beam-server/README.md): HTTP API, OIDC auth/sessions, admin API, direct-play
  streaming, and process wiring (main binary).
- [`beam-index`](beam-index/README.md): media library scanning, filesystem watching, FFmpeg
  probing, and metadata enrichment (via [`cameo`](https://crates.io/crates/cameo) against
  TMDB/AniList).
- [`beam-auth`](beam-auth/README.md): OIDC Authorization Code + PKCE flow, session management
  (library crate, no binary).
- [`beam-domain`](beam-domain/README.md): core domain models and repository/provider trait
  definitions, framework- and infrastructure-agnostic.
- [`beam-entity`](beam-entity/README.md): sea-orm entity definitions for the Postgres schema.
- [`beam-migration`](beam-migration/README.md): sea-orm-migration schema migrations.

Currently, there is one client app to interact with Beam:

- [`beam-web`](beam-web/README.md): web frontend (TypeScript/React/TanStack Router) to browse,
  search, and play media, plus an admin area.

## Installation & Deployment

### Install a release

Each release after `v0.2.0-rc.2` has a `compose.yaml` that runs its signed, published images. Put it
beside a `.env` with your address, media directory, database password and identity provider, and run
`docker compose up -d`. [The install guide](https://beam.justinchung.net/install/) has every step, and
[`docs/operations/deployment.md`](docs/operations/deployment.md#verify-a-release) the command that verifies a release.

### Build from source with Docker/Podman Compose

1. **Clone the repository**:

   ```bash
   git clone https://github.com/justin13888/beam.git
   cd beam
   ```

2. **Configure environment variables**:

   ```bash
   cp .env.example .env
   ```

   Set `POSTGRES_PASSWORD` in it to the output of `openssl rand -hex 24`. There is no default.

3. **Start the services**:

   ```bash
   # Using Podman
   podman compose up -d
   
   # Or using Docker
   docker compose up -d
   ```

4. **Access the application**:

   - Frontend: <http://localhost:8080>
   - Backend API: <http://localhost:8000>
   - API docs (Scalar): <http://localhost:8000/openapi>

### Production Deployment

For production deployments, we recommend reviewing all configurations in `.env` but at least:

1. **Security**:
   - Keep `POSTGRES_PASSWORD` out of version control
   - Use HTTPS with a reverse proxy (nginx, Caddy, Traefik)
   - Set `BEAM_SERVER_URL` and `C_STREAM_SERVER_URL` to your public domain

2. **Storage**:
   - Set `HOST_VIDEO_DIR` to your media library location
   - Ensure sufficient disk space for `HOST_DATA_DIR`
   - Postgres data lives in the `postgres` named volume declared in
     `compose.dependencies.yaml`; point it at dependable storage (edit that
     file to bind-mount a host path if preferred) and back it up

3. **Performance**:
   - Set `BEAM_ENABLE_METRICS=true` for monitoring
   - Adjust `RUST_LOG` to `info` or `warn` in production

Run [`verify-config.sh`](verify-config.sh) after editing `.env` to sanity-check the required
variables are set (see [`docs/operations/configuration.md`](docs/operations/configuration.md)
for the full reference).

## Development

macOS and Linux are the supported development platforms, and both follow the same steps:

0. Install [`rustup`](https://rustup.rs/) and [`mise`](https://mise.jdx.dev/) 2026.5.0 or later
   (mise supplies Bun, the JDK, `nasm` and the rest of the tooling; rustup reads the toolchain from
   `rust-toolchain.toml`). On macOS, the Apple client also needs Xcode, which nothing can install
   for you.
1. Clone repository
2. `mise install && mise run setup` -- installs tools, JS dependencies, and the git hooks, and
   updates rustup's `stable`. Beam builds on the latest stable Rust, and rustup does not update an
   installed `stable` by itself, so run `mise run rust:toolchain` after each new Rust release

That is all the git hooks need. Anything heavier is provisioned by the task that uses it, the first
time it runs: the JS tasks -- including the `pre-commit` hook's biome step -- install `node_modules`
(and reinstall it when `bun.lock`, a `package.json` or the pinned Bun version changes), and every
`android:*` task runs
`android:sdk`, which installs the pinned Android SDK packages and NDK into
`$XDG_DATA_HOME/beam/android-sdk` (`~/.local/share/beam/android-sdk` by default). That location is
set by `mise.toml` rather than read from `ANDROID_HOME`, so no `beam-android/local.properties` is
needed; to share the SDK with Android Studio, point Studio at the same directory. The first
Android run downloads about 2 GB; `mise run android:avd` adds the emulator on top, about 10 GB more.
It creates the `medium_phone` and `medium_tablet` AVDs on the pinned `google_apis` system image,
which adb can drive without an on-screen confirmation; on a headless Linux host, boot one with
`"$ANDROID_SDK_ROOT/emulator/emulator" -avd medium_phone -no-window -gpu guest`.

`mise.toml` is the single source of truth for every command CI and the git hooks run. `mise tasks`
lists them; `mise run ci` runs everything CI does except coverage and image builds. See
[ADR-0009](docs/architecture/decisions/ADR-0009-release-engineering.md).

On hosts without system FFmpeg development libraries, the Rust tasks statically vendor an LGPL-only
FFmpeg, assembled with the `nasm` mise installs -- see
[ADR-0007](docs/architecture/decisions/ADR-0007-vendored-ffmpeg-local-dev.md). Its source is fetched
once per host, into `beam/ffmpeg-source` under mise's `xdg_cache_home` (the
`BEAM_FFMPEG_SOURCE_MIRROR` that `mise env` prints), and every later build directory clones it from
there; delete that directory to refetch. If you do have the
system libraries, set `BEAM_CARGO_FEATURES = ""` in a `mise.local.toml` to link against them
instead.

### Start up

See individual README files for each component.

For a full local stack with a working login, run:

```bash
mise run dev:up
```

That brings up Postgres, Traefik, the server, the web client, and the bundled
[Dex](https://dexidp.io/) dev OIDC provider, then prints where to reach them. Sign in as
`admin@beam.localhost` / `password` for an admin, or `user@beam.localhost` / `password` for a
non-admin (admin comes from Dex's `groups` claim, as it would from a real IdP). `mise run dev:down`
tears it back down, and `mise run dev:verify-oidc` smoke-tests the OIDC wiring.

Beam is bring-your-own-IdP, so the bundled Dex is **opt-in**: it sits behind the `dev-idp` compose
profile and `mise run dev:up` is what enables it. A plain `podman compose up -d` brings up
everything *except* Traefik and an identity provider, which is the shape a real deployment has — login stays
disabled with a clear error until you point `BEAM_OIDC_*` at your own provider. See
[`docs/operations/deployment.md`](docs/operations/deployment.md).

Its static test users live in `dex/config.yaml` and are for local development only. If
`curl http://dex.beam.localhost:5556/dex/.well-known/openid-configuration` fails to resolve on your
host, add `127.0.0.1 dex.beam.localhost` to `/etc/hosts`.

## License

This project is licensed under the AGPL License - see the [LICENSE](LICENSE) file for details.
