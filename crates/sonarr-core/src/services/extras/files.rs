//! Upstream `Extras/Files/**`: the three kinds of extra file
//! (`OtherExtraFile`, `SubtitleFile`, `MetadataFile`), their repositories
//! (`ExtraFileService`) and the `ExtraFileManager` base behaviour (naming
//! an extra after its episode file, transferring and renaming it).

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use sonarr_db::encoding::StringList;
use sonarr_db::repositories::media::{
    ExtraFileRepository, ExtraFileRow, MetadataFileRepository, MetadataFileRow,
    SubtitleFileRepository, SubtitleFileRow,
};

use super::{ExtrasEnv, ExtrasResult};
use crate::app::AppContext;
use crate::disk::path_ext::{
    combine, get_directory_name, get_file_name_without_extension, get_relative_path,
    path_not_equals,
};
use crate::disk::TransferMode;
use crate::ids::{EpisodeFileId, SeriesId};
use crate::media_files::moving::select_transfer_mode;
use crate::models::{EpisodeFile, Language, Series};

/// Id of an extra file row (`ExtraFiles`, `SubtitleFiles` or
/// `MetadataFiles`, depending on the kind).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct ExtraFileId(pub i32);

impl ExtraFileId {
    pub const fn get(self) -> i32 {
        self.0
    }
}

impl std::fmt::Display for ExtraFileId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

/// Upstream `OtherExtraFile` (`ExtraFiles`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct OtherExtraFile {
    pub id: ExtraFileId,
    pub series_id: SeriesId,
    pub season_number: i32,
    pub episode_file_id: EpisodeFileId,
    /// Relative to the series folder.
    pub relative_path: String,
    /// With the dot, e.g. `.nfo`.
    pub extension: String,
    pub added: DateTime<Utc>,
    pub last_updated: DateTime<Utc>,
}

/// Upstream `SubtitleFile` (`SubtitleFiles`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SubtitleFile {
    pub id: ExtraFileId,
    pub series_id: SeriesId,
    pub season_number: i32,
    pub episode_file_id: EpisodeFileId,
    pub relative_path: String,
    pub extension: String,
    pub added: DateTime<Utc>,
    pub last_updated: DateTime<Utc>,
    pub language: Language,
    /// e.g. `["forced", "sdh"]`.
    pub language_tags: Vec<String>,
    pub title: Option<String>,
    pub copy: i32,
}

impl SubtitleFile {
    /// Upstream `AggregateString`: what groups copies of one subtitle.
    pub fn aggregate_key(&self) -> String {
        format!(
            "{}{}{}{}",
            self.language.name,
            self.title.as_deref().unwrap_or(""),
            self.language_tags.join("."),
            self.extension
        )
    }
}

/// Upstream `MetadataType`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum MetadataType {
    #[default]
    Unknown = 0,
    SeriesMetadata = 1,
    EpisodeMetadata = 2,
    SeriesImage = 3,
    SeasonImage = 4,
    EpisodeImage = 5,
}

impl MetadataType {
    pub fn from_i32(value: i32) -> Self {
        match value {
            1 => Self::SeriesMetadata,
            2 => Self::EpisodeMetadata,
            3 => Self::SeriesImage,
            4 => Self::SeasonImage,
            5 => Self::EpisodeImage,
            _ => Self::Unknown,
        }
    }

    pub fn as_i32(self) -> i32 {
        self as i32
    }
}

/// Upstream `MetadataFile` (`MetadataFiles`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct MetadataFile {
    pub id: ExtraFileId,
    pub series_id: SeriesId,
    pub season_number: Option<i32>,
    pub episode_file_id: Option<EpisodeFileId>,
    pub relative_path: String,
    pub extension: String,
    pub added: DateTime<Utc>,
    pub last_updated: DateTime<Utc>,
    /// SHA-256 (lower-case hex) of what was written.
    pub hash: Option<String>,
    /// The consumer's class name, e.g. `XbmcMetadata`.
    pub consumer: String,
    pub metadata_type: MetadataType,
}

/// What every kind of extra file shares (upstream `ExtraFile` and
/// `IExtraFileService<T>`).
#[async_trait]
pub trait ExtraKind: Sized + Clone + Send + Sync + 'static {
    /// For log messages.
    const KIND: &'static str;

    fn id(&self) -> ExtraFileId;
    fn relative_path(&self) -> &str;
    fn set_timestamps(&mut self, now: DateTime<Utc>);

    async fn by_series(ctx: &AppContext, series_id: SeriesId) -> ExtrasResult<Vec<Self>>;
    async fn by_episode_file(ctx: &AppContext, id: EpisodeFileId) -> ExtrasResult<Vec<Self>>;
    /// Inserts new rows (id 0, assigning their ids) and updates the rest.
    async fn save(ctx: &AppContext, files: &mut [Self]) -> ExtrasResult<()>;
    async fn delete_many(ctx: &AppContext, ids: &[ExtraFileId]) -> ExtrasResult<()>;
}

/// Upstream `ExtraFileService.Upsert`: stamps `LastUpdated` (and `Added`
/// for new rows), then saves.
pub async fn upsert<T: ExtraKind>(ctx: &AppContext, files: &mut [T]) -> ExtrasResult<()> {
    if files.is_empty() {
        return Ok(());
    }
    let now = Utc::now();
    for f in files.iter_mut() {
        f.set_timestamps(now);
    }
    T::save(ctx, files).await
}

macro_rules! save_rows {
    ($repo:expr, $files:expr, $to_row:expr) => {{
        let repo = $repo;
        let files = $files;
        let new_rows: Vec<_> = files.iter().filter(|f| f.id.0 == 0).map($to_row).collect();
        let existing: Vec<_> = files.iter().filter(|f| f.id.0 > 0).map($to_row).collect();
        let ids = repo.insert_many(&new_rows).await?;
        let mut ids = ids.into_iter();
        for f in files.iter_mut().filter(|f| f.id.0 == 0) {
            if let Some(id) = ids.next() {
                f.id = ExtraFileId(id);
            }
        }
        repo.update_many(&existing).await?;
        Ok(())
    }};
}

fn stamp(id: ExtraFileId, added: &mut DateTime<Utc>, last: &mut DateTime<Utc>, now: DateTime<Utc>) {
    *last = now;
    if id.0 == 0 {
        *added = now;
    }
}

// ---- OtherExtraFile ---------------------------------------------------------

fn other_from_row(r: ExtraFileRow) -> OtherExtraFile {
    OtherExtraFile {
        id: ExtraFileId(r.id),
        series_id: SeriesId::new(r.series_id),
        season_number: r.season_number,
        episode_file_id: EpisodeFileId::new(r.episode_file_id),
        relative_path: r.relative_path,
        extension: r.extension,
        added: r.added,
        last_updated: r.last_updated,
    }
}

fn other_to_row(f: &OtherExtraFile) -> ExtraFileRow {
    ExtraFileRow {
        id: f.id.0,
        series_id: f.series_id.get(),
        season_number: f.season_number,
        episode_file_id: f.episode_file_id.get(),
        relative_path: f.relative_path.clone(),
        extension: f.extension.clone(),
        added: f.added,
        last_updated: f.last_updated,
    }
}

#[async_trait]
impl ExtraKind for OtherExtraFile {
    const KIND: &'static str = "extra";

    fn id(&self) -> ExtraFileId {
        self.id
    }
    fn relative_path(&self) -> &str {
        &self.relative_path
    }
    fn set_timestamps(&mut self, now: DateTime<Utc>) {
        stamp(self.id, &mut self.added, &mut self.last_updated, now);
    }

    async fn by_series(ctx: &AppContext, series_id: SeriesId) -> ExtrasResult<Vec<Self>> {
        Ok(ExtraFileRepository::new(ctx.main_db().pool())
            .get_files_by_series(series_id.get())
            .await?
            .into_iter()
            .map(other_from_row)
            .collect())
    }

    async fn by_episode_file(ctx: &AppContext, id: EpisodeFileId) -> ExtrasResult<Vec<Self>> {
        Ok(ExtraFileRepository::new(ctx.main_db().pool())
            .get_files_by_episode_file(id.get())
            .await?
            .into_iter()
            .map(other_from_row)
            .collect())
    }

    async fn save(ctx: &AppContext, files: &mut [Self]) -> ExtrasResult<()> {
        save_rows!(
            ExtraFileRepository::new(ctx.main_db().pool()),
            files,
            other_to_row
        )
    }

    async fn delete_many(ctx: &AppContext, ids: &[ExtraFileId]) -> ExtrasResult<()> {
        let ids: Vec<i32> = ids.iter().map(|i| i.0).collect();
        Ok(ExtraFileRepository::new(ctx.main_db().pool())
            .delete_many(&ids)
            .await?)
    }
}

/// `OtherExtraFileService.FindByPath`.
pub async fn find_other_by_path(
    ctx: &AppContext,
    series_id: SeriesId,
    relative_path: &str,
) -> ExtrasResult<Option<OtherExtraFile>> {
    Ok(ExtraFileRepository::new(ctx.main_db().pool())
        .find_by_path(series_id.get(), relative_path)
        .await?
        .map(other_from_row))
}

// ---- SubtitleFile -----------------------------------------------------------

fn subtitle_from_row(r: SubtitleFileRow) -> SubtitleFile {
    SubtitleFile {
        id: ExtraFileId(r.id),
        series_id: SeriesId::new(r.series_id),
        season_number: r.season_number,
        episode_file_id: EpisodeFileId::new(r.episode_file_id),
        relative_path: r.relative_path,
        extension: r.extension,
        added: r.added,
        last_updated: r.last_updated,
        language: Language::find_by_id(r.language).unwrap_or(Language::UNKNOWN),
        language_tags: r.language_tags.0,
        title: r.title,
        copy: r.copy,
    }
}

fn subtitle_to_row(f: &SubtitleFile) -> SubtitleFileRow {
    SubtitleFileRow {
        id: f.id.0,
        series_id: f.series_id.get(),
        season_number: f.season_number,
        episode_file_id: f.episode_file_id.get(),
        relative_path: f.relative_path.clone(),
        extension: f.extension.clone(),
        added: f.added,
        last_updated: f.last_updated,
        language: f.language.id,
        language_tags: StringList(f.language_tags.clone()),
        title: f.title.clone(),
        copy: f.copy,
    }
}

#[async_trait]
impl ExtraKind for SubtitleFile {
    const KIND: &'static str = "subtitle";

    fn id(&self) -> ExtraFileId {
        self.id
    }
    fn relative_path(&self) -> &str {
        &self.relative_path
    }
    fn set_timestamps(&mut self, now: DateTime<Utc>) {
        stamp(self.id, &mut self.added, &mut self.last_updated, now);
    }

    async fn by_series(ctx: &AppContext, series_id: SeriesId) -> ExtrasResult<Vec<Self>> {
        Ok(SubtitleFileRepository::new(ctx.main_db().pool())
            .get_files_by_series(series_id.get())
            .await?
            .into_iter()
            .map(subtitle_from_row)
            .collect())
    }

    async fn by_episode_file(ctx: &AppContext, id: EpisodeFileId) -> ExtrasResult<Vec<Self>> {
        Ok(SubtitleFileRepository::new(ctx.main_db().pool())
            .get_files_by_episode_file(id.get())
            .await?
            .into_iter()
            .map(subtitle_from_row)
            .collect())
    }

    async fn save(ctx: &AppContext, files: &mut [Self]) -> ExtrasResult<()> {
        save_rows!(
            SubtitleFileRepository::new(ctx.main_db().pool()),
            files,
            subtitle_to_row
        )
    }

    async fn delete_many(ctx: &AppContext, ids: &[ExtraFileId]) -> ExtrasResult<()> {
        let ids: Vec<i32> = ids.iter().map(|i| i.0).collect();
        Ok(SubtitleFileRepository::new(ctx.main_db().pool())
            .delete_many(&ids)
            .await?)
    }
}

// ---- MetadataFile -----------------------------------------------------------

fn metadata_from_row(r: MetadataFileRow) -> MetadataFile {
    MetadataFile {
        id: ExtraFileId(r.id),
        series_id: SeriesId::new(r.series_id),
        season_number: r.season_number,
        episode_file_id: r.episode_file_id.map(EpisodeFileId::new),
        relative_path: r.relative_path,
        extension: r.extension,
        added: r.added,
        last_updated: r.last_updated,
        hash: r.hash,
        consumer: r.consumer,
        metadata_type: MetadataType::from_i32(r.metadata_type),
    }
}

fn metadata_to_row(f: &MetadataFile) -> MetadataFileRow {
    MetadataFileRow {
        id: f.id.0,
        series_id: f.series_id.get(),
        consumer: f.consumer.clone(),
        metadata_type: f.metadata_type.as_i32(),
        relative_path: f.relative_path.clone(),
        last_updated: f.last_updated,
        season_number: f.season_number,
        episode_file_id: f.episode_file_id.map(|i| i.get()),
        hash: f.hash.clone(),
        added: f.added,
        extension: f.extension.clone(),
    }
}

#[async_trait]
impl ExtraKind for MetadataFile {
    const KIND: &'static str = "metadata";

    fn id(&self) -> ExtraFileId {
        self.id
    }
    fn relative_path(&self) -> &str {
        &self.relative_path
    }
    fn set_timestamps(&mut self, now: DateTime<Utc>) {
        stamp(self.id, &mut self.added, &mut self.last_updated, now);
    }

    async fn by_series(ctx: &AppContext, series_id: SeriesId) -> ExtrasResult<Vec<Self>> {
        Ok(MetadataFileRepository::new(ctx.main_db().pool())
            .get_files_by_series(series_id.get())
            .await?
            .into_iter()
            .map(metadata_from_row)
            .collect())
    }

    async fn by_episode_file(ctx: &AppContext, id: EpisodeFileId) -> ExtrasResult<Vec<Self>> {
        Ok(MetadataFileRepository::new(ctx.main_db().pool())
            .get_files_by_episode_file(id.get())
            .await?
            .into_iter()
            .map(metadata_from_row)
            .collect())
    }

    async fn save(ctx: &AppContext, files: &mut [Self]) -> ExtrasResult<()> {
        save_rows!(
            MetadataFileRepository::new(ctx.main_db().pool()),
            files,
            metadata_to_row
        )
    }

    async fn delete_many(ctx: &AppContext, ids: &[ExtraFileId]) -> ExtrasResult<()> {
        let ids: Vec<i32> = ids.iter().map(|i| i.0).collect();
        Ok(MetadataFileRepository::new(ctx.main_db().pool())
            .delete_many(&ids)
            .await?)
    }
}

// ---- ExtraFileService.Handle(EpisodeFileDeletedEvent) --------------------------

/// Recycles the extras of a deleted episode file (when `series` is given)
/// and deletes their rows. Rows of files that could not be recycled are
/// kept, so the file stays tracked.
pub async fn delete_for_episode_file<T: ExtraKind>(
    env: &ExtrasEnv,
    series: Option<&Series>,
    episode_file: &EpisodeFile,
) {
    let extras = match T::by_episode_file(&env.ctx, episode_file.id).await {
        Ok(e) => e,
        Err(e) => {
            tracing::warn!(
                "Unable to load {} files of {}: {e}",
                T::KIND,
                episode_file.relative_path
            );
            return;
        }
    };
    let mut delete = Vec::new();
    for extra in extras {
        if let Some(series) = series {
            let path = combine(&series.path, extra.relative_path());
            if env.file_exists(&path).await {
                // Send to the recycling bin so they can be recovered if necessary
                if let Err(e) = env.recycle_series_file(series, &path).await {
                    tracing::warn!("Unable to recycle {} file {path}: {e}", T::KIND);
                    continue;
                }
            }
        }
        delete.push(extra.id());
    }
    tracing::debug!(
        "Deleting {} files from database for episode file: {}",
        T::KIND,
        episode_file.relative_path
    );
    if let Err(e) = T::delete_many(&env.ctx, &delete).await {
        tracing::warn!("Unable to delete {} rows: {e}", T::KIND);
    }
}

// ---- ExtraFileManager -------------------------------------------------------

/// The path an extra of `episode_file` gets: next to it, named after it,
/// plus `suffix` and `extension`.
pub fn extra_path_for(
    series: &Series,
    episode_file: &EpisodeFile,
    suffix: Option<&str>,
    extension: &str,
) -> String {
    let episode_path = combine(&series.path, &episode_file.relative_path);
    let folder = get_directory_name(&episode_path).unwrap_or_else(|| series.path.clone());
    let mut name = get_file_name_without_extension(&episode_file.relative_path).to_string();
    if let Some(suffix) = suffix.filter(|s| !s.trim().is_empty()) {
        name.push_str(suffix);
    }
    name.push_str(extension);
    combine(&folder, &name)
}

/// The fields `ImportFile` fills in.
#[derive(Debug, Clone, PartialEq)]
pub struct ImportedExtra {
    pub series_id: SeriesId,
    pub season_number: i32,
    pub episode_file_id: EpisodeFileId,
    pub relative_path: String,
    pub extension: String,
    /// The absolute path the file was transferred to.
    pub full_path: String,
}

/// Upstream `ExtraFileManager.ImportFile`: transfers `path` next to the
/// episode file (moving it, or copying / hard linking it when the import
/// is read-only, as the video itself), replacing what is there.
pub async fn import_file(
    env: &ExtrasEnv,
    series: &Series,
    episode_file: &EpisodeFile,
    path: &str,
    read_only: bool,
    extension: &str,
    suffix: Option<&str>,
) -> ExtrasResult<ImportedExtra> {
    let new_file_name = extra_path_for(series, episode_file, suffix, extension);
    let mode = if read_only {
        select_transfer_mode(true, env.config.copy_using_hardlinks)
    } else {
        TransferMode::MOVE
    };
    env.transfer
        .transfer_file_async(path.to_string(), new_file_name.clone(), mode, true)
        .await?;
    Ok(ImportedExtra {
        series_id: series.id,
        season_number: episode_file.season_number,
        episode_file_id: episode_file.id,
        relative_path: get_relative_path(&series.path, &new_file_name)?,
        extension: extension.to_string(),
        full_path: new_file_name,
    })
}

/// Upstream `ExtraFileManager.MoveFile`: renames an extra after its
/// episode file was renamed. Returns the new relative path when the file
/// was moved; `None` when it is already in place or the move failed (an
/// existing file at the destination is never replaced).
pub async fn move_file(
    env: &ExtrasEnv,
    series: &Series,
    episode_file: &EpisodeFile,
    relative_path: &str,
    extension: &str,
    suffix: Option<&str>,
) -> Option<String> {
    let new_file_name = extra_path_for(series, episode_file, suffix, extension);
    let existing = combine(&series.path, relative_path);
    if !path_not_equals(&new_file_name, &existing) {
        return None;
    }
    tracing::trace!("Renaming extra file: {existing} to {new_file_name}");
    let (from, to) = (existing.clone(), new_file_name.clone());
    match env.disk(move |d| d.move_file(&from, &to, false)).await {
        Ok(()) => match get_relative_path(&series.path, &new_file_name) {
            Ok(relative) => {
                tracing::trace!("Renamed extra file from: {existing}");
                Some(relative)
            }
            Err(e) => {
                tracing::warn!("Unable to move file after rename: {existing}: {e}");
                None
            }
        },
        Err(e) => {
            tracing::warn!("Unable to move file after rename: {existing}: {e}");
            None
        }
    }
}
