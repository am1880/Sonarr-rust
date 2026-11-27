# sonarr-indexers

Indexer integrations ported from upstream `NzbDrone.Core/Indexers`: Newznab,
Torznab, Torrent RSS, Nyaa, IPTorrents, TorrentLeech, Fanzub, BroadcasTheNet,
HDBits and FileList. A leaf crate: it has its own `ReleaseInfo` and
`SearchCriteria` types, which core maps to and from its domain types.

## Layout

- `common/` – what every provider shares: `IndexerDefinition`,
  `IndexerRequest` / `IndexerResponse` / `RequestChain`, `HttpIndexerBase`
  (rate-limited execution, the paged fetch loop, `TestConnection`),
  validation, seed criteria, the RSS parser, XML, dates, URLs, redaction.
- `registry.rs` – `create_indexer`, `implementations`, default settings,
  default definitions and presets.
- `schema.rs` – settings field schemas (upstream `SchemaBuilder` output).
- one module per provider.

## How core constructs an indexer

```rust
// once per application
let shared = SharedState::new(client.clone());

// per row of the `Indexers` table
let definition = IndexerDefinition {
    id: row.id,
    name: row.name,
    priority: row.priority,
    season_search_maximum_single_episode_age: row.season_search_maximum_single_episode_age,
};
let indexer = create_indexer(&row.implementation, definition, &row.settings, client, &shared)?;
indexer.set_last_rss_sync_release(status.last_rss_sync_release_info);

let releases = indexer.fetch_recent().await;              // RSS sync
let releases = indexer.search(&criteria).await;           // search
let warnings = indexer.test().await?;                     // "Test" button
let validation = indexer.validate();                      // settings validation
let file = indexer.download(&release.download_url).await; // grab: .nzb / .torrent
```

`download` is upstream's `GetDownloadRequest` plus the fetch the download
clients do with it (`common/download.rs`): the indexer's request
(`download_request`; Torrent RSS adds its cookie for links on the feed's
host), `Accept: application/x-bittorrent` for torrents, redirects followed
by hand with a redirect to a magnet link returned as
`ReleaseDownload::Magnet`, 5xx/408 retried twice, 404/410 →
`IndexerError::ReleaseUnavailable`, 429 → `RequestLimitReached { retry_after }`,
and the bytes validated (`InvalidRelease("Invalid torrent file")` /
`InvalidRelease("Invalid NZB: ...")`). Upstream v4's providers do not override
`GetDownloadRequest` (their download links carry the passkey / API key), so
the others use the default. Core passes `ReleaseDownload::File` to the download
client as `RemoteRelease::file_content` (see the `sonarr-download` README).

Use one `SharedState` for all indexers so that Newznab/Torznab capabilities
and detected Torrent RSS feed formats are cached, and so that the
per-indexer rate limit (2s, 5s for BroadcasTheNet, keyed by indexer id)
holds even if indexer objects are recreated. `set_rate_limit(Duration::ZERO)`
turns rate limiting off (for tests).

For the API: `implementations()` gives the name, display name, protocol,
config contract, info link and RSS/search support of each implementation;
`settings_schema(implementation)` / `settings_fields(implementation, &json)`
give the `fields` (secrets masked); `default_definition` and `presets` give
the schema templates (only Newznab has presets).

## What is left to core

- **Recording failures and backoff.** Errors are returned, not recorded.
  Core updates the indexer status and backs off as upstream does: on
  `IndexerError::RequestLimitReached` it disables the indexer for
  `retry_after`, or one hour when the indexer gave none; other errors use the
  normal escalating backoff. A successful fetch records success.
- **Persisting the last RSS release.** After `fetch_recent`, read
  `last_rss_sync_release()` and store it in
  `IndexerStatus.LastRssSyncReleaseInfo`; restore it with
  `set_last_rss_sync_release` before the next sync. Paging stops at that
  release, and BroadcasTheNet narrows its recent query with its id.
- **`multiLanguages`.** Upstream's `CleanupReleases` gives releases without
  languages the indexer's `MultiLanguages` setting when the title has a
  multi-language marker. That needs the release parser, so core applies it.
- **Language names.** `ReleaseInfo::languages` holds the names the indexer
  reported (Newznab/Torznab `language` attributes); core maps them to
  languages, keeping only names upstream's `IsoLanguages.FindByName` knows.
- **Test results.** `test()` returns the warnings of a passing test; on an
  error, `IndexerError::to_validation_failure()` builds the failure upstream
  would report. Settings validation (`validate()`) is separate, as upstream
  validates before testing.
- **Select options from converters.** Schema fields with
  `select_options_converter == Some("RealLanguageFieldConverter")` need the
  language list; fields with a `select_options_provider_action` are answered
  by the indexer (`Newznab::category_options`).
