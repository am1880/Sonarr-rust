//! Shared mapping for the episode, episode file, calendar and wanted
//! controllers (upstream `EpisodeControllerWithSignalR.MapToResource` and
//! `EpisodeFileResourceMapper`).

use std::collections::BTreeMap;

use axum::http::StatusCode;
use serde::Serialize;
use sonarr_core::app::{AppContext, ResourceAction, ResourceEvent};
use sonarr_core::ids::{EpisodeFileId, SeriesId};
use sonarr_core::models::{CustomFormat, Episode, EpisodeFile, Series};
use sonarr_core::naming::media_info_format as mif;
use sonarr_core::services::episodes::{
    EpisodeError, EpisodeFileCalculator, EpisodeFileService, EpisodeService, PagingSpec,
    SortDirection as DbSortDirection,
};

use crate::error::{ApiError, ApiResult};
use crate::paging::PagingRequest;
use crate::resources::mappers::{
    episode_file_resource, episode_resource, media_cover, series_resource, EpisodeFileExtras,
    MediaInfoFormats,
};
use crate::resources::{CustomFormatResource, EpisodeFileResource, EpisodeResource, SortDirection};

/// SignalR resource name of episodes.
pub const EPISODE: &str = "episode";
/// SignalR resource name of episode files.
pub const EPISODE_FILE: &str = "episodefile";

impl From<EpisodeError> for ApiError {
    fn from(e: EpisodeError) -> Self {
        match e {
            EpisodeError::NotFound { .. } => ApiError::ModelNotFound(e.to_string()),
            EpisodeError::Conflict(message) => ApiError::Client {
                status: StatusCode::CONFLICT,
                message,
            },
            EpisodeError::Disk(message) => ApiError::Client {
                status: StatusCode::INTERNAL_SERVER_ERROR,
                message,
            },
            EpisodeError::Invalid(message) => ApiError::BadRequest(message),
            EpisodeError::InvalidOperation(message) => ApiError::InvalidOperation(message),
            EpisodeError::Db(db) => ApiError::Internal(db.to_string()),
        }
    }
}

/// Broadcasts a resource change to UI clients.
pub fn publish<T: Serialize>(ctx: &AppContext, name: &str, action: ResourceAction, resource: &T) {
    ctx.events().publish(ResourceEvent {
        name: name.to_string(),
        action,
        resource: serde_json::to_value(resource).ok(),
    });
}

/// Broadcasts a deletion (`BroadcastResourceChange(Deleted, id)`: the
/// resource is `{"id": id}`).
pub fn publish_deleted(ctx: &AppContext, name: &str, id: i32) {
    ctx.events().publish(ResourceEvent {
        name: name.to_string(),
        action: ResourceAction::Deleted,
        resource: Some(serde_json::json!({ "id": id })),
    });
}

/// `MediaInfoFormatter` values for a file's media info.
fn media_info_formats(file: &EpisodeFile) -> Option<MediaInfoFormats> {
    let mi = file.media_info.as_ref()?;
    let scene_name = file.scene_name.as_deref().unwrap_or_default();
    let primary = mi.primary_audio_stream();
    let some = |s: String| Some(s);
    Some(MediaInfoFormats {
        audio_channels: mif::format_audio_channels(primary),
        audio_codec: some(mif::format_audio_codec(primary, scene_name)),
        video_codec: some(mif::format_video_codec(
            Some(mi),
            file.scene_name.as_deref(),
        )),
        video_dynamic_range: some(mif::format_video_dynamic_range(mi)),
        video_dynamic_range_type: some(mif::format_video_dynamic_range_type(mi)),
    })
}

/// `CustomFormatResourceMapper.ToResource(includeDetails: false)`: id and
/// name only.
pub fn custom_format_refs(formats: &[CustomFormat]) -> Vec<CustomFormatResource> {
    formats
        .iter()
        .map(|cf| CustomFormatResource {
            id: cf.id.get(),
            name: Some(cf.name.clone()),
            include_custom_format_when_renaming: None,
            specifications: None,
        })
        .collect()
}

/// `EpisodeFileResourceMapper.ToResource(series, upgradableSpecification,
/// formatCalculator)`.
pub fn file_resource(
    file: &EpisodeFile,
    series: &Series,
    calc: &EpisodeFileCalculator,
) -> EpisodeFileResource {
    let details = calc.details(file, series);
    let extras = EpisodeFileExtras {
        quality_cutoff_not_met: details.quality_cutoff_not_met,
        custom_formats: custom_format_refs(&details.custom_formats),
        custom_format_score: details.custom_format_score,
        media_info: media_info_formats(file),
    };
    episode_file_resource(file, &series.path, &extras)
}

/// Resources of several files (series loaded once per series id).
pub async fn file_resources(
    ctx: &AppContext,
    files: &[EpisodeFile],
) -> ApiResult<Vec<EpisodeFileResource>> {
    if files.is_empty() {
        return Ok(Vec::new());
    }
    let calc = EpisodeFileCalculator::load(ctx).await?;
    let service = EpisodeFileService::new(ctx);
    let mut series: BTreeMap<SeriesId, Series> = BTreeMap::new();
    let mut out = Vec::with_capacity(files.len());
    for file in files {
        if let std::collections::btree_map::Entry::Vacant(entry) = series.entry(file.series_id) {
            entry.insert(service.series(file.series_id).await?);
        }
        if let Some(s) = series.get(&file.series_id) {
            out.push(file_resource(file, s, &calc));
        }
    }
    Ok(out)
}

/// What to embed in episode resources.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Includes {
    pub series: bool,
    pub episode_file: bool,
    pub images: bool,
}

impl Includes {
    /// `GetResourceById`: everything.
    pub const ALL: Includes = Includes {
        series: true,
        episode_file: true,
        images: true,
    };

    fn any(self) -> bool {
        self.series || self.episode_file || self.images
    }
}

/// `MapToResource(episodes, includeSeries, includeEpisodeFile,
/// includeImages)`. `known` holds series already loaded (e.g. by a joined
/// query); others are loaded by id.
pub async fn episode_resources(
    ctx: &AppContext,
    episodes: &[Episode],
    mut known: BTreeMap<SeriesId, Series>,
    files: BTreeMap<EpisodeFileId, EpisodeFile>,
    includes: Includes,
) -> ApiResult<Vec<EpisodeResource>> {
    let mut out: Vec<EpisodeResource> = episodes.iter().map(episode_resource).collect();
    if !includes.any() {
        return Ok(out);
    }

    let episode_service = EpisodeService::new(ctx);
    let missing: Vec<SeriesId> = episodes
        .iter()
        .map(|e| e.series_id)
        .filter(|id| !known.contains_key(id))
        .collect();
    if !missing.is_empty() {
        known.extend(episode_service.series_for(&missing).await?);
    }

    let mut files = files;
    let (calc, needed): (Option<EpisodeFileCalculator>, Vec<EpisodeFileId>) =
        if includes.episode_file {
            let needed: Vec<EpisodeFileId> = episodes
                .iter()
                .filter(|e| e.has_file() && !files.contains_key(&e.episode_file_id))
                .map(|e| e.episode_file_id)
                .collect();
            (Some(EpisodeFileCalculator::load(ctx).await?), needed)
        } else {
            (None, Vec::new())
        };
    if !needed.is_empty() {
        for f in EpisodeFileService::new(ctx).get_many(&needed).await? {
            files.insert(f.id, f);
        }
    }

    for (episode, resource) in episodes.iter().zip(out.iter_mut()) {
        let Some(series) = known.get(&episode.series_id) else {
            return Err(EpisodeError::NotFound {
                entity: "Series",
                id: episode.series_id.get(),
            }
            .into());
        };
        if includes.series {
            resource.series = Some(series_resource(series, false));
        }
        if let (Some(calc), true) = (&calc, episode.has_file()) {
            if let Some(file) = files.get(&episode.episode_file_id) {
                resource.episode_file = Some(file_resource(file, series, calc));
            }
        }
        if includes.images {
            resource.images = Some(episode.images.iter().map(media_cover).collect());
        }
    }
    Ok(out)
}

/// One episode resource (`MapToResource(episode, ...)`).
pub async fn episode_resource_with(
    ctx: &AppContext,
    episode: &Episode,
    includes: Includes,
) -> ApiResult<EpisodeResource> {
    let mut list = episode_resources(
        ctx,
        std::slice::from_ref(episode),
        BTreeMap::new(),
        BTreeMap::new(),
        includes,
    )
    .await?;
    list.pop()
        .ok_or_else(|| ApiError::Internal("episode mapping produced no resource".into()))
}

/// Broadcasts episodes as `GetResourceById` would build them.
pub async fn publish_episodes(ctx: &AppContext, episodes: &[Episode]) -> ApiResult<()> {
    let resources = episode_resources(
        ctx,
        episodes,
        BTreeMap::new(),
        BTreeMap::new(),
        Includes::ALL,
    )
    .await?;
    for r in &resources {
        publish(ctx, EPISODE, ResourceAction::Updated, r);
    }
    Ok(())
}

/// Sort keys of the wanted endpoints.
pub const WANTED_SORT_KEYS: &[&str] = &[
    "episodes.airDateUtc",
    "episodes.lastSearchTime",
    "series.sortTitle",
];

/// `MapToPagingSpec` for the wanted endpoints, plus the database spec.
pub fn wanted_spec(request: &PagingRequest) -> (crate::paging::PagingSpec, PagingSpec) {
    let spec = request.to_spec(
        WANTED_SORT_KEYS,
        "episodes.airDateUtc",
        SortDirection::Ascending,
    );
    let db = PagingSpec {
        page: i64::from(spec.page),
        page_size: i64::from(spec.page_size),
        sort_key: Some(spec.sort_key.clone()),
        sort_direction: match spec.sort_direction {
            SortDirection::Descending => DbSortDirection::Descending,
            SortDirection::Ascending => DbSortDirection::Ascending,
            SortDirection::Default => DbSortDirection::Default,
        },
    };
    (spec, db)
}
