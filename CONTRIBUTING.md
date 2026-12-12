# Contributing to Sonarr-rust

Thanks for helping. Sonarr-rust is a Rust rewrite of [Sonarr](https://github.com/Sonarr/Sonarr)'s backend, meant to be a drop-in replacement for the upstream container. It is in beta, so bug reports from real libraries are as valuable as code.

By taking part you agree to the [Code of Conduct](CODE_OF_CONDUCT.md).

## Reporting bugs

Open an issue with the **Bug report** form. The most useful reports say:

- the image tag or commit you ran, and the architecture (amd64 / arm64);
- whether `/config` came from upstream Sonarr (and which version) or was created fresh;
- what you did, what happened, and what upstream Sonarr does in the same situation;
- the relevant log lines.

**Remove API keys, passwords, indexer URLs with keys in them and anything else private before you post logs or config.**

Problems with the web UI's look or wording usually belong upstream: `frontend/` is Sonarr's own v4 UI. If the UI misbehaves because the server answers differently from upstream, that is a bug here.

## Suggesting features

The goal is to match upstream Sonarr v4 (stable, API v3), not to grow new behaviour. A request for something upstream does that this does not is always welcome. A request for something upstream does not do is better made [upstream](https://github.com/Sonarr/Sonarr/issues).

## Building and testing

You need a recent stable Rust toolchain (CI pins the exact version in `.github/workflows/ci.yml`).

```sh
cargo build --workspace
cargo test --workspace
cargo run -p sonarr          # serves on http://localhost:8989
```

The web UI is built separately:

```sh
cd frontend && yarn install --frozen-lockfile && yarn build --env production
```

Then run the server against it:

```sh
SONARR_UI_FOLDER=$PWD/frontend/_output/UI cargo run -p sonarr -- -nobrowser -data=./data
```

A full debug build with tests takes several GB. If disk is tight, build with `CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0`.

## Before you open a pull request

All three must pass; CI runs the same checks:

```sh
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

## What a good change looks like

- **Upstream is the reference.** When behaviour is unspecified, read how upstream v4 (`main` branch, 4.0.x) does it in `src/NzbDrone.Core` and `src/Sonarr.Api.V3` and match it. Do not port v5-only behaviour. `tools/apidiff/` can diff this server's API against a real Sonarr.
- **Port behaviour, not structure.** Write idiomatic Rust rather than transliterating C# class hierarchies.
- **Stay wire- and data-compatible.** Keep API v3 JSON field names and casing, and upstream's database table and column names and value encodings (`crates/sonarr-db/SCHEMA.md`). Never change user data in a way that stops it being read without a backup and a warning.
- **Tests come with the change.** Where upstream has test cases or fixtures for the feature, port them.
- No `unwrap()` / `expect()` / `panic!` outside tests and genuinely unreachable states; no `unsafe` without a comment saying why it is needed and sound; never block the async runtime.
- Never log API keys, passwords or indexer / download-client credentials.
- Stick to the existing stack (tokio, axum, reqwest, sqlx, serde, thiserror, tracing, clap, chrono) rather than adding a second library for the same job, and do not add dependencies whose licence is incompatible with GPL-3.0.
- Fix UI problems in the backend; `frontend/` stays as close to upstream as possible (see `frontend/README.md`).

The crate layout and architecture are described in [`CLAUDE.md`](CLAUDE.md).

## Licence

The project is [GPL-3.0](LICENSE), like upstream Sonarr. By contributing you agree that your contribution is licensed under the same terms.
