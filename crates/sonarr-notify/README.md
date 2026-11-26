# sonarr-notify

Notifications / connections, ported from upstream
`NzbDrone.Core/Notifications`. A leaf crate: it knows nothing about the
database or domain types. `sonarr-core` turns its domain events into the
message structs in `src/messages.rs` and hands them to providers.

## Building providers

Each row of the upstream `Notifications` table becomes one provider:

```rust
let definition = NotificationDefinition {
    id, name, implementation: row.implementation.clone(),
    config_contract: row.config_contract.clone(), tags,
    on_grab, on_download, on_upgrade, /* ... the other On* columns */
    ..Default::default()
};
let notification = sonarr_notify::create_notification(
    &row.implementation,          // "Discord", "PlexServer", "MailGun", ...
    definition,
    &settings_json,               // the Settings column, parsed
    http_client.clone(),          // one shared reqwest client
    AppContext { instance_name, application_url, plex_client_identifier },
)?;
```

`implementations()` lists every implementation name the registry accepts
(the class names upstream stores), with display name, config contract,
links and the `SupportsOn*` flags. `settings_schema(name)` and
`default_settings(name)` give what the API needs for
`/api/v3/notification/schema`: fields as upstream's `SchemaBuilder` builds
them (English labels and help texts, select options, privacy) and the
default settings JSON. These are plain structs; `sonarr-api` maps them to
its own resources. The tables are generated from the upstream sources with
`scripts/gen_schema.py <upstream>/src/NzbDrone.Core src/registry/schema_data.rs`.

## Sending events

For each event core must:

1. pick the definitions enabled for it
   (`NotificationDefinition::is_enabled_for`, which covers the
   `OnUpgrade` / `OnEpisodeFileDeleteForUpgrade` combinations), the
   implementation supports it (`Notification::supports`), and the tags
   match (series tags vs definition tags, empty = all), and for health
   issues `include_health_warnings`;
2. build the message and call the handler (`on_grab`, `on_download`
   (also for upgrades: `old_files` non-empty), `on_import_complete`,
   `on_rename`, `on_series_add`, `on_series_delete`,
   `on_episode_file_delete`, `on_health_issue`, `on_health_restored`,
   `on_application_update`, `on_manual_interaction_required`);
3. call `process_queue()` on every provider after downloads are processed,
   renames complete, deletes complete and health checks run (upstream
   `NotificationService.ProcessQueue`). Plex, Emby / Jellyfin and Kodi
   only queue library updates in their handlers and run them here;
4. after a call, store `updated_settings()` back into the row when it
   returns `Some` (Trakt renews its tokens);
5. log errors per provider and record them in `NotificationStatus` like
   upstream; one failing connection must not stop the others.

`test_failures()` runs the provider's test and returns upstream-style
validation failures (field name + message) for the API's `test` action;
`validate_settings()` checks the stored settings before saving.

## What core must supply in messages

- `SeriesInfo`: ids (`tvdb_id`, `tv_maze_id`, `tmdb_id`, `tv_rage_id`,
  `imdb_id`, MAL / AniList), title, slug, path, `root_folder_path` (the
  configured root folder containing the series, upstream
  `GetBestRootFolderPath`), type, year, genres, images (local `url` already
  converted by the media cover service, plus `remote_url`), tag **labels**,
  `original_language` / `original_country`, `ratings`, overview, network.
- `EpisodeInfo` per episode; `EpisodeFileInfo` with relative path, quality
  (name, revision, resolution, source), languages as `LanguageInfo` (id +
  name, `LanguageInfo::from_id`), media info (formatted codecs as
  `MediaInfoFormatter` produces them, scan type, HDR format), indexer flags,
  release type and `episode_ids`.
- Releases: `ReleaseSummary` (grab) and `GrabbedReleaseSummary` (imports,
  from download history) with indexer flags as upstream enum names and
  release type as camelCase name.
- The `message` text of each event (upstream builds it in
  `NotificationService.GetMessage`); download client name / type and id
  where known; for manual interaction the tracked download status
  (camelCase) and messages, size, title and the parsed release group.

## Layout

- `common/`: validation (`ValidationFailure`), HTTP helpers, title
  constants, .NET formatting, the language table, metadata links, path
  mapping (`os_path`) and the media-server update queue;
- `registry/`: `create_notification`, schema data;
- one module per provider; `webhook::WebhookPayloadBuilder` is shared with
  Notifiarr.
