# Sonarr (Rust)

A Rust rewrite of the [Sonarr](https://github.com/Sonarr/Sonarr) backend. Sonarr is a TV series PVR for Usenet and BitTorrent: it watches RSS feeds and indexers for new episodes, sends them to a download client, then imports, renames and organises the files.

The goal is a drop-in replacement for an existing Sonarr container: same port, same `/config` volume, same database, same API. You change the `image:` line and nothing else.

> **Status: work in progress — not usable yet.**
> The building blocks below are implemented and tested, but they are not yet connected into a running application. Do not point this at a Sonarr `/config` directory you care about.

## What exists

| Area | State |
|---|---|
| Release parsing (title, quality, language) | Ported, with upstream's parser test cases |
| Database | Upstream schema at migration 241, adoption checks, backup before migration |
| `config.xml`, `SONARR__*` environment overrides, CLI arguments | Ported |
| Indexers | Newznab, Torznab, Torrent RSS, Nyaa, IPTorrents, Torrentleech, Fanzub, BroadcasTheNet, HDBits, FileList |
| Download clients | SABnzbd, NZBGet, blackhole, qBittorrent, Transmission, Vuze, Deluge, rTorrent, uTorrent, Flood, Aria2, Download Station, Hadouken |
| Metadata | SkyHook, scene mappings, TheXEM |
| Notifications | Webhook, Discord, Slack, Telegram, Email, Custom Script, Plex, Emby/Jellyfin, Kodi, Pushover, Gotify, ntfy, Apprise, Notifiarr, Pushbullet |
| Core logic | File naming, custom formats, decision engine, disk and media file handling |
| API | Server skeleton, API-key auth, system, health and language endpoints, v3 resource types |

## What is missing

- Database repositories and the wiring between the pieces
- Most API endpoints (series, episodes, queue, history, commands)
- Background jobs (RSS sync, search, import, refresh)
- The web UI and Forms login
- A tested Docker image

## Compatibility goals

- **REST API v3** wire-compatible with upstream (`/api/v3/...`, `X-Api-Key`), so the Sonarr frontend and tools such as Overseerr, Prowlarr and Bazarr keep working.
- **Existing data keeps working.** An upstream `/config` directory is read as-is: `config.xml`, `sonarr.db` and `logs.db`. The API key stays the same.
- **Upstream's database schema is the schema.** A database at upstream's latest migration is adopted unchanged; an older one must be upgraded with upstream Sonarr first. A backup is written to `/config/Backups` before any migration.
- **Same container contract** as the common images: port `8989`, volume `/config`, and the `PUID`, `PGID`, `UMASK` and `TZ` variables.

## Building

Requires a recent stable Rust toolchain.

```sh
cargo build --workspace
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all
```

## Docker

```sh
docker build -t sonarr .
```

A sample [`docker-compose.yml`](docker-compose.yml) is included. The image is intended to be published as `ghcr.io/am1880/sonarr`; nothing has been published yet.

## Layout

```
crates/
  sonarr/            binary: startup, config, wiring
  sonarr-api/        axum routes and API v3 resource types
  sonarr-core/       domain logic: naming, custom formats, decision engine, import
  sonarr-parser/     release and file name parsing (pure, no I/O)
  sonarr-db/         SQLite schema, migrations and repositories
  sonarr-indexers/   indexer clients
  sonarr-download/   download client integrations
  sonarr-metadata/   series metadata source (SkyHook)
  sonarr-notify/     notifications
migrations/          schema baselines and forward migrations
docker/              container entrypoint and healthcheck
```

## Licence

GPL-3.0, the same as upstream Sonarr, of which this is a derivative work. See [`LICENSE`](LICENSE).

This project is not affiliated with or endorsed by the Sonarr team.
