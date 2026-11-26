-- Upstream Sonarr baseline schema for sonarr.db at upstream migration version 241.
--
-- GENERATED: produced by replaying every upstream FluentMigrator migration
-- (src/NzbDrone.Core/Datastore/Migration/*.cs, MainDbUpgrade path) against SQLite with
-- the semantics of FluentMigrator's SQLite generator and Sonarr's
-- NzbDroneSQLiteProcessor (table rebuilds drop column DEFAULTs).
-- Source: upstream v4 migrations, then the develop migrations v4 lacks, in version order.
-- Do not edit by hand (see crates/sonarr-db/SCHEMA.md, "Regenerating").
--
-- TEST FIXTURE ONLY: the database an upstream build leaves behind at this
-- version. The app never creates it; tests start from it to exercise the
-- upgrade to the current baseline.


CREATE TABLE "VersionInfo" ("Version" INTEGER NOT NULL, "AppliedOn" DATETIME, "Description" TEXT);
CREATE UNIQUE INDEX "UC_Version" ON "VersionInfo" ("Version" ASC);

CREATE TABLE "AutoTagging" ("Id" INTEGER PRIMARY KEY AUTOINCREMENT NOT NULL, "Name" TEXT NOT NULL, "Specifications" TEXT NOT NULL DEFAULT '[]', "RemoveTagsAutomatically" INTEGER NOT NULL DEFAULT 0, "Tags" TEXT NOT NULL DEFAULT '[]');
CREATE UNIQUE INDEX "IX_AutoTagging_Name" ON "AutoTagging" ("Name" ASC);

CREATE TABLE "Blocklist" ("Id" INTEGER PRIMARY KEY AUTOINCREMENT NOT NULL, "SeriesId" INTEGER NOT NULL, "EpisodeIds" TEXT NOT NULL, "SourceTitle" TEXT NOT NULL, "Quality" TEXT NOT NULL, "Date" DATETIME NOT NULL, "PublishedDate" DATETIME, "Size" INTEGER, "Protocol" INTEGER, "Indexer" TEXT, "Message" TEXT, "TorrentInfoHash" TEXT, "Languages" TEXT NOT NULL, "IndexerFlags" INTEGER NOT NULL DEFAULT 0, "ReleaseType" INTEGER NOT NULL DEFAULT 0, "Source" TEXT);
CREATE INDEX "IX_Blacklist_SeriesId" ON "Blocklist" ("SeriesId" ASC);
CREATE INDEX "IX_Blocklist_QualityId" ON "Blocklist" (json_extract("Quality", '$.quality'));

CREATE TABLE "Commands" ("Id" INTEGER PRIMARY KEY AUTOINCREMENT NOT NULL, "Name" TEXT NOT NULL, "Body" TEXT NOT NULL, "Priority" INTEGER NOT NULL, "Status" INTEGER NOT NULL, "QueuedAt" DATETIME NOT NULL, "StartedAt" DATETIME, "EndedAt" DATETIME, "Duration" TEXT, "Exception" TEXT, "Trigger" INTEGER NOT NULL, "Result" INTEGER NOT NULL);

CREATE TABLE "Config" ("Id" INTEGER PRIMARY KEY AUTOINCREMENT NOT NULL, "Key" TEXT NOT NULL, "Value" TEXT NOT NULL);
CREATE UNIQUE INDEX "IX_Config_Key" ON "Config" ("Key" ASC);

CREATE TABLE "CustomFilters" ("Id" INTEGER PRIMARY KEY AUTOINCREMENT NOT NULL, "Type" TEXT NOT NULL, "Label" TEXT NOT NULL, "Filters" TEXT NOT NULL);

CREATE TABLE "CustomFormats" ("Id" INTEGER PRIMARY KEY AUTOINCREMENT NOT NULL, "Name" TEXT NOT NULL, "Specifications" TEXT NOT NULL DEFAULT '[]', "IncludeCustomFormatWhenRenaming" INTEGER NOT NULL DEFAULT 0);
CREATE UNIQUE INDEX "IX_CustomFormats_Name" ON "CustomFormats" ("Name" ASC);

CREATE TABLE "DelayProfiles" ("Id" INTEGER PRIMARY KEY AUTOINCREMENT NOT NULL, "EnableUsenet" INTEGER NOT NULL, "EnableTorrent" INTEGER NOT NULL, "PreferredProtocol" INTEGER NOT NULL, "UsenetDelay" INTEGER NOT NULL, "TorrentDelay" INTEGER NOT NULL, "Order" INTEGER NOT NULL, "Tags" TEXT NOT NULL, "BypassIfHighestQuality" INTEGER NOT NULL DEFAULT 0, "BypassIfAboveCustomFormatScore" INTEGER NOT NULL DEFAULT 0, "MinimumCustomFormatScore" INTEGER);

CREATE TABLE "DownloadClientStatus" ("Id" INTEGER PRIMARY KEY AUTOINCREMENT NOT NULL, "ProviderId" INTEGER NOT NULL, "InitialFailure" DATETIME, "MostRecentFailure" DATETIME, "EscalationLevel" INTEGER NOT NULL, "DisabledTill" DATETIME);
CREATE UNIQUE INDEX "IX_DownloadClientStatus_ProviderId" ON "DownloadClientStatus" ("ProviderId" ASC);

CREATE TABLE "DownloadClients" ("Id" INTEGER PRIMARY KEY AUTOINCREMENT NOT NULL, "Enable" INTEGER NOT NULL, "Name" TEXT NOT NULL, "Implementation" TEXT NOT NULL, "Settings" TEXT NOT NULL, "ConfigContract" TEXT NOT NULL, "Priority" INTEGER NOT NULL DEFAULT 1, "RemoveCompletedDownloads" INTEGER NOT NULL DEFAULT 1, "RemoveFailedDownloads" INTEGER NOT NULL DEFAULT 1, "Tags" TEXT);

CREATE TABLE "DownloadHistory" ("Id" INTEGER PRIMARY KEY AUTOINCREMENT NOT NULL, "EventType" INTEGER NOT NULL, "SeriesId" INTEGER NOT NULL, "DownloadId" TEXT NOT NULL, "SourceTitle" TEXT NOT NULL, "Date" DATETIME NOT NULL, "Protocol" INTEGER, "IndexerId" INTEGER, "DownloadClientId" INTEGER, "Release" TEXT, "Data" TEXT);
CREATE INDEX "IX_DownloadHistory_DownloadId" ON "DownloadHistory" ("DownloadId" ASC);
CREATE INDEX "IX_DownloadHistory_EventType" ON "DownloadHistory" ("EventType" ASC);
CREATE INDEX "IX_DownloadHistory_SeriesId" ON "DownloadHistory" ("SeriesId" ASC);

CREATE TABLE "EpisodeFiles" ("Id" INTEGER PRIMARY KEY AUTOINCREMENT NOT NULL, "SeriesId" INTEGER NOT NULL, "Quality" TEXT NOT NULL, "Size" INTEGER NOT NULL, "DateAdded" DATETIME NOT NULL, "SeasonNumber" INTEGER NOT NULL, "SceneName" TEXT, "ReleaseGroup" TEXT, "MediaInfo" TEXT, "RelativePath" TEXT, "OriginalFilePath" TEXT, "Languages" TEXT NOT NULL, "IndexerFlags" INTEGER NOT NULL DEFAULT 0, "ReleaseType" INTEGER NOT NULL DEFAULT 0, "ReleaseHash" TEXT);
CREATE INDEX "IX_EpisodeFiles_QualityId" ON "EpisodeFiles" (json_extract("Quality", '$.quality'));
CREATE INDEX "IX_EpisodeFiles_SeriesId" ON "EpisodeFiles" ("SeriesId" ASC);

CREATE TABLE "Episodes" ("Id" INTEGER PRIMARY KEY AUTOINCREMENT NOT NULL, "SeriesId" INTEGER NOT NULL, "SeasonNumber" INTEGER NOT NULL, "EpisodeNumber" INTEGER NOT NULL, "Title" TEXT, "Overview" TEXT, "EpisodeFileId" INTEGER, "AbsoluteEpisodeNumber" INTEGER, "SceneAbsoluteEpisodeNumber" INTEGER, "SceneSeasonNumber" INTEGER, "SceneEpisodeNumber" INTEGER, "Monitored" INTEGER, "AirDateUtc" DATETIME, "AirDate" TEXT, "Ratings" TEXT, "Images" TEXT, "UnverifiedSceneNumbering" INTEGER NOT NULL, "LastSearchTime" DATETIME, "AiredAfterSeasonNumber" INTEGER, "AiredBeforeSeasonNumber" INTEGER, "AiredBeforeEpisodeNumber" INTEGER, "TvdbId" INTEGER, "Runtime" INTEGER NOT NULL, "FinaleType" TEXT);
CREATE INDEX "IX_Episodes_EpisodeFileId" ON "Episodes" ("EpisodeFileId" ASC);
CREATE INDEX "IX_Episodes_SeriesId" ON "Episodes" ("SeriesId" ASC);
CREATE INDEX "IX_Episodes_SeriesId_AirDate" ON "Episodes" ("SeriesId" ASC, "AirDate" ASC);
CREATE INDEX "IX_Episodes_SeriesId_SeasonNumber_EpisodeNumber" ON "Episodes" ("SeriesId" ASC, "SeasonNumber" ASC, "EpisodeNumber" ASC);

CREATE TABLE "ExtraFiles" ("Id" INTEGER PRIMARY KEY AUTOINCREMENT NOT NULL, "SeriesId" INTEGER NOT NULL, "SeasonNumber" INTEGER NOT NULL, "EpisodeFileId" INTEGER NOT NULL, "RelativePath" TEXT NOT NULL, "Extension" TEXT NOT NULL, "Added" DATETIME NOT NULL, "LastUpdated" DATETIME NOT NULL);

CREATE TABLE "History" ("Id" INTEGER PRIMARY KEY AUTOINCREMENT NOT NULL, "EpisodeId" INTEGER NOT NULL, "SeriesId" INTEGER NOT NULL, "SourceTitle" TEXT NOT NULL, "Date" DATETIME NOT NULL, "Quality" TEXT NOT NULL, "Data" TEXT NOT NULL, "EventType" INTEGER, "DownloadId" TEXT, "Languages" TEXT NOT NULL);
CREATE INDEX "IX_History_Date" ON "History" ("Date" ASC);
CREATE INDEX "IX_History_DownloadId_Date" ON "History" ("DownloadId" ASC, "Date" DESC);
CREATE INDEX "IX_History_EpisodeId_Date" ON "History" ("EpisodeId" ASC, "Date" DESC);
CREATE INDEX "IX_History_EventType" ON "History" ("EventType" ASC);
CREATE INDEX "IX_History_QualityId" ON "History" (json_extract("Quality", '$.quality'));
CREATE INDEX "IX_History_SeriesId" ON "History" ("SeriesId" ASC);

CREATE TABLE "ImportListExclusions" ("Id" INTEGER PRIMARY KEY AUTOINCREMENT NOT NULL, "TvdbId" INTEGER NOT NULL, "Title" TEXT NOT NULL);
CREATE UNIQUE INDEX "IX_ImportListExclusions_TvdbId" ON "ImportListExclusions" ("TvdbId" ASC);

CREATE TABLE "ImportListItems" ("Id" INTEGER PRIMARY KEY AUTOINCREMENT NOT NULL, "ImportListId" INTEGER NOT NULL, "Title" TEXT NOT NULL, "TvdbId" INTEGER NOT NULL, "Year" INTEGER, "TmdbId" INTEGER, "ImdbId" TEXT, "MalId" INTEGER, "AniListId" INTEGER, "ReleaseDate" DATETIME);

CREATE TABLE "ImportListStatus" ("Id" INTEGER PRIMARY KEY AUTOINCREMENT NOT NULL, "ProviderId" INTEGER NOT NULL, "InitialFailure" DATETIME, "MostRecentFailure" DATETIME, "EscalationLevel" INTEGER NOT NULL, "DisabledTill" DATETIME, "LastInfoSync" DATETIME, "HasRemovedItemSinceLastClean" INTEGER NOT NULL DEFAULT 0);
CREATE UNIQUE INDEX "IX_ImportListStatus_ProviderId" ON "ImportListStatus" ("ProviderId" ASC);

CREATE TABLE "ImportLists" ("Id" INTEGER PRIMARY KEY AUTOINCREMENT NOT NULL, "Name" TEXT NOT NULL, "Implementation" TEXT NOT NULL, "Settings" TEXT, "ConfigContract" TEXT, "EnableAutomaticAdd" INTEGER, "RootFolderPath" TEXT NOT NULL, "ShouldMonitor" INTEGER NOT NULL, "QualityProfileId" INTEGER NOT NULL, "Tags" TEXT, "SeriesType" INTEGER NOT NULL, "SeasonFolder" INTEGER NOT NULL, "SearchForMissingEpisodes" INTEGER NOT NULL, "MonitorNewItems" INTEGER NOT NULL, "Language" INTEGER, "TagExisting" INTEGER NOT NULL DEFAULT 0);
CREATE UNIQUE INDEX "IX_ImportLists_Name" ON "ImportLists" ("Name" ASC);

CREATE TABLE "IndexerStatus" ("Id" INTEGER PRIMARY KEY AUTOINCREMENT NOT NULL, "ProviderId" INTEGER NOT NULL, "InitialFailure" DATETIME, "MostRecentFailure" DATETIME, "EscalationLevel" INTEGER NOT NULL, "DisabledTill" DATETIME, "LastRssSyncReleaseInfo" TEXT);
CREATE UNIQUE INDEX "IX_IndexerStatus_ProviderId" ON "IndexerStatus" ("ProviderId" ASC);

CREATE TABLE "Indexers" ("Id" INTEGER PRIMARY KEY AUTOINCREMENT NOT NULL, "Name" TEXT NOT NULL, "Implementation" TEXT NOT NULL, "Settings" TEXT, "ConfigContract" TEXT, "EnableRss" INTEGER, "EnableAutomaticSearch" INTEGER, "EnableInteractiveSearch" INTEGER NOT NULL, "Priority" INTEGER NOT NULL DEFAULT 25, "Tags" TEXT, "DownloadClientId" INTEGER NOT NULL DEFAULT 0, "SeasonSearchMaximumSingleEpisodeAge" INTEGER NOT NULL DEFAULT 0);
CREATE UNIQUE INDEX "IX_Indexers_Name" ON "Indexers" ("Name" ASC);

CREATE TABLE "Metadata" ("Id" INTEGER PRIMARY KEY AUTOINCREMENT NOT NULL, "Enable" INTEGER NOT NULL, "Name" TEXT NOT NULL, "Implementation" TEXT NOT NULL, "Settings" TEXT NOT NULL, "ConfigContract" TEXT NOT NULL);

CREATE TABLE "MetadataFiles" ("Id" INTEGER PRIMARY KEY AUTOINCREMENT NOT NULL, "SeriesId" INTEGER NOT NULL, "Consumer" TEXT NOT NULL, "Type" INTEGER NOT NULL, "RelativePath" TEXT NOT NULL, "LastUpdated" DATETIME NOT NULL, "SeasonNumber" INTEGER, "EpisodeFileId" INTEGER, "Hash" TEXT, "Added" DATETIME, "Extension" TEXT NOT NULL);

CREATE TABLE "NamingConfig" ("Id" INTEGER PRIMARY KEY AUTOINCREMENT NOT NULL, "MultiEpisodeStyle" INTEGER NOT NULL, "RenameEpisodes" INTEGER, "StandardEpisodeFormat" TEXT, "DailyEpisodeFormat" TEXT, "SeasonFolderFormat" TEXT, "SeriesFolderFormat" TEXT, "AnimeEpisodeFormat" TEXT, "ReplaceIllegalCharacters" INTEGER NOT NULL DEFAULT 1, "SpecialsFolderFormat" TEXT, "ColonReplacementFormat" INTEGER NOT NULL DEFAULT 4, "CustomColonReplacementFormat" TEXT NOT NULL DEFAULT '');

CREATE TABLE "NotificationStatus" ("Id" INTEGER PRIMARY KEY AUTOINCREMENT NOT NULL, "ProviderId" INTEGER NOT NULL, "InitialFailure" DATETIME, "MostRecentFailure" DATETIME, "EscalationLevel" INTEGER NOT NULL, "DisabledTill" DATETIME);
CREATE UNIQUE INDEX "IX_NotificationStatus_ProviderId" ON "NotificationStatus" ("ProviderId" ASC);

CREATE TABLE "Notifications" ("Id" INTEGER PRIMARY KEY AUTOINCREMENT NOT NULL, "Name" TEXT NOT NULL, "OnGrab" INTEGER NOT NULL, "OnDownload" INTEGER NOT NULL, "Settings" TEXT NOT NULL, "Implementation" TEXT NOT NULL, "ConfigContract" TEXT, "OnUpgrade" INTEGER, "Tags" TEXT, "OnRename" INTEGER NOT NULL, "OnHealthIssue" INTEGER NOT NULL DEFAULT 0, "IncludeHealthWarnings" INTEGER NOT NULL DEFAULT 0, "OnSeriesDelete" INTEGER NOT NULL DEFAULT 0, "OnEpisodeFileDelete" INTEGER NOT NULL DEFAULT 0, "OnEpisodeFileDeleteForUpgrade" INTEGER NOT NULL DEFAULT 1, "OnApplicationUpdate" INTEGER NOT NULL DEFAULT 0, "OnManualInteractionRequired" INTEGER NOT NULL DEFAULT 0, "OnSeriesAdd" INTEGER NOT NULL DEFAULT 0, "OnHealthRestored" INTEGER NOT NULL DEFAULT 0, "OnImportComplete" INTEGER NOT NULL DEFAULT 0);

CREATE TABLE "OidcLogouts" ("Id" INTEGER PRIMARY KEY AUTOINCREMENT NOT NULL, "SessionId" TEXT, "Subject" TEXT, "Timestamp" DATETIME NOT NULL);

CREATE TABLE "PendingReleases" ("Id" INTEGER PRIMARY KEY AUTOINCREMENT NOT NULL, "SeriesId" INTEGER NOT NULL, "Title" TEXT NOT NULL, "Added" DATETIME NOT NULL, "ParsedEpisodeInfo" TEXT NOT NULL, "Release" TEXT NOT NULL, "Reason" INTEGER NOT NULL, "AdditionalInfo" TEXT);

CREATE TABLE "QualityDefinitions" ("Id" INTEGER PRIMARY KEY AUTOINCREMENT NOT NULL, "Quality" INTEGER NOT NULL, "Title" TEXT NOT NULL);
CREATE UNIQUE INDEX "IX_QualityDefinitions_Quality" ON "QualityDefinitions" ("Quality" ASC);
CREATE UNIQUE INDEX "IX_QualityDefinitions_Title" ON "QualityDefinitions" ("Title" ASC);

CREATE TABLE "QualityProfileQualityRanks" ("Id" INTEGER PRIMARY KEY AUTOINCREMENT NOT NULL, "ProfileId" INTEGER NOT NULL, "QualityId" INTEGER NOT NULL, "Score" NUMERIC NOT NULL);
CREATE UNIQUE INDEX "IX_QualityProfileQualityRanks_ProfileId_QualityId" ON "QualityProfileQualityRanks" ("ProfileId" ASC, "QualityId" ASC);

CREATE TABLE "QualityProfiles" ("Id" INTEGER PRIMARY KEY AUTOINCREMENT NOT NULL, "Name" TEXT NOT NULL, "Cutoff" INTEGER NOT NULL, "Items" TEXT NOT NULL, "UpgradeAllowed" INTEGER, "FormatItems" TEXT NOT NULL DEFAULT '[]', "MinFormatScore" INTEGER NOT NULL DEFAULT 0, "CutoffFormatScore" INTEGER NOT NULL DEFAULT 0, "MinUpgradeFormatScore" INTEGER NOT NULL DEFAULT 1);
CREATE UNIQUE INDEX "IX_QualityProfiles_Name" ON "QualityProfiles" ("Name" ASC);

CREATE TABLE "ReleaseProfiles" ("Id" INTEGER PRIMARY KEY AUTOINCREMENT NOT NULL, "Required" TEXT, "Ignored" TEXT, "Tags" TEXT NOT NULL, "Enabled" INTEGER NOT NULL, "Name" TEXT, "ExcludedTags" TEXT NOT NULL, "IndexerIds" TEXT NOT NULL, "AirDateRestriction" INTEGER NOT NULL DEFAULT 0, "AirDateGracePeriod" INTEGER NOT NULL DEFAULT 0, "AllowSeasonPackWithoutAllEpisodesAired" INTEGER NOT NULL DEFAULT 0);

CREATE TABLE "RemotePathMappings" ("Id" INTEGER PRIMARY KEY AUTOINCREMENT NOT NULL, "Host" TEXT NOT NULL, "RemotePath" TEXT NOT NULL, "LocalPath" TEXT NOT NULL);

CREATE TABLE "RootFolders" ("Id" INTEGER PRIMARY KEY AUTOINCREMENT NOT NULL, "Path" TEXT NOT NULL);
CREATE UNIQUE INDEX "IX_RootFolders_Path" ON "RootFolders" ("Path" ASC);

CREATE TABLE "SceneMappings" ("Id" INTEGER PRIMARY KEY AUTOINCREMENT NOT NULL, "TvdbId" INTEGER NOT NULL, "SeasonNumber" INTEGER, "SearchTerm" TEXT NOT NULL, "ParseTerm" TEXT NOT NULL, "Title" TEXT, "Type" TEXT, "SceneSeasonNumber" INTEGER, "FilterRegex" TEXT, "SceneOrigin" TEXT, "SearchMode" INTEGER, "Comment" TEXT, "MappingId" TEXT);

CREATE TABLE "ScheduledTasks" ("Id" INTEGER PRIMARY KEY AUTOINCREMENT NOT NULL, "TypeName" TEXT NOT NULL, "Interval" INTEGER NOT NULL, "LastExecution" DATETIME NOT NULL, "LastStartTime" DATETIME);
CREATE UNIQUE INDEX "IX_ScheduledTasks_TypeName" ON "ScheduledTasks" ("TypeName" ASC);

CREATE TABLE "Series" ("Id" INTEGER PRIMARY KEY AUTOINCREMENT NOT NULL, "TvdbId" INTEGER NOT NULL, "TvRageId" INTEGER NOT NULL, "ImdbId" TEXT, "Title" TEXT NOT NULL, "TitleSlug" TEXT, "CleanTitle" TEXT NOT NULL, "Status" INTEGER NOT NULL, "Overview" TEXT, "AirTime" TEXT, "Images" TEXT NOT NULL, "Path" TEXT NOT NULL, "Monitored" INTEGER NOT NULL, "SeasonFolder" INTEGER NOT NULL, "LastInfoSync" DATETIME, "LastDiskSync" DATETIME, "Runtime" INTEGER NOT NULL, "SeriesType" INTEGER NOT NULL, "Network" TEXT, "UseSceneNumbering" INTEGER NOT NULL, "FirstAired" DATETIME, "NextAiring" DATETIME, "Year" INTEGER, "Seasons" TEXT, "Actors" TEXT, "Ratings" TEXT, "Genres" TEXT, "Certification" TEXT, "SortTitle" TEXT, "QualityProfileId" INTEGER, "Tags" TEXT, "Added" DATETIME, "AddOptions" TEXT, "TvMazeId" INTEGER NOT NULL, "OriginalLanguage" INTEGER NOT NULL, "LastAired" DATETIME, "MonitorNewItems" INTEGER NOT NULL DEFAULT 0, "TmdbId" INTEGER NOT NULL DEFAULT 0, "MalIds" TEXT NOT NULL DEFAULT '[]', "AniListIds" TEXT NOT NULL DEFAULT '[]', "Language" INTEGER DEFAULT 1, "OriginalTitle" TEXT, "CleanOriginalTitle" TEXT, "SeasonType" TEXT DEFAULT 'official', "SeasonTypes" TEXT DEFAULT '[]', "OriginalCountry" TEXT, "PendingPath" TEXT);
CREATE INDEX "IX_Series_CleanOriginalTitle" ON "Series" ("CleanOriginalTitle" ASC);
CREATE INDEX "IX_Series_CleanTitle" ON "Series" ("CleanTitle" ASC);
CREATE INDEX "IX_Series_Path" ON "Series" ("Path" ASC);
CREATE INDEX "IX_Series_TitleSlug" ON "Series" ("TitleSlug" ASC);
CREATE INDEX "IX_Series_TmdbId" ON "Series" ("TmdbId" ASC);
CREATE INDEX "IX_Series_TvMazeId" ON "Series" ("TvMazeId" ASC);
CREATE INDEX "IX_Series_TvRageId" ON "Series" ("TvRageId" ASC);
CREATE UNIQUE INDEX "IX_Series_TvdbId" ON "Series" ("TvdbId" ASC);

CREATE TABLE "SeriesTranslations" ("Id" INTEGER PRIMARY KEY AUTOINCREMENT NOT NULL, "SeriesId" INTEGER NOT NULL, "Title" TEXT, "CleanTitle" TEXT, "Overview" TEXT, "Language" INTEGER NOT NULL);
CREATE INDEX "IX_SeriesTranslations_SeriesId" ON "SeriesTranslations" ("SeriesId" ASC);

CREATE TABLE "SubtitleFiles" ("Id" INTEGER PRIMARY KEY AUTOINCREMENT NOT NULL, "SeriesId" INTEGER NOT NULL, "SeasonNumber" INTEGER NOT NULL, "EpisodeFileId" INTEGER NOT NULL, "RelativePath" TEXT NOT NULL, "Extension" TEXT NOT NULL, "Added" DATETIME, "LastUpdated" DATETIME NOT NULL, "Language" INTEGER NOT NULL, "LanguageTags" TEXT, "Title" TEXT, "Copy" INTEGER NOT NULL DEFAULT 0);

CREATE TABLE "Tags" ("Id" INTEGER PRIMARY KEY AUTOINCREMENT NOT NULL, "Label" TEXT NOT NULL);
CREATE UNIQUE INDEX "IX_Tags_Label" ON "Tags" ("Label" ASC);

CREATE TABLE "Users" ("Id" INTEGER PRIMARY KEY AUTOINCREMENT NOT NULL, "Identifier" TEXT NOT NULL, "Username" TEXT NOT NULL, "Password" TEXT NOT NULL, "Salt" TEXT, "Iterations" INTEGER);
CREATE UNIQUE INDEX "IX_Users_Identifier" ON "Users" ("Identifier" ASC);
CREATE UNIQUE INDEX "IX_Users_Username" ON "Users" ("Username" ASC);

-- Seed rows inserted by upstream *migrations* on a fresh database (not by app startup):
-- migration 51 (download_client_import): completed download handling on for new installs.
INSERT INTO "Config" ("Key", "Value") VALUES ('enablecompleteddownloadhandling', 'True');
-- migration 70 (delay_profile) inserts the default delay profile; 156 sets BypassIfHighestQuality on all rows.
INSERT INTO "DelayProfiles" ("EnableUsenet", "EnableTorrent", "PreferredProtocol", "UsenetDelay", "TorrentDelay", "Order", "Tags", "BypassIfHighestQuality", "BypassIfAboveCustomFormatScore", "MinimumCustomFormatScore") VALUES (1, 1, 1, 0, 0, 2147483647, '[]', 1, 0, NULL);

-- FluentMigrator bookkeeping: one row per applied upstream migration (Description is the C# class name).
INSERT INTO "VersionInfo" ("Version", "AppliedOn", "Description") VALUES
(1, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'InitialSetup'),
(2, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'remove_tvrage_imdb_unique_constraint'),
(3, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'remove_renamed_scene_mapping_columns'),
(4, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'updated_history'),
(5, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'added_eventtype_to_history'),
(6, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_index_to_log_time'),
(7, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_renameEpisodes_to_naming'),
(8, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'remove_backlog'),
(9, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'fix_rename_episodes'),
(10, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_monitored'),
(11, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'remove_ignored'),
(12, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'remove_custom_start_date'),
(13, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_air_date_utc'),
(14, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'drop_air_date'),
(15, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_air_date_as_string'),
(16, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'updated_imported_history_item'),
(17, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'reset_scene_names'),
(18, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'remove_duplicates'),
(19, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'restore_unique_constraints'),
(20, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_year_and_seasons_to_series'),
(21, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'drop_seasons_table'),
(22, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'move_indexer_to_generic_provider'),
(23, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_config_contract_to_indexers'),
(24, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'drop_tvdb_episodeid'),
(25, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'move_notification_to_generic_provider'),
(26, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_config_contract_to_notifications'),
(27, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'fix_omgwtfnzbs'),
(28, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_blacklist_table'),
(29, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_formats_to_naming_config'),
(30, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_season_folder_format_to_naming_config'),
(31, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'delete_old_naming_config_columns'),
(32, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'set_default_release_group'),
(33, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_api_key_to_pushover'),
(34, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'remove_series_contraints'),
(35, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_series_folder_format_to_naming_config'),
(36, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'update_with_quality_converters'),
(37, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_configurable_qualities'),
(38, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_on_upgrade_to_notifications'),
(39, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_metadata_tables'),
(40, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_metadata_to_episodes_and_series'),
(41, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'fix_xbmc_season_images_metadata'),
(42, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_download_clients_table'),
(43, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'convert_config_to_download_clients'),
(44, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'fix_xbmc_episode_metadata'),
(45, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_indexes'),
(46, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'fix_nzb_su_url'),
(47, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_temporary_blacklist_columns'),
(48, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_title_to_scenemappings'),
(49, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'fix_dognzb_url'),
(50, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_hash_to_metadata_files'),
(51, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'download_client_import'),
(52, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_columns_for_anime'),
(53, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_series_sorttitle'),
(54, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'rename_profiles'),
(55, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'drop_old_profile_columns'),
(56, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_mediainfo_to_episodefile'),
(57, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'convert_episode_file_path_to_relative'),
(58, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'drop_episode_file_path'),
(59, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_enable_options_to_indexers'),
(60, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'remove_enable_from_indexers'),
(61, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'clear_bad_scene_names'),
(62, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'convert_quality_models'),
(63, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_remotepathmappings'),
(64, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'remove_method_from_logs'),
(65, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'make_scene_numbering_nullable'),
(66, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_tags'),
(67, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_added_to_series'),
(68, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_release_restrictions'),
(69, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'quality_proper'),
(70, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'delay_profile'),
(71, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'unknown_quality_in_profile'),
(72, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'history_downloadId'),
(73, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'clear_ratings'),
(74, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'disable_eztv'),
(75, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'force_lib_update'),
(76, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_users_table'),
(77, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_add_options_to_series'),
(78, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_commands_table'),
(79, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'dedupe_tags'),
(81, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'move_dot_prefix_to_transmission_category'),
(82, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_fanzub_settings'),
(83, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'additonal_blacklist_columns'),
(84, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'update_quality_minmax_size'),
(85, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'expand_transmission_urlbase'),
(86, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'pushbullet_device_ids'),
(87, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'remove_eztv'),
(88, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'pushbullet_devices_channels_list'),
(89, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_on_rename_to_notifcations'),
(90, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'update_kickass_url'),
(91, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'added_indexerstatus'),
(92, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_unverifiedscenenumbering'),
(93, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'naming_config_replace_illegal_characters'),
(94, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_tvmazeid'),
(95, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_additional_episodes_index'),
(96, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'disable_kickass'),
(97, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_reason_to_pending_releases'),
(98, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'remove_titans_of_tv'),
(99, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'extra_and_subtitle_files'),
(100, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_scene_season_number'),
(101, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_ultrahd_quality_in_profiles'),
(102, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_language_to_episodeFiles_history_and_blacklist'),
(103, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'fix_metadata_file_extensions'),
(104, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'remove_kickass'),
(105, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'rename_torrent_downloadstation'),
(106, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'update_btn_url'),
(107, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'remove_wombles'),
(108, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'fix_extra_file_extension'),
(109, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'import_extra_files'),
(110, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'fix_extra_files_config'),
(111, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'create_language_profiles'),
(112, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'added_regex_to_scenemapping'),
(113, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'consolidate_indexer_baseurl'),
(114, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'rename_indexer_status_id'),
(115, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_downloadclient_status'),
(116, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'disable_nyaa'),
(117, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_webrip_and_br480_qualites_in_profile'),
(118, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_history_eventType_index'),
(119, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'separate_automatic_and_interactive_searches'),
(120, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'update_series_episodes_history_indexes'),
(121, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'update_animetosho_url'),
(122, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_remux_qualities_in_profile'),
(123, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_history_seriesId_index'),
(124, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'remove_media_browser_metadata'),
(125, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'remove_notify_my_android_and_pushalot_notifications'),
(126, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_custom_filters'),
(127, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'rename_restrictions_to_release_profiles'),
(128, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'rename_quality_profiles_add_upgrade_allowed'),
(129, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_relative_original_path_to_episode_file'),
(130, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'episode_last_searched_time'),
(131, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'download_propers_config'),
(132, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_download_client_priority'),
(134, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_specials_folder_format'),
(135, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'health_issue_notification'),
(136, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_indexer_and_enabled_to_release_profiles'),
(137, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_airedbefore_to_episodes'),
(138, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'remove_bitmetv'),
(139, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_download_history'),
(140, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'remove_chown_and_folderchmod_config_v2'),
(141, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_update_history'),
(142, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'import_lists'),
(143, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_priority_to_indexers'),
(144, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'import_lists_series_type_and_season_folder'),
(145, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'remove_growl'),
(146, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'cleanup_duplicates_updatehistory'),
(147, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'swap_filechmod_for_folderchmod'),
(148, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'mediainfo_channels'),
(149, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_on_delete_to_notifications'),
(150, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_scene_mapping_origin'),
(151, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'remove_custom_filter_type'),
(152, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'update_btn_url_to_https'),
(153, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_on_episodefiledelete_for_upgrade'),
(154, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_name_release_profile'),
(155, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_arabic_and_hindi_languages'),
(156, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_bypass_to_delay_profile'),
(157, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'email_multiple_addresses'),
(158, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'cdh_per_downloadclient'),
(159, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_indexer_tags'),
(160, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'rename_blacklist_to_blocklist'),
(161, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'remove_plex_hometheatre'),
(162, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'release_profile_to_array'),
(163, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'mediainfo_to_ffmpeg'),
(164, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'download_client_per_indexer'),
(165, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_on_update_to_notifications'),
(166, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'update_series_sort_title'),
(167, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_tvdbid_to_episode'),
(168, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_additional_info_to_pending_releases'),
(169, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_malayalam_and_ukrainian_languages'),
(170, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_language_tags_to_subtitle_files'),
(171, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_custom_formats'),
(172, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_SeasonSearchMaximumSingleEpisodeAge_to_indexers'),
(173, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'remove_omg'),
(174, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_salt_to_users'),
(175, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'language_profiles_to_custom_formats'),
(176, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'original_language'),
(177, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_on_manual_interaction_required_to_notifications'),
(178, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'list_sync_time'),
(179, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_auto_tagging'),
(180, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'task_duration'),
(181, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'quality_definition_preferred_size'),
(182, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_custom_format_score_bypass_to_delay_profile'),
(183, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'update_images_remote_url'),
(184, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'remove_invalid_roksbox_metadata_images'),
(185, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_episode_runtime'),
(186, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_result_to_commands'),
(187, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_on_series_add_to_notifications'),
(188, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'postgres_update_timestamp_columns_to_with_timezone'),
(189, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_colon_replacement_to_naming_config'),
(190, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'health_restored_notification'),
(191, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_download_client_tags'),
(192, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'import_exclusion_type'),
(193, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_import_list_items'),
(194, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_notification_status'),
(195, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'parse_language_tags_from_existing_subtitle_files'),
(196, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_finale_type'),
(197, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'list_add_missing_search'),
(198, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'parse_title_from_existing_subtitle_files'),
(199, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'series_last_aired'),
(200, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'AddNewItemMonitorType'),
(201, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'email_encryption'),
(202, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_indexer_flags'),
(203, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'release_type'),
(204, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_add_release_hash'),
(205, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'rename_season_pack_spec'),
(206, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_tmdbid'),
(207, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_size_to_quality_profiles'),
(208, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'metadata_translations'),
(209, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_on_import_complete_to_notifications'),
(210, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_monitored_seasons_filter'),
(211, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_custom_colon_replacement_to_naming_config'),
(212, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_minium_upgrade_format_score_to_quality_profiles'),
(214, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_blurary576p_quality_in_profiles'),
(215, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_blurary576p_quality_in_profiles_with_grouped_blurary480p'),
(217, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_mal_and_anilist_ids'),
(218, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'telegram_link_preview'),
(219, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'nzb_su_url_to_nzb_life'),
(220, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'enable_season_pack_seeding_goal'),
(221, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_exclusion_tags_to_release_profiles'),
(223, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_source_to_blocklist'),
(224, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'release_profile_indexer_ids'),
(225, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'mediainfo_multiple_streams'),
(226, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_air_date_filtering_to_release_profiles'),
(227, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'original_country'),
(230, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_mapping_id_to_scene_mappings'),
(231, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_tag_existing_to_importlists'),
(232, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_season_pack_air_date_to_release_profiles'),
(233, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'quality_profile_quality_ranks'),
(234, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_pending_path_to_series'),
(236, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'import_list_tag_existing_type'),
(237, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'pending_releases_season_numbers'),
(240, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'series_title_slug_not_unique'),
(241, strftime('%Y-%m-%dT%H:%M:%S', 'now'), 'add_oidc_logouts');
