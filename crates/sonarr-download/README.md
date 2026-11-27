# sonarr-download

Download client integrations, ported from upstream `NzbDrone.Core/Download`:
SABnzbd, NZBGet, Usenet/Torrent Blackhole, qBittorrent, Transmission, Vuze,
Deluge, rTorrent, uTorrent, Flood, Aria2, Download Station (torrent and
Usenet) and Hadouken.

The crate is a leaf: it has its own input types (`RemoteRelease`,
`DownloadClientDefinition`) and output types (`DownloadClientItem`,
`DownloadClientInfo`, `ValidationFailure`); `sonarr-core` maps its domain
types into and out of them.

## Constructing a client

Core reads a `DownloadClients` row and calls the registry:

```rust
use sonarr_download::{
    common, create_download_client, ClientPorts, DownloadClientDefinition,
};

let definition = DownloadClientDefinition {
    id: row.id,
    name: row.name,
    priority: row.priority,
    remove_completed_downloads: row.remove_completed_downloads,
    remove_failed_downloads: row.remove_failed_downloads,
    tags: row.tags,
};
let ports = ClientPorts {
    seed_config: Some(seed_config_provider), // IDownloadSeedConfigProvider
    blocklist: Some(blocklist),              // IBlocklistService hash lookup
};
let client = create_download_client(
    &row.implementation,       // e.g. "QBittorrent"
    definition,
    &row.settings,             // stored settings JSON (camelCase)
    common::http_client()?,    // shared; no cookie store
    ports,
)?;
```

- **Keep instances alive.** Clients cache login cookies, session ids,
  CSRF tokens and API versions per instance. Build one per definition and
  rebuild it only when the definition changes.
- `implementations()` lists every provider (implementation name, display
  name, protocol, config contract, info link); `default_settings(impl)` gives
  a new client's settings JSON; `settings_schema(impl)` / `settings_fields(impl,
  json)` describe the settings fields as upstream's `SchemaBuilder` does
  (English labels and help texts plus their localisation keys, secrets
  masked as `********`). These are plain data for the API crate to
  serialise.
- `validate()` returns every `ValidationFailure`, warnings included
  (upstream `Test(List<ValidationFailure>)`); `test()` turns errors into
  `DownloadClientError::Validation`.
- `download()` returns the download id, or `None` for the blackholes.

## Left to core

- **Remote path mapping.** Upstream remaps output paths inside each client;
  here `output_path` / `output_root_folders` are the client's own paths, and
  core applies remote path mappings before using them or passing an item back
  (`remove_item(.., delete_data = true)` deletes `output_path` locally, so it
  must already be mapped; `get_import_item` likewise).
- **Blocklist.** The grab-time hash check calls the `TorrentBlocklist` port
  when `RemoteRelease::reject_blocklisted_torrent_hash` is set and the info
  hash was not known from the indexer. Blocklisting itself, and upstream's
  rejected-file-extension check (`EnsureTorrentDoesNotContainRejectedFiles`:
  dangerous / executable / user-defined extensions per indexer settings),
  stay in core: fetch the `.torrent`, inspect
  `common::torrent::file_names_from_torrent_file` and pass the bytes in
  `RemoteRelease::file_content`.
- **Indexer download requests.** Without `file_content`, clients fetch
  `download_url` themselves with a plain GET (with upstream's retry on
  5xx/408), which fails for indexers whose downloads need the indexer's
  request (upstream `IIndexer.GetDownloadRequest`, e.g. Torrent RSS
  cookies). Core fetches through the indexer instead and passes the result
  in; every client (all usenet clients via `fetch_nzb`, all torrent clients
  and the torrent blackhole via `TorrentClientBase::download`) uses
  `file_content` when it is set and never fetches `download_url` then:

  ```rust
  // in send_to_client, before building RemoteRelease, when the release has an
  // http(s) download_url (not a magnet link) and an indexer:
  let mut file_content = None;
  let mut magnet_url = release.magnet_url.clone();
  if let Some(indexer) = live_indexer /* Arc<dyn sonarr_indexers::Indexer> */ {
      match indexer.download(&release.download_url).await {
          Ok(sonarr_indexers::ReleaseDownload::File(bytes)) => file_content = Some(bytes),
          // The indexer redirected to a magnet link: hand that over instead.
          Ok(sonarr_indexers::ReleaseDownload::Magnet(link)) => magnet_url = Some(link),
          // 404/410: upstream ReleaseUnavailableException (no indexer failure).
          Err(sonarr_indexers::IndexerError::ReleaseUnavailable(m)) => return Err(/* unavailable */),
          // 429: record an indexer failure with retry_after (upstream
          // ReleaseDownloadException → IndexerStatusService.RecordFailure).
          Err(sonarr_indexers::IndexerError::RequestLimitReached { retry_after }) => { /* .. */ }
          // InvalidRelease ("Invalid torrent file" / "Invalid NZB: ..."),
          // HttpStatus, Http, Other: a failed grab, as upstream.
          Err(e) => return Err(/* release download failed: e */),
      }
  }
  let request = RemoteRelease { file_content, magnet_url, /* .. */ };
  ```

  With a `Magnet` result, also clear `download_url` (or set it to the
  magnet link) so the client does not fetch the web URL. The indexer does
  not rate-limit this request; core's per-host wait before a grab (upstream
  `DownloadService`) still applies. `ReleaseUnavailable`, `ReleaseDownload`
  and `ReleaseRateLimited` errors from the clients' own fetch tell core how
  to record the indexer failure in the same way.
- **Failure tracking and removal policy.** Tracking downloads, failed
  download handling, `remove_failed_downloads` and when to call
  `remove_item` / `mark_item_as_imported` (which returns `NotSupported`
  where upstream throws `NotSupportedException`) are core's.
- **Seed goals.** rTorrent and Flood have no seeding goals of their own; they
  ask the `SeedConfigProvider` port for the goals recorded at grab time.
