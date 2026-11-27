//! Upstream `Extras/Subtitles/**`: `SubtitleService` (import next to the
//! episode file, rename with it), `ExistingSubtitleImporter`,
//! `SubtitleFileExtensions`, plus `AggregateSubtitleInfo` (the title /
//! tag clean-up of existing subtitle names).

use std::collections::HashMap;

use sonarr_parser::language::{
    iso, parse_basic_subtitle, parse_language_tags, parse_subtitle_language,
    parse_subtitle_language_information,
};
use sonarr_parser::model::SubtitleTitleInfo;

use super::existing::{augment_extra, filter_and_clean, Augmented};
use super::files::{import_file, move_file, upsert, ExtraFileId, SubtitleFile};
use super::{ExtrasEnv, ExtrasResult};
use crate::disk::path_ext::{
    combine, get_extension, get_file_name_without_extension, get_parent_path, get_relative_path,
};
use crate::ids::EpisodeFileId;
use crate::media_files::detect_sample::is_sample_with_runtime;
use crate::media_files::extensions::is_video_extension;
use crate::media_files::DetectSampleResult;
use crate::models::{EpisodeFile, Language, LocalEpisode, Series};
use crate::services::imports::ImportEnv;

/// Upstream `SubtitleFileExtensions.Extensions`.
pub const SUBTITLE_EXTENSIONS: &[&str] = &[
    ".aqt", ".ass", ".idx", ".jss", ".psb", ".rt", ".smi", ".srt", ".ssa", ".sub", ".txt", ".utf",
    ".utf8", ".utf-8", ".vtt",
];

/// Whether `extension` (with the dot) is a subtitle extension, ignoring
/// case.
pub fn is_subtitle_extension(extension: &str) -> bool {
    SUBTITLE_EXTENSIONS
        .iter()
        .any(|e| e.eq_ignore_ascii_case(extension))
}

/// Upstream `SubtitleService.GetSuffix`: `[.title[ - copy] | .copy][.xx][.tags]`.
pub fn get_suffix(
    language: Language,
    copy: i32,
    language_tags: &[String],
    multiple_copies: bool,
    title: Option<&str>,
) -> String {
    let mut suffix = String::new();
    if let Some(title) = title {
        suffix.push('.');
        suffix.push_str(title);
        if multiple_copies {
            suffix.push_str(" - ");
            suffix.push_str(&copy.to_string());
        }
    } else if multiple_copies {
        suffix.push('.');
        suffix.push_str(&copy.to_string());
    }

    if language != Language::UNKNOWN {
        if let Some(code) = iso::get(language) {
            suffix.push('.');
            suffix.push_str(code.two_letter_code);
        }
    }

    if !language_tags.is_empty() {
        suffix.push('.');
        suffix.push_str(&language_tags.join("."));
    }
    suffix
}

fn starts_with_ignore_case(value: &str, prefix: &str) -> bool {
    value.to_lowercase().starts_with(&prefix.to_lowercase())
}

/// Upstream's "same name or same season and episodes" test of
/// `SubtitleService` / `OtherExtraService.ImportFiles`.
pub(crate) fn matches_episode(file: &str, local: &LocalEpisode) -> bool {
    let source_file_name = get_file_name_without_extension(&local.path);
    // Filename match
    if starts_with_ignore_case(get_file_name_without_extension(file), source_file_name) {
        return true;
    }

    // Season and episode match
    let Some(parsed) = sonarr_parser::title::parse_path(file) else {
        return false;
    };
    if parsed.episode_numbers.is_empty() {
        return false;
    }
    let Some(info) = local.file_episode_info.as_ref() else {
        tracing::debug!("No episode info for {}, cannot match {file}", local.path);
        return false;
    };
    parsed.season_number() == info.season_number() && parsed.episode_numbers == info.episode_numbers
}

/// Upstream `SubtitleService.ImportFiles`.
pub async fn import_files(
    env: &ExtrasEnv,
    series: &Series,
    local: &LocalEpisode,
    episode_file: &EpisodeFile,
    files: &[String],
    read_only: bool,
) -> Vec<SubtitleFile> {
    let mut imported = Vec::new();
    let filtered: Vec<&String> = files
        .iter()
        .filter(|f| is_subtitle_extension(get_extension(f)))
        .collect();
    if filtered.is_empty() {
        return imported;
    }

    let mut matching: Vec<String> = filtered
        .iter()
        .filter(|f| matches_episode(f, local))
        .map(|f| f.to_string())
        .collect();

    // Use any sub if only episode in folder
    if matching.is_empty() {
        if !only_episode_in_folder(env, series, &local.path).await {
            return imported;
        }
        matching.extend(filtered.iter().map(|f| f.to_string()));
        tracing::warn!(
            "Imported any available subtitle file for episode: {}",
            local.path
        );
    }

    let mut subtitle_files: Vec<SubtitleFile> = matching
        .iter()
        .map(|file| SubtitleFile {
            language: parse_subtitle_language(file),
            extension: get_extension(file).to_string(),
            language_tags: parse_language_tags(file),
            relative_path: file.clone(),
            ..Default::default()
        })
        .collect();

    // GroupBy(AggregateString), in first-seen order.
    let mut groups: Vec<(String, Vec<SubtitleFile>)> = Vec::new();
    for f in subtitle_files.drain(..) {
        let key = f.aggregate_key();
        match groups.iter_mut().find(|(k, _)| *k == key) {
            Some((_, g)) => g.push(f),
            None => groups.push((key, vec![f])),
        }
    }

    for (_, group) in groups {
        let multiple = group.len() > 1;
        let mut copy = 1;
        for file in group {
            let path = file.relative_path.clone();
            let suffix = get_suffix(file.language, copy, &file.language_tags, multiple, None);
            match import_file(
                env,
                series,
                episode_file,
                &path,
                read_only,
                &file.extension,
                Some(&suffix),
            )
            .await
            {
                Ok(done) => {
                    env.set_file_permissions(&done.full_path).await;
                    let mut row = SubtitleFile {
                        id: ExtraFileId(0),
                        series_id: done.series_id,
                        season_number: done.season_number,
                        episode_file_id: done.episode_file_id,
                        relative_path: done.relative_path,
                        extension: done.extension,
                        language: file.language,
                        language_tags: file.language_tags.clone(),
                        ..Default::default()
                    };
                    if let Err(e) = upsert(&env.ctx, std::slice::from_mut(&mut row)).await {
                        tracing::warn!("Failed to save subtitle file {path}: {e}");
                    }
                    imported.push(row);
                    copy += 1;
                }
                Err(e) => tracing::warn!("Failed to import subtitle file: {path}: {e}"),
            }
        }
    }
    imported
}

/// Whether the source folder holds no more than this one (non-sample)
/// video, so an unmatched subtitle can only belong to it.
async fn only_episode_in_folder(env: &ExtrasEnv, series: &Series, source_path: &str) -> bool {
    let Some(source_folder) = get_parent_path(source_path) else {
        return false;
    };
    let folder = source_folder.clone();
    let video_files: Vec<String> = match env.disk(move |d| d.get_files(&folder, true)).await {
        Ok(files) => files
            .into_iter()
            .filter(|f| is_video_extension(get_extension(f)))
            .collect(),
        Err(e) => {
            tracing::warn!("Unable to list {source_folder}: {e}");
            return false;
        }
    };
    if video_files.len() > 2 {
        return false;
    }

    // Filter out samples
    let media_info = crate::services::imports::env::media_info_provider(&env.ctx);
    let mut not_samples = 0;
    for file in &video_files {
        let runtime = if crate::media_files::detect_sample::is_sample_by_path(file, false)
            == DetectSampleResult::Indeterminate
        {
            media_info.media_info(file).await.map(|m| m.run_time)
        } else {
            None
        };
        if is_sample_with_runtime(series, file, false, || runtime) != DetectSampleResult::Sample {
            not_samples += 1;
        }
    }
    not_samples == 1
}

/// Upstream `SubtitleService.MoveFilesAfterRename`.
pub async fn move_files_after_rename(
    env: &ExtrasEnv,
    series: &Series,
    episode_files: &[EpisodeFile],
) -> ExtrasResult<Vec<SubtitleFile>> {
    use super::files::ExtraKind;
    let subtitle_files = SubtitleFile::by_series(&env.ctx, series.id).await?;
    let mut moved = Vec::new();

    for episode_file in episode_files {
        let mut groups: Vec<(String, Vec<SubtitleFile>)> = Vec::new();
        for f in subtitle_files
            .iter()
            .filter(|s| s.episode_file_id == episode_file.id)
        {
            let key = f.aggregate_key();
            match groups.iter_mut().find(|(k, _)| *k == key) {
                Some((_, g)) => g.push(f.clone()),
                None => groups.push((key, vec![f.clone()])),
            }
        }

        for (_, group) in groups {
            let multiple = group.len() > 1;
            let mut copy = group.first().map(|f| f.copy).unwrap_or(0);
            let mut ordered = group;
            ordered.sort_by_key(|s| -s.copy);
            for mut subtitle in ordered {
                if multiple && subtitle.copy == 0 {
                    copy += 1;
                    subtitle.copy = copy;
                }
                let suffix = get_suffix(
                    subtitle.language,
                    subtitle.copy,
                    &subtitle.language_tags,
                    multiple,
                    subtitle.title.as_deref(),
                );
                if let Some(new_relative) = move_file(
                    env,
                    series,
                    episode_file,
                    &subtitle.relative_path,
                    &subtitle.extension,
                    Some(&suffix),
                )
                .await
                {
                    subtitle.relative_path = new_relative;
                    moved.push(subtitle);
                }
            }
        }
    }

    upsert(&env.ctx, &mut moved).await?;
    Ok(moved)
}

/// Upstream `AggregateSubtitleInfo.CleanSubtitleTitleInfo`: a subtitle
/// "title" that is really part of the episode file's name is dropped, as
/// are tags that appear in it.
pub fn clean_subtitle_title_info(
    episode_file: &EpisodeFile,
    path: &str,
    file_name_before_rename: Option<&str>,
) -> SubtitleTitleInfo {
    let mut info = parse_subtitle_language_information(path);
    let episode_file_title = get_file_name_without_extension(
        file_name_before_rename.unwrap_or(&episode_file.relative_path),
    )
    .to_string();
    let original_title = episode_file
        .original_file_path
        .as_deref()
        .map(get_file_name_without_extension)
        .unwrap_or("")
        .to_string();

    let contains =
        |haystack: &str, needle: &str| haystack.to_lowercase().contains(&needle.to_lowercase());

    if info.title_first {
        if let Some(raw) = info.raw_title.clone() {
            if contains(&episode_file_title, &raw) || contains(&original_title, &raw) {
                tracing::debug!(
                    "Subtitle title '{raw}' is in episode file title '{episode_file_title}'. Removing from subtitle title."
                );
                info = parse_basic_subtitle(path);
            }
        }
    }

    let cleaned: Vec<String> = info
        .language_tags
        .iter()
        .filter(|t| !contains(&episode_file_title, t))
        .cloned()
        .collect();
    if cleaned.len() != info.language_tags.len() {
        tracing::debug!(
            "Removed language tags from subtitle title '{}'.",
            info.raw_title.as_deref().unwrap_or("")
        );
        info.language_tags = cleaned;
    }
    info
}

/// Upstream `ExistingSubtitleImporter.ProcessFiles`.
pub async fn process_existing(
    env: &ExtrasEnv,
    import_env: &ImportEnv,
    series: &Series,
    files_on_disk: &[String],
    imported_files: &[String],
    file_name_before_rename: Option<&str>,
    episode_files: &HashMap<EpisodeFileId, EpisodeFile>,
) -> ExtrasResult<Vec<SubtitleFile>> {
    tracing::debug!("Looking for existing subtitle files in {}", series.path);
    let filter = filter_and_clean::<SubtitleFile>(
        &env.ctx,
        series,
        files_on_disk,
        imported_files,
        file_name_before_rename.is_some(),
    )
    .await?;

    let mut subtitle_files = Vec::new();
    for possible in &filter.files_on_disk {
        let extension = get_extension(possible).to_string();
        if !is_subtitle_extension(&extension) {
            continue;
        }
        let Some(Augmented {
            season_number,
            episode_file_id,
        }) = augment_extra(
            import_env,
            series,
            possible,
            file_name_before_rename,
            "Subtitle",
        )
        .await
        else {
            continue;
        };

        // AggregateSubtitleInfo
        let info = episode_files
            .get(&episode_file_id)
            .map(|f| clean_subtitle_title_info(f, possible, file_name_before_rename));

        let Ok(relative_path) = get_relative_path(&series.path, possible) else {
            continue;
        };
        subtitle_files.push(SubtitleFile {
            series_id: series.id,
            season_number,
            episode_file_id,
            relative_path,
            language: info
                .as_ref()
                .map(|i| i.language)
                .unwrap_or(Language::UNKNOWN),
            language_tags: info
                .as_ref()
                .map(|i| i.language_tags.clone())
                .unwrap_or_default(),
            title: info.as_ref().and_then(|i| i.title.clone()),
            copy: info.as_ref().map(|i| i.copy).unwrap_or(0),
            extension,
            ..Default::default()
        });
    }

    tracing::info!("Found {} existing subtitle files", subtitle_files.len());
    upsert(&env.ctx, &mut subtitle_files).await?;

    // Return files that were just imported along with files that were
    // previously imported so previously imported files aren't imported twice
    let mut all = subtitle_files;
    all.extend(filter.previously_imported);
    Ok(all)
}

/// The absolute path of a subtitle row.
pub fn full_path(series: &Series, file: &SubtitleFile) -> String {
    combine(&series.path, &file.relative_path)
}
