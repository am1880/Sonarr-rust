# Sonarr (Rust)

A Rust rewrite of the [Sonarr](https://github.com/Sonarr/Sonarr) backend. Sonarr is a TV series PVR for Usenet and BitTorrent: it watches RSS feeds and indexers for new episodes, sends them to a download client, then imports, renames and organises the files.

The goal is a drop-in replacement for an existing Sonarr container: same port, same `/config` volume, same database, same API, and upstream's own v4 web UI. You change the `image:` line and nothing else.

> **Status: early, partly usable, not a replacement yet.**
> The server runs, serves upstream's v4 web UI and opens an existing Sonarr v4 `/config` (after a one-way database upgrade, see below). You can browse and manage your library and settings. It does **not yet download anything by itself**: RSS sync, searching, grabbing and importing are still being written. Keep upstream Sonarr for real use, and try this on a **copy** of your `/config`.

## What works

| Area | State |
|---|---|
| Startup | `config.xml` (port, URL base, API key, authentication), `SONARR__SECTION__KEY` overrides, upstream's command-line arguments and exit codes, graceful shutdown on SIGTERM |
| Existing data | Opens upstream's `sonarr.db` and `logs.db`; v4 databases are upgraded to schema 241 after a backup copy (see below). The API key stays the same |
| Web UI | Upstream's unmodified v4 frontend (built from [`frontend/`](frontend/)), Forms / Basic / external authentication, live updates over SignalR |
| API v3 | Series, episodes, episode files, calendar, wanted, root folders, settings (quality profiles and definitions, custom formats, delay / release profiles, naming, tags, remote path mappings, auto tagging, UI / media management / indexer / download client config, host config), indexers, download clients, notifications, import lists, metadata (CRUD, schema, test), commands and scheduled tasks, history, blocklist, queue, logs, disk space, file system browser, health, backups, system status, shutdown and restart |
| Library | Adding a series fetches its episodes and images from SkyHook; refresh, rename and move work |
| Health checks | Upstream's checks (indexers, download clients, root folders, remote path mappings, removed series, read-only mounts, recycle bin, import lists, notifications, proxy, system time, API key, allowed hosts, ...) with upstream's messages and wiki links; re-run on start-up, every 6 hours, on the relevant changes and on demand |
| Notifications | 22 connection types (Webhook, Discord, Slack, Telegram, Email, Plex, Emby / Jellyfin, Kodi, Pushover, ntfy, Gotify, Apprise, Notifiarr, ...). Health issue / restored notifications are sent; the other events follow as the features that raise them land |
| Backups | Manual and scheduled backups (`BackupFolder`, `BackupInterval`, `BackupRetention`), named and laid out as upstream's; download, delete and restore (from the list or an upload) |
| Building blocks | Release parsing with upstream's test cases, the decision engine, custom formats, file naming, indexer clients (Newznab, Torznab, RSS and others), download clients (SABnzbd, NZBGet, qBittorrent, Transmission, Deluge, rTorrent and others), metadata (SkyHook, scene mappings, TheXEM) |

## What does not work yet

- **In progress**: RSS sync, automatic and interactive search, grabbing releases, and importing completed downloads (and with them the grab / import notifications).
- Not started: import lists syncing, metadata / extra files, updates (the image is the update), PostgreSQL (refused at start-up), HTTPS (`EnableSsl` is ignored with a warning), OIDC login.

## Existing databases: a one-way upgrade

Upstream's database schema is the schema here: same tables, columns and value encodings. This build targets upstream's schema **241** (upstream's develop branch); stable Sonarr v4 stops at 217.

When it opens a v4 database it first writes a copy to `/config/Backups/sonarr_pre_upgrade_from_v<N>_<timestamp>.db`, then upgrades the database in place. **Upstream Sonarr v4 cannot open the upgraded database.** To go back to upstream v4, stop this container, restore that copy as `sonarr.db` and start upstream again; changes made in the meantime are lost. Databases older than v4 must be upgraded with upstream Sonarr first.

The same applies to backups made here: they hold a schema-241 database, so upstream v4 cannot restore them. Upstream v4 backups restore here (they are upgraded on the next start). A restore is staged and applied at the restart the UI asks for; the files it replaces are kept in `/config/Backups/restore_replaced_<timestamp>/`.

## Docker

```sh
docker build -t sonarr .
```

The image runs the static binary on Alpine as a non-root user, with port `8989`, the `/config` volume, the `PUID`, `PGID`, `UMASK` and `TZ` variables and a `HEALTHCHECK` against `/ping`, like the common Sonarr images. A sample [`docker-compose.yml`](docker-compose.yml) is included; coming from `linuxserver/sonarr`, `hotio/sonarr` or the official image, only the `image:` line changes. Keep `restart: unless-stopped` (or `always`): *System → Restart* in the UI exits the process and relies on the restart policy to start it again, as upstream's Docker images do.

The image is intended to be published as `ghcr.io/am1880/sonarr`; nothing has been published yet.

## Building and running locally

Requires a recent stable Rust toolchain, and Node 20+ with yarn 1.x for the UI.

```sh
# The web UI (upstream's v4 frontend), once:
cd frontend && yarn install --frozen-lockfile && yarn build --env production && cd ..

# The server, on http://localhost:8989, with its data in ./data:
SONARR_UI_FOLDER=$PWD/frontend/_output/UI cargo run -p sonarr -- -data=./data
```

The UI is looked up in `<folder of the sonarr binary>/UI`, as upstream does; `SONARR_UI_FOLDER` points it elsewhere. Without a UI the API still works. See [`frontend/README.md`](frontend/README.md) for details.

Development checks:

```sh
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all
```

## Layout

```
crates/
  sonarr/            binary: startup, config, wiring
  sonarr-api/        axum routes and API v3 resource types
  sonarr-core/       domain logic and services (library, settings, providers, activity, commands, maintenance, ...)
  sonarr-parser/     release and file name parsing (pure, no I/O)
  sonarr-db/         SQLite schema, migrations and repositories
  sonarr-indexers/   indexer clients
  sonarr-download/   download client integrations
  sonarr-metadata/   series metadata source (SkyHook)
  sonarr-notify/     notifications
frontend/            upstream's v4 web UI (unmodified)
migrations/          schema baselines and forward migrations
docker/              container entrypoint and healthcheck
```

## Licence

GPL-3.0, the same as upstream Sonarr, of which this is a derivative work. See [`LICENSE`](LICENSE). The web UI in `frontend/` is upstream's, copyright Team Sonarr and contributors.

This project is not affiliated with or endorsed by the Sonarr team.
