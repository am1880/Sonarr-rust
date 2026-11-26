# Database schema reference

This is upstream Sonarr's SQLite schema at FluentMigrator migration **241**
(`241_add_oidc_logouts.cs`), which is the schema of this crate. Repositories
must use these exact table and column names (always double-quote them, e.g.
`SELECT "Title" FROM "Series"`, since several are SQL keywords such as
`"Order"`, `"Key"`, `"Trigger"`) and the
value encodings below, so that a `/config` directory keeps working with
upstream Sonarr and with us.

The column tables below are generated from the baseline SQL in
`migrations/main/baseline/upstream_v241.sql` and `migrations/log/baseline/upstream_v241.sql`,
which were derived by replaying every upstream migration (see "How this was
derived"). The "C# type" column is the type of the upstream model property
the column maps to (`TableMapping.cs`; property name = column name).

## Conventions

* Every table except `VersionInfo` has `"Id" INTEGER PRIMARY KEY AUTOINCREMENT NOT NULL`.
  Use ID newtypes (`SeriesId`, …) in Rust; upstream uses `int`.
* **NOT NULL means the C# side always writes a value**, not that SQLite would
  supply one: upstream inserts list every mapped column explicitly. Most
  `DEFAULT`s that migrations declared were lost when upstream's SQLite
  processor rebuilt a table (its schema dumper does not read defaults), so do
  not rely on defaults; always bind every column.
* There are **no foreign keys** in the schema; upstream deletes children itself
  (and runs housekeeping tasks for orphans). Connections run with
  `foreign_keys=OFF`, as upstream.
* Column types are FluentMigrator's SQLite mapping: `INTEGER` (int, long,
  bool, enums), `TEXT` (strings, JSON), `DATETIME` (date-times, stored as
  text), `NUMERIC` (double).

## Value encodings

Helpers live in `sonarr_db::encoding`.

| C# type | Stored as | Rust helper |
|---|---|---|
| `int`, `long`, `int?` | INTEGER | `i32`, `i64`, `Option<_>` |
| `double` | NUMERIC (REAL value) | `f64` |
| `bool` | INTEGER `0`/`1`. Exception: migration 158 can leave the **text** `'false'` in `DownloadClients.RemoveCompletedDownloads` | `bool`; `DbBool` where text may occur |
| `enum` column | INTEGER value of the enum (values listed per column) | `i32` + `TryFrom` |
| `DateTime`, `DateTime?` | TEXT, UTC, `yyyy-MM-dd HH:mm:ss.fffffffZ` (System.Data.SQLite ISO-8601, `DateTimeKind.Utc`; 1–7 fraction digits, trailing zeros trimmed, fraction omitted when zero). Older/migration-written rows: `yyyy-MM-dd HH:mm:ss`, `yyyy-MM-ddTHH:mm:ss`. No offset = UTC | `DbDateTime` (`format_db_datetime`, `parse_datetime`) |
| `TimeSpan` | TEXT, .NET "c" format `[-][d.]hh:mm:ss[.fffffff]` | `DbTimeSpan` |
| `Guid` | TEXT, lowercase hyphenated | `String` |
| `System.Version` | TEXT `major.minor.build.revision` | `String` |
| `OsPath` | TEXT full path | `String` |
| `Quality` column | INTEGER quality id (`Qualities/Quality.cs`: 0 Unknown, 1 SDTV, 2 DVD, 3 WEBDL-1080p, 4 HDTV-720p, 5 WEBDL-720p, 6 Bluray-720p, 7 Bluray-1080p, 8 WEBDL-480p, 9 HDTV-1080p, 10 Raw-HD, 12 WEBRip-480p, 13 Bluray-480p, 14 WEBRip-720p, 15 WEBRip-1080p, 16 HDTV-2160p, 17 WEBRip-2160p, 18 WEBDL-2160p, 19 Bluray-2160p, 20 Bluray-1080p Remux, 21 Bluray-2160p Remux, 22 Bluray-576p) | `i32` |
| `Language` column | INTEGER language id (`Languages/Language.cs`: 0 Unknown, 1 English, 2 French, … 53 Irish); NULL reads as Unknown | `i32` |
| `List<int>`, `HashSet<int>`, `List<Language>` | TEXT JSON array of ints | `Json<Vec<i32>>`, `Json<BTreeSet<i32>>` |
| `List<string>` | TEXT JSON array; comma-separated text tolerated on read | `StringList` |
| embedded documents, dictionaries, `ReleaseInfo`, … | TEXT JSON (rules below) | `Json<T>` |
| provider `Settings` | TEXT JSON of the settings class named by the row's `ConfigContract` (e.g. `NewznabSettings`); `Implementation` names the provider class (e.g. `Newznab`) | `Json<T>` / `serde_json::Value` |
| `Command` (`Commands.Body`) | TEXT JSON of the whole command; its `"name"` (e.g. `"RefreshSeries"`) selects `<name>Command` | `Json<T>` |

### JSON documents

Written by `EmbeddedDocumentConverter` (System.Text.Json):

* camelCase property names and dictionary keys; read case-insensitively.
* `null` properties are omitted.
* indented with two spaces (`serde_json::to_string_pretty` produces the same
  layout); trailing commas are accepted on read.
* enums are camelCase **strings** (`"poster"`, `"usenet"`), integers accepted on
  read; `[Flags]` enums are comma-separated names (`"freeleech, scene"`).
  Exceptions: `Quality` is written as its integer id inside `QualityModel`,
  quality-profile items and `ParsedEpisodeInfo`; `Language` as its id inside
  language lists and `ParsedEpisodeInfo`; a `CustomFormat` inside
  `QualityProfiles.FormatItems` is its integer id.
* `DateTime` is `yyyy-MM-ddTHH:mm:ssZ` (`encoding::json_utc`), `TimeSpan` as above.
* polymorphic specification lists (`CustomFormats.Specifications`,
  `AutoTagging.Specifications`) are `[{"type": "<C# class name>", "body": {…}}]`.

## Bookkeeping tables

* `VersionInfo` — FluentMigrator's table: `"Version" INTEGER NOT NULL`,
  `"AppliedOn" DATETIME` (written as `yyyy-MM-ddTHH:mm:ss`), `"Description" TEXT`
  (the migration's C# class name), unique index `UC_Version`. Both databases
  hold one row per upstream migration (231 rows, versions 1–241 with gaps:
  80, 133, 213, 216, 222, 228, 229, 235, 238, 239 do not exist). **Never write to it**
  except through the upstream upgrade below (which appends exactly the rows
  upstream would); it is upstream's schema version.
* `_sqlx_migrations` — created by sqlx once we ship our first forward
  migration (`migrations/<db>/NNNN_*.sql`); upstream ignores it.

## Supported upstream versions and the upgrade path

| `MAX("Version")` of `VersionInfo` | What happens |
|---|---|
| no tables | baseline created (`SchemaOrigin::Created`) |
| < 217 | refused, `UpstreamSchemaTooOld`: update upstream Sonarr to the latest v4 release and start it once |
| 217..=241, upstream migrations missing | **upgraded** (`SchemaOrigin::Upgraded { from }`), see below |
| 241, nothing missing | adopted unchanged (`SchemaOrigin::Adopted`) |
| > 241 | refused, `UpstreamSchemaTooNew` |

**Why 217.** Upstream's latest stable release, Sonarr v4 (branch `main`),
ends at migration 217 (`add_mal_and_anilist_ids`); 241 is the schema of the
unreleased develop (v5) branch. So every real user's database is at 217.
Stable v4's migrations 1..217 are identical to develop's except that develop
also has **207** (`add_size_to_quality_profiles`) and **208**
(`metadata_translations`), which v4 never had. (Five other files differ only
cosmetically: `000`, `057`, `163`, `184`, `192`; `034` additionally re-states
`TvRageId` as `AsInt32()` in develop, which re-emits the same
`"TvRageId" INTEGER NOT NULL` column.)

**How upstream upgrades.** FluentMigrator applies every migration whose
number is missing from `VersionInfo`, in version order, also below the
current maximum. Opening a v4 database, develop therefore applies 207, 208,
218, 219, 220, 221, 223, 224, 225, 226, 227, 230, 231, 232, 233, 234, 236, 237,
240, 241 — in `logs.db` too (none of them has a `LogDbUpgrade` part, so only
the `VersionInfo` rows are added there).

**How we upgrade** (`src/upstream_migrations/`):

1. `plan` compares `VersionInfo` with upstream's full list
   (`history.rs`). Missing migrations that we have not ported (any below 217
   except 207/208) → `UpstreamHistoryIncomplete`, nothing touched.
2. A backup is written with `VACUUM INTO` to
   `<config>/Backups/<stem>_pre_upgrade_from_v<N>_<yyyy.MM.dd_HH.mm.ss>.db`
   (retaken on every attempt; an older copy with the same prefix is removed
   once the new one is complete).
3. In **one transaction per database** each missing migration runs (`steps.rs`,
   one function per upstream class) followed by its `VersionInfo` row
   (`AppliedOn` = UTC now as `yyyy-MM-ddTHH:mm:ss`, `Description` = class name).
   Any error rolls everything back: `UpstreamUpgradeFailed` names the
   migration, the file is unchanged.
4. A warning is logged that upstream stable v4 cannot open the database any
   more, naming the backup as the way back.

Schema changes follow FluentMigrator's SQLite generator and
`NzbDroneSQLiteProcessor` exactly (`schema_ops.rs`: `ALTER TABLE … ADD COLUMN`,
and for alter/delete column the `<table>_temp` rebuild that drops every
column's `DEFAULT` and recreates the indexes). Data conversions:

| # | Migration | Data |
|---|---|---|
| 207 | `add_size_to_quality_profiles` | each quality item (and grouped sub-item) of every `QualityProfiles.Items` gets `minSize`/`maxSize`/`preferredSize` from `QualityDefinitions`; items are re-serialised as upstream's `ProfileItem207` (Newtonsoft, indented; `id` omitted when 0, nulls omitted, unknown properties dropped); then `MinSize`, `MaxSize`, `PreferredSize` are dropped from `QualityDefinitions` (three rebuilds) |
| 208 | `metadata_translations` | `ImportLists.Language`, `Series.Language` (default 1), `OriginalTitle`, `CleanOriginalTitle`, `SeasonType` (`'official'`), `SeasonTypes` (`'[]'`), `SeriesTranslations` table; **every series' `LastInfoSync` set to `2026-01-01 00:00:00`** (forces a metadata refresh) |
| 218 | `telegram_link_preview` | every Telegram notification gets `linkPreview` = first `metadataLinks` entry that is not TheTVDB (1), else -1 (None); document re-serialised (Newtonsoft, indented, order kept) |
| 219 | `nzb_su_url_to_nzb_life` | Newznab settings: `//api.nzb.su` → `//api.nzb.life` (SQL `replace`) |
| 220 | `enable_season_pack_seeding_goal` | indexers whose `seedCriteria` has `seasonPackSeedTime` get `seasonPackSeedGoal: 1` and `seasonPackSeedRatio` = `seedRatio`; top-level keys camel-cased (Newtonsoft dictionary) |
| 224 | `release_profile_indexer_ids` | `IndexerId` (0 = any) → `IndexerIds` JSON list; `IndexerId` dropped (rebuild) |
| 225 | `mediainfo_multiple_streams` | `EpisodeFiles.MediaInfo`: `audioLanguages` + the single-track `audio*` fields → `audioStreams` (first stream carries format/codec/profile/bitrate/channels/positions; no languages → one `und` stream), `subtitles` → `subtitleStreams`; System.Text.Json compact output; unparsable JSON or non-array language lists → `NULL` |
| 236 | `import_list_tag_existing_type` | `ImportLists.TagExisting` becomes `INTEGER NOT NULL DEFAULT 0` (rebuild; values unchanged) |
| 237 | `pending_releases_season_numbers` | `PendingReleases.ParsedEpisodeInfo.seasonNumber` → `seasonNumbers` (the title re-parsed with `sonarr-parser` when its first season matches, e.g. `S01-S03` → `[1,2,3]`; else `[seasonNumber]`, `[]` for null) |
| 221, 223, 226, 227, 230–234, 240, 241 | | schema only (new columns with defaults, `QualityProfileQualityRanks` and the three `json_extract` quality-id indexes, `IX_Series_TitleSlug` no longer unique, `OidcLogouts`) |

Where upstream's C# would throw on a malformed row (non-JSON settings, a
non-string language, …) the step fails and the whole upgrade is rolled back,
as upstream's own upgrade would abort.

**Result.** The upgraded schema is exactly what upstream develop produces
from a v4 database (`tests/fixtures/upgrade/main/upgraded_from_v217.sql`,
emulated independently). It equals the fresh baseline except for the column
*order* of `Series`: 208's columns come after 217's `MalIds`/`AniListIds`
instead of before them — the same for every upstream user who upgrades.
Upgrades from every intermediate develop version (218..240) produce the
baseline exactly.

**Adding the next upstream migration** (say 242): add its row to
`history.rs` (regenerate from the new baseline), regenerate the baselines and
fixtures (below; `upstream_v242.sql`, bump `UPSTREAM_SCHEMA_VERSION`,
`UPSTREAM_MIGRATION_COUNT` and `MAIN_BASELINE`/`LOG_BASELINE` in `schema.rs`),
write the step in `steps.rs` (schema with `schema_ops`, data conversions
ported line by line from the C#, including where it throws), add it to
`PORTED` and `apply` in `upstream_migrations/mod.rs`, port its
`*Fixture.cs` cases into `tests/upgrade_data.rs`, and add `develop_v241.sql`
to `MAIN_DEVELOP` in `tests/upgrade_support/mod.rs`.

## Rows seeded by migrations

A fresh `sonarr.db` contains exactly these rows besides `VersionInfo`
(everything else is seeded by upstream at application start-up, see the crate
docs):

* `Config`: `("enablecompleteddownloadhandling", "True")` (migration 51).
* `DelayProfiles` Id 1: usenet and torrent enabled, `PreferredProtocol` 1
  (usenet), no delays, `Order` 2147483647, `Tags` `[]`,
  `BypassIfHighestQuality` 1 (migrations 70, 156).

## How this was derived

Upstream's migrations (`src/NzbDrone.Core/Datastore/Migration/*.cs`) were
replayed in order with an emulator that parses their FluentMigrator calls
(`Create.TableForModel`, `Alter.Table…AddColumn/AlterColumn`,
`Delete.Column`, `Rename.Table/Column`, `Create/Delete.Index`, `Execute.Sql`,
`Insert/Update/Delete` data expressions, `IfDatabase` — only the SQLite
branches) and applies the semantics of FluentMigrator's SQLite generator plus
upstream's `NzbDroneSQLiteProcessor` (alter/delete/rename column rebuild the
table, dropping DEFAULTs of every other column; `.Unique()`/`.Indexed()` create
`IX_<Table>_<Column>` indexes; renamed tables keep their old index names, e.g.
`IX_Blacklist_SeriesId` on `Blocklist`). Every raw-SQL and data statement was
executed against the emulated schema, which validated column names along the
way. The 66 `Execute.WithConnection` C# data migrations were reviewed by hand:
on an empty database only migration 51 writes a surviving row (the `Config`
row above; 111's default language profile is dropped with its table by 175).

Known approximation: the exact DDL *text* in `sqlite_master` (clause order such
as `PRIMARY KEY AUTOINCREMENT NOT NULL`) follows FluentMigrator's generator as
best understood; names, types, nullability, defaults and indexes are what
matter to both upstream (which re-parses the DDL with its own dumper) and us.

## `sonarr.db` tables

### `AutoTagging`

Model: `AutoTag` (`NzbDrone.Core/AutoTagging/AutoTag.cs`).

| Column | SQL type | Null | Default | C# type | Stored as |
|---|---|---|---|---|---|
| `Id` | INTEGER | PK |  | `int` | row id (newtype ID) |
| `Name` | TEXT | no |  | `string` | text |
| `Specifications` | TEXT | no | `'[]'` | `List<IAutoTaggingSpecification>` | `[{"type": "<C# spec class>", "body": {...spec}}]` |
| `RemoveTagsAutomatically` | INTEGER | no | `0` | `bool` | bool as 0/1 |
| `Tags` | TEXT | no | `'[]'` | `HashSet<int>` | JSON array of ints (tag / id set) |

Indexes:

- `CREATE UNIQUE INDEX "IX_AutoTagging_Name" ON "AutoTagging" ("Name" ASC)`

### `Blocklist`

Model: `Blocklist` (`NzbDrone.Core/Blocklisting/Blocklist.cs`).

| Column | SQL type | Null | Default | C# type | Stored as |
|---|---|---|---|---|---|
| `Id` | INTEGER | PK |  | `int` | row id (newtype ID) |
| `SeriesId` | INTEGER | no |  | `int` | int |
| `EpisodeIds` | TEXT | no |  | `List<int>` | JSON array of ints |
| `SourceTitle` | TEXT | no |  | `string` | text |
| `Quality` | TEXT | no |  | `QualityModel` | `{"quality": <quality id>, "revision": {"version": 1, "real": 0, "isRepack": false}}` |
| `Date` | DATETIME | no |  | `DateTime` | UTC text `yyyy-MM-dd HH:mm:ss.fffffffZ` (`DbDateTime`) |
| `PublishedDate` | DATETIME | yes |  | `DateTime?` | UTC text `yyyy-MM-dd HH:mm:ss.fffffffZ` (`DbDateTime`) |
| `Size` | INTEGER | yes |  | `long?` | long |
| `Protocol` | INTEGER | yes |  | `DownloadProtocol` | enum int: Unknown=0, Usenet=1, Torrent=2 |
| `Indexer` | TEXT | yes |  | `string` | text |
| `Message` | TEXT | yes |  | `string` | text |
| `TorrentInfoHash` | TEXT | yes |  | `string` | text |
| `Languages` | TEXT | no |  | `List<Language>` | JSON array of language ids, e.g. `[1]` |
| `IndexerFlags` | INTEGER | no | `0` | `IndexerFlags` | enum int: flags: Freeleech=1, Halfleech=2, DoubleUpload=4, Internal=8, Scene=16, Freeleech75=32, Freeleech25=64, Nuked=128, Subtitles=256 |
| `ReleaseType` | INTEGER | no | `0` | `ReleaseType` | enum int: Unknown=0, SingleEpisode=1, MultiEpisode=2, SeasonPack=3, MultiSeasonPack=4 |
| `Source` | TEXT | yes |  | `string` | text |

Indexes:

- `CREATE INDEX "IX_Blacklist_SeriesId" ON "Blocklist" ("SeriesId" ASC)`
- `CREATE INDEX "IX_Blocklist_QualityId" ON "Blocklist" (json_extract("Quality", '$.quality'))`

### `Commands`

Model: `CommandModel` (`NzbDrone.Core/Messaging/Commands/CommandModel.cs`).

| Column | SQL type | Null | Default | C# type | Stored as |
|---|---|---|---|---|---|
| `Id` | INTEGER | PK |  | `int` | row id (newtype ID) |
| `Name` | TEXT | no |  | `string` | text |
| `Body` | TEXT | no |  | `Command` | JSON of the command object; `"name"` selects the `<name>Command` class, unknown names load as `UnknownCommand` |
| `Priority` | INTEGER | no |  | `CommandPriority` | enum int: Low=-1, Normal=0, High=1 |
| `Status` | INTEGER | no |  | `CommandStatus` | enum int: Queued=0, Started=1, Completed=2, Failed=3, Aborted=4, Cancelled=5, Orphaned=6 |
| `QueuedAt` | DATETIME | no |  | `DateTime` | UTC text `yyyy-MM-dd HH:mm:ss.fffffffZ` (`DbDateTime`) |
| `StartedAt` | DATETIME | yes |  | `DateTime?` | UTC text `yyyy-MM-dd HH:mm:ss.fffffffZ` (`DbDateTime`) |
| `EndedAt` | DATETIME | yes |  | `DateTime?` | UTC text `yyyy-MM-dd HH:mm:ss.fffffffZ` (`DbDateTime`) |
| `Duration` | TEXT | yes |  | `TimeSpan?` | `[d.]hh:mm:ss[.fffffff]` (`DbTimeSpan`) |
| `Exception` | TEXT | yes |  | `string` | text |
| `Trigger` | INTEGER | no |  | `CommandTrigger` | enum int: Unspecified=0, Manual=1, Scheduled=2 |
| `Result` | INTEGER | no |  | `CommandResult` | enum int: Unknown=0, Successful=1, Unsuccessful=2, Indeterminate=3 |

Not persisted (`.Ignore()` in `TableMapping`): `Message`.

### `Config`

Model: `Config` (`NzbDrone.Core/Configuration/Config.cs`).

| Column | SQL type | Null | Default | C# type | Stored as |
|---|---|---|---|---|---|
| `Id` | INTEGER | PK |  | `int` | row id (newtype ID) |
| `Key` | TEXT | no |  | `-` | string, always lower-cased by the model setter |
| `Value` | TEXT | no |  | `string` | text |

Indexes:

- `CREATE UNIQUE INDEX "IX_Config_Key" ON "Config" ("Key" ASC)`

### `CustomFilters`

Model: `CustomFilter` (`NzbDrone.Core/CustomFilters/CustomFilter.cs`).

| Column | SQL type | Null | Default | C# type | Stored as |
|---|---|---|---|---|---|
| `Id` | INTEGER | PK |  | `int` | row id (newtype ID) |
| `Type` | TEXT | no |  | `string` | text |
| `Label` | TEXT | no |  | `string` | text |
| `Filters` | TEXT | no |  | `string` | text |

### `CustomFormats`

Model: `CustomFormat` (`NzbDrone.Core/CustomFormats/CustomFormat.cs`).

| Column | SQL type | Null | Default | C# type | Stored as |
|---|---|---|---|---|---|
| `Id` | INTEGER | PK |  | `int` | row id (newtype ID) |
| `Name` | TEXT | no |  | `string` | text |
| `Specifications` | TEXT | no | `'[]'` | `List<ICustomFormatSpecification>` | `[{"type": "<C# spec class>", "body": {...spec}}]` |
| `IncludeCustomFormatWhenRenaming` | INTEGER | no | `0` | `bool` | bool as 0/1 |

Indexes:

- `CREATE UNIQUE INDEX "IX_CustomFormats_Name" ON "CustomFormats" ("Name" ASC)`

### `DelayProfiles`

Model: `DelayProfile` (`NzbDrone.Core/Profiles/Delay/DelayProfile.cs`).

| Column | SQL type | Null | Default | C# type | Stored as |
|---|---|---|---|---|---|
| `Id` | INTEGER | PK |  | `int` | row id (newtype ID) |
| `EnableUsenet` | INTEGER | no |  | `bool` | bool as 0/1 |
| `EnableTorrent` | INTEGER | no |  | `bool` | bool as 0/1 |
| `PreferredProtocol` | INTEGER | no |  | `DownloadProtocol` | enum int: Unknown=0, Usenet=1, Torrent=2 |
| `UsenetDelay` | INTEGER | no |  | `int` | int |
| `TorrentDelay` | INTEGER | no |  | `int` | int |
| `Order` | INTEGER | no |  | `int` | int |
| `Tags` | TEXT | no |  | `HashSet<int>` | JSON array of ints (tag / id set) |
| `BypassIfHighestQuality` | INTEGER | no | `0` | `bool` | bool as 0/1 |
| `BypassIfAboveCustomFormatScore` | INTEGER | no | `0` | `bool` | bool as 0/1 |
| `MinimumCustomFormatScore` | INTEGER | yes |  | `int` | int |

### `DownloadClientStatus`

Model: `DownloadClientStatus` (`NzbDrone.Core/Download/DownloadClientStatus.cs`).

| Column | SQL type | Null | Default | C# type | Stored as |
|---|---|---|---|---|---|
| `Id` | INTEGER | PK |  | `int` | row id (newtype ID) |
| `ProviderId` | INTEGER | no |  | `int` | int |
| `InitialFailure` | DATETIME | yes |  | `DateTime?` | UTC text `yyyy-MM-dd HH:mm:ss.fffffffZ` (`DbDateTime`) |
| `MostRecentFailure` | DATETIME | yes |  | `DateTime?` | UTC text `yyyy-MM-dd HH:mm:ss.fffffffZ` (`DbDateTime`) |
| `EscalationLevel` | INTEGER | no |  | `int` | int |
| `DisabledTill` | DATETIME | yes |  | `DateTime?` | UTC text `yyyy-MM-dd HH:mm:ss.fffffffZ` (`DbDateTime`) |

Indexes:

- `CREATE UNIQUE INDEX "IX_DownloadClientStatus_ProviderId" ON "DownloadClientStatus" ("ProviderId" ASC)`

### `DownloadClients`

Model: `DownloadClientDefinition` (`NzbDrone.Core/Download/DownloadClientDefinition.cs`).

| Column | SQL type | Null | Default | C# type | Stored as |
|---|---|---|---|---|---|
| `Id` | INTEGER | PK |  | `int` | row id (newtype ID) |
| `Enable` | INTEGER | no |  | `bool` | bool as 0/1 |
| `Name` | TEXT | no |  | `string` | text |
| `Implementation` | TEXT | no |  | `string` | text |
| `Settings` | TEXT | no |  | `-` | provider settings JSON (camelCase) of the class named in `ConfigContract` |
| `ConfigContract` | TEXT | no |  | `string` | text |
| `Priority` | INTEGER | no | `1` | `int` | int |
| `RemoveCompletedDownloads` | INTEGER | no | `1` | `bool` | bool as 0/1 |
| `RemoveFailedDownloads` | INTEGER | no | `1` | `bool` | bool as 0/1 |
| `Tags` | TEXT | yes |  | `HashSet<int>` | JSON array of ints (tag / id set) |

Not persisted (`.Ignore()` in `TableMapping`): `ImplementationName`, `Protocol`.

### `DownloadHistory`

Model: `DownloadHistory` (`NzbDrone.Core/Download/History/DownloadHistory.cs`).

| Column | SQL type | Null | Default | C# type | Stored as |
|---|---|---|---|---|---|
| `Id` | INTEGER | PK |  | `int` | row id (newtype ID) |
| `EventType` | INTEGER | no |  | `DownloadHistoryEventType` | enum int: DownloadGrabbed=1, DownloadImported=2, DownloadFailed=3, DownloadIgnored=4, FileImported=5 |
| `SeriesId` | INTEGER | no |  | `int` | int |
| `DownloadId` | TEXT | no |  | `string` | text |
| `SourceTitle` | TEXT | no |  | `string` | text |
| `Date` | DATETIME | no |  | `DateTime` | UTC text `yyyy-MM-dd HH:mm:ss.fffffffZ` (`DbDateTime`) |
| `Protocol` | INTEGER | yes |  | `DownloadProtocol` | enum int: Unknown=0, Usenet=1, Torrent=2 |
| `IndexerId` | INTEGER | yes |  | `int` | int |
| `DownloadClientId` | INTEGER | yes |  | `int` | int |
| `Release` | TEXT | yes |  | `ReleaseInfo` | JSON `ReleaseInfo` (camelCase; enums as camelCase strings, `indexerFlags` as flag names) |
| `Data` | TEXT | yes |  | `Dictionary<string, string>` | JSON object of string values (camelCase keys) |

Indexes:

- `CREATE INDEX "IX_DownloadHistory_DownloadId" ON "DownloadHistory" ("DownloadId" ASC)`
- `CREATE INDEX "IX_DownloadHistory_EventType" ON "DownloadHistory" ("EventType" ASC)`
- `CREATE INDEX "IX_DownloadHistory_SeriesId" ON "DownloadHistory" ("SeriesId" ASC)`

### `EpisodeFiles`

Model: `EpisodeFile` (`NzbDrone.Core/MediaFiles/EpisodeFile.cs`).

| Column | SQL type | Null | Default | C# type | Stored as |
|---|---|---|---|---|---|
| `Id` | INTEGER | PK |  | `int` | row id (newtype ID) |
| `SeriesId` | INTEGER | no |  | `int` | int |
| `Quality` | TEXT | no |  | `QualityModel` | `{"quality": <quality id>, "revision": {"version": 1, "real": 0, "isRepack": false}}` |
| `Size` | INTEGER | no |  | `long` | long |
| `DateAdded` | DATETIME | no |  | `DateTime` | UTC text `yyyy-MM-dd HH:mm:ss.fffffffZ` (`DbDateTime`) |
| `SeasonNumber` | INTEGER | no |  | `int` | int |
| `SceneName` | TEXT | yes |  | `string` | text |
| `ReleaseGroup` | TEXT | yes |  | `string` | text |
| `MediaInfo` | TEXT | yes |  | `MediaInfoModel` | JSON `MediaInfoModel` (ffprobe-derived; see upstream `MediaFiles/MediaInfo/MediaInfoModel.cs`) |
| `RelativePath` | TEXT | yes |  | `string` | text |
| `OriginalFilePath` | TEXT | yes |  | `string` | text |
| `Languages` | TEXT | no |  | `List<Language>` | JSON array of language ids, e.g. `[1]` |
| `IndexerFlags` | INTEGER | no | `0` | `IndexerFlags` | enum int: flags: Freeleech=1, Halfleech=2, DoubleUpload=4, Internal=8, Scene=16, Freeleech75=32, Freeleech25=64, Nuked=128, Subtitles=256 |
| `ReleaseType` | INTEGER | no | `0` | `ReleaseType` | enum int: Unknown=0, SingleEpisode=1, MultiEpisode=2, SeasonPack=3, MultiSeasonPack=4 |
| `ReleaseHash` | TEXT | yes |  | `string` | text |

Not persisted (`.Ignore()` in `TableMapping`): `Path`.

Indexes:

- `CREATE INDEX "IX_EpisodeFiles_QualityId" ON "EpisodeFiles" (json_extract("Quality", '$.quality'))`
- `CREATE INDEX "IX_EpisodeFiles_SeriesId" ON "EpisodeFiles" ("SeriesId" ASC)`

### `Episodes`

Model: `Episode` (`NzbDrone.Core/Tv/Episode.cs`).

| Column | SQL type | Null | Default | C# type | Stored as |
|---|---|---|---|---|---|
| `Id` | INTEGER | PK |  | `int` | row id (newtype ID) |
| `SeriesId` | INTEGER | no |  | `int` | int |
| `SeasonNumber` | INTEGER | no |  | `int` | int |
| `EpisodeNumber` | INTEGER | no |  | `int` | int |
| `Title` | TEXT | yes |  | `string` | text |
| `Overview` | TEXT | yes |  | `string` | text |
| `EpisodeFileId` | INTEGER | yes |  | `int` | int |
| `AbsoluteEpisodeNumber` | INTEGER | yes |  | `int?` | int |
| `SceneAbsoluteEpisodeNumber` | INTEGER | yes |  | `int?` | int |
| `SceneSeasonNumber` | INTEGER | yes |  | `int?` | int |
| `SceneEpisodeNumber` | INTEGER | yes |  | `int?` | int |
| `Monitored` | INTEGER | yes |  | `bool` | bool as 0/1 |
| `AirDateUtc` | DATETIME | yes |  | `DateTime?` | UTC text `yyyy-MM-dd HH:mm:ss.fffffffZ` (`DbDateTime`) |
| `AirDate` | TEXT | yes |  | `string` | text |
| `Ratings` | TEXT | yes |  | `Ratings` | `{"votes": 0, "value": 0.0}` |
| `Images` | TEXT | yes |  | `List<MediaCover.MediaCover>` | `[{"coverType": "poster", "remoteUrl": "…", "url": "…"}]` (coverType camelCase string) |
| `UnverifiedSceneNumbering` | INTEGER | no |  | `bool` | bool as 0/1 |
| `LastSearchTime` | DATETIME | yes |  | `DateTime?` | UTC text `yyyy-MM-dd HH:mm:ss.fffffffZ` (`DbDateTime`) |
| `AiredAfterSeasonNumber` | INTEGER | yes |  | `int?` | int |
| `AiredBeforeSeasonNumber` | INTEGER | yes |  | `int?` | int |
| `AiredBeforeEpisodeNumber` | INTEGER | yes |  | `int?` | int |
| `TvdbId` | INTEGER | yes |  | `int` | int |
| `Runtime` | INTEGER | no |  | `int` | int |
| `FinaleType` | TEXT | yes |  | `string` | text |

Not persisted (`.Ignore()` in `TableMapping`): `SeriesTitle`, `Series`, `AbsoluteEpisodeNumberAdded`.

Indexes:

- `CREATE INDEX "IX_Episodes_EpisodeFileId" ON "Episodes" ("EpisodeFileId" ASC)`
- `CREATE INDEX "IX_Episodes_SeriesId" ON "Episodes" ("SeriesId" ASC)`
- `CREATE INDEX "IX_Episodes_SeriesId_AirDate" ON "Episodes" ("SeriesId" ASC, "AirDate" ASC)`
- `CREATE INDEX "IX_Episodes_SeriesId_SeasonNumber_EpisodeNumber" ON "Episodes" ("SeriesId" ASC, "SeasonNumber" ASC, "EpisodeNumber" ASC)`

### `ExtraFiles`

Model: `OtherExtraFile` (`NzbDrone.Core/Extras/Others/OtherExtraFile.cs`).

| Column | SQL type | Null | Default | C# type | Stored as |
|---|---|---|---|---|---|
| `Id` | INTEGER | PK |  | `int` | row id (newtype ID) |
| `SeriesId` | INTEGER | no |  | `int` | int |
| `SeasonNumber` | INTEGER | no |  | `int?` | int |
| `EpisodeFileId` | INTEGER | no |  | `int?` | int |
| `RelativePath` | TEXT | no |  | `string` | text |
| `Extension` | TEXT | no |  | `string` | text |
| `Added` | DATETIME | no |  | `DateTime` | UTC text `yyyy-MM-dd HH:mm:ss.fffffffZ` (`DbDateTime`) |
| `LastUpdated` | DATETIME | no |  | `DateTime` | UTC text `yyyy-MM-dd HH:mm:ss.fffffffZ` (`DbDateTime`) |

### `History`

Model: `EpisodeHistory` (`NzbDrone.Core/History/EpisodeHistory.cs`).

| Column | SQL type | Null | Default | C# type | Stored as |
|---|---|---|---|---|---|
| `Id` | INTEGER | PK |  | `int` | row id (newtype ID) |
| `EpisodeId` | INTEGER | no |  | `int` | int |
| `SeriesId` | INTEGER | no |  | `int` | int |
| `SourceTitle` | TEXT | no |  | `string` | text |
| `Date` | DATETIME | no |  | `DateTime` | UTC text `yyyy-MM-dd HH:mm:ss.fffffffZ` (`DbDateTime`) |
| `Quality` | TEXT | no |  | `QualityModel` | `{"quality": <quality id>, "revision": {"version": 1, "real": 0, "isRepack": false}}` |
| `Data` | TEXT | no |  | `Dictionary<string, string>` | JSON object of string values (camelCase keys) |
| `EventType` | INTEGER | yes |  | `EpisodeHistoryEventType` | enum int: Unknown=0, Grabbed=1, SeriesFolderImported=2, DownloadFolderImported=3, DownloadFailed=4, EpisodeFileDeleted=5, EpisodeFileRenamed=6, DownloadIgnored=7 |
| `DownloadId` | TEXT | yes |  | `string` | text |
| `Languages` | TEXT | no |  | `List<Language>` | JSON array of language ids, e.g. `[1]` |

Indexes:

- `CREATE INDEX "IX_History_Date" ON "History" ("Date" ASC)`
- `CREATE INDEX "IX_History_DownloadId_Date" ON "History" ("DownloadId" ASC, "Date" DESC)`
- `CREATE INDEX "IX_History_EpisodeId_Date" ON "History" ("EpisodeId" ASC, "Date" DESC)`
- `CREATE INDEX "IX_History_EventType" ON "History" ("EventType" ASC)`
- `CREATE INDEX "IX_History_QualityId" ON "History" (json_extract("Quality", '$.quality'))`
- `CREATE INDEX "IX_History_SeriesId" ON "History" ("SeriesId" ASC)`

### `ImportListExclusions`

Model: `ImportListExclusion` (`NzbDrone.Core/ImportLists/Exclusions/ImportListExclusion.cs`).

| Column | SQL type | Null | Default | C# type | Stored as |
|---|---|---|---|---|---|
| `Id` | INTEGER | PK |  | `int` | row id (newtype ID) |
| `TvdbId` | INTEGER | no |  | `int` | int |
| `Title` | TEXT | no |  | `string` | text |

Indexes:

- `CREATE UNIQUE INDEX "IX_ImportListExclusions_TvdbId" ON "ImportListExclusions" ("TvdbId" ASC)`

### `ImportListItems`

Model: `ImportListItemInfo` (`NzbDrone.Core/Parser/Model/ImportListItemInfo.cs`).

| Column | SQL type | Null | Default | C# type | Stored as |
|---|---|---|---|---|---|
| `Id` | INTEGER | PK |  | `int` | row id (newtype ID) |
| `ImportListId` | INTEGER | no |  | `int` | int |
| `Title` | TEXT | no |  | `string` | text |
| `TvdbId` | INTEGER | no |  | `int` | int |
| `Year` | INTEGER | yes |  | `int` | int |
| `TmdbId` | INTEGER | yes |  | `int` | int |
| `ImdbId` | TEXT | yes |  | `string` | text |
| `MalId` | INTEGER | yes |  | `int` | int |
| `AniListId` | INTEGER | yes |  | `int` | int |
| `ReleaseDate` | DATETIME | yes |  | `DateTime` | UTC text `yyyy-MM-dd HH:mm:ss.fffffffZ` (`DbDateTime`) |

Not persisted (`.Ignore()` in `TableMapping`): `ImportList`, `Seasons`.

### `ImportListStatus`

Model: `ImportListStatus` (`NzbDrone.Core/ImportLists/ImportListStatus.cs`).

| Column | SQL type | Null | Default | C# type | Stored as |
|---|---|---|---|---|---|
| `Id` | INTEGER | PK |  | `int` | row id (newtype ID) |
| `ProviderId` | INTEGER | no |  | `int` | int |
| `InitialFailure` | DATETIME | yes |  | `DateTime?` | UTC text `yyyy-MM-dd HH:mm:ss.fffffffZ` (`DbDateTime`) |
| `MostRecentFailure` | DATETIME | yes |  | `DateTime?` | UTC text `yyyy-MM-dd HH:mm:ss.fffffffZ` (`DbDateTime`) |
| `EscalationLevel` | INTEGER | no |  | `int` | int |
| `DisabledTill` | DATETIME | yes |  | `DateTime?` | UTC text `yyyy-MM-dd HH:mm:ss.fffffffZ` (`DbDateTime`) |
| `LastInfoSync` | DATETIME | yes |  | `DateTime?` | UTC text `yyyy-MM-dd HH:mm:ss.fffffffZ` (`DbDateTime`) |
| `HasRemovedItemSinceLastClean` | INTEGER | no | `0` | `bool` | bool as 0/1 |

Indexes:

- `CREATE UNIQUE INDEX "IX_ImportListStatus_ProviderId" ON "ImportListStatus" ("ProviderId" ASC)`

### `ImportLists`

Model: `ImportListDefinition` (`NzbDrone.Core/ImportLists/ImportListDefinition.cs`).

| Column | SQL type | Null | Default | C# type | Stored as |
|---|---|---|---|---|---|
| `Id` | INTEGER | PK |  | `int` | row id (newtype ID) |
| `Name` | TEXT | no |  | `string` | text |
| `Implementation` | TEXT | no |  | `string` | text |
| `Settings` | TEXT | yes |  | `-` | provider settings JSON (camelCase) of the class named in `ConfigContract` |
| `ConfigContract` | TEXT | yes |  | `string` | text |
| `EnableAutomaticAdd` | INTEGER | yes |  | `bool` | bool as 0/1 |
| `RootFolderPath` | TEXT | no |  | `string` | text |
| `ShouldMonitor` | INTEGER | no |  | `MonitorTypes` | enum int: Unknown=0, All=1, Future=2, Missing=3, Existing=4, FirstSeason=5, LastSeason=6, LatestSeason=7, Pilot=8, Recent=9, MonitorSpecials=10, UnmonitorSpecials=11, None=12, Skip=13 |
| `QualityProfileId` | INTEGER | no |  | `int` | int |
| `Tags` | TEXT | yes |  | `HashSet<int>` | JSON array of ints (tag / id set) |
| `SeriesType` | INTEGER | no |  | `SeriesTypes` | enum int: Standard=0, Daily=1, Anime=2 |
| `SeasonFolder` | INTEGER | no |  | `bool` | bool as 0/1 |
| `SearchForMissingEpisodes` | INTEGER | no |  | `bool` | bool as 0/1 |
| `MonitorNewItems` | INTEGER | no |  | `NewItemMonitorTypes` | enum int: All=0, None=1 |
| `Language` | INTEGER | yes |  | `Language` | language id (int) |
| `TagExisting` | INTEGER | no | `0` | `TagExistingType` | enum int: None=0, Add=1, Sync=2 |

Not persisted (`.Ignore()` in `TableMapping`): `ImplementationName`, `Enable`, `ListType`, `MinRefreshInterval`.

Indexes:

- `CREATE UNIQUE INDEX "IX_ImportLists_Name" ON "ImportLists" ("Name" ASC)`

### `IndexerStatus`

Model: `IndexerStatus` (`NzbDrone.Core/Indexers/IndexerStatus.cs`).

| Column | SQL type | Null | Default | C# type | Stored as |
|---|---|---|---|---|---|
| `Id` | INTEGER | PK |  | `int` | row id (newtype ID) |
| `ProviderId` | INTEGER | no |  | `int` | int |
| `InitialFailure` | DATETIME | yes |  | `DateTime?` | UTC text `yyyy-MM-dd HH:mm:ss.fffffffZ` (`DbDateTime`) |
| `MostRecentFailure` | DATETIME | yes |  | `DateTime?` | UTC text `yyyy-MM-dd HH:mm:ss.fffffffZ` (`DbDateTime`) |
| `EscalationLevel` | INTEGER | no |  | `int` | int |
| `DisabledTill` | DATETIME | yes |  | `DateTime?` | UTC text `yyyy-MM-dd HH:mm:ss.fffffffZ` (`DbDateTime`) |
| `LastRssSyncReleaseInfo` | TEXT | yes |  | `ReleaseInfo` | JSON `ReleaseInfo` (camelCase; enums as camelCase strings, `indexerFlags` as flag names) |

Indexes:

- `CREATE UNIQUE INDEX "IX_IndexerStatus_ProviderId" ON "IndexerStatus" ("ProviderId" ASC)`

### `Indexers`

Model: `IndexerDefinition` (`NzbDrone.Core/Indexers/IndexerDefinition.cs`).

| Column | SQL type | Null | Default | C# type | Stored as |
|---|---|---|---|---|---|
| `Id` | INTEGER | PK |  | `int` | row id (newtype ID) |
| `Name` | TEXT | no |  | `string` | text |
| `Implementation` | TEXT | no |  | `string` | text |
| `Settings` | TEXT | yes |  | `-` | provider settings JSON (camelCase) of the class named in `ConfigContract` |
| `ConfigContract` | TEXT | yes |  | `string` | text |
| `EnableRss` | INTEGER | yes |  | `bool` | bool as 0/1 |
| `EnableAutomaticSearch` | INTEGER | yes |  | `bool` | bool as 0/1 |
| `EnableInteractiveSearch` | INTEGER | no |  | `bool` | bool as 0/1 |
| `Priority` | INTEGER | no | `25` | `int` | int |
| `Tags` | TEXT | yes |  | `HashSet<int>` | JSON array of ints (tag / id set) |
| `DownloadClientId` | INTEGER | no | `0` | `int` | int |
| `SeasonSearchMaximumSingleEpisodeAge` | INTEGER | no | `0` | `int` | int |

Not persisted (`.Ignore()` in `TableMapping`): `ImplementationName`, `Enable`, `Protocol`, `SupportsRss`, `SupportsSearch`.

Indexes:

- `CREATE UNIQUE INDEX "IX_Indexers_Name" ON "Indexers" ("Name" ASC)`

### `Metadata`

Model: `MetadataDefinition` (`NzbDrone.Core/Extras/Metadata/MetadataDefinition.cs`).

| Column | SQL type | Null | Default | C# type | Stored as |
|---|---|---|---|---|---|
| `Id` | INTEGER | PK |  | `int` | row id (newtype ID) |
| `Enable` | INTEGER | no |  | `bool` | bool as 0/1 |
| `Name` | TEXT | no |  | `string` | text |
| `Implementation` | TEXT | no |  | `string` | text |
| `Settings` | TEXT | no |  | `-` | provider settings JSON (camelCase) of the class named in `ConfigContract` |
| `ConfigContract` | TEXT | no |  | `string` | text |

Not persisted (`.Ignore()` in `TableMapping`): `ImplementationName`, `Tags`.

### `MetadataFiles`

Model: `MetadataFile` (`NzbDrone.Core/Extras/Metadata/Files/MetadataFile.cs`).

| Column | SQL type | Null | Default | C# type | Stored as |
|---|---|---|---|---|---|
| `Id` | INTEGER | PK |  | `int` | row id (newtype ID) |
| `SeriesId` | INTEGER | no |  | `int` | int |
| `Consumer` | TEXT | no |  | `string` | text |
| `Type` | INTEGER | no |  | `MetadataType` | enum int: Unknown=0, SeriesMetadata=1, EpisodeMetadata=2, SeriesImage=3, SeasonImage=4, EpisodeImage=5 |
| `RelativePath` | TEXT | no |  | `string` | text |
| `LastUpdated` | DATETIME | no |  | `DateTime` | UTC text `yyyy-MM-dd HH:mm:ss.fffffffZ` (`DbDateTime`) |
| `SeasonNumber` | INTEGER | yes |  | `int?` | int |
| `EpisodeFileId` | INTEGER | yes |  | `int?` | int |
| `Hash` | TEXT | yes |  | `string` | text |
| `Added` | DATETIME | yes |  | `DateTime` | UTC text `yyyy-MM-dd HH:mm:ss.fffffffZ` (`DbDateTime`) |
| `Extension` | TEXT | no |  | `string` | text |

### `NamingConfig`

Model: `NamingConfig` (`NzbDrone.Core/Organizer/NamingConfig.cs`).

| Column | SQL type | Null | Default | C# type | Stored as |
|---|---|---|---|---|---|
| `Id` | INTEGER | PK |  | `int` | row id (newtype ID) |
| `MultiEpisodeStyle` | INTEGER | no |  | `MultiEpisodeStyle` | enum int: Extend=0, Duplicate=1, Repeat=2, Scene=3, Range=4, PrefixedRange=5 |
| `RenameEpisodes` | INTEGER | yes |  | `bool` | bool as 0/1 |
| `StandardEpisodeFormat` | TEXT | yes |  | `string` | text |
| `DailyEpisodeFormat` | TEXT | yes |  | `string` | text |
| `SeasonFolderFormat` | TEXT | yes |  | `string` | text |
| `SeriesFolderFormat` | TEXT | yes |  | `string` | text |
| `AnimeEpisodeFormat` | TEXT | yes |  | `string` | text |
| `ReplaceIllegalCharacters` | INTEGER | no | `1` | `bool` | bool as 0/1 |
| `SpecialsFolderFormat` | TEXT | yes |  | `string` | text |
| `ColonReplacementFormat` | INTEGER | no | `4` | `ColonReplacementFormat` | enum int: Delete=0, Dash=1, SpaceDash=2, SpaceDashSpace=3, Smart=4, Custom=5 |
| `CustomColonReplacementFormat` | TEXT | no | `''` | `string` | text |

### `NotificationStatus`

Model: `NotificationStatus` (`NzbDrone.Core/Notifications/NotificationStatus.cs`).

| Column | SQL type | Null | Default | C# type | Stored as |
|---|---|---|---|---|---|
| `Id` | INTEGER | PK |  | `int` | row id (newtype ID) |
| `ProviderId` | INTEGER | no |  | `int` | int |
| `InitialFailure` | DATETIME | yes |  | `DateTime?` | UTC text `yyyy-MM-dd HH:mm:ss.fffffffZ` (`DbDateTime`) |
| `MostRecentFailure` | DATETIME | yes |  | `DateTime?` | UTC text `yyyy-MM-dd HH:mm:ss.fffffffZ` (`DbDateTime`) |
| `EscalationLevel` | INTEGER | no |  | `int` | int |
| `DisabledTill` | DATETIME | yes |  | `DateTime?` | UTC text `yyyy-MM-dd HH:mm:ss.fffffffZ` (`DbDateTime`) |

Indexes:

- `CREATE UNIQUE INDEX "IX_NotificationStatus_ProviderId" ON "NotificationStatus" ("ProviderId" ASC)`

### `Notifications`

Model: `NotificationDefinition` (`NzbDrone.Core/Notifications/NotificationDefinition.cs`).

| Column | SQL type | Null | Default | C# type | Stored as |
|---|---|---|---|---|---|
| `Id` | INTEGER | PK |  | `int` | row id (newtype ID) |
| `Name` | TEXT | no |  | `string` | text |
| `OnGrab` | INTEGER | no |  | `bool` | bool as 0/1 |
| `OnDownload` | INTEGER | no |  | `bool` | bool as 0/1 |
| `Settings` | TEXT | no |  | `-` | provider settings JSON (camelCase) of the class named in `ConfigContract` |
| `Implementation` | TEXT | no |  | `string` | text |
| `ConfigContract` | TEXT | yes |  | `string` | text |
| `OnUpgrade` | INTEGER | yes |  | `bool` | bool as 0/1 |
| `Tags` | TEXT | yes |  | `HashSet<int>` | JSON array of ints (tag / id set) |
| `OnRename` | INTEGER | no |  | `bool` | bool as 0/1 |
| `OnHealthIssue` | INTEGER | no | `0` | `bool` | bool as 0/1 |
| `IncludeHealthWarnings` | INTEGER | no | `0` | `bool` | bool as 0/1 |
| `OnSeriesDelete` | INTEGER | no | `0` | `bool` | bool as 0/1 |
| `OnEpisodeFileDelete` | INTEGER | no | `0` | `bool` | bool as 0/1 |
| `OnEpisodeFileDeleteForUpgrade` | INTEGER | no | `1` | `bool` | bool as 0/1 |
| `OnApplicationUpdate` | INTEGER | no | `0` | `bool` | bool as 0/1 |
| `OnManualInteractionRequired` | INTEGER | no | `0` | `bool` | bool as 0/1 |
| `OnSeriesAdd` | INTEGER | no | `0` | `bool` | bool as 0/1 |
| `OnHealthRestored` | INTEGER | no | `0` | `bool` | bool as 0/1 |
| `OnImportComplete` | INTEGER | no | `0` | `bool` | bool as 0/1 |

Not persisted (`.Ignore()` in `TableMapping`): `ImplementationName`, `SupportsOnGrab`, `SupportsOnDownload`, `SupportsOnUpgrade`, `SupportsOnRename`, `SupportsOnImportComplete`, `SupportsOnSeriesAdd`, `SupportsOnSeriesDelete`, `SupportsOnEpisodeFileDelete`, `SupportsOnEpisodeFileDeleteForUpgrade`, `SupportsOnHealthIssue`, `SupportsOnHealthRestored`, `SupportsOnApplicationUpdate`, `SupportsOnManualInteractionRequired`.

### `OidcLogouts`

Model: `OidcLogout` (`NzbDrone.Core/Authentication/OidcLogout.cs`).

| Column | SQL type | Null | Default | C# type | Stored as |
|---|---|---|---|---|---|
| `Id` | INTEGER | PK |  | `int` | row id (newtype ID) |
| `SessionId` | TEXT | yes |  | `string` | text |
| `Subject` | TEXT | yes |  | `string` | text |
| `Timestamp` | DATETIME | no |  | `DateTime` | UTC text `yyyy-MM-dd HH:mm:ss.fffffffZ` (`DbDateTime`) |

### `PendingReleases`

Model: `PendingRelease` (`NzbDrone.Core/Download/Pending/PendingRelease.cs`).

| Column | SQL type | Null | Default | C# type | Stored as |
|---|---|---|---|---|---|
| `Id` | INTEGER | PK |  | `int` | row id (newtype ID) |
| `SeriesId` | INTEGER | no |  | `int` | int |
| `Title` | TEXT | no |  | `string` | text |
| `Added` | DATETIME | no |  | `DateTime` | UTC text `yyyy-MM-dd HH:mm:ss.fffffffZ` (`DbDateTime`) |
| `ParsedEpisodeInfo` | TEXT | no |  | `ParsedEpisodeInfo` | JSON `ParsedEpisodeInfo` (quality/languages as ids) |
| `Release` | TEXT | no |  | `ReleaseInfo` | JSON `ReleaseInfo` (camelCase; enums as camelCase strings, `indexerFlags` as flag names) |
| `Reason` | INTEGER | no |  | `PendingReleaseReason` | enum int: Delay=0, DownloadClientUnavailable=1, Fallback=2 |
| `AdditionalInfo` | TEXT | yes |  | `PendingReleaseAdditionalInfo` | `{"seriesMatchType": "<camelCase enum>", "releaseSource": "<camelCase enum>"}` |

Not persisted (`.Ignore()` in `TableMapping`): `RemoteEpisode`.

### `QualityDefinitions`

Model: `QualityDefinition` (`NzbDrone.Core/Qualities/QualityDefinition.cs`).

| Column | SQL type | Null | Default | C# type | Stored as |
|---|---|---|---|---|---|
| `Id` | INTEGER | PK |  | `int` | row id (newtype ID) |
| `Quality` | INTEGER | no |  | `Quality` | quality id (int) |
| `Title` | TEXT | no |  | `string` | text |

Not persisted (`.Ignore()` in `TableMapping`): `GroupName`, `Weight`, `MinSize`, `MaxSize`, `PreferredSize`.

Indexes:

- `CREATE UNIQUE INDEX "IX_QualityDefinitions_Quality" ON "QualityDefinitions" ("Quality" ASC)`
- `CREATE UNIQUE INDEX "IX_QualityDefinitions_Title" ON "QualityDefinitions" ("Title" ASC)`

### `QualityProfileQualityRanks`

Model: `QualityProfileQualityRank` (`NzbDrone.Core/Profiles/Qualities/QualityProfileQualityRank.cs`).

| Column | SQL type | Null | Default | C# type | Stored as |
|---|---|---|---|---|---|
| `Id` | INTEGER | PK |  | `int` | row id (newtype ID) |
| `ProfileId` | INTEGER | no |  | `int` | int |
| `QualityId` | INTEGER | no |  | `int` | int |
| `Score` | NUMERIC | no |  | `double` | double |

Indexes:

- `CREATE UNIQUE INDEX "IX_QualityProfileQualityRanks_ProfileId_QualityId" ON "QualityProfileQualityRanks" ("ProfileId" ASC, "QualityId" ASC)`

### `QualityProfiles`

Model: `QualityProfile` (`NzbDrone.Core/Profiles/Qualities/QualityProfile.cs`).

| Column | SQL type | Null | Default | C# type | Stored as |
|---|---|---|---|---|---|
| `Id` | INTEGER | PK |  | `int` | row id (newtype ID) |
| `Name` | TEXT | no |  | `string` | text |
| `Cutoff` | INTEGER | no |  | `int` | int |
| `Items` | TEXT | no |  | `List<QualityProfileQualityItem>` | tree `[{"quality": <id>, "items": [], "allowed": true, "minSize", "maxSize", "preferredSize"}]` or groups `{"id": 1000+, "name", "items": [...], "allowed"}` |
| `UpgradeAllowed` | INTEGER | yes |  | `bool` | bool as 0/1 |
| `FormatItems` | TEXT | no | `'[]'` | `List<ProfileFormatItem>` | `[{"format": <custom format id>, "score": 0}]` |
| `MinFormatScore` | INTEGER | no | `0` | `int` | int |
| `CutoffFormatScore` | INTEGER | no | `0` | `int` | int |
| `MinUpgradeFormatScore` | INTEGER | no | `1` | `int` | int |

Indexes:

- `CREATE UNIQUE INDEX "IX_QualityProfiles_Name" ON "QualityProfiles" ("Name" ASC)`

### `ReleaseProfiles`

Model: `ReleaseProfile` (`NzbDrone.Core/Profiles/Releases/ReleaseProfile.cs`).

| Column | SQL type | Null | Default | C# type | Stored as |
|---|---|---|---|---|---|
| `Id` | INTEGER | PK |  | `int` | row id (newtype ID) |
| `Required` | TEXT | yes |  | `List<string>` | JSON array of strings; comma-separated text tolerated (`StringList`) |
| `Ignored` | TEXT | yes |  | `List<string>` | JSON array of strings; comma-separated text tolerated (`StringList`) |
| `Tags` | TEXT | no |  | `HashSet<int>` | JSON array of ints (tag / id set) |
| `Enabled` | INTEGER | no |  | `bool` | bool as 0/1 |
| `Name` | TEXT | yes |  | `string` | text |
| `ExcludedTags` | TEXT | no |  | `HashSet<int>` | JSON array of ints (tag / id set) |
| `IndexerIds` | TEXT | no |  | `List<int>` | JSON array of ints |
| `AirDateRestriction` | INTEGER | no | `0` | `bool` | bool as 0/1 |
| `AirDateGracePeriod` | INTEGER | no | `0` | `int` | int |
| `AllowSeasonPackWithoutAllEpisodesAired` | INTEGER | no | `0` | `bool` | bool as 0/1 |

### `RemotePathMappings`

Model: `RemotePathMapping` (`NzbDrone.Core/RemotePathMappings/RemotePathMapping.cs`).

| Column | SQL type | Null | Default | C# type | Stored as |
|---|---|---|---|---|---|
| `Id` | INTEGER | PK |  | `int` | row id (newtype ID) |
| `Host` | TEXT | no |  | `string` | text |
| `RemotePath` | TEXT | no |  | `string` | text |
| `LocalPath` | TEXT | no |  | `string` | text |

### `RootFolders`

Model: `RootFolder` (`NzbDrone.Core/RootFolders/RootFolder.cs`).

| Column | SQL type | Null | Default | C# type | Stored as |
|---|---|---|---|---|---|
| `Id` | INTEGER | PK |  | `int` | row id (newtype ID) |
| `Path` | TEXT | no |  | `string` | text |

Not persisted (`.Ignore()` in `TableMapping`): `Accessible`, `IsEmpty`, `FreeSpace`, `TotalSpace`.

Indexes:

- `CREATE UNIQUE INDEX "IX_RootFolders_Path" ON "RootFolders" ("Path" ASC)`

### `SceneMappings`

Model: `SceneMapping` (`NzbDrone.Core/DataAugmentation/Scene/SceneMapping.cs`).

| Column | SQL type | Null | Default | C# type | Stored as |
|---|---|---|---|---|---|
| `Id` | INTEGER | PK |  | `int` | row id (newtype ID) |
| `TvdbId` | INTEGER | no |  | `int` | int |
| `SeasonNumber` | INTEGER | yes |  | `int?` | int |
| `SearchTerm` | TEXT | no |  | `string` | text |
| `ParseTerm` | TEXT | no |  | `string` | text |
| `Title` | TEXT | yes |  | `string` | text |
| `Type` | TEXT | yes |  | `string` | text |
| `SceneSeasonNumber` | INTEGER | yes |  | `int?` | int |
| `FilterRegex` | TEXT | yes |  | `string` | text |
| `SceneOrigin` | TEXT | yes |  | `string` | text |
| `SearchMode` | INTEGER | yes |  | `SearchMode?` | enum int: Default=0, SearchID=1, SearchTitle=2 |
| `Comment` | TEXT | yes |  | `string` | text |
| `MappingId` | TEXT | yes |  | `string` | text |

### `ScheduledTasks`

Model: `ScheduledTask` (`NzbDrone.Core/Jobs/ScheduledTask.cs`).

| Column | SQL type | Null | Default | C# type | Stored as |
|---|---|---|---|---|---|
| `Id` | INTEGER | PK |  | `int` | row id (newtype ID) |
| `TypeName` | TEXT | no |  | `string` | text |
| `Interval` | INTEGER | no |  | `int` | int |
| `LastExecution` | DATETIME | no |  | `DateTime` | UTC text `yyyy-MM-dd HH:mm:ss.fffffffZ` (`DbDateTime`) |
| `LastStartTime` | DATETIME | yes |  | `DateTime` | UTC text `yyyy-MM-dd HH:mm:ss.fffffffZ` (`DbDateTime`) |

Not persisted (`.Ignore()` in `TableMapping`): `Priority`.

Indexes:

- `CREATE UNIQUE INDEX "IX_ScheduledTasks_TypeName" ON "ScheduledTasks" ("TypeName" ASC)`

### `Series`

Model: `Series` (`NzbDrone.Core/Tv/Series.cs`).

| Column | SQL type | Null | Default | C# type | Stored as |
|---|---|---|---|---|---|
| `Id` | INTEGER | PK |  | `int` | row id (newtype ID) |
| `TvdbId` | INTEGER | no |  | `int` | int |
| `TvRageId` | INTEGER | no |  | `int` | int |
| `ImdbId` | TEXT | yes |  | `string` | text |
| `Title` | TEXT | no |  | `string` | text |
| `TitleSlug` | TEXT | yes |  | `string` | text |
| `CleanTitle` | TEXT | no |  | `string` | text |
| `Status` | INTEGER | no |  | `SeriesStatusType` | enum int: Deleted=-1, Continuing=0, Ended=1, Upcoming=2 |
| `Overview` | TEXT | yes |  | `string` | text |
| `AirTime` | TEXT | yes |  | `string` | text |
| `Images` | TEXT | no |  | `List<MediaCover.MediaCover>` | `[{"coverType": "poster", "remoteUrl": "…", "url": "…"}]` (coverType camelCase string) |
| `Path` | TEXT | no |  | `string` | text |
| `Monitored` | INTEGER | no |  | `bool` | bool as 0/1 |
| `SeasonFolder` | INTEGER | no |  | `bool` | bool as 0/1 |
| `LastInfoSync` | DATETIME | yes |  | `DateTime?` | UTC text `yyyy-MM-dd HH:mm:ss.fffffffZ` (`DbDateTime`) |
| `LastDiskSync` | DATETIME | yes |  | `-` | **no model property** (legacy column, leave NULL / untouched) |
| `Runtime` | INTEGER | no |  | `int` | int |
| `SeriesType` | INTEGER | no |  | `SeriesTypes` | enum int: Standard=0, Daily=1, Anime=2 |
| `Network` | TEXT | yes |  | `string` | text |
| `UseSceneNumbering` | INTEGER | no |  | `bool` | bool as 0/1 |
| `FirstAired` | DATETIME | yes |  | `DateTime?` | UTC text `yyyy-MM-dd HH:mm:ss.fffffffZ` (`DbDateTime`) |
| `NextAiring` | DATETIME | yes |  | `-` | **no model property** (legacy column, leave NULL / untouched) |
| `Year` | INTEGER | yes |  | `int` | int |
| `Seasons` | TEXT | yes |  | `List<Season>` | `[{"seasonNumber": 1, "monitored": true, "images": [...]}]` |
| `Actors` | TEXT | yes |  | `List<Actor>` | `[{"name": "…", "character": "…", "images": [...]}]` |
| `Ratings` | TEXT | yes |  | `Ratings` | `{"votes": 0, "value": 0.0}` |
| `Genres` | TEXT | yes |  | `List<string>` | JSON array of strings; comma-separated text tolerated (`StringList`) |
| `Certification` | TEXT | yes |  | `string` | text |
| `SortTitle` | TEXT | yes |  | `string` | text |
| `QualityProfileId` | INTEGER | yes |  | `int` | int |
| `Tags` | TEXT | yes |  | `HashSet<int>` | JSON array of ints (tag / id set) |
| `Added` | DATETIME | yes |  | `DateTime` | UTC text `yyyy-MM-dd HH:mm:ss.fffffffZ` (`DbDateTime`) |
| `AddOptions` | TEXT | yes |  | `AddSeriesOptions` | `{"ignoreEpisodesWithFiles", "ignoreEpisodesWithoutFiles", "monitor": "<camelCase MonitorTypes>", "searchForMissingEpisodes", "searchForCutoffUnmetEpisodes"}` |
| `TvMazeId` | INTEGER | no |  | `int` | int |
| `OriginalLanguage` | INTEGER | no |  | `Language` | language id (int) |
| `LastAired` | DATETIME | yes |  | `DateTime?` | UTC text `yyyy-MM-dd HH:mm:ss.fffffffZ` (`DbDateTime`) |
| `MonitorNewItems` | INTEGER | no | `0` | `NewItemMonitorTypes` | enum int: All=0, None=1 |
| `TmdbId` | INTEGER | no | `0` | `int` | int |
| `Language` | INTEGER | yes | `1` | `Language` | language id (int) |
| `OriginalTitle` | TEXT | yes |  | `string` | text |
| `CleanOriginalTitle` | TEXT | yes |  | `string` | text |
| `SeasonType` | TEXT | yes | `'official'` | `string` | text |
| `SeasonTypes` | TEXT | yes | `'[]'` | `List<SeasonType>` | `[{"name", "type", "seasonNumbers": [..], "episodeCount"}]` |
| `MalIds` | TEXT | no | `'[]'` | `HashSet<int>` | JSON array of ints (tag / id set) |
| `AniListIds` | TEXT | no | `'[]'` | `HashSet<int>` | JSON array of ints (tag / id set) |
| `OriginalCountry` | TEXT | yes |  | `string` | text |
| `PendingPath` | TEXT | yes |  | `string` | text |

Not persisted (`.Ignore()` in `TableMapping`): `RootFolderPath`, `Translations`.

Indexes:

- `CREATE INDEX "IX_Series_CleanOriginalTitle" ON "Series" ("CleanOriginalTitle" ASC)`
- `CREATE INDEX "IX_Series_CleanTitle" ON "Series" ("CleanTitle" ASC)`
- `CREATE INDEX "IX_Series_Path" ON "Series" ("Path" ASC)`
- `CREATE INDEX "IX_Series_TitleSlug" ON "Series" ("TitleSlug" ASC)`
- `CREATE INDEX "IX_Series_TmdbId" ON "Series" ("TmdbId" ASC)`
- `CREATE INDEX "IX_Series_TvMazeId" ON "Series" ("TvMazeId" ASC)`
- `CREATE INDEX "IX_Series_TvRageId" ON "Series" ("TvRageId" ASC)`
- `CREATE UNIQUE INDEX "IX_Series_TvdbId" ON "Series" ("TvdbId" ASC)`

### `SeriesTranslations`

Model: `SeriesTranslation` (`NzbDrone.Core/Tv/SeriesTranslation.cs`).

| Column | SQL type | Null | Default | C# type | Stored as |
|---|---|---|---|---|---|
| `Id` | INTEGER | PK |  | `int` | row id (newtype ID) |
| `SeriesId` | INTEGER | no |  | `int` | int |
| `Title` | TEXT | yes |  | `string` | text |
| `CleanTitle` | TEXT | yes |  | `string` | text |
| `Overview` | TEXT | yes |  | `string` | text |
| `Language` | INTEGER | no |  | `Language` | language id (int) |

Indexes:

- `CREATE INDEX "IX_SeriesTranslations_SeriesId" ON "SeriesTranslations" ("SeriesId" ASC)`

### `SubtitleFiles`

Model: `SubtitleFile` (`NzbDrone.Core/Extras/Subtitles/SubtitleFile.cs`).

| Column | SQL type | Null | Default | C# type | Stored as |
|---|---|---|---|---|---|
| `Id` | INTEGER | PK |  | `int` | row id (newtype ID) |
| `SeriesId` | INTEGER | no |  | `int` | int |
| `SeasonNumber` | INTEGER | no |  | `int?` | int |
| `EpisodeFileId` | INTEGER | no |  | `int?` | int |
| `RelativePath` | TEXT | no |  | `string` | text |
| `Extension` | TEXT | no |  | `string` | text |
| `Added` | DATETIME | yes |  | `DateTime` | UTC text `yyyy-MM-dd HH:mm:ss.fffffffZ` (`DbDateTime`) |
| `LastUpdated` | DATETIME | no |  | `DateTime` | UTC text `yyyy-MM-dd HH:mm:ss.fffffffZ` (`DbDateTime`) |
| `Language` | INTEGER | no |  | `Language` | language id (int) |
| `LanguageTags` | TEXT | yes |  | `List<string>` | JSON array of strings; comma-separated text tolerated (`StringList`) |
| `Title` | TEXT | yes |  | `string` | text |
| `Copy` | INTEGER | no | `0` | `int` | int |

### `Tags`

Model: `Tag` (`NzbDrone.Core/Tags/Tag.cs`).

| Column | SQL type | Null | Default | C# type | Stored as |
|---|---|---|---|---|---|
| `Id` | INTEGER | PK |  | `int` | row id (newtype ID) |
| `Label` | TEXT | no |  | `string` | text |

Indexes:

- `CREATE UNIQUE INDEX "IX_Tags_Label" ON "Tags" ("Label" ASC)`

### `Users`

Model: `User` (`NzbDrone.Core/Authentication/User.cs`).

| Column | SQL type | Null | Default | C# type | Stored as |
|---|---|---|---|---|---|
| `Id` | INTEGER | PK |  | `int` | row id (newtype ID) |
| `Identifier` | TEXT | no |  | `Guid` | lowercase hyphenated GUID text |
| `Username` | TEXT | no |  | `string` | text |
| `Password` | TEXT | no |  | `string` | text |
| `Salt` | TEXT | yes |  | `string` | text |
| `Iterations` | INTEGER | yes |  | `int` | int |

Indexes:

- `CREATE UNIQUE INDEX "IX_Users_Identifier" ON "Users" ("Identifier" ASC)`
- `CREATE UNIQUE INDEX "IX_Users_Username" ON "Users" ("Username" ASC)`

## `logs.db` tables

### `Logs`

Model: `Log` (`NzbDrone.Core/Instrumentation/Log.cs`).

| Column | SQL type | Null | Default | C# type | Stored as |
|---|---|---|---|---|---|
| `Id` | INTEGER | PK |  | `int` | row id (newtype ID) |
| `Message` | TEXT | no |  | `string` | text |
| `Time` | DATETIME | no |  | `DateTime` | UTC text `yyyy-MM-dd HH:mm:ss.fffffffZ` (`DbDateTime`) |
| `Logger` | TEXT | no |  | `string` | text |
| `Exception` | TEXT | yes |  | `string` | text |
| `ExceptionType` | TEXT | yes |  | `string` | text |
| `Level` | TEXT | no |  | `string` | text |

Indexes:

- `CREATE INDEX "IX_Logs_Time" ON "Logs" ("Time" ASC)`

### `UpdateHistory`

Model: `UpdateHistory` (`NzbDrone.Core/Update/History/UpdateHistory.cs`).

| Column | SQL type | Null | Default | C# type | Stored as |
|---|---|---|---|---|---|
| `Id` | INTEGER | PK |  | `int` | row id (newtype ID) |
| `Date` | DATETIME | no |  | `DateTime` | UTC text `yyyy-MM-dd HH:mm:ss.fffffffZ` (`DbDateTime`) |
| `Version` | TEXT | no |  | `Version` | version text, e.g. `4.0.0.1` |
| `EventType` | INTEGER | no |  | `UpdateHistoryEventType` | enum int: Unknown=0, Initiated=1, Installed=2 |

Indexes:

- `CREATE INDEX "IX_UpdateHistory_Date" ON "UpdateHistory" ("Date" ASC)`

## Regenerating the baseline

`tools/emulate.py` (the migration emulator) and `tools/gen_baseline.py`
reproduce the baseline from an upstream checkout:

```sh
M=<upstream>/src/NzbDrone.Core/Datastore/Migration
python3 tools/emulate.py "$M" main /tmp/main.db   # prints anything needing manual review
python3 tools/emulate.py "$M" log  /tmp/log.db
python3 tools/gen_baseline.py "$M" main /tmp/main.db ../../migrations/main/baseline/upstream_v241.sql
python3 tools/gen_baseline.py "$M" log  /tmp/log.db  ../../migrations/log/baseline/upstream_v241.sql
```

`Execute.WithConnection` migrations are listed for review, not executed; the
seed rows they produce are hard-coded in `gen_baseline.py`.

`emulate.py --max-version N` stops after migration N (the schema upstream
leaves at version N); `emulate.py <develop dir> … --start <v4 dir>` replays the
v4 migrations and then the develop migrations v4 lacks, as upstream's runner
does when develop opens a v4 database. `gen_baseline.py` reads the version
list from the emulated database's `VersionInfo`; `--purpose fixture` marks
the output as a test fixture. The upgrade baselines and fixtures are written
by one script, given a develop and a stable (`main`) checkout:

```sh
tools/gen_upgrade_fixtures.sh <upstream develop checkout> <upstream v4 checkout>
```

It writes `migrations/{main,log}/baseline/upstream_v217.sql` (stable v4's
schema; a **test fixture source**, never executed by the app),
`tests/fixtures/upgrade/main/upgraded_from_v217.sql` (develop's result of
upgrading it) and `tests/fixtures/upgrade/main/develop_vNNN.sql` for every
intermediate develop version.
