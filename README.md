# Sonarr (Rust)

A Rust rewrite of the [Sonarr](https://github.com/Sonarr/Sonarr) backend. Sonarr is a TV series PVR for Usenet and BitTorrent: it watches RSS feeds and indexers for new episodes, sends them to a download client, then imports, renames and organises the files.

The goal is a drop-in replacement for an existing Sonarr container: same port, same `/config` volume, same database, same API, and upstream's own v4 web UI. You change the `image:` line and nothing else.

> **Status: feature-complete on paper, unproven in real use.**
> The server runs, serves upstream's v4 web UI and opens an existing Sonarr v4 `/config` (after a one-way database upgrade, see below). The whole pipeline is implemented and tested against mock services: RSS sync, search, grabbing, importing, renaming, notifications. **It has not yet been run against a real indexer, download client or media library.** Importing moves and deletes files, so try it on a **copy** of your `/config` and a copy of some media first, and keep upstream Sonarr for real use until it has proven itself.

## What works

| Area | State |
|---|---|
| Startup | `config.xml` (port, URL base, API key, authentication), `SONARR__SECTION__KEY` overrides, upstream's command-line arguments and exit codes, single-instance check, graceful shutdown on SIGTERM |
| HTTPS | `EnableSsl` serves HTTPS on `SslPort` next to HTTP, with a PKCS#12 (`.pfx`) or PEM certificate |
| Existing data | Opens upstream's `sonarr.db` and `logs.db`; v4 databases are upgraded to schema 241 after a backup copy (see below). The API key and existing logins stay the same |
| Web UI | Upstream's unmodified v4 frontend (built from [`frontend/`](frontend/)), Forms / Basic / external authentication, live updates over SignalR |
| API v3 | Series, episodes, episode files, calendar, wanted, root folders, all settings pages, indexers, download clients, notifications, import lists, metadata, commands and scheduled tasks, history, blocklist, queue, releases (interactive search and grab), manual import, rename preview, logs, disk space, file system browser, health, backups, system status, shutdown and restart |
| Library | Adding a series fetches its episodes and images from SkyHook; refresh, disk scan, rename and move |
| Releases | RSS sync; episode, season, series, missing and cutoff-unmet searches; interactive search; delay profiles and pending releases; grabbing through the indexer to the download client |
| Importing | Completed download handling (move, copy or hardlink), upgrades into the recycle bin, failed download handling with blocklist and re-search, manual import |
| Extras | Subtitles and other extra files follow their video on import, rename and delete; metadata files for Kodi, Plex, Roksbox and WDTV |
| Import lists | Another Sonarr instance, Plex watchlist, Trakt (list, popular, user), IMDb list, Simkl, MyAnimeList, custom list; sync and clean-up |
| Notifications | 22 connection types (Webhook, Discord, Slack, Telegram, Email, Plex, Emby / Jellyfin, Kodi, Pushover, ntfy, Gotify, Apprise, Notifiarr, ...), sent on grab, import, upgrade, rename, series add / delete, file delete, health issue / restored and manual interaction required |
| Health checks | Upstream's checks with upstream's messages and wiki links; re-run on start-up, every 6 hours, on the relevant changes and on demand |
| Backups | Manual and scheduled backups, named and laid out as upstream's; download, delete and restore |
| Indexers | Newznab, Torznab, Torrent RSS, Nyaa, IPTorrents, Torrentleech, Fanzub, BroadcasTheNet, HDBits, FileList |
| Download clients | SABnzbd, NZBGet, blackhole, qBittorrent, Transmission, Vuze, Deluge, rTorrent, uTorrent, Flood, Aria2, Download Station, Hadouken |

## What does not work yet

- Not implemented: AniList and Plex RSS import lists, script import, updates (the image is the update), PostgreSQL (refused at start-up), OIDC login, backup of anything but the database and `config.xml`.
- Known differences from upstream are noted in the code where they are deliberate; anything else that differs is a bug.

## Performance

Measured once against official Sonarr 4.0.20 on the same 4-core machine with the same 10 series: about 35 to 55 times faster to start, about 7 times less memory, and equal or faster on every API request measured. The harness, numbers and caveats are in [`bench/`](bench/).

## Existing databases: a one-way upgrade

Upstream's database schema is the schema here: same tables, columns and value encodings. This build targets upstream's schema **241** (upstream's develop branch); stable Sonarr v4 stops at 217.

When it opens a v4 database it first writes a copy to `/config/Backups/sonarr_pre_upgrade_from_v<N>_<timestamp>.db`, then upgrades the database in place. **Upstream Sonarr v4 cannot open the upgraded database.** To go back to upstream v4, stop this container, restore that copy as `sonarr.db` and start upstream again; changes made in the meantime are lost. Databases older than v4 must be upgraded with upstream Sonarr first.

The same applies to backups made here: they hold a schema-241 database, so upstream v4 cannot restore them. Upstream v4 backups restore here (they are upgraded on the next start). A restore is staged and applied at the restart the UI asks for; the files it replaces are kept in `/config/Backups/restore_replaced_<timestamp>/`.

## Docker

```sh
docker build -t sonarr .
```

The image runs the static binary on Alpine as a non-root user, with port `8989`, the `/config` volume, the `PUID`, `PGID`, `UMASK` and `TZ` variables and a `HEALTHCHECK` against `/ping`, like the common Sonarr images. A sample [`docker-compose.yml`](docker-compose.yml) is included; coming from `linuxserver/sonarr`, `hotio/sonarr` or the official image, only the `image:` line changes. *System → Restart* in the UI restarts Sonarr inside the running container (the process replaces itself), so, as with the s6-supervised linuxserver and hotio images, it works whatever the restart policy is. `PUID`/`PGID` default to the owner of an existing `/config` (else 1000), `FILE__<NAME>` variables load secrets from files, and `--read-only` (with a writable `/config`) and `--user uid:gid` are supported.

The image is built for `linux/amd64` and `linux/arm64` and published as `ghcr.io/am1880/sonarr` (`latest` from `main`, version tags from `v*` tags) by the Docker workflow.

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
