<div align="center">

<img src="screenshots/logo.svg" width="96" alt="">

# Sonarr-rust

**Sonarr, rewritten in Rust.** Same UI, same API, same `/config`. Starts in milliseconds and uses a fraction of the memory.

[![CI](https://github.com/am1880/Sonarr-rust/actions/workflows/ci.yml/badge.svg)](https://github.com/am1880/Sonarr-rust/actions/workflows/ci.yml)
[![Docker](https://github.com/am1880/Sonarr-rust/actions/workflows/docker.yml/badge.svg)](https://github.com/am1880/Sonarr-rust/actions/workflows/docker.yml)
[![Image size](https://ghcr-badge.egpl.dev/am1880/sonarr-rust/size)](https://github.com/am1880/Sonarr-rust/pkgs/container/sonarr-rust)
[![Stars](https://img.shields.io/github/stars/am1880/Sonarr-rust?style=flat)](https://github.com/am1880/Sonarr-rust/stargazers)
[![Issues](https://img.shields.io/github/issues/am1880/Sonarr-rust)](https://github.com/am1880/Sonarr-rust/issues)
[![Last commit](https://img.shields.io/github/last-commit/am1880/Sonarr-rust)](https://github.com/am1880/Sonarr-rust/commits/main)
[![Licence](https://img.shields.io/badge/licence-GPL--3.0-blue)](LICENSE)

Image downloads are counted on the [package page](https://github.com/am1880/Sonarr-rust/pkgs/container/sonarr-rust).

<img src="screenshots/series.png" width="820" alt="The series page">

</div>

## What it is

An unofficial rewrite of the [Sonarr](https://github.com/Sonarr/Sonarr) backend in Rust. Sonarr is a TV series PVR for Usenet and BitTorrent: it watches RSS feeds and indexers for new episodes, sends them to a download client, then imports, renames and organises the files.

It is a drop-in replacement for an existing Sonarr container: same port, same `/config` volume, same database, same API, and Sonarr's own v4 web UI. You change the `image:` line and nothing else.

## Compared with official Sonarr

Measured once against official Sonarr 4.0.20 on the same 4-core machine with the same 10 series. Details and caveats are in [`bench/`](bench/).

| | Sonarr-rust | Sonarr 4.0.20 |
|---|---|---|
| Cold start | 49 ms | 3,099 ms |
| Install size | 31 MB | 232 MB |
| `GET /series` (p50) | 5.5 ms | 7.8 ms |
| `GET /wanted/missing` (p50) | 8.3 ms | 20.8 ms |

Memory at idle was about 7 times lower.

## Quick start

```yaml
services:
  sonarr:
    image: ghcr.io/am1880/sonarr-rust:latest
    container_name: sonarr
    environment:
      - PUID=1000
      - PGID=1000
      - TZ=Etc/UTC
    volumes:
      - /path/to/config:/config
      - /path/to/tv:/tv
      - /path/to/downloads:/downloads
    ports:
      - 8989:8989
    restart: unless-stopped
```

Already running Sonarr? Stop it, **copy your `/config` folder**, change only the `image:` line, and start it again. Read [the one-way upgrade](#existing-databases-a-one-way-upgrade) first.

> **Status: tested against real software, not yet run on a real user's library.**
> The server has been run side by side with official Sonarr 4.0.20: it took over real `linuxserver/sonarr` and `hotio/sonarr` config folders with only the image changed, its API answers were compared request by request, the whole web UI was driven page by page against both, a 281-file library was imported, renamed and upgraded on both with identical results, and it was tried with real download clients (qBittorrent, Transmission, Deluge, SABnzbd, NZBGet, rTorrent, Flood, aria2) and real apps (Prowlarr, Jellyseerr, Bazarr, Recyclarr, Unpackerr). See [What was tested](#what-was-tested). **No one has yet run it on a real, years-old library.** Importing moves and deletes files, so start it on a **copy** of your `/config` first, and keep the pre-upgrade database backup it writes.

## What works

| Area | State |
|---|---|
| Startup | `config.xml` (port, URL base, API key, authentication), `SONARR__SECTION__KEY` overrides, upstream's command-line arguments and exit codes, single-instance check, graceful shutdown on SIGTERM |
| HTTPS | `EnableSsl` serves HTTPS on `SslPort` next to HTTP, with a PKCS#12 (`.pfx`) or PEM certificate |
| Existing data | Opens upstream's `sonarr.db` and `logs.db`; v4 databases are upgraded to schema 241 after a backup copy (see below). The API key and existing logins stay the same |
| Web UI | Upstream's v4 frontend (built from [`frontend/`](frontend/); only the sign-in page and the *More Info* links are changed), Forms / Basic / external authentication, live updates over SignalR |
| API v3 | Series, episodes, episode files, calendar, wanted, root folders, all settings pages, indexers, download clients, notifications, import lists, metadata, commands and scheduled tasks, history, blocklist, queue, releases (interactive search and grab), manual import, rename preview, logs, disk space, file system browser, health, backups, system status, shutdown and restart |
| Library | Adding a series fetches its episodes and images from SkyHook; refresh, disk scan, rename and move |
| Releases | RSS sync; episode, season, series, missing and cutoff-unmet searches; interactive search; delay profiles and pending releases; grabbing through the indexer to the download client |
| Importing | Completed download handling (move, copy or hardlink), upgrades into the recycle bin, failed download handling with blocklist and re-search, manual import |
| Extras | Subtitles and other extra files follow their video on import, rename and delete; metadata files for Kodi, Plex, Roksbox, WDTV and Kometa; script import |
| Import lists | Another Sonarr instance, Plex watchlist, Plex RSS, Trakt (list, popular, user), IMDb list, Simkl, MyAnimeList, AniList, custom list; sync and clean-up |
| Notifications | All 25 of upstream v4's connection types (Webhook, Discord, Slack, Telegram, Email, Plex, Emby / Jellyfin, Kodi, Pushover, ntfy, Gotify, Apprise, Notifiarr, ...), sent on grab, import, upgrade, rename, series add / delete, file delete, health issue / restored and manual interaction required |
| Health checks | Upstream's checks with upstream's messages and wiki links; re-run on start-up, every 6 hours, on the relevant changes and on demand |
| Backups | Manual and scheduled backups, named and laid out as upstream's; download, delete and restore |
| Indexers | Newznab, Torznab, Torrent RSS, Nyaa, IPTorrents, Torrentleech, Fanzub, BroadcasTheNet, HDBits, FileList |
| Download clients | SABnzbd, NZBGet, NZBVortex, Pneumatic, blackhole, qBittorrent, Transmission, Vuze, Deluge, rTorrent, uTorrent, Flood, Aria2, Download Station, Freebox, Hadouken |

## What does not work

- Not implemented: PostgreSQL (refused at start-up; SQLite only), built-in updates (the image is the update), backup of anything but the database and `config.xml`.
- The web UI never sends error reports to the Sonarr team's Sentry, whatever the analytics setting says.
- A provider row of a type this build does not know is hidden and left untouched in the database (upstream deletes such rows).
- After switching images you log in once more: login cookies do not carry over.
- Known differences from upstream are noted in the code where they are deliberate; anything else that differs is a bug.

## What was tested

Against real software, in Docker, next to official Sonarr 4.0.20:

- **Image swap**: real `linuxserver/sonarr` and `hotio/sonarr` config folders taken over by changing only `image:`; ownership, API key, port and data kept; rollback from the pre-upgrade backup confirmed with real Sonarr.
- **API**: 209 GET requests and 62 writes compared with upstream's answers (the scripts are in [`tools/apidiff/`](tools/apidiff/)).
- **Web UI**: every page driven with the same browser script on both servers.
- **Files**: a 281-file library with messy names imported, renamed, upgraded and deleted on both; file trees and database rows compared after each step.
- **Download clients**: qBittorrent 4 and 5, Transmission 3 and 4, Deluge 2, SABnzbd, NZBGet, rTorrent, Flood, aria2 and both blackholes, with real downloads completing and importing.
- **Apps**: Prowlarr (with real public indexers), Jellyseerr, Bazarr, Recyclarr, Unpackerr; notifications delivered to ntfy, Gotify, Apprise, an SMTP server, Jellyfin and a webhook receiver.

Not tested against the real thing (mocks only): uTorrent, Vuze, Hadouken, Download Station, Freebox, NZBVortex; AniList, Plex, Trakt and the other account-based import lists; most hosted notification services; the arm64 image at run time; HTTPS to download clients.

## Existing databases: a one-way upgrade

Upstream's database schema is the schema here: same tables, columns and value encodings. This build targets upstream's schema **241** (upstream's develop branch); stable Sonarr v4 stops at 217.

When it opens a v4 database it first writes a copy to `/config/Backups/sonarr_pre_upgrade_from_v<N>_<timestamp>.db`, then upgrades the database in place. **Upstream Sonarr v4 cannot open the upgraded database.** To go back to upstream v4, stop this container, restore that copy as `sonarr.db` and start upstream again; changes made in the meantime are lost. Databases older than v4 must be upgraded with upstream Sonarr first.

The same applies to backups made here: they hold a schema-241 database, so upstream v4 cannot restore them. Upstream v4 backups restore here (they are upgraded on the next start). A restore is staged and applied at the restart the UI asks for; the files it replaces are kept in `/config/Backups/restore_replaced_<timestamp>/`.

## Docker

```sh
docker build -t sonarr .
```

The image runs the static binary on Alpine as a non-root user, with port `8989`, the `/config` volume, the `PUID`, `PGID`, `UMASK` and `TZ` variables and a `HEALTHCHECK` against `/ping`, like the common Sonarr images. A sample [`docker-compose.yml`](docker-compose.yml) is included; coming from `linuxserver/sonarr`, `hotio/sonarr` or the official image, only the `image:` line changes. *System → Restart* in the UI restarts Sonarr inside the running container (the process replaces itself), so, as with the s6-supervised linuxserver and hotio images, it works whatever the restart policy is. `PUID`/`PGID` default to the owner of an existing `/config` (else 1000), `FILE__<NAME>` variables load secrets from files, and `--read-only` (with a writable `/config`) and `--user uid:gid` are supported.

The image is built for `linux/amd64` and `linux/arm64` and published as `ghcr.io/am1880/sonarr-rust` by the Docker workflow: `latest` when the workflow is run by hand on `main`, version tags from `v*` tags.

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
frontend/            upstream's v4 web UI
migrations/          schema baselines and forward migrations
docker/              container entrypoint and healthcheck
```

## Licence

GPL-3.0, the same as upstream Sonarr, of which this is a derivative work. See [`LICENSE`](LICENSE). The web UI in `frontend/` is upstream's, copyright Team Sonarr and contributors.

This project is not affiliated with or endorsed by the Sonarr team.
