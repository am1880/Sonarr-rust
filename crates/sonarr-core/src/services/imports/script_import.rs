//! Script import (upstream v4 `MediaFiles/ScriptImportDecider.cs`,
//! `ImportScriptService`): with `UseScriptImport` on, the configured
//! `ScriptImportPath` is run as `script "<source>" "<destination>"` instead
//! of Sonarr's own transfer, and its output decides what happens next.
//!
//! Output lines the script can print:
//!
//! - `[MoveStatus] MoveComplete` (the default): the script put the file in
//!   place; `[MoveStatus] RenameRequested`: it did, and Sonarr should rename
//!   it afterwards; `[MoveStatus] DeferMove`: Sonarr transfers as usual.
//! - `[MediaFile] <path>`: where the media file ended up (one at most, an
//!   existing video file).
//! - `[ExtraFile] <path>`: possible extra files to import with it.
//! - `[PreventExtraImport]`: do not import extra files.

use std::process::Stdio;
use std::sync::LazyLock;

use regex::Regex;
use sonarr_db::repositories::profiles::TagRepository;

use crate::disk::path_ext::{combine, get_extension};
use crate::disk::{DiskProvider, TransferMode};
use crate::media_files::extensions::is_video_extension;
use crate::models::{EpisodeFile, LocalEpisode, Series};
use crate::naming::media_info_format::{
    format_audio_channels, format_audio_codec, format_video_codec, format_video_dynamic_range_type,
};
use crate::services::imports::env::ImportEnv;

/// Upstream `ScriptImportDecision`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScriptImportDecision {
    MoveComplete,
    RenameRequested,
    DeferMove,
}

/// Upstream `ScriptImportInfo`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScriptImportInfo {
    pub possible_extra_files: Vec<String>,
    pub media_file: Option<String>,
    pub decision: ScriptImportDecision,
    pub import_extra_files: bool,
}

static OUTPUT: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(
        r"^(?:\[(?:(?P<mediaFile>MediaFile)|(?P<extraFile>ExtraFile))\]\s?(?P<fileName>.+)|(?P<preventExtraImport>\[PreventExtraImport\])|\[MoveStatus\]\s?(?:(?P<deferMove>DeferMove)|(?P<moveComplete>MoveComplete)|(?P<renameRequested>RenameRequested)))$",
    )
    .ok()
});

/// Upstream `ProcessOutput`; errors are upstream's `ScriptImportException`
/// messages.
pub fn process_output(
    disk: &dyn DiskProvider,
    lines: &[String],
) -> Result<ScriptImportInfo, String> {
    let mut info = ScriptImportInfo {
        possible_extra_files: Vec::new(),
        media_file: None,
        decision: ScriptImportDecision::MoveComplete,
        import_extra_files: true,
    };
    let Some(re) = OUTPUT.as_ref() else {
        return Ok(info);
    };
    for line in lines {
        let Some(c) = re.captures(line) else {
            continue;
        };
        let file_name = c.name("fileName").map(|m| m.as_str().to_string());
        if c.name("mediaFile").is_some() {
            if info.media_file.is_some() {
                return Err("Script output contains multiple media files. Only one media file can be returned.".into());
            }
            let media = file_name.unwrap_or_default();
            if !is_video_extension(get_extension(&media)) {
                return Err(format!(
                    "Script output contains invalid media file: {media}"
                ));
            }
            if !disk.file_exists(&media) {
                return Err(format!(
                    "Script output contains non-existent media file: {media}"
                ));
            }
            info.media_file = Some(media);
        } else if c.name("extraFile").is_some() {
            let extra = file_name.unwrap_or_default();
            if !disk.file_exists(&extra) {
                tracing::warn!("Script output contains non-existent possible extra file: {extra}");
            }
            info.possible_extra_files.push(extra);
        } else if c.name("moveComplete").is_some() {
            info.decision = ScriptImportDecision::MoveComplete;
        } else if c.name("renameRequested").is_some() {
            info.decision = ScriptImportDecision::RenameRequested;
        } else if c.name("deferMove").is_some() {
            info.decision = ScriptImportDecision::DeferMove;
        } else if c.name("preventExtraImport").is_some() {
            info.import_extra_files = false;
        }
    }
    Ok(info)
}

/// The `Sonarr_*` environment of upstream `TryImport`. Upstream puts them
/// in a `StringDictionary`, which lower-cases the names, so on Linux its
/// scripts see `sonarr_sourcepath`; both spellings are exported (as the
/// custom script notification does).
pub async fn environment(
    env: &ImportEnv,
    source: &str,
    destination: &str,
    local: &LocalEpisode,
    series: &Series,
    mode: TransferMode,
) -> Vec<(String, String)> {
    let mut vars: Vec<(String, String)> = Vec::new();
    let mut add = |k: &str, v: String| vars.push((k.to_string(), v));
    let identity = crate::services::maintenance::host::identity(&env.ctx);
    let tags = TagRepository::new(env.ctx.main_db().pool())
        .all()
        .await
        .unwrap_or_default();
    let labels: Vec<String> = series
        .tags
        .iter()
        .filter_map(|t| {
            tags.iter()
                .find(|r| r.id == t.get())
                .map(|r| r.label.clone())
        })
        .collect();
    let join = |values: Vec<String>, sep: &str| values.join(sep);
    let eps = &local.episodes;

    add("Sonarr_SourcePath", source.to_string());
    add("Sonarr_DestinationPath", destination.to_string());
    add(
        "Sonarr_InstanceName",
        if identity.instance_name.is_empty() {
            "Sonarr".to_string()
        } else {
            identity.instance_name.clone()
        },
    );
    add("Sonarr_ApplicationUrl", env.config.application_url.clone());
    add("Sonarr_TransferMode", mode.to_string());
    add("Sonarr_Series_Id", series.id.get().to_string());
    add("Sonarr_Series_Title", series.title.clone());
    add("Sonarr_Series_TitleSlug", series.title_slug.clone());
    add("Sonarr_Series_Path", series.path.clone());
    add("Sonarr_Series_TvdbId", series.tvdb_id.to_string());
    add("Sonarr_Series_TvMazeId", series.tv_maze_id.to_string());
    add("Sonarr_Series_TmdbId", series.tmdb_id.to_string());
    add(
        "Sonarr_Series_ImdbId",
        series.imdb_id.clone().unwrap_or_default(),
    );
    add("Sonarr_Series_Type", format!("{:?}", series.series_type));
    add(
        "Sonarr_Series_OriginalLanguage",
        sonarr_notify::LanguageInfo::from_id(series.original_language.id)
            .three_letter_code()
            .unwrap_or_default()
            .to_string(),
    );
    add("Sonarr_Series_Genres", series.genres.join("|"));
    add("Sonarr_Series_Tags", labels.join("|"));
    add("Sonarr_EpisodeFile_EpisodeCount", eps.len().to_string());
    add(
        "Sonarr_EpisodeFile_EpisodeIds",
        join(eps.iter().map(|e| e.id.get().to_string()).collect(), ","),
    );
    add(
        "Sonarr_EpisodeFile_SeasonNumber",
        local.season_number().unwrap_or_default().to_string(),
    );
    add(
        "Sonarr_EpisodeFile_EpisodeNumbers",
        join(
            eps.iter().map(|e| e.episode_number.to_string()).collect(),
            ",",
        ),
    );
    add(
        "Sonarr_EpisodeFile_EpisodeAirDates",
        join(
            eps.iter()
                .map(|e| e.air_date.clone().unwrap_or_default())
                .collect(),
            ",",
        ),
    );
    add(
        "Sonarr_EpisodeFile_EpisodeAirDatesUtc",
        join(
            eps.iter()
                .map(|e| {
                    e.air_date_utc
                        .map(|d| d.format("%-m/%-d/%Y %-I:%M:%S %p").to_string())
                        .unwrap_or_default()
                })
                .collect(),
            ",",
        ),
    );
    add(
        "Sonarr_EpisodeFile_EpisodeTitles",
        join(eps.iter().map(|e| e.title.clone()).collect(), "|"),
    );
    add(
        "Sonarr_EpisodeFile_EpisodeOverviews",
        join(
            eps.iter()
                .map(|e| e.overview.clone().unwrap_or_default())
                .collect(),
            "|",
        ),
    );
    add(
        "Sonarr_EpisodeFile_Quality",
        local.quality.quality.name.to_string(),
    );
    add(
        "Sonarr_EpisodeFile_QualityVersion",
        local.quality.revision.version.to_string(),
    );
    add(
        "Sonarr_EpisodeFile_ReleaseGroup",
        local.release_group.clone().unwrap_or_default(),
    );
    add(
        "Sonarr_EpisodeFile_SceneName",
        local.scene_name.clone().unwrap_or_default(),
    );
    let item = local.download_item.as_ref();
    add(
        "Sonarr_Download_Client",
        item.map(|i| i.download_client_name.clone())
            .unwrap_or_default(),
    );
    add(
        "Sonarr_Download_Client_Type",
        item.map(|i| i.download_client_type.clone())
            .unwrap_or_default(),
    );
    add(
        "Sonarr_Download_Id",
        item.map(|i| i.download_id.clone()).unwrap_or_default(),
    );
    let mi = local.media_info.as_ref();
    let primary = mi.and_then(|m| m.primary_audio_stream());
    let languages: Vec<String> = mi
        .map(|m| {
            m.audio_streams
                .iter()
                .filter_map(|a| a.language.clone())
                .collect()
        })
        .unwrap_or_default();
    let mut distinct = languages.clone();
    distinct.dedup();
    add(
        "Sonarr_EpisodeFile_MediaInfo_AudioChannels",
        format_audio_channels(primary).to_string(),
    );
    add(
        "Sonarr_EpisodeFile_MediaInfo_AudioCodec",
        format_audio_codec(primary, ""),
    );
    add(
        "Sonarr_EpisodeFile_MediaInfo_AudioLanguages",
        distinct.join(" / "),
    );
    add(
        "Sonarr_EpisodeFile_MediaInfo_Languages",
        languages.join(" / "),
    );
    add(
        "Sonarr_EpisodeFile_MediaInfo_Height",
        mi.map(|m| m.height).unwrap_or_default().to_string(),
    );
    add(
        "Sonarr_EpisodeFile_MediaInfo_Width",
        mi.map(|m| m.width).unwrap_or_default().to_string(),
    );
    add(
        "Sonarr_EpisodeFile_MediaInfo_Subtitles",
        mi.map(|m| {
            m.subtitle_streams
                .iter()
                .filter_map(|s| s.language.clone())
                .collect::<Vec<_>>()
                .join(" / ")
        })
        .unwrap_or_default(),
    );
    add(
        "Sonarr_EpisodeFile_MediaInfo_VideoCodec",
        format_video_codec(mi, None),
    );
    add(
        "Sonarr_EpisodeFile_MediaInfo_VideoDynamicRangeType",
        mi.map(format_video_dynamic_range_type).unwrap_or_default(),
    );
    add(
        "Sonarr_EpisodeFile_CustomFormat",
        join(
            local
                .custom_formats
                .iter()
                .map(|c| c.name.clone())
                .collect(),
            "|",
        ),
    );
    add(
        "Sonarr_EpisodeFile_CustomFormatScore",
        local.custom_format_score.to_string(),
    );
    if !local.old_files.is_empty() {
        let old = &local.old_files;
        add(
            "Sonarr_DeletedRelativePaths",
            join(
                old.iter()
                    .map(|o| o.episode_file.relative_path.clone())
                    .collect(),
                "|",
            ),
        );
        add(
            "Sonarr_DeletedPaths",
            join(
                old.iter()
                    .map(|o| combine(&series.path, &o.episode_file.relative_path))
                    .collect(),
                "|",
            ),
        );
        add(
            "Sonarr_DeletedDateAdded",
            join(
                old.iter()
                    .map(|o| {
                        o.episode_file
                            .date_added
                            .format("%-m/%-d/%Y %-I:%M:%S %p")
                            .to_string()
                    })
                    .collect(),
                "|",
            ),
        );
        add(
            "Sonarr_DeletedRecycleBinPaths",
            join(
                old.iter()
                    .map(|o| o.recycle_bin_path.clone().unwrap_or_default())
                    .collect(),
                "|",
            ),
        );
    }
    let lower: Vec<(String, String)> = vars
        .iter()
        .map(|(k, v)| (k.to_lowercase(), v.clone()))
        .collect();
    vars.extend(lower);
    vars
}

/// Runs the script (blocking) and returns its output lines; a non-zero
/// exit code is upstream's "Script exited with non-zero exit code".
pub fn run(
    script: &str,
    source: &str,
    destination: &str,
    vars: &[(String, String)],
) -> Result<Vec<String>, String> {
    tracing::debug!("Executing external script: {script}");
    let output = std::process::Command::new(script)
        .arg(source)
        .arg(destination)
        .envs(vars.iter().map(|(k, v)| (k.as_str(), v.as_str())))
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("Unable to run import script {script}: {e}"))?;
    let mut lines: Vec<String> = String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(str::to_string)
        .collect();
    lines.extend(
        String::from_utf8_lossy(&output.stderr)
            .lines()
            .map(str::to_string),
    );
    tracing::debug!("Script Output: \r\n{}", lines.join("\r\n"));
    match output.status.code() {
        Some(0) => Ok(lines),
        code => Err(format!(
            "Script exited with non-zero exit code: {}",
            code.unwrap_or(-1)
        )),
    }
}

/// Applies a script's result to the new episode file (the rest of
/// upstream `TryImport`): its path, and the local episode's extras.
pub fn apply(
    info: &ScriptImportInfo,
    destination: &str,
    series: &Series,
    file: &mut EpisodeFile,
    local: &mut LocalEpisode,
) {
    let media_file = info
        .media_file
        .clone()
        .unwrap_or_else(|| destination.to_string());
    local.possible_extra_files = info.possible_extra_files.clone();
    file.relative_path =
        crate::disk::path_ext::get_relative_path(&series.path, &media_file).unwrap_or_default();
    file.path = Some(media_file);
    local.should_import_extras = info.import_extra_files;
    if info.decision != ScriptImportDecision::DeferMove {
        local.script_imported = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::disk::LocalDiskProvider;

    fn lines(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn output_lines_set_the_decision_files_and_extras() {
        let dir = tempfile::tempdir().unwrap();
        let media = dir.path().join("out.mkv");
        std::fs::write(&media, "x").unwrap();
        let media = media.to_string_lossy().into_owned();
        let disk = LocalDiskProvider::new();

        let info = process_output(&disk, &lines(&["hello"])).unwrap();
        assert_eq!(info.decision, ScriptImportDecision::MoveComplete);
        assert!(info.import_extra_files && info.media_file.is_none());

        let info = process_output(
            &disk,
            &lines(&[
                &format!("[MediaFile] {media}"),
                "[ExtraFile] /nowhere/x.srt",
                "[PreventExtraImport]",
                "[MoveStatus] RenameRequested",
            ]),
        )
        .unwrap();
        assert_eq!(info.decision, ScriptImportDecision::RenameRequested);
        assert_eq!(info.media_file.as_deref(), Some(media.as_str()));
        assert_eq!(info.possible_extra_files, vec!["/nowhere/x.srt"]);
        assert!(!info.import_extra_files);

        let defer = process_output(&disk, &lines(&["[MoveStatus] DeferMove"])).unwrap();
        assert_eq!(defer.decision, ScriptImportDecision::DeferMove);

        let two = process_output(
            &disk,
            &lines(&[
                &format!("[MediaFile] {media}"),
                &format!("[MediaFile] {media}"),
            ]),
        );
        assert!(two.unwrap_err().contains("multiple media files"));
        let bad = process_output(&disk, &lines(&["[MediaFile] /x/readme.txt"]));
        assert!(bad.unwrap_err().contains("invalid media file"));
        let missing = process_output(&disk, &lines(&["[MediaFile] /x/missing.mkv"]));
        assert!(missing.unwrap_err().contains("non-existent media file"));
    }

    #[cfg(unix)]
    #[test]
    fn runs_the_script_with_paths_and_environment() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("import.sh");
        std::fs::write(
            &script,
            "#!/bin/sh\necho \"src=$1 dst=$2 id=$Sonarr_Series_Id lower=$sonarr_series_id\"\necho '[MoveStatus] DeferMove'\n",
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let script = script.to_string_lossy().into_owned();
        let vars = vec![
            ("Sonarr_Series_Id".to_string(), "7".to_string()),
            ("sonarr_series_id".to_string(), "7".to_string()),
        ];
        let out = run(&script, "/a b/src.mkv", "/tv/dst.mkv", &vars).unwrap();
        assert_eq!(out[0], "src=/a b/src.mkv dst=/tv/dst.mkv id=7 lower=7");
        assert_eq!(out[1], "[MoveStatus] DeferMove");

        let failing = dir.path().join("fail.sh");
        std::fs::write(&failing, "#!/bin/sh\nexit 3\n").unwrap();
        std::fs::set_permissions(&failing, std::fs::Permissions::from_mode(0o755)).unwrap();
        let err = run(&failing.to_string_lossy(), "a", "b", &[]).unwrap_err();
        assert_eq!(err, "Script exited with non-zero exit code: 3");
    }
}
