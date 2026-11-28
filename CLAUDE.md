# CLAUDE.md

Standing instructions for Claude Code sessions in this repository.

## Project

A **Rust rewrite of [Sonarr](https://github.com/Sonarr/Sonarr)**, the TV series PVR for Usenet and BitTorrent: it monitors RSS feeds and indexers for new episodes, sends them to a download client, then imports, renames and organises the files.

- Upstream is C#/.NET (backend) with a React/TypeScript frontend. This repo reimplements the **backend in Rust**.
- Upstream is the **behavioural reference**. When something is unspecified, read how upstream does it (`src/NzbDrone.Core`, `src/Sonarr.Api.V3`) and match it, rather than inventing behaviour.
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
frontend/             # upstream UI, if and when it is brought in
```

Dependency direction: `sonarr` → `sonarr-api` → `sonarr-core` → leaf crates. `sonarr-parser` depends on nothing in the workspace. API resource types stay in `sonarr-api`; never serialise domain or database types directly to the wire.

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

- **Always push to `main`.** Commit work and push it directly to `main` — do not leave it on a feature or session branch, and do not open a pull request unless asked.
- If the push is rejected because `main` has moved, fetch and merge `origin/main`, then push again. Never force-push `main`.
