# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## Project

A **Rust rewrite of [Sonarr](https://github.com/Sonarr/Sonarr)**, the TV series PVR for Usenet and BitTorrent: it monitors RSS feeds and indexers for new episodes, sends them to a download client, then imports, renames and organises the files.

- Upstream is C#/.NET (backend) with a React/TypeScript frontend. This repo reimplements the **backend in Rust**.
- Upstream is the **behavioural reference**. When something is unspecified, read how upstream does it (`src/NzbDrone.Core`, `src/Sonarr.Api.V3`) and match it, rather than inventing behaviour.
- The reference for **behaviour** is upstream's stable **v4** (`main` branch, 4.0.x, API v3), because the bundled UI is upstream's v4 frontend (`frontend/`). Upstream's `develop` branch (v5, `/api/v5`) is only the source of the database schema (see below). Do not port v5-only behaviour.
- Port behaviour, not structure: write idiomatic Rust, do not transliterate C# class hierarchies, DI containers or interface-per-class patterns.
- Licence: upstream is **GPL-3.0**, and this is a derivative work, so this repo is GPL-3.0 too. Keep the `LICENSE` file and do not add dependencies with GPL-incompatible licences.

### Compatibility goals

- **REST API v3** wire-compatible with upstream (`/api/v3/...`, `X-Api-Key` auth, same JSON field names and casing), so the existing Sonarr frontend and third-party tools (Overseerr, Prowlarr, Bazarr, mobile apps) work unchanged.
- Default port **8989**, same URL base behaviour.
- Same naming-token, quality-profile, and release-parsing semantics. Release-name parsing must agree with upstream's results; port upstream's parser test cases as the test suite.

### Docker: drop-in replacement

The app ships as a Docker image that people can `docker pull` and swap in for an existing Sonarr container **without changing anything else** in their compose file or losing data. Someone coming from the official, `linuxserver/sonarr` or `hotio/sonarr` image changes only the `image:` line.

- Image published to `ghcr.io/am1880/sonarr-rust` (`latest` plus version tags), multi-arch: `linux/amd64` and `linux/arm64`.
- Same container contract as the common images: port **8989**, config volume at **`/config`**, and the `PUID`, `PGID`, `UMASK` and `TZ` environment variables. Media and download paths are whatever the user mounts.
- **Existing data must keep working.** On start, read an upstream `/config` directory as-is: `config.xml` (port, URL base, API key, auth settings) and the upstream SQLite databases (`sonarr.db`, `logs.db`). The API key must stay the same so connected apps keep working.
- That makes the **upstream database schema the schema**. Use upstream's table and column names and value encodings; do not design a new one. Our migrations start from upstream's latest schema version and only move forward from there.
- The schema here is upstream's version **241** (develop); stable v4 stops at 217. A v4 database (217..240) is backed up, then upgraded in one transaction by the ported upstream migrations in `crates/sonarr-db/src/upstream_migrations`; anything older than 217 is refused. The upgrade is one-way (upstream v4 cannot open the result) and the README says so. `crates/sonarr-db/SCHEMA.md` documents tables and encodings.
- Before the first migration of an upstream database, write a backup copy into `/config/Backups`. Never modify user data in a way that stops upstream Sonarr from opening it again unless the user has been warned.
- Also honour upstream's `SONARR__SECTION__KEY` environment-variable overrides (for example `SONARR__SERVER__PORT`, `SONARR__AUTH__APIKEY`).
- Small image: static binary (musl) on a minimal base, running as a non-root user, with a `HEALTHCHECK` against `/ping`.
- `Dockerfile` and a sample `docker-compose.yml` live at the repo root. Build with `docker build -t sonarr .`.

## Tech stack

Use these unless the user says otherwise; do not add an alternative for the same job.

| Concern | Choice |
|---|---|
| Async runtime | `tokio` |
| HTTP server | `axum` (+ `tower`, `tower-http`) |
| HTTP client | `reqwest` (rustls) |
| Database | SQLite via `sqlx`, with migrations in `migrations/` |
| Serialisation | `serde`, `serde_json`; `quick-xml` for Newznab/Torznab/RSS |
| Errors | `thiserror` in library crates, `anyhow` only in the binary |
| Logging | `tracing` + `tracing-subscriber` |
| CLI / config | `clap`; config file read with `serde` |
| Time | `chrono` |
| Testing | built-in `#[test]` / `#[tokio::test]`; `wiremock` for HTTP; `insta` for snapshot tests |

## Layout

A Cargo workspace. Create crates as they are needed, not up front.

```
Cargo.toml            # workspace
crates/
  sonarr/             # binary: startup, config, wiring
  sonarr-api/         # axum routes and API v3 resource types (DTOs)
  sonarr-core/        # domain logic: series, episodes, profiles, decision engine, import, rename
  sonarr-parser/      # release / file name parsing (pure, no I/O)
  sonarr-db/          # sqlx repositories and migrations
  sonarr-indexers/    # Newznab, Torznab, RSS clients
  sonarr-download/    # download client integrations (SABnzbd, NZBGet, qBittorrent, Transmission, ...)
  sonarr-metadata/    # series metadata source (SkyHook / TVDB)
  sonarr-notify/      # notifications / connections
migrations/
frontend/             # upstream's v4 web UI (two files changed, see frontend/README.md)
tools/apidiff/        # scripts that diff this server's API against real Sonarr
bench/                # start-up / memory / latency benchmark against real Sonarr
```

Dependency direction: `sonarr` → `sonarr-api` → `sonarr-core` → leaf crates. `sonarr-parser` depends on nothing in the workspace (one known exception: `sonarr-db` uses it for a ported upstream migration). API resource types stay in `sonarr-api`; never serialise domain or database types directly to the wire.

## Architecture

- **`AppContext`** (`sonarr_core::app`) is the one shared handle: main and log databases, the app-data folder, the HTTP client, the event bus, cloud URLs (`with_cloud_urls` redirects SkyHook and friends in tests) and typed extensions (`extensions().get_or_init::<T>()`) for per-process state. There is no DI container: services are cheap structs built per call from the context (`SeriesService::new(&ctx)`).
- **Feature areas** live in `crates/sonarr-core/src/services/<area>` (series, episodes, settings, providers, commands, activity, auth, library, releases, imports, maintenance, import_lists, extras) and are mirrored in `crates/sonarr-api/src/controllers/<area>/mod.rs`, each exposing `v3_routes()` (and where needed `ui_routes()` / `anonymous_routes()`), merged in `controllers/mod.rs`. axum panics on duplicate routes, so an endpoint must be registered in exactly one area.
- **Commands** (everything upstream runs as a `Command`: refresh, RSS sync, searches, imports, backups, housekeeping) go through `services::commands`: each area has `register_handlers(&mut HandlerRegistry)`, the binary collects them in `crates/sonarr/src/app.rs::command_handlers()`, and `CommandRuntime` runs the queue and the scheduled tasks. A new command needs a handler registered there, or it fails as "not implemented".
- **Events**: services publish `ResourceEvent { name, action, resource }` on `ctx.events()`; the SignalR hub at `/signalr/messages` forwards them to the UI (only the resource names upstream sends). Work that must happen as part of an operation (renaming extras, notifications, metadata files) is called directly from the service, not hung off the event bus: a lagging receiver must never lose it.
- **Providers** (indexers, download clients, notifications, import lists, metadata consumers) are registries keyed by upstream's `Implementation` name, with `settings_schema` producing what `/schema` returns. Stored `Settings` JSON is upstream's. A row whose implementation is unknown is hidden from the API and never rewritten or deleted.
- **The pipeline**: RSS sync / search (`services::releases`, decisions in `decision/`) → grab through the indexer to the download client → tracked downloads and queue (`services::activity`) → completed-download import (`services::imports`, `media_files/`) → extras and metadata (`services::extras`) → notifications (`services::maintenance::notifications`).
- **Authentication** follows `AuthenticationMethod` in `config.xml` as upstream v4 does: `Forms` serves the sign-in page (`frontend/frontend/src/login.html`), `Basic` makes the browser show its own login box, `External` trusts a reverse proxy, and the API always needs the key. There is one account, and sign-in needs both its username and password.
- **Shutdown** stops the command runtime, then checkpoints and closes the databases, so the `.db` files alone hold everything; SIGTERM handlers are installed before start-up, not at first poll.
- **Start-up** is in `crates/sonarr/src/app.rs`: `prepare()` builds the context and API state, `seed_and_recover()` runs each area's `on_startup`, then the command runtime starts. Config comes from `config.xml` plus `SONARR__SECTION__KEY` overrides; HTTPS is rustls; a PID file enforces one instance per data folder.
- `frontend/` is upstream's v4 UI. Only two files differ from upstream (the sign-in page and the *More Info* links, listed in `frontend/README.md`); when the UI misbehaves, fix the backend, not the UI. The server always tells the UI analytics are off, so it never reports errors to upstream's Sentry.

### Comparing with real upstream

Behaviour questions are settled by running real Sonarr 4.0.x next to this server, not by reading alone. `tools/apidiff/` holds scripts that populate an upstream instance, capture every GET endpoint from both, replay writes and diff the results (see its README); `bench/` holds the start-up / memory / latency benchmark. When a response differs from upstream's for no deliberate reason, it is a bug here.

## Commands

```sh
cargo build --workspace
cargo test --workspace
cargo test -p sonarr-parser <name>     # single crate / test
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all
cargo run -p sonarr                     # serves on http://localhost:8989
```

Before every commit: `cargo fmt --all`, `cargo clippy ... -D warnings`, and `cargo test --workspace` must all pass. Do not report work as done without running them.

- The web UI is built separately: `cd frontend && yarn install --frozen-lockfile && yarn build --env production`. Run the server against it with `SONARR_UI_FOLDER=$PWD/frontend/_output/UI cargo run -p sonarr -- -nobrowser -data=./data` (the API key is then in `./data/config.xml`; `SONARR__AUTH__METHOD=External` skips the login).
- Integration tests are per crate under `crates/<crate>/tests/` (`cargo test -p sonarr-api --test api_settings <name>`). `crates/sonarr/tests/startup.rs` starts the real binary.
- CI (`.github/workflows/ci.yml`) pins the Rust toolchain and runs on every push to `main`. The Docker workflow takes about half an hour, so it does **not** run on a push to `main`: it runs on `v*` tags and when started by hand (`workflow_dispatch` on `main` publishes `:latest`). Build an image only when the user asks for one.
- `.github/workflows/downloads.yml` runs daily and commits the image's download count into the README between the `downloads:start` / `downloads:end` markers, so `main` can move without anyone pushing: fetch before you push, and keep those markers in place.
- A full debug build with tests is several GB. Where disk is tight, build with `CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0`.

## Coding rules

- No `unwrap()` / `expect()` / `panic!` outside tests and genuinely unreachable states; return `Result`.
- No `unsafe` without a comment explaining why it is needed and sound.
- Never block the async runtime: file-system-heavy and CPU-heavy work goes through `tokio::fs` or `spawn_blocking`.
- Use newtypes for IDs (`SeriesId`, `EpisodeId`, ...) instead of bare integers.
- Integrations (indexers, download clients, notifications) sit behind a trait, one module per provider.
- Every ported feature comes with tests; where upstream has test fixtures for it, port those.
- Never log API keys, passwords or indexer/download-client credentials.

## "Run upp agents"

When the user says **"run upp agents"** (or "run up agents"), do the work with subagents:

- The main session (Fable) is the **controller**: it breaks the task down, writes the briefs, dispatches subagents, reviews what they return, and integrates the results. It does not hand off the final judgment.
- Every subagent runs on **Opus 5.5** — pass `model: "opus"` on each Agent call.
- **The controller decides how many subagents to run.** Do not ask the user for a number; pick it per task from how much of the work is truly independent and how much output can be properly reviewed before it lands on `main`. Use one (or none) for foundation work that everything else depends on, more when the work splits cleanly across crates, fewer again when it converges on shared code.
- Launch independent subagents in parallel (a single message with multiple Agent calls), and split work along crate boundaries so they do not edit the same files.
- Give each subagent a self-contained brief: the goal, the relevant files, the scope limits, and what to report back.
- Verify subagent output before treating it as done (read the diff, run the build/tests).

## Git

- **Always push to `main`.** Commit work and push it directly to `main` — do not leave it on a feature or session branch, and do not open a pull request unless asked. Do not push session or scratch branches to GitHub at all: the owner deletes them.
- If the push is rejected because `main` has moved, fetch and merge `origin/main`, then push again. Never force-push `main`.
- The history of `main` was rewritten once by the owner (to remove an email address). If a local copy has diverged from `origin/main` with identical files, reset to `origin/main`; never merge the old history back in.
- Commit messages carry **no** `Co-Authored-By` line, no model name and no session link.
- The repository is `am1880/Sonarr-rust`, public, and described as beta in the README. The project and image are named Sonarr-rust; the application itself still reports the name "Sonarr" (API clients such as Prowlarr check it), and file names in `/config`, the port and the `SONARR__` variables keep upstream's names.
