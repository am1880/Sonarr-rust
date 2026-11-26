//! `Configuration/ConfigService.cs`: the typed settings stored in the
//! `Config` key/value table.
//!
//! [`ConfigService::load`] returns a [`Config`] snapshot with every setting
//! (upstream defaults for missing or blank rows, as `GetValue` does);
//! [`ConfigService::save`] writes back only the settings that changed, in
//! upstream's value encoding (booleans `True`/`False`, invariant numbers,
//! enums as lower-cased names), which is upstream's `SaveConfigDictionary`.

use std::collections::BTreeMap;

use sonarr_db::repositories::profiles::ConfigRepository;

use super::SettingsResult;
use crate::app::{AppContext, ResourceAction, ResourceEvent};
use crate::decision::{DecisionConfig, ProperDownloadTypes, SeasonPackUpgradeType};

/// An enum setting: its upstream member names and integer values.
#[derive(Debug, Clone, Copy)]
pub struct EnumSetting {
    pub members: &'static [(&'static str, i32)],
}

impl EnumSetting {
    /// `Enum.Parse(type, text, ignoreCase: true)`: a member name or a number.
    pub fn parse(&self, text: &str) -> Option<i32> {
        let text = text.trim();
        if let Some((_, v)) = self
            .members
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(text))
        {
            return Some(*v);
        }
        text.parse::<i32>().ok()
    }

    /// `SetValue(key, Enum)`: the member name lower-cased (the number when
    /// the value is not a member, as .NET's `ToString` does).
    pub fn encode(&self, value: i32) -> String {
        self.members
            .iter()
            .find(|(_, v)| *v == value)
            .map_or_else(|| value.to_string(), |(n, _)| n.to_lowercase())
    }

    /// Whether `value` is a declared member.
    pub fn contains(&self, value: i32) -> bool {
        self.members.iter().any(|(_, v)| *v == value)
    }
}

/// `ProperDownloadTypes`.
pub const PROPER_DOWNLOAD_TYPES: EnumSetting = EnumSetting {
    members: &[
        ("PreferAndUpgrade", 0),
        ("DoNotUpgrade", 1),
        ("DoNotPrefer", 2),
    ],
};
/// `FileDateType`.
pub const FILE_DATE_TYPES: EnumSetting = EnumSetting {
    members: &[("None", 0), ("LocalAirDate", 1), ("UtcAirDate", 2)],
};
/// `RescanAfterRefreshType`.
pub const RESCAN_AFTER_REFRESH_TYPES: EnumSetting = EnumSetting {
    members: &[("Always", 0), ("AfterManual", 1), ("Never", 2)],
};
/// `EpisodeTitleRequiredType`.
pub const EPISODE_TITLE_REQUIRED_TYPES: EnumSetting = EnumSetting {
    members: &[("Always", 0), ("BulkSeasonReleases", 1), ("Never", 2)],
};
/// `SeasonPackUpgradeType`.
pub const SEASON_PACK_UPGRADE_TYPES: EnumSetting = EnumSetting {
    members: &[("All", 0), ("Threshold", 1), ("Any", 2)],
};
/// `ListSyncLevelType`.
pub const LIST_SYNC_LEVEL_TYPES: EnumSetting = EnumSetting {
    members: &[
        ("Disabled", 0),
        ("LogOnly", 1),
        ("KeepAndUnmonitor", 2),
        ("KeepAndTag", 3),
    ],
};
/// `ProxyType`.
pub const PROXY_TYPES: EnumSetting = EnumSetting {
    members: &[("Http", 0), ("Socks4", 1), ("Socks5", 2)],
};
/// `CertificateValidationType`.
pub const CERTIFICATE_VALIDATION_TYPES: EnumSetting = EnumSetting {
    members: &[
        ("Enabled", 0),
        ("DisabledForLocalAddresses", 1),
        ("Disabled", 2),
    ],
};

/// `ListSyncLevelType.KeepAndTag`.
pub const LIST_SYNC_KEEP_AND_TAG: i32 = 3;

/// Every `IConfigService` setting. [`Default`] is upstream's defaults.
/// Enum settings hold upstream's integer value (see the `*_TYPES` tables).
#[derive(Debug, Clone, PartialEq)]
pub struct Config {
    // Media management
    pub auto_unmonitor_previously_downloaded_episodes: bool,
    pub recycle_bin: String,
    pub recycle_bin_cleanup_days: i32,
    pub download_propers_and_repacks: i32,
    pub create_empty_series_folders: bool,
    pub delete_empty_folders: bool,
    pub file_date: i32,
    pub rescan_after_refresh: i32,
    pub set_permissions_linux: bool,
    pub chmod_folder: String,
    pub chown_group: String,
    pub episode_title_required: i32,
    pub skip_free_space_check_when_grabbing: bool,
    pub skip_free_space_check_when_importing: bool,
    pub minimum_free_space_when_importing: i32,
    pub copy_using_hardlinks: bool,
    pub use_script_import: bool,
    pub script_import_path: String,
    pub import_extra_files: bool,
    pub extra_file_extensions: String,
    pub enable_media_info: bool,
    pub user_rejected_extensions: String,
    pub season_pack_upgrade: i32,
    pub season_pack_upgrade_threshold: f64,
    // Indexers
    pub minimum_age: i32,
    pub retention: i32,
    pub maximum_size: i32,
    pub rss_sync_interval: i32,
    // Download clients
    pub download_client_working_folders: String,
    pub enable_completed_download_handling: bool,
    pub auto_redownload_failed: bool,
    pub auto_redownload_failed_from_interactive_search: bool,
    pub download_client_history_limit: i32,
    // Import lists
    pub list_sync_level: i32,
    pub list_sync_tag: i32,
    // UI
    pub first_day_of_week: i32,
    pub calendar_week_column_header: String,
    pub short_date_format: String,
    pub long_date_format: String,
    pub time_format: String,
    pub time_zone: String,
    pub show_relative_dates: bool,
    pub enable_color_impaired_mode: bool,
    pub header_color: String,
    pub ui_language: i32,
    pub preferred_metadata_language: i32,
    pub cleanup_metadata_images: bool,
    // Host (stored in the database, edited through `config/host`)
    pub proxy_enabled: bool,
    pub proxy_type: i32,
    pub proxy_hostname: String,
    pub proxy_port: i32,
    pub proxy_username: String,
    pub proxy_password: String,
    pub proxy_bypass_filter: String,
    pub proxy_bypass_local_addresses: bool,
    pub backup_folder: String,
    pub backup_interval: i32,
    pub backup_retention: i32,
    pub certificate_validation: i32,
    pub application_url: String,
    pub trust_cgnat_ip_addresses: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self::from_values(&BTreeMap::new())
    }
}

/// Upstream's `Convert.ToBoolean` of a stored value; unparsable values
/// fall back to the default instead of throwing.
fn read_bool(values: &BTreeMap<String, String>, key: &str, default: bool) -> bool {
    match lookup(values, key) {
        Some(v) if v.trim().eq_ignore_ascii_case("true") => true,
        Some(v) if v.trim().eq_ignore_ascii_case("false") => false,
        _ => default,
    }
}

fn read_int(values: &BTreeMap<String, String>, key: &str, default: i32) -> i32 {
    lookup(values, key)
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(default)
}

fn read_double(values: &BTreeMap<String, String>, key: &str, default: f64) -> f64 {
    lookup(values, key)
        .and_then(|v| v.trim().parse::<f64>().ok())
        .filter(|v| v.is_finite())
        .unwrap_or(default)
}

fn read_string(values: &BTreeMap<String, String>, key: &str, default: &str) -> String {
    lookup(values, key).unwrap_or(default).to_owned()
}

fn read_enum(
    values: &BTreeMap<String, String>,
    key: &str,
    setting: EnumSetting,
    default: i32,
) -> i32 {
    lookup(values, key)
        .and_then(|v| setting.parse(v))
        .unwrap_or(default)
}

/// `GetValue`: blank stored values count as missing.
fn lookup<'a>(values: &'a BTreeMap<String, String>, key: &str) -> Option<&'a str> {
    values
        .get(&key.to_lowercase())
        .map(String::as_str)
        .filter(|v| !v.is_empty())
}

fn bool_text(v: bool) -> String {
    if v { "True" } else { "False" }.to_owned()
}

impl Config {
    /// Builds the snapshot from the stored `key -> value` map (keys lower-case).
    pub fn from_values(v: &BTreeMap<String, String>) -> Self {
        Self {
            auto_unmonitor_previously_downloaded_episodes: read_bool(
                v,
                "AutoUnmonitorPreviouslyDownloadedEpisodes",
                false,
            ),
            recycle_bin: read_string(v, "RecycleBin", ""),
            recycle_bin_cleanup_days: read_int(v, "RecycleBinCleanupDays", 7),
            download_propers_and_repacks: read_enum(
                v,
                "DownloadPropersAndRepacks",
                PROPER_DOWNLOAD_TYPES,
                0,
            ),
            create_empty_series_folders: read_bool(v, "CreateEmptySeriesFolders", false),
            delete_empty_folders: read_bool(v, "DeleteEmptyFolders", false),
            file_date: read_enum(v, "FileDate", FILE_DATE_TYPES, 0),
            rescan_after_refresh: read_enum(v, "RescanAfterRefresh", RESCAN_AFTER_REFRESH_TYPES, 0),
            set_permissions_linux: read_bool(v, "SetPermissionsLinux", false),
            chmod_folder: read_string(v, "ChmodFolder", "755"),
            chown_group: read_string(v, "ChownGroup", ""),
            episode_title_required: read_enum(
                v,
                "EpisodeTitleRequired",
                EPISODE_TITLE_REQUIRED_TYPES,
                0,
            ),
            skip_free_space_check_when_grabbing: read_bool(
                v,
                "SkipFreeSpaceCheckWhenGrabbing",
                false,
            ),
            skip_free_space_check_when_importing: read_bool(
                v,
                "SkipFreeSpaceCheckWhenImporting",
                false,
            ),
            minimum_free_space_when_importing: read_int(v, "MinimumFreeSpaceWhenImporting", 100),
            copy_using_hardlinks: read_bool(v, "CopyUsingHardlinks", true),
            use_script_import: read_bool(v, "UseScriptImport", false),
            script_import_path: read_string(v, "ScriptImportPath", ""),
            import_extra_files: read_bool(v, "ImportExtraFiles", false),
            extra_file_extensions: read_string(v, "ExtraFileExtensions", "srt"),
            enable_media_info: read_bool(v, "EnableMediaInfo", true),
            user_rejected_extensions: read_string(v, "UserRejectedExtensions", ""),
            season_pack_upgrade: read_enum(v, "SeasonPackUpgrade", SEASON_PACK_UPGRADE_TYPES, 0),
            season_pack_upgrade_threshold: read_double(v, "SeasonPackUpgradeThreshold", 100.0),
            minimum_age: read_int(v, "MinimumAge", 0),
            retention: read_int(v, "Retention", 0),
            maximum_size: read_int(v, "MaximumSize", 0),
            rss_sync_interval: read_int(v, "RssSyncInterval", 15),
            download_client_working_folders: read_string(
                v,
                "DownloadClientWorkingFolders",
                "_UNPACK_|_FAILED_",
            ),
            enable_completed_download_handling: read_bool(
                v,
                "EnableCompletedDownloadHandling",
                true,
            ),
            auto_redownload_failed: read_bool(v, "AutoRedownloadFailed", true),
            auto_redownload_failed_from_interactive_search: read_bool(
                v,
                "AutoRedownloadFailedFromInteractiveSearch",
                true,
            ),
            download_client_history_limit: read_int(v, "DownloadClientHistoryLimit", 60),
            list_sync_level: read_enum(v, "ListSyncLevel", LIST_SYNC_LEVEL_TYPES, 0),
            list_sync_tag: read_int(v, "ListSyncTag", 0),
            // `CultureInfo.CurrentCulture` is the invariant culture in the
            // container images: Sunday.
            first_day_of_week: read_int(v, "FirstDayOfWeek", 0),
            calendar_week_column_header: read_string(v, "CalendarWeekColumnHeader", "ddd M/D"),
            short_date_format: read_string(v, "ShortDateFormat", "MMM D YYYY"),
            long_date_format: read_string(v, "LongDateFormat", "dddd, MMMM D YYYY"),
            time_format: read_string(v, "TimeFormat", "h(:mm)a"),
            time_zone: read_string(v, "TimeZone", ""),
            show_relative_dates: read_bool(v, "ShowRelativeDates", true),
            enable_color_impaired_mode: read_bool(v, "EnableColorImpairedMode", false),
            header_color: read_string(v, "HeaderColor", "fullColor"),
            ui_language: read_int(v, "UILanguage", 1),
            preferred_metadata_language: read_int(v, "PreferredMetadataLanguage", 1),
            cleanup_metadata_images: read_bool(v, "CleanupMetadataImages", true),
            proxy_enabled: read_bool(v, "ProxyEnabled", false),
            proxy_type: read_enum(v, "ProxyType", PROXY_TYPES, 0),
            proxy_hostname: read_string(v, "ProxyHostname", ""),
            proxy_port: read_int(v, "ProxyPort", 8080),
            proxy_username: read_string(v, "ProxyUsername", ""),
            proxy_password: read_string(v, "ProxyPassword", ""),
            proxy_bypass_filter: read_string(v, "ProxyBypassFilter", ""),
            proxy_bypass_local_addresses: read_bool(v, "ProxyBypassLocalAddresses", true),
            backup_folder: read_string(v, "BackupFolder", "Backups"),
            backup_interval: read_int(v, "BackupInterval", 7),
            backup_retention: read_int(v, "BackupRetention", 28),
            certificate_validation: read_enum(
                v,
                "CertificateValidation",
                CERTIFICATE_VALIDATION_TYPES,
                0,
            ),
            application_url: read_string(v, "ApplicationUrl", ""),
            trust_cgnat_ip_addresses: read_bool(v, "TrustCgnatIpAddresses", false),
        }
    }

    /// Every setting as `(upstream key, stored text)`, in upstream's value
    /// encoding.
    pub fn to_entries(&self) -> Vec<(&'static str, String)> {
        vec![
            (
                "AutoUnmonitorPreviouslyDownloadedEpisodes",
                bool_text(self.auto_unmonitor_previously_downloaded_episodes),
            ),
            ("RecycleBin", self.recycle_bin.clone()),
            (
                "RecycleBinCleanupDays",
                self.recycle_bin_cleanup_days.to_string(),
            ),
            (
                "DownloadPropersAndRepacks",
                PROPER_DOWNLOAD_TYPES.encode(self.download_propers_and_repacks),
            ),
            (
                "CreateEmptySeriesFolders",
                bool_text(self.create_empty_series_folders),
            ),
            ("DeleteEmptyFolders", bool_text(self.delete_empty_folders)),
            ("FileDate", FILE_DATE_TYPES.encode(self.file_date)),
            (
                "RescanAfterRefresh",
                RESCAN_AFTER_REFRESH_TYPES.encode(self.rescan_after_refresh),
            ),
            ("SetPermissionsLinux", bool_text(self.set_permissions_linux)),
            ("ChmodFolder", self.chmod_folder.clone()),
            ("ChownGroup", self.chown_group.clone()),
            (
                "EpisodeTitleRequired",
                EPISODE_TITLE_REQUIRED_TYPES.encode(self.episode_title_required),
            ),
            (
                "SkipFreeSpaceCheckWhenGrabbing",
                bool_text(self.skip_free_space_check_when_grabbing),
            ),
            (
                "SkipFreeSpaceCheckWhenImporting",
                bool_text(self.skip_free_space_check_when_importing),
            ),
            (
                "MinimumFreeSpaceWhenImporting",
                self.minimum_free_space_when_importing.to_string(),
            ),
            ("CopyUsingHardlinks", bool_text(self.copy_using_hardlinks)),
            ("UseScriptImport", bool_text(self.use_script_import)),
            ("ScriptImportPath", self.script_import_path.clone()),
            ("ImportExtraFiles", bool_text(self.import_extra_files)),
            ("ExtraFileExtensions", self.extra_file_extensions.clone()),
            ("EnableMediaInfo", bool_text(self.enable_media_info)),
            (
                "UserRejectedExtensions",
                self.user_rejected_extensions.clone(),
            ),
            (
                "SeasonPackUpgrade",
                SEASON_PACK_UPGRADE_TYPES.encode(self.season_pack_upgrade),
            ),
            (
                "SeasonPackUpgradeThreshold",
                self.season_pack_upgrade_threshold.to_string(),
            ),
            ("MinimumAge", self.minimum_age.to_string()),
            ("Retention", self.retention.to_string()),
            ("MaximumSize", self.maximum_size.to_string()),
            ("RssSyncInterval", self.rss_sync_interval.to_string()),
            (
                "DownloadClientWorkingFolders",
                self.download_client_working_folders.clone(),
            ),
            (
                "EnableCompletedDownloadHandling",
                bool_text(self.enable_completed_download_handling),
            ),
            (
                "AutoRedownloadFailed",
                bool_text(self.auto_redownload_failed),
            ),
            (
                "AutoRedownloadFailedFromInteractiveSearch",
                bool_text(self.auto_redownload_failed_from_interactive_search),
            ),
            (
                "DownloadClientHistoryLimit",
                self.download_client_history_limit.to_string(),
            ),
            (
                "ListSyncLevel",
                LIST_SYNC_LEVEL_TYPES.encode(self.list_sync_level),
            ),
            ("ListSyncTag", self.list_sync_tag.to_string()),
            ("FirstDayOfWeek", self.first_day_of_week.to_string()),
            (
                "CalendarWeekColumnHeader",
                self.calendar_week_column_header.clone(),
            ),
            ("ShortDateFormat", self.short_date_format.clone()),
            ("LongDateFormat", self.long_date_format.clone()),
            ("TimeFormat", self.time_format.clone()),
            ("TimeZone", self.time_zone.clone()),
            ("ShowRelativeDates", bool_text(self.show_relative_dates)),
            (
                "EnableColorImpairedMode",
                bool_text(self.enable_color_impaired_mode),
            ),
            ("HeaderColor", self.header_color.clone()),
            ("UILanguage", self.ui_language.to_string()),
            (
                "PreferredMetadataLanguage",
                self.preferred_metadata_language.to_string(),
            ),
            (
                "CleanupMetadataImages",
                bool_text(self.cleanup_metadata_images),
            ),
            ("ProxyEnabled", bool_text(self.proxy_enabled)),
            ("ProxyType", PROXY_TYPES.encode(self.proxy_type)),
            ("ProxyHostname", self.proxy_hostname.clone()),
            ("ProxyPort", self.proxy_port.to_string()),
            ("ProxyUsername", self.proxy_username.clone()),
            ("ProxyPassword", self.proxy_password.clone()),
            ("ProxyBypassFilter", self.proxy_bypass_filter.clone()),
            (
                "ProxyBypassLocalAddresses",
                bool_text(self.proxy_bypass_local_addresses),
            ),
            ("BackupFolder", self.backup_folder.clone()),
            ("BackupInterval", self.backup_interval.to_string()),
            ("BackupRetention", self.backup_retention.to_string()),
            (
                "CertificateValidation",
                CERTIFICATE_VALIDATION_TYPES.encode(self.certificate_validation),
            ),
            ("ApplicationUrl", self.application_url.clone()),
            (
                "TrustCgnatIpAddresses",
                bool_text(self.trust_cgnat_ip_addresses),
            ),
        ]
    }

    /// `DownloadPropersAndRepacks` as the decision engine's enum.
    pub fn proper_download_type(&self) -> ProperDownloadTypes {
        match self.download_propers_and_repacks {
            1 => ProperDownloadTypes::DoNotUpgrade,
            2 => ProperDownloadTypes::DoNotPrefer,
            _ => ProperDownloadTypes::PreferAndUpgrade,
        }
    }

    /// `SeasonPackUpgrade` as the decision engine's enum.
    pub fn season_pack_upgrade_type(&self) -> SeasonPackUpgradeType {
        match self.season_pack_upgrade {
            1 => SeasonPackUpgradeType::Threshold,
            2 => SeasonPackUpgradeType::Any,
            _ => SeasonPackUpgradeType::All,
        }
    }

    /// The values the decision engine reads (`decision::settings`).
    pub fn decision_config(&self) -> DecisionConfig {
        DecisionConfig {
            download_propers_and_repacks: self.proper_download_type(),
            enable_completed_download_handling: self.enable_completed_download_handling,
            minimum_age: self.minimum_age,
            retention: self.retention,
            maximum_size: self.maximum_size,
            skip_free_space_check_when_grabbing: self.skip_free_space_check_when_grabbing,
            minimum_free_space_when_importing: self.minimum_free_space_when_importing,
            auto_unmonitor_previously_downloaded_episodes: self
                .auto_unmonitor_previously_downloaded_episodes,
            season_pack_upgrade: self.season_pack_upgrade_type(),
            season_pack_upgrade_threshold: self.season_pack_upgrade_threshold,
        }
    }
}

/// Upstream `ConfigService` over the `Config` table.
#[derive(Debug, Clone)]
pub struct ConfigService {
    ctx: AppContext,
    repo: ConfigRepository,
}

impl ConfigService {
    pub fn new(ctx: &AppContext) -> Self {
        Self {
            ctx: ctx.clone(),
            repo: ConfigRepository::new(ctx.main_db().pool()),
        }
    }

    /// Every setting, with upstream defaults for missing values.
    pub async fn load(&self) -> SettingsResult<Config> {
        Ok(Config::from_values(&self.repo.all_as_map().await?))
    }

    /// The decision engine's config values.
    pub async fn decision_config(&self) -> SettingsResult<DecisionConfig> {
        Ok(self.load().await?.decision_config())
    }

    /// Writes every setting of `config` whose encoded value differs from
    /// the current one (upstream `SaveConfigDictionary`). Returns whether
    /// anything changed; publishes a `ConfigSavedEvent` equivalent then.
    pub async fn save(&self, config: &Config) -> SettingsResult<bool> {
        let current: BTreeMap<&str, String> = self.load().await?.to_entries().into_iter().collect();
        let changed: BTreeMap<String, String> = config
            .to_entries()
            .into_iter()
            .filter(|(key, value)| current.get(key) != Some(value))
            .map(|(key, value)| (key.to_lowercase(), value))
            .collect();
        self.save_values(changed).await
    }

    /// Writes raw `key -> value` settings (keys case-insensitive) that
    /// differ from what is stored. Returns whether anything changed.
    pub async fn save_values(&self, values: BTreeMap<String, String>) -> SettingsResult<bool> {
        if values.is_empty() {
            return Ok(false);
        }
        let values: BTreeMap<String, String> = values
            .into_iter()
            .map(|(k, v)| (k.to_lowercase(), v))
            .collect();
        self.repo.upsert_values(&values).await?;
        self.ctx.events().publish(ResourceEvent {
            name: "config".into(),
            action: ResourceAction::Updated,
            resource: None,
        });
        Ok(true)
    }

    /// `GetValue(key, default)`: the stored value, or `default` when it is
    /// missing or blank.
    pub async fn get_value(&self, key: &str, default: &str) -> SettingsResult<String> {
        Ok(self
            .repo
            .get_value(key)
            .await?
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| default.to_owned()))
    }

    /// `SetValue(key, value)`.
    pub async fn set_value(&self, key: &str, value: &str) -> SettingsResult<()> {
        self.repo.upsert_value(key, value).await?;
        Ok(())
    }

    /// `IsDefined(key)`.
    pub async fn is_defined(&self, key: &str) -> SettingsResult<bool> {
        Ok(self.repo.get_by_key(key).await?.is_some())
    }
}
