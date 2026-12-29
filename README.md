# Beam

**Your video, anywhere, securely.**

Beam is a media server you run yourself. It turns a folder of films and shows into a library you can watch
at home or away from it, in original quality, on the web, Android, iPhone, iPad and Mac.

[Website](https://beam.justinchung.net) · [Install](https://beam.justinchung.net/install/) ·
[Watch from outside your home](https://beam.justinchung.net/operate/remote-access/) ·
[Report a vulnerability](SECURITY.md)

> [!NOTE]
> Beam is pre-alpha, and its [releases](https://github.com/justin13888/beam/releases) so far are candidates.
> Expect breaking changes, including database migrations that discard data. Your media is not at risk: Beam
> only reads it.

## Why Beam

| | What backs it |
|---|---|
| **Original quality.** Beam sends the file you have, byte for byte. If you keep several versions of a title, players choose one that suits the device, and move to a smaller one when playback keeps stalling. | [Streaming](docs/architecture/streaming.md) |
| **Your own sign-in, and no other.** People sign in through your identity provider, so its passkeys and second factors apply. Beam stores no passwords. | [OIDC flow](docs/architecture/security.md#oidc--bff-flow) |
| **Your session is never in an address.** Browsers and apps hold it in a cookie. A television or another player gets a link to one file, for four hours at most. | [NFR-102](docs/requirements/non-functional.md), [media grants](docs/architecture/security.md#media-grants) |
| **Ending access ends it.** Sign a device out or disable a user, and what they are playing stops within about five seconds. | [When access ends](docs/architecture/security.md#when-access-ends) |
| **Your library is never written to.** Beam mounts it read-only. | [Read-only media](docs/architecture/security.md#read-only-media-filesystem-as-a-security-boundary) |
| **Made to be reached from outside.** Tested recipes for a VPN, a public address and a tunnel you run, a check to run from outside, and measurements over simulated long-distance networks. | [Guide](https://beam.justinchung.net/operate/remote-access/), [measurements](docs/testing.md#what-was-measured) |

**Choose something else if** your devices cannot play the files you have and you want the server to convert
them. Beam does not transcode today, though it [may become an
option](https://github.com/justin13888/beam/issues/704). The same goes if you do not want to run an identity provider, or need
something finished today.

## Clients

*Every client uses the public API contracts as its source of truth.*

- [x] Web, which comes with the server
- [x] Android 8.0 and later (Kotlin): the `.apk` attached to each [release](https://github.com/justin13888/beam/releases)
- [x] iOS, iPadOS and macOS 26 and later (Swift): built from source, with no download yet
- [ ] Android TV: development builds only, until it has been tried on a real television
- [ ] tvOS (see [#66](https://github.com/justin13888/beam/issues/66))
- [ ] Linux (GTK)

[What each one can do](https://beam.justinchung.net/getting-started/#the-apps), and what nobody has tried on real
devices yet. A native Windows client is out of scope (see
[#64](https://github.com/justin13888/beam/issues/64)).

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

The clients:

- [`beam-web`](beam-web/README.md): web frontend (TypeScript/React/TanStack Router) to browse,
  search, and play media, plus an admin area.
- [`beam-android`](docs/architecture/components.md#android-client-beam-android) and
  [`beam-apple`](docs/architecture/components.md#apple-client-beam-apple): the native apps, over the shared
  Rust core in [`beam-client-core`](docs/architecture/components.md).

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

To reach Beam from outside your home, follow
[the remote access guide](https://beam.justinchung.net/operate/remote-access/) first. For production deployments, we recommend reviewing all configurations in `.env` but at least:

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
