//! Upstream `Extras/Others/**`: `OtherExtraService` (any other wanted
//! extension, e.g. a scene `.nfo` or `.jpg`), `ExistingOtherExtraImporter`
//! and `OtherExtraFileRenamer`.

use super::existing::{augment_extra, filter_and_clean, Augmented};
use super::files::{
    find_other_by_path, import_file, move_file, upsert, ExtraFileId, ExtraKind, OtherExtraFile,
};
use super::subtitles::matches_episode;
use super::{ExtrasEnv, ExtrasResult};
use crate::disk::path_ext::{get_directory_name, get_extension, get_relative_path};
use crate::models::{EpisodeFile, LocalEpisode, Series};
use crate::services::imports::ImportEnv;

/// Upstream `OtherExtraService.ImportFiles`.
pub async fn import_files(
    env: &ExtrasEnv,
    series: &Series,
    local: &LocalEpisode,
    episode_file: &EpisodeFile,
    files: &[String],
    read_only: bool,
) -> Vec<OtherExtraFile> {
    let mut imported = Vec::new();
    let mut matching = Vec::new();
    let mut has_nfo = false;

    for file in files {
        // Filter out duplicate NFO files
        if file.to_lowercase().ends_with(".nfo") {
            if has_nfo {
                continue;
            }
            has_nfo = true;
        }
        if matches_episode(file, local) {
            matching.push(file.clone());
        }
    }

    for file in matching {
        let extension = get_extension(&file).to_string();
        match import_file(
            env,
            series,
            episode_file,
            &file,
            read_only,
            &extension,
            None,
        )
        .await
        {
            Ok(done) => {
                env.set_file_permissions(&done.full_path).await;
                let mut row = OtherExtraFile {
                    id: ExtraFileId(0),
                    series_id: done.series_id,
                    season_number: done.season_number,
                    episode_file_id: done.episode_file_id,
                    relative_path: done.relative_path,
                    extension: done.extension,
                    ..Default::default()
                };
                if let Err(e) = upsert(&env.ctx, std::slice::from_mut(&mut row)).await {
                    tracing::warn!("Failed to save extra file {file}: {e}");
                }
                imported.push(row);
            }
            Err(e) => tracing::warn!("Failed to import extra file: {file}: {e}"),
        }
    }
    imported
}

/// Upstream `OtherExtraService.MoveFilesAfterRename`.
pub async fn move_files_after_rename(
    env: &ExtrasEnv,
    series: &Series,
    episode_files: &[EpisodeFile],
) -> ExtrasResult<Vec<OtherExtraFile>> {
    let extra_files = OtherExtraFile::by_series(&env.ctx, series.id).await?;
    let mut moved = Vec::new();
    for episode_file in episode_files {
        for extra in extra_files
            .iter()
            .filter(|e| e.episode_file_id == episode_file.id)
        {
            if let Some(new_relative) = move_file(
                env,
                series,
                episode_file,
                &extra.relative_path,
                &extra.extension,
                None,
            )
            .await
            {
                let mut extra = extra.clone();
                extra.relative_path = new_relative;
                moved.push(extra);
            }
        }
    }
    upsert(&env.ctx, &mut moved).await?;
    Ok(moved)
}

/// Upstream `ExistingOtherExtraImporter.ProcessFiles`.
pub async fn process_existing(
    env: &ExtrasEnv,
    import_env: &ImportEnv,
    series: &Series,
    files_on_disk: &[String],
    imported_files: &[String],
    file_name_before_rename: Option<&str>,
) -> ExtrasResult<Vec<OtherExtraFile>> {
    tracing::debug!("Looking for existing extra files in {}", series.path);
    let filter = filter_and_clean::<OtherExtraFile>(
        &env.ctx,
        series,
        files_on_disk,
        imported_files,
        file_name_before_rename.is_some(),
    )
    .await?;

    let mut extra_files = Vec::new();
    for possible in &filter.files_on_disk {
        let extension = get_extension(possible).to_string();
        if extension.trim().is_empty() {
            tracing::debug!("No extension for file: {possible}");
            continue;
        }
        let Some(Augmented {
            season_number,
            episode_file_id,
        }) = augment_extra(import_env, series, possible, None, "Extra").await
        else {
            continue;
        };
        let Ok(relative_path) = get_relative_path(&series.path, possible) else {
            continue;
        };
        extra_files.push(OtherExtraFile {
            series_id: series.id,
            season_number,
            episode_file_id,
            relative_path,
            extension,
            ..Default::default()
        });
    }

    tracing::info!("Found {} existing other extra files", extra_files.len());
    upsert(&env.ctx, &mut extra_files).await?;

    let mut all = extra_files;
    all.extend(filter.previously_imported);
    Ok(all)
}

/// Upstream `OtherExtraFileRenamer.RenameOtherExtraFile`: before a
/// metadata file is written to `path`, an other-extra file tracked there
/// (e.g. an imported scene `.nfo`) is renamed to `<name>-orig` instead of
/// being overwritten; an older `-orig` it would replace goes to the
/// recycle bin first.
pub async fn rename_other_extra_file(env: &ExtrasEnv, series: &Series, path: &str) {
    if let Err(e) = rename_inner(env, series, path).await {
        tracing::warn!("Unable to rename extra file {path}: {e}");
    }
}

async fn rename_inner(env: &ExtrasEnv, series: &Series, path: &str) -> ExtrasResult<()> {
    if !env.file_exists(path).await {
        return Ok(());
    }
    let relative_path = get_relative_path(&series.path, path)?;
    let Some(mut extra) = find_other_by_path(&env.ctx, series.id, &relative_path).await? else {
        return Ok(());
    };
    let new_path = format!("{path}-orig");

    // Recycle an existing -orig file.
    remove_other_extra_file(env, series, &new_path).await?;

    // Rename the file to .*-orig
    let (from, to) = (path.to_string(), new_path.clone());
    env.disk(move |d| d.move_file(&from, &to, false)).await?;
    extra.relative_path = format!("{relative_path}-orig");
    extra.extension.push_str("-orig");
    upsert(&env.ctx, std::slice::from_mut(&mut extra)).await?;
    Ok(())
}

async fn remove_other_extra_file(env: &ExtrasEnv, series: &Series, path: &str) -> ExtrasResult<()> {
    if !env.file_exists(path).await {
        return Ok(());
    }
    let relative_path = get_relative_path(&series.path, path)?;
    if find_other_by_path(&env.ctx, series.id, &relative_path)
        .await?
        .is_some()
    {
        let subfolder = get_directory_name(&relative_path).unwrap_or_default();
        env.recycle_file(path, &subfolder).await?;
    }
    Ok(())
}
