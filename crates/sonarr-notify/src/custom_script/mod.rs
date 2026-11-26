//! Custom script notification (runs a user script with `Sonarr_*`
//! environment variables), ported from upstream
//! `NzbDrone.Core/Notifications/CustomScript`.
//!
//! Variable names and values follow upstream exactly. Upstream stores them in
//! a .NET `StringDictionary`, which lower-cases keys, so on Linux upstream
//! scripts actually receive `sonarr_eventtype` etc. To stay a drop-in
//! replacement for scripts written against either spelling, every variable
//! is exported both as upstream names it (`Sonarr_EventType`) and in
//! lower case (`sonarr_eventtype`).

use std::process::Stdio;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::common::dotnet::{
    self, directory_name, indexer_flags_string, invariant_date, pascal_case, path_combine,
};
use crate::messages::*;
use crate::{Notification, NotifyError};

/// `CustomScriptSettings`, as stored in the `Notifications.Settings` column.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CustomScriptSettings {
    pub path: String,
    /// Deprecated upstream; must be empty to validate.
    pub arguments: Option<String>,
}

impl CustomScriptSettings {
    /// Upstream `CustomScriptSettingsValidator` (path checks that need the
    /// system folders are left to the caller).
    pub fn validate(&self) -> Result<(), NotifyError> {
        if self.path.trim().is_empty() {
            return Err(NotifyError::InvalidConfig("Path: must not be empty".into()));
        }
        if self
            .arguments
            .as_deref()
            .is_some_and(|a| !a.trim().is_empty())
        {
            return Err(NotifyError::InvalidConfig(
                "Arguments: Arguments are no longer supported for custom scripts".into(),
            ));
        }
        Ok(())
    }
}

/// The environment passed to the script, in insertion order. A `None`
/// value is not exported (upstream skips `null` values).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ScriptEnvironment {
    vars: Vec<(String, Option<String>)>,
}

impl ScriptEnvironment {
    pub fn new() -> Self {
        Self::default()
    }

    fn add(&mut self, name: &str, value: impl Into<Option<String>>) {
        self.vars.push((name.to_string(), value.into()));
    }

    fn add_str(&mut self, name: &str, value: &str) {
        self.add(name, Some(value.to_string()));
    }

    /// Value of a variable by its upstream name (`None` if absent or null).
    pub fn get(&self, name: &str) -> Option<&str> {
        self.vars
            .iter()
            .find(|(n, _)| n == name)
            .and_then(|(_, v)| v.as_deref())
    }

    /// Whether the variable was added (even with a null value).
    pub fn contains(&self, name: &str) -> bool {
        self.vars.iter().any(|(n, _)| n == name)
    }

    /// All variables in insertion order.
    pub fn vars(&self) -> &[(String, Option<String>)] {
        &self.vars
    }
}

/// Output of a script run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessOutput {
    pub exit_code: i32,
    pub stdout: Vec<String>,
    pub stderr: Vec<String>,
}

fn join<T: ToString>(sep: &str, items: impl IntoIterator<Item = T>) -> String {
    items
        .into_iter()
        .map(|i| i.to_string())
        .collect::<Vec<_>>()
        .join(sep)
}

fn opt_join<'a>(sep: &str, items: impl IntoIterator<Item = Option<&'a str>>) -> String {
    join(sep, items.into_iter().map(|i| i.unwrap_or_default()))
}

fn series_type_name(t: SeriesType) -> &'static str {
    match t {
        SeriesType::Standard => "Standard",
        SeriesType::Daily => "Daily",
        SeriesType::Anime => "Anime",
    }
}

fn health_level_name(level: HealthCheckResult) -> &'static str {
    match level {
        HealthCheckResult::Ok => "Ok",
        HealthCheckResult::Notice => "Notice",
        HealthCheckResult::Warning => "Warning",
        HealthCheckResult::Error => "Error",
    }
}

fn air_dates(episodes: &[EpisodeInfo]) -> String {
    opt_join(",", episodes.iter().map(|e| e.air_date.as_deref()))
}

fn air_dates_utc(episodes: &[EpisodeInfo]) -> String {
    join(
        ",",
        episodes.iter().map(|e| {
            e.air_date_utc
                .map(|d| invariant_date(&d))
                .unwrap_or_default()
        }),
    )
}

fn release_type_name(release_type: Option<&str>) -> String {
    pascal_case(release_type.unwrap_or("unknown"))
}

/// The custom script notification.
pub struct CustomScript {
    settings: CustomScriptSettings,
    instance_name: String,
    application_url: String,
}

impl CustomScript {
    pub fn new(
        settings: CustomScriptSettings,
        instance_name: impl Into<String>,
        application_url: impl Into<String>,
    ) -> Self {
        Self {
            settings,
            instance_name: instance_name.into(),
            application_url: application_url.into(),
        }
    }

    pub fn settings(&self) -> &CustomScriptSettings {
        &self.settings
    }

    fn instance_vars(&self, env: &mut ScriptEnvironment, event_type: &str) {
        env.add_str("Sonarr_EventType", event_type);
        env.add_str("Sonarr_InstanceName", &self.instance_name);
        env.add_str("Sonarr_ApplicationUrl", &self.application_url);
    }

    fn series_vars(env: &mut ScriptEnvironment, series: Option<&SeriesInfo>) {
        let Some(series) = series else {
            return;
        };
        let mut tags: Vec<&str> = series
            .tags
            .iter()
            .map(String::as_str)
            .filter(|t| !t.trim().is_empty())
            .collect();
        tags.sort_unstable();

        env.add("Sonarr_Series_Id", series.id.to_string());
        env.add_str("Sonarr_Series_Title", &series.title);
        env.add_str("Sonarr_Series_TitleSlug", &series.title_slug);
        env.add_str("Sonarr_Series_Path", &series.path);
        env.add("Sonarr_Series_TvdbId", series.tvdb_id.to_string());
        env.add("Sonarr_Series_TvMazeId", series.tv_maze_id.to_string());
        env.add("Sonarr_Series_TmdbId", series.tmdb_id.to_string());
        env.add(
            "Sonarr_Series_ImdbId",
            series.imdb_id.clone().unwrap_or_default(),
        );
        env.add_str("Sonarr_Series_Type", series_type_name(series.series_type));
        env.add("Sonarr_Series_Year", series.year.to_string());
        env.add(
            "Sonarr_Series_OriginalCountry",
            series.original_country.clone(),
        );
        env.add(
            "Sonarr_Series_OriginalLanguage",
            series
                .original_language
                .as_ref()
                .and_then(LanguageInfo::three_letter_code)
                .map(str::to_string),
        );
        env.add("Sonarr_Series_Genres", series.genres.join("|"));
        env.add("Sonarr_Series_Tags", tags.join("|"));
    }

    fn download_client_vars(
        env: &mut ScriptEnvironment,
        client: Option<&DownloadClientSummary>,
        download_id: Option<&str>,
    ) {
        env.add(
            "Sonarr_Download_Client",
            client.map(|c| c.name.clone()).unwrap_or_default(),
        );
        env.add(
            "Sonarr_Download_Client_Type",
            client.map(|c| c.type_name.clone()).unwrap_or_default(),
        );
        env.add(
            "Sonarr_Download_Id",
            download_id.unwrap_or_default().to_string(),
        );
    }

    pub fn grab_environment(&self, m: &GrabMessage) -> ScriptEnvironment {
        let mut env = ScriptEnvironment::new();
        let episodes = &m.episodes;
        let release = &m.release;
        self.instance_vars(&mut env, "Grab");
        Self::series_vars(&mut env, Some(&m.series));
        env.add("Sonarr_Release_EpisodeCount", episodes.len().to_string());
        env.add(
            "Sonarr_Release_SeasonNumber",
            episodes.first().map(|e| e.season_number.to_string()),
        );
        env.add(
            "Sonarr_Release_EpisodeNumbers",
            join(",", episodes.iter().map(|e| e.episode_number)),
        );
        env.add(
            "Sonarr_Release_AbsoluteEpisodeNumbers",
            join(
                ",",
                episodes.iter().map(|e| {
                    e.absolute_episode_number
                        .map(|n| n.to_string())
                        .unwrap_or_default()
                }),
            ),
        );
        env.add("Sonarr_Release_EpisodeAirDates", air_dates(episodes));
        env.add("Sonarr_Release_EpisodeAirDatesUtc", air_dates_utc(episodes));
        env.add(
            "Sonarr_Release_EpisodeTitles",
            join("|", episodes.iter().map(|e| e.title.as_str())),
        );
        env.add(
            "Sonarr_Release_EpisodeOverviews",
            opt_join("|", episodes.iter().map(|e| e.overview.as_deref())),
        );
        env.add(
            "Sonarr_Release_FinaleTypes",
            opt_join("|", episodes.iter().map(|e| e.finale_type.as_deref())),
        );
        env.add_str("Sonarr_Release_Title", &release.release_title);
        env.add_str("Sonarr_Release_Indexer", &release.indexer);
        env.add("Sonarr_Release_Size", release.size.to_string());
        env.add_str("Sonarr_Release_Quality", &release.quality.name);
        env.add(
            "Sonarr_Release_QualityVersion",
            release.quality.version.to_string(),
        );
        env.add(
            "Sonarr_Release_ReleaseGroup",
            release.release_group.clone().unwrap_or_default(),
        );
        env.add(
            "Sonarr_Release_IndexerFlags",
            indexer_flags_string(&release.indexer_flags),
        );
        Self::download_client_vars(
            &mut env,
            m.download_client.as_ref(),
            m.download_id.as_deref(),
        );
        env.add(
            "Sonarr_Release_CustomFormat",
            join("|", release.custom_formats.iter().map(|c| c.name.as_str())),
        );
        env.add(
            "Sonarr_Release_CustomFormatScore",
            release.custom_format_score.to_string(),
        );
        env.add(
            "Sonarr_Release_ReleaseType",
            release_type_name(release.release_type.as_deref()),
        );
        env
    }

    pub fn download_environment(&self, m: &DownloadMessage) -> ScriptEnvironment {
        let mut env = ScriptEnvironment::new();
        let series = &m.series;
        let file = &m.episode_file;
        let episodes = &m.episodes;
        let media = file.media_info.clone().unwrap_or_default();
        let source_path = m.source_path.clone().or_else(|| file.source_path.clone());

        self.instance_vars(&mut env, "Download");
        Self::series_vars(&mut env, Some(series));
        env.add(
            "Sonarr_IsUpgrade",
            if m.is_upgrade() { "True" } else { "False" }.to_string(),
        );
        env.add("Sonarr_EpisodeFile_Id", file.id.to_string());
        env.add(
            "Sonarr_EpisodeFile_EpisodeCount",
            episodes.len().to_string(),
        );
        env.add_str("Sonarr_EpisodeFile_RelativePath", &file.relative_path);
        env.add(
            "Sonarr_EpisodeFile_Path",
            path_combine(&series.path, &file.relative_path),
        );
        env.add(
            "Sonarr_EpisodeFile_EpisodeIds",
            join(",", episodes.iter().map(|e| e.id)),
        );
        env.add(
            "Sonarr_EpisodeFile_SeasonNumber",
            episodes.first().map_or(0, |e| e.season_number).to_string(),
        );
        env.add(
            "Sonarr_EpisodeFile_EpisodeNumbers",
            join(",", episodes.iter().map(|e| e.episode_number)),
        );
        env.add("Sonarr_EpisodeFile_EpisodeAirDates", air_dates(episodes));
        env.add(
            "Sonarr_EpisodeFile_EpisodeAirDatesUtc",
            air_dates_utc(episodes),
        );
        env.add(
            "Sonarr_EpisodeFile_EpisodeTitles",
            join("|", episodes.iter().map(|e| e.title.as_str())),
        );
        env.add(
            "Sonarr_EpisodeFile_EpisodeOverviews",
            opt_join("|", episodes.iter().map(|e| e.overview.as_deref())),
        );
        env.add(
            "Sonarr_EpisodeFile_FinaleTypes",
            opt_join("|", episodes.iter().map(|e| e.finale_type.as_deref())),
        );
        env.add_str("Sonarr_EpisodeFile_Quality", &file.quality.name);
        env.add(
            "Sonarr_EpisodeFile_QualityVersion",
            file.quality.version.to_string(),
        );
        env.add(
            "Sonarr_EpisodeFile_ReleaseGroup",
            file.release_group.clone().unwrap_or_default(),
        );
        env.add(
            "Sonarr_EpisodeFile_SceneName",
            file.scene_name.clone().unwrap_or_default(),
        );
        env.add(
            "Sonarr_EpisodeFile_SourceFolder",
            source_path.as_deref().and_then(directory_name),
        );
        env.add("Sonarr_EpisodeFile_SourcePath", source_path);
        Self::download_client_vars(
            &mut env,
            m.download_client.as_ref(),
            m.download_id.as_deref(),
        );
        env.add(
            "Sonarr_EpisodeFile_MediaInfo_AudioChannels",
            dotnet::decimal_string(media.audio_channels),
        );
        env.add(
            "Sonarr_EpisodeFile_MediaInfo_AudioCodec",
            media.audio_codec.clone().unwrap_or_default(),
        );
        let mut distinct_audio: Vec<&str> = Vec::new();
        for l in &media.audio_languages {
            if !distinct_audio.contains(&l.as_str()) {
                distinct_audio.push(l);
            }
        }
        env.add(
            "Sonarr_EpisodeFile_MediaInfo_AudioLanguages",
            distinct_audio.join(" / "),
        );
        env.add(
            "Sonarr_EpisodeFile_MediaInfo_Languages",
            media.audio_languages.join(" / "),
        );
        env.add(
            "Sonarr_EpisodeFile_MediaInfo_Height",
            media.height.to_string(),
        );
        env.add(
            "Sonarr_EpisodeFile_MediaInfo_Width",
            media.width.to_string(),
        );
        env.add(
            "Sonarr_EpisodeFile_MediaInfo_Subtitles",
            media.subtitles.join(" / "),
        );
        env.add(
            "Sonarr_EpisodeFile_MediaInfo_VideoCodec",
            media.video_codec.clone().unwrap_or_default(),
        );
        env.add(
            "Sonarr_EpisodeFile_MediaInfo_VideoDynamicRangeType",
            media.video_dynamic_range_type.clone().unwrap_or_default(),
        );
        env.add(
            "Sonarr_EpisodeFile_CustomFormat",
            join("|", m.custom_formats.iter().map(|c| c.name.as_str())),
        );
        env.add(
            "Sonarr_EpisodeFile_CustomFormatScore",
            m.custom_format_score.to_string(),
        );
        let release = m.release.as_ref();
        env.add("Sonarr_Release_Indexer", release.map(|r| r.indexer.clone()));
        env.add(
            "Sonarr_Release_Size",
            release.map(|r| r.size.map(|s| s.to_string()).unwrap_or_default()),
        );
        env.add(
            "Sonarr_Release_Title",
            release.map(|r| r.release_title.clone()),
        );
        env.add(
            "Sonarr_Release_ReleaseType",
            release
                .map(|r| release_type_name(r.release_type.as_deref()))
                .unwrap_or_default(),
        );

        if m.is_upgrade() {
            env.add(
                "Sonarr_DeletedRelativePaths",
                join("|", m.old_files.iter().map(|f| f.relative_path.as_str())),
            );
            env.add(
                "Sonarr_DeletedPaths",
                join(
                    "|",
                    m.old_files
                        .iter()
                        .map(|f| path_combine(&series.path, &f.relative_path)),
                ),
            );
            env.add(
                "Sonarr_DeletedDateAdded",
                join(
                    "|",
                    m.old_files.iter().map(|f| {
                        f.date_added
                            .map(|d| invariant_date(&d))
                            .unwrap_or_else(|| "01/01/0001 00:00:00".to_string())
                    }),
                ),
            );
            env.add(
                "Sonarr_DeletedRecycleBinPaths",
                opt_join(
                    "|",
                    m.old_files.iter().map(|f| f.recycle_bin_path.as_deref()),
                ),
            );
        }
        env
    }

    pub fn import_complete_environment(&self, m: &ImportCompleteMessage) -> ScriptEnvironment {
        let mut env = ScriptEnvironment::new();
        let series = &m.series;
        let episodes = &m.episodes;
        let files = &m.episode_files;

        self.instance_vars(&mut env, "Download");
        Self::series_vars(&mut env, Some(series));
        env.add(
            "Sonarr_EpisodeFile_Ids",
            join("|", files.iter().map(|f| f.id)),
        );
        env.add("Sonarr_EpisodeFile_Count", files.len().to_string());
        env.add(
            "Sonarr_EpisodeFile_RelativePaths",
            join("|", files.iter().map(|f| f.relative_path.as_str())),
        );
        env.add(
            "Sonarr_EpisodeFile_Paths",
            join(
                "|",
                files
                    .iter()
                    .map(|f| path_combine(&series.path, &f.relative_path)),
            ),
        );
        env.add(
            "Sonarr_EpisodeFile_EpisodeIds",
            join(",", episodes.iter().map(|e| e.id)),
        );
        env.add(
            "Sonarr_EpisodeFile_SeasonNumber",
            episodes.first().map(|e| e.season_number.to_string()),
        );
        env.add(
            "Sonarr_EpisodeFile_EpisodeNumbers",
            join(",", episodes.iter().map(|e| e.episode_number)),
        );
        env.add("Sonarr_EpisodeFile_EpisodeAirDates", air_dates(episodes));
        env.add(
            "Sonarr_EpisodeFile_EpisodeAirDatesUtc",
            air_dates_utc(episodes),
        );
        env.add(
            "Sonarr_EpisodeFile_EpisodeTitles",
            join("|", episodes.iter().map(|e| e.title.as_str())),
        );
        env.add(
            "Sonarr_EpisodeFile_EpisodeOverviews",
            opt_join("|", episodes.iter().map(|e| e.overview.as_deref())),
        );
        env.add(
            "Sonarr_EpisodeFile_FinaleTypes",
            opt_join("|", episodes.iter().map(|e| e.finale_type.as_deref())),
        );
        env.add(
            "Sonarr_EpisodeFile_Qualities",
            join("|", files.iter().map(|f| f.quality.name.as_str())),
        );
        env.add(
            "Sonarr_EpisodeFile_QualityVersions",
            join("|", files.iter().map(|f| f.quality.version)),
        );
        env.add(
            "Sonarr_EpisodeFile_ReleaseGroups",
            opt_join("|", files.iter().map(|f| f.release_group.as_deref())),
        );
        env.add(
            "Sonarr_EpisodeFile_SceneNames",
            opt_join("|", files.iter().map(|f| f.scene_name.as_deref())),
        );
        Self::download_client_vars(
            &mut env,
            m.download_client.as_ref(),
            m.download_id.as_deref(),
        );
        env.add(
            "Sonarr_Release_Group",
            m.release_group.clone().unwrap_or_default(),
        );
        env.add(
            "Sonarr_Release_Quality",
            m.release_quality
                .as_ref()
                .map(|q| q.name.clone())
                .unwrap_or_default(),
        );
        env.add(
            "Sonarr_Release_QualityVersion",
            m.release_quality
                .as_ref()
                .map(|q| q.version.to_string())
                .unwrap_or_default(),
        );
        let release = m.release.as_ref();
        env.add(
            "Sonarr_Release_Indexer",
            release.map(|r| r.indexer.clone()).unwrap_or_default(),
        );
        env.add(
            "Sonarr_Release_Size",
            release
                .and_then(|r| r.size)
                .map(|s| s.to_string())
                .unwrap_or_default(),
        );
        env.add(
            "Sonarr_Release_Title",
            release.map(|r| r.release_title.clone()).unwrap_or_default(),
        );
        // Without a release upstream uses the first file's release type.
        env.add(
            "Sonarr_Release_ReleaseType",
            release_type_name(release.map_or_else(
                || {
                    m.episode_files
                        .first()
                        .and_then(|f| f.release_type.as_deref())
                },
                |r| r.release_type.as_deref(),
            )),
        );
        env.add(
            "Sonarr_SourceFolder",
            m.source_path.as_deref().and_then(directory_name),
        );
        env.add("Sonarr_SourcePath", m.source_path.clone());
        env.add(
            "Sonarr_DestinationFolder",
            m.destination_path.as_deref().and_then(directory_name),
        );
        env.add("Sonarr_DestinationPath", m.destination_path.clone());
        env
    }

    pub fn rename_environment(&self, m: &RenameMessage) -> ScriptEnvironment {
        let mut env = ScriptEnvironment::new();
        let series = &m.series;
        let files = &m.renamed_files;
        self.instance_vars(&mut env, "Rename");
        Self::series_vars(&mut env, Some(series));
        env.add(
            "Sonarr_EpisodeFile_Ids",
            join(",", files.iter().map(|f| f.episode_file.id)),
        );
        env.add(
            "Sonarr_EpisodeFile_RelativePaths",
            join(
                "|",
                files.iter().map(|f| f.episode_file.relative_path.as_str()),
            ),
        );
        env.add(
            "Sonarr_EpisodeFile_Paths",
            join(
                "|",
                files
                    .iter()
                    .map(|f| path_combine(&series.path, &f.episode_file.relative_path)),
            ),
        );
        env.add(
            "Sonarr_EpisodeFile_PreviousRelativePaths",
            join("|", files.iter().map(|f| f.previous_relative_path.as_str())),
        );
        env.add(
            "Sonarr_EpisodeFile_PreviousPaths",
            join("|", files.iter().map(|f| f.previous_path.as_str())),
        );
        env
    }

    pub fn episode_file_delete_environment(&self, m: &EpisodeDeleteMessage) -> ScriptEnvironment {
        let mut env = ScriptEnvironment::new();
        let series = &m.series;
        let file = &m.episode_file;
        let episodes = &m.episodes;
        self.instance_vars(&mut env, "EpisodeFileDelete");
        Self::series_vars(&mut env, Some(series));
        env.add("Sonarr_EpisodeFile_Id", file.id.to_string());
        env.add(
            "Sonarr_EpisodeFile_EpisodeCount",
            episodes.len().to_string(),
        );
        env.add_str("Sonarr_EpisodeFile_RelativePath", &file.relative_path);
        env.add(
            "Sonarr_EpisodeFile_Path",
            path_combine(&series.path, &file.relative_path),
        );
        env.add(
            "Sonarr_EpisodeFile_EpisodeIds",
            join(",", episodes.iter().map(|e| e.id)),
        );
        env.add(
            "Sonarr_EpisodeFile_SeasonNumber",
            episodes.first().map_or(0, |e| e.season_number).to_string(),
        );
        env.add(
            "Sonarr_EpisodeFile_EpisodeNumbers",
            join(",", episodes.iter().map(|e| e.episode_number)),
        );
        env.add("Sonarr_EpisodeFile_EpisodeAirDates", air_dates(episodes));
        env.add(
            "Sonarr_EpisodeFile_EpisodeAirDatesUtc",
            air_dates_utc(episodes),
        );
        env.add(
            "Sonarr_EpisodeFile_EpisodeTitles",
            join("|", episodes.iter().map(|e| e.title.as_str())),
        );
        env.add(
            "Sonarr_EpisodeFile_EpisodeOverviews",
            opt_join("|", episodes.iter().map(|e| e.overview.as_deref())),
        );
        env.add_str("Sonarr_EpisodeFile_Quality", &file.quality.name);
        env.add(
            "Sonarr_EpisodeFile_QualityVersion",
            file.quality.version.to_string(),
        );
        env.add(
            "Sonarr_EpisodeFile_ReleaseGroup",
            file.release_group.clone().unwrap_or_default(),
        );
        env.add(
            "Sonarr_EpisodeFile_SceneName",
            file.scene_name.clone().unwrap_or_default(),
        );
        env
    }

    pub fn series_add_environment(&self, m: &SeriesAddMessage) -> ScriptEnvironment {
        let mut env = ScriptEnvironment::new();
        self.instance_vars(&mut env, "SeriesAdd");
        Self::series_vars(&mut env, Some(&m.series));
        env
    }

    pub fn series_delete_environment(&self, m: &SeriesDeleteMessage) -> ScriptEnvironment {
        let mut env = ScriptEnvironment::new();
        self.instance_vars(&mut env, "SeriesDelete");
        Self::series_vars(&mut env, Some(&m.series));
        env
    }

    pub fn health_issue_environment(&self, check: &HealthCheck) -> ScriptEnvironment {
        let mut env = ScriptEnvironment::new();
        self.instance_vars(&mut env, "HealthIssue");
        env.add_str("Sonarr_Health_Issue_Level", health_level_name(check.kind));
        env.add_str("Sonarr_Health_Issue_Message", &check.message);
        env.add_str("Sonarr_Health_Issue_Type", &check.source);
        env.add(
            "Sonarr_Health_Issue_Wiki",
            check.wiki_url.clone().unwrap_or_default(),
        );
        env
    }

    pub fn health_restored_environment(&self, check: &HealthCheck) -> ScriptEnvironment {
        let mut env = ScriptEnvironment::new();
        self.instance_vars(&mut env, "HealthRestored");
        env.add_str(
            "Sonarr_Health_Restored_Level",
            health_level_name(check.kind),
        );
        env.add_str("Sonarr_Health_Restored_Message", &check.message);
        env.add_str("Sonarr_Health_Restored_Type", &check.source);
        env.add(
            "Sonarr_Health_Restored_Wiki",
            check.wiki_url.clone().unwrap_or_default(),
        );
        env
    }

    pub fn application_update_environment(
        &self,
        m: &ApplicationUpdateMessage,
    ) -> ScriptEnvironment {
        let mut env = ScriptEnvironment::new();
        self.instance_vars(&mut env, "ApplicationUpdate");
        env.add_str("Sonarr_Update_Message", &m.message);
        env.add_str("Sonarr_Update_NewVersion", &m.new_version);
        env.add_str("Sonarr_Update_PreviousVersion", &m.previous_version);
        env
    }

    pub fn manual_interaction_required_environment(
        &self,
        m: &ManualInteractionRequiredMessage,
    ) -> ScriptEnvironment {
        let mut env = ScriptEnvironment::new();
        self.instance_vars(&mut env, "ManualInteractionRequired");
        Self::series_vars(&mut env, m.series.as_ref());
        Self::download_client_vars(
            &mut env,
            m.download_client.as_ref(),
            m.download_id.as_deref(),
        );
        env.add("Sonarr_Download_Size", m.download_size.to_string());
        env.add_str("Sonarr_Download_Title", &m.download_title);
        env
    }

    pub fn test_environment(&self) -> ScriptEnvironment {
        let mut env = ScriptEnvironment::new();
        self.instance_vars(&mut env, "Test");
        env
    }

    /// Runs the script with `env` (upstream `ExecuteScript` /
    /// `ProcessProvider.StartAndCapture`).
    pub async fn execute(&self, env: &ScriptEnvironment) -> Result<ProcessOutput, NotifyError> {
        let path = &self.settings.path;
        tracing::debug!("Executing external script: {path}");

        let mut command = tokio::process::Command::new(path);
        if let Some(args) = self.settings.arguments.as_deref() {
            command.args(args.split_whitespace());
        }
        for (name, value) in env.vars() {
            if let Some(value) = value {
                command.env(name, value);
                let lower = name.to_lowercase();
                if lower != *name {
                    command.env(lower, value);
                }
            }
        }
        command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);

        let output = command.output().await?;
        let lines = |bytes: &[u8]| -> Vec<String> {
            String::from_utf8_lossy(bytes)
                .lines()
                .filter(|l| !l.trim().is_empty())
                .map(str::to_string)
                .collect()
        };
        let result = ProcessOutput {
            exit_code: output.status.code().unwrap_or(-1),
            stdout: lines(&output.stdout),
            stderr: lines(&output.stderr),
        };
        for line in &result.stderr {
            tracing::error!("{line}");
        }
        tracing::debug!(
            "Executed external script: {path} - Status: {}",
            result.exit_code
        );
        tracing::debug!("Script Output: \r\n{}", result.stdout.join("\r\n"));
        Ok(result)
    }

    async fn run(&self, env: ScriptEnvironment) -> Result<(), NotifyError> {
        self.execute(&env).await.map(|_| ())
    }
}

#[async_trait]
impl Notification for CustomScript {
    fn name(&self) -> &str {
        "Custom Script"
    }

    fn link(&self) -> &str {
        "https://wiki.servarr.com/sonarr/settings#connections"
    }

    fn validate_settings(&self) -> Result<(), NotifyError> {
        self.settings.validate()
    }

    async fn on_grab(&self, m: &GrabMessage) -> Result<(), NotifyError> {
        self.run(self.grab_environment(m)).await
    }

    async fn on_download(&self, m: &DownloadMessage) -> Result<(), NotifyError> {
        self.run(self.download_environment(m)).await
    }

    async fn on_import_complete(&self, m: &ImportCompleteMessage) -> Result<(), NotifyError> {
        self.run(self.import_complete_environment(m)).await
    }

    async fn on_rename(&self, m: &RenameMessage) -> Result<(), NotifyError> {
        self.run(self.rename_environment(m)).await
    }

    async fn on_series_add(&self, m: &SeriesAddMessage) -> Result<(), NotifyError> {
        self.run(self.series_add_environment(m)).await
    }

    async fn on_series_delete(&self, m: &SeriesDeleteMessage) -> Result<(), NotifyError> {
        self.run(self.series_delete_environment(m)).await
    }

    async fn on_episode_file_delete(&self, m: &EpisodeDeleteMessage) -> Result<(), NotifyError> {
        self.run(self.episode_file_delete_environment(m)).await
    }

    async fn on_health_issue(&self, check: &HealthCheck) -> Result<(), NotifyError> {
        self.run(self.health_issue_environment(check)).await
    }

    async fn on_health_restored(&self, previous_check: &HealthCheck) -> Result<(), NotifyError> {
        self.run(self.health_restored_environment(previous_check))
            .await
    }

    async fn on_application_update(&self, m: &ApplicationUpdateMessage) -> Result<(), NotifyError> {
        self.run(self.application_update_environment(m)).await
    }

    async fn on_manual_interaction_required(
        &self,
        m: &ManualInteractionRequiredMessage,
    ) -> Result<(), NotifyError> {
        self.run(self.manual_interaction_required_environment(m))
            .await
    }

    async fn test(&self) -> Result<(), NotifyError> {
        let exists = tokio::fs::metadata(&self.settings.path)
            .await
            .map(|m| m.is_file())
            .unwrap_or(false);
        if !exists {
            return Err(NotifyError::Validation(vec![
                crate::common::ValidationFailure::new("Path", "File does not exist"),
            ]));
        }
        let output = self.execute(&self.test_environment()).await?;
        if output.exit_code != 0 {
            return Err(NotifyError::Other(format!(
                "Script exited with code: {}",
                output.exit_code
            )));
        }
        Ok(())
    }
}
