//! Metadata source results to domain types: the parts of upstream
//! `SkyHookProxy.MapSeries` / `MapEpisode` / `MapTranslations` that the
//! metadata crate leaves for core (clean and sort titles, ISO language
//! resolution), plus the plain field mapping.

use sonarr_metadata as meta;
use sonarr_parser::language::iso;
use sonarr_parser::Language;

use super::error::TvError;
use super::title::{clean_original_title, clean_title, normalize_sort_title};
use crate::models::{
    Actor, Episode, MediaCover, MediaCoverType, Ratings, Season, SeasonType, Series, SeriesStatus,
    SeriesTranslation, SeriesType,
};

/// The metadata language code to request for a series language (upstream
/// `IsoLanguages.Get(language) ?? IsoLanguages.Get(English)`, three-letter
/// code).
pub fn metadata_language_code(language: Language) -> &'static str {
    iso::get(language)
        .or_else(|| iso::get(Language::ENGLISH))
        .map_or(meta::DEFAULT_LANGUAGE, |l| l.three_letter_code)
}

/// Upstream `OriginalLanguage` resolution: the ISO code's language, English
/// when the code is missing, blank or unknown.
pub fn resolve_original_language(code: Option<&str>) -> Language {
    code.filter(|c| !c.trim().is_empty())
        .and_then(|c| iso::language_from_iso_code(&c.to_lowercase()))
        .unwrap_or(Language::ENGLISH)
}

/// Converts a metadata error, keeping "series not found" distinct.
pub fn map_metadata_error(error: meta::MetadataError) -> TvError {
    match error {
        meta::MetadataError::SeriesNotFound { tvdb_id } => TvError::MetadataSeriesNotFound(tvdb_id),
        other => TvError::Metadata(other),
    }
}

fn map_status(status: meta::SeriesStatus) -> SeriesStatus {
    match status {
        meta::SeriesStatus::Continuing => SeriesStatus::Continuing,
        meta::SeriesStatus::Ended => SeriesStatus::Ended,
        meta::SeriesStatus::Upcoming => SeriesStatus::Upcoming,
    }
}

fn map_series_type(series_type: meta::SeriesType) -> SeriesType {
    match series_type {
        meta::SeriesType::Standard => SeriesType::Standard,
        meta::SeriesType::Daily => SeriesType::Daily,
        meta::SeriesType::Anime => SeriesType::Anime,
    }
}

fn map_cover_type(cover_type: meta::MediaCoverType) -> MediaCoverType {
    match cover_type {
        meta::MediaCoverType::Unknown => MediaCoverType::Unknown,
        meta::MediaCoverType::Poster => MediaCoverType::Poster,
        meta::MediaCoverType::Banner => MediaCoverType::Banner,
        meta::MediaCoverType::Fanart => MediaCoverType::Fanart,
        meta::MediaCoverType::Screenshot => MediaCoverType::Screenshot,
        meta::MediaCoverType::Headshot => MediaCoverType::Headshot,
        meta::MediaCoverType::Clearlogo => MediaCoverType::Clearlogo,
    }
}

/// Maps one image.
pub fn map_image(image: &meta::MediaCover) -> MediaCover {
    MediaCover {
        cover_type: map_cover_type(image.cover_type),
        url: None,
        remote_url: Some(image.remote_url.clone()),
    }
}

fn map_images(images: &[meta::MediaCover]) -> Vec<MediaCover> {
    images.iter().map(map_image).collect()
}

fn map_ratings(ratings: meta::Ratings) -> Ratings {
    Ratings {
        votes: ratings.votes,
        value: ratings.value,
    }
}

fn map_season(season: &meta::RemoteSeason) -> Season {
    Season {
        season_number: season.season_number,
        monitored: season.monitored,
        title: season.title.clone(),
        images: map_images(&season.images),
    }
}

fn map_season_type(season_type: &meta::SeasonType) -> SeasonType {
    SeasonType {
        name: season_type.name.clone().unwrap_or_default(),
        kind: season_type.kind.clone().unwrap_or_default(),
        season_numbers: season_type.season_numbers.clone(),
        episode_count: season_type.episode_count,
    }
}

/// Upstream `MapTranslations`: translations whose ISO code is unknown or
/// whose title is blank are dropped.
pub fn map_translations(translations: &[meta::SeriesTranslation]) -> Vec<SeriesTranslation> {
    translations
        .iter()
        .filter(|t| !t.title.trim().is_empty())
        .filter_map(|t| {
            let language = iso::find(&t.language)?.language;
            Some(SeriesTranslation {
                series_id: Default::default(),
                language,
                title: t.title.clone(),
                clean_title: clean_title(&t.title),
                overview: t.overview.clone(),
            })
        })
        .collect()
}

/// Upstream `SkyHookProxy.MapSeries`, completed with the title, language and
/// translation work the metadata crate leaves to core. Library-only fields
/// (id, path, profile, tags, ...) keep their defaults.
pub fn map_series(remote: &meta::RemoteSeries) -> Series {
    let mut seen = std::collections::BTreeSet::new();
    let seasons = remote
        .seasons
        .iter()
        .filter(|s| seen.insert(s.season_number))
        .map(map_season)
        .collect();

    Series {
        tvdb_id: remote.tvdb_id,
        tv_rage_id: remote.tv_rage_id,
        tv_maze_id: remote.tv_maze_id,
        tmdb_id: remote.tmdb_id,
        imdb_id: remote.imdb_id.clone(),
        mal_ids: remote.mal_ids.iter().copied().collect(),
        ani_list_ids: remote.ani_list_ids.iter().copied().collect(),
        title: remote.title.clone(),
        clean_title: clean_title(&remote.title),
        sort_title: normalize_sort_title(&remote.title, remote.tvdb_id),
        original_title: remote.original_title.clone(),
        clean_original_title: clean_original_title(remote.original_title.as_deref()),
        original_language: resolve_original_language(remote.original_language.as_deref()),
        first_aired: remote.first_aired,
        year: remote.year,
        last_aired: remote.last_aired,
        overview: remote.overview.clone(),
        runtime: remote.runtime,
        network: remote.network.clone(),
        air_time: remote.air_time.clone(),
        title_slug: remote.title_slug.clone().unwrap_or_default(),
        status: map_status(remote.status),
        ratings: map_ratings(remote.ratings),
        genres: remote.genres.clone(),
        original_country: remote.original_country.clone(),
        certification: remote.certification.clone(),
        series_type: map_series_type(remote.series_type),
        actors: remote
            .actors
            .iter()
            .map(|a| Actor {
                name: a.name.clone(),
                character: a.character.clone(),
                images: map_images(&a.images),
            })
            .collect(),
        seasons,
        images: map_images(&remote.images),
        monitored: remote.monitored,
        season_types: remote.season_types.iter().map(map_season_type).collect(),
        translations: map_translations(&remote.translations),
        // Not in the library yet: upstream's `default(DateTime)`, which
        // lookups show as `0001-01-01T00:00:00Z` (not the Unix epoch).
        added: crate::services::commands::dotnet_min_date(),
        ..Default::default()
    }
}

/// Upstream `SkyHookProxy.MapEpisode`.
pub fn map_episode(remote: &meta::RemoteEpisode) -> Episode {
    Episode {
        tvdb_id: remote.tvdb_id,
        season_number: remote.season_number,
        episode_number: remote.episode_number,
        absolute_episode_number: remote.absolute_episode_number,
        aired_after_season_number: remote.aired_after_season_number,
        aired_before_season_number: remote.aired_before_season_number,
        aired_before_episode_number: remote.aired_before_episode_number,
        // Left `None`-like (empty) here; the refresh substitutes "TBA".
        title: remote.title.clone().unwrap_or_default(),
        overview: remote.overview.clone(),
        air_date: remote.air_date.clone(),
        air_date_utc: remote.air_date_utc,
        runtime: remote.runtime,
        finale_type: remote.finale_type.clone(),
        ratings: map_ratings(remote.ratings),
        images: map_images(&remote.images),
        ..Default::default()
    }
}

/// A metadata episode in domain form, keeping whether the source had a
/// title (upstream's `Title ?? "TBA"` distinguishes null from empty).
#[derive(Debug, Clone, PartialEq)]
pub struct IncomingEpisode {
    pub episode: Episode,
    pub has_title: bool,
}

impl IncomingEpisode {
    /// An episode from the metadata source.
    pub fn from_remote(remote: &meta::RemoteEpisode) -> Self {
        Self {
            episode: map_episode(remote),
            has_title: remote.title.is_some(),
        }
    }

    /// An already-mapped episode; an empty title counts as present.
    pub fn new(episode: Episode) -> Self {
        Self {
            episode,
            has_title: true,
        }
    }

    /// An episode whose source title was null.
    pub fn without_title(mut episode: Episode) -> Self {
        episode.title.clear();
        Self {
            episode,
            has_title: false,
        }
    }
}

impl From<Episode> for IncomingEpisode {
    fn from(episode: Episode) -> Self {
        Self::new(episode)
    }
}

/// A full metadata result in domain form.
#[derive(Debug, Clone, PartialEq)]
pub struct MappedSeriesInfo {
    pub series: Series,
    pub episodes: Vec<IncomingEpisode>,
}

/// Maps a whole [`meta::SeriesInfo`].
pub fn map_series_info(info: &meta::SeriesInfo) -> MappedSeriesInfo {
    MappedSeriesInfo {
        series: map_series(&info.series),
        episodes: info
            .episodes
            .iter()
            .map(IncomingEpisode::from_remote)
            .collect(),
    }
}
