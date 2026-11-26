//! Resource → result mapping, ported from upstream `SkyHookProxy.Map*`.

use std::collections::HashSet;

use chrono::{DateTime, Datelike, NaiveDate, Utc};

use super::resource::{
    ActorResource, EpisodeResource, ImageResource, RatingResource, SeasonResource,
    SeasonTypeResource, ShowResource, TranslationResource,
};
use crate::error::{MetadataError, Result};
use crate::model::{
    Actor, MediaCover, MediaCoverType, Ratings, RemoteEpisode, RemoteSeason, RemoteSeries,
    SeasonType, SeriesStatus, SeriesTranslation, SeriesType,
};

/// Upstream `MapSeries`. `is_daily` answers `IDailySeriesService.IsDailySeries`.
pub(crate) fn map_series(show: ShowResource, is_daily: bool) -> Result<RemoteSeries> {
    let original_title = show
        .translations
        .iter()
        .find(|t| t.language == show.original_language)
        .and_then(|t| t.title.clone());

    let original_language = show
        .original_language
        .as_deref()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_lowercase);

    let first_aired = show
        .first_aired
        .as_deref()
        .map(parse_air_date)
        .transpose()?;
    let last_aired = show.last_aired.as_deref().map(parse_air_date).transpose()?;

    let certification = show
        .content_rating
        .as_deref()
        .filter(|c| !c.trim().is_empty())
        .map(str::to_uppercase);

    let mut seen_seasons = HashSet::new();
    let seasons = show
        .seasons
        .into_iter()
        .filter(|s| seen_seasons.insert(s.season_number))
        .map(map_season)
        .collect();

    Ok(RemoteSeries {
        tvdb_id: show.tvdb_id,
        tv_rage_id: show.tv_rage_id.unwrap_or_default(),
        tv_maze_id: show.tv_maze_id.unwrap_or_default(),
        tmdb_id: show.tmdb_id.unwrap_or_default(),
        imdb_id: show.imdb_id,
        mal_ids: show.mal_ids,
        ani_list_ids: show.ani_list_ids,
        title: show.title.unwrap_or_default(),
        original_title,
        original_language,
        year: first_aired.map(|d| d.year()).unwrap_or_default(),
        first_aired,
        last_aired,
        overview: show.overview,
        runtime: show.runtime.unwrap_or_default(),
        network: show.network,
        air_time: show
            .time_of_day
            .map(|t| format!("{:02}:{:02}", t.hours, t.minutes)),
        title_slug: show.slug,
        status: SeriesStatus::from_skyhook(show.status.as_deref().unwrap_or_default()),
        ratings: map_ratings(show.rating.as_ref()),
        genres: show.genres,
        original_country: show.original_country,
        certification,
        series_type: if is_daily {
            SeriesType::Daily
        } else {
            SeriesType::Standard
        },
        actors: show.actors.into_iter().map(map_actor).collect(),
        seasons,
        images: show.images.into_iter().filter_map(map_image).collect(),
        monitored: true,
        season_types: show.season_types.into_iter().map(map_season_type).collect(),
        translations: map_translations(show.translations),
    })
}

/// Upstream parses with `DateTime.ParseExact(.., "yyyy-MM-dd", ..,
/// AssumeUniversal | AdjustToUniversal)`: midnight UTC.
fn parse_air_date(s: &str) -> Result<DateTime<Utc>> {
    NaiveDate::parse_from_str(s, "%Y-%m-%d")
        .ok()
        .and_then(|d| d.and_hms_opt(0, 0, 0))
        .map(|dt| dt.and_utc())
        .ok_or_else(|| MetadataError::Parse(format!("invalid air date '{s}'")))
}

/// Upstream `MapActors`.
fn map_actor(actor: ActorResource) -> Actor {
    Actor {
        name: actor.name.unwrap_or_default(),
        character: actor.character,
        images: actor
            .image
            .map(|url| MediaCover {
                cover_type: MediaCoverType::Headshot,
                remote_url: url,
            })
            .into_iter()
            .collect(),
    }
}

/// Upstream `MapEpisode`.
pub(crate) fn map_episode(episode: EpisodeResource) -> RemoteEpisode {
    RemoteEpisode {
        tvdb_id: episode.tvdb_id,
        season_number: episode.season_number,
        episode_number: episode.episode_number,
        absolute_episode_number: episode.absolute_episode_number,
        aired_after_season_number: episode.aired_after_season_number,
        aired_before_season_number: episode.aired_before_season_number,
        aired_before_episode_number: episode.aired_before_episode_number,
        title: episode.title,
        overview: episode.overview,
        air_date: episode.air_date,
        air_date_utc: episode.air_date_utc,
        runtime: episode.runtime,
        finale_type: episode.finale_type,
        ratings: map_ratings(episode.rating.as_ref()),
        // Only the episode's own image; series fanart is never used as a
        // screenshot.
        images: episode
            .image
            .map(|url| MediaCover {
                cover_type: MediaCoverType::Screenshot,
                remote_url: url,
            })
            .into_iter()
            .collect(),
    }
}

/// Upstream `MapSeason`.
fn map_season(season: SeasonResource) -> RemoteSeason {
    RemoteSeason {
        season_number: season.season_number,
        title: season.title,
        images: season.images.into_iter().filter_map(map_image).collect(),
        monitored: season.season_number > 0,
    }
}

/// Upstream `MapRatings`: missing rating → zeroed ratings.
fn map_ratings(rating: Option<&RatingResource>) -> Ratings {
    rating
        .map(|r| Ratings {
            votes: r.count,
            value: r.value,
        })
        .unwrap_or_default()
}

/// Upstream `MapImage`. Images without a URL are dropped (upstream would
/// keep a cover with a null `RemoteUrl`, which nothing can use).
fn map_image(image: ImageResource) -> Option<MediaCover> {
    let url = image.url.filter(|u| !u.is_empty())?;
    Some(MediaCover {
        cover_type: MediaCoverType::from_skyhook(image.cover_type.as_deref().unwrap_or_default()),
        remote_url: url,
    })
}

/// Upstream `MapSeasonType`.
fn map_season_type(season_type: SeasonTypeResource) -> SeasonType {
    SeasonType {
        name: season_type.name,
        kind: season_type.kind,
        season_numbers: season_type.season_numbers,
        episode_count: season_type.episode_count,
    }
}

/// Upstream `MapTranslations`, minus the `IsoLanguages.Find` filter which
/// core applies (see the crate-level docs in [`crate::model`]).
fn map_translations(translations: Vec<TranslationResource>) -> Vec<SeriesTranslation> {
    translations
        .into_iter()
        .filter_map(|t| {
            let language = t.language.filter(|l| !l.trim().is_empty())?;
            let title = t.title.filter(|title| !title.trim().is_empty())?;
            Some(SeriesTranslation {
                language,
                title,
                overview: t.overview,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn show(json: &str) -> ShowResource {
        serde_json::from_str(json).unwrap()
    }

    #[test]
    fn status_mapping() {
        assert_eq!(SeriesStatus::from_skyhook("Ended"), SeriesStatus::Ended);
        assert_eq!(SeriesStatus::from_skyhook("ENDED"), SeriesStatus::Ended);
        assert_eq!(
            SeriesStatus::from_skyhook("upcoming"),
            SeriesStatus::Upcoming
        );
        assert_eq!(
            SeriesStatus::from_skyhook("Continuing"),
            SeriesStatus::Continuing
        );
        assert_eq!(SeriesStatus::from_skyhook(""), SeriesStatus::Continuing);
        assert_eq!(
            SeriesStatus::from_skyhook("whatever"),
            SeriesStatus::Continuing
        );
    }

    #[test]
    fn cover_type_mapping() {
        assert_eq!(
            MediaCoverType::from_skyhook("Poster"),
            MediaCoverType::Poster
        );
        assert_eq!(
            MediaCoverType::from_skyhook("banner"),
            MediaCoverType::Banner
        );
        assert_eq!(
            MediaCoverType::from_skyhook("FANART"),
            MediaCoverType::Fanart
        );
        assert_eq!(
            MediaCoverType::from_skyhook("Clearlogo"),
            MediaCoverType::Clearlogo
        );
        assert_eq!(
            MediaCoverType::from_skyhook("screenshot"),
            MediaCoverType::Unknown
        );
        assert_eq!(MediaCoverType::from_skyhook(""), MediaCoverType::Unknown);
    }

    #[test]
    fn minimal_show_uses_upstream_defaults() {
        let s = map_series(show(r#"{"tvdbId":42,"title":"Minimal"}"#), false).unwrap();
        assert_eq!(s.tvdb_id, 42);
        assert_eq!(s.title, "Minimal");
        assert_eq!(s.tv_rage_id, 0);
        assert_eq!(s.tv_maze_id, 0);
        assert_eq!(s.tmdb_id, 0);
        assert_eq!(s.year, 0);
        assert_eq!(s.first_aired, None);
        assert_eq!(s.last_aired, None);
        assert_eq!(s.runtime, 0);
        assert_eq!(s.air_time, None);
        assert_eq!(s.certification, None);
        assert_eq!(s.original_title, None);
        assert_eq!(s.original_language, None);
        assert_eq!(s.status, SeriesStatus::Continuing);
        assert_eq!(s.series_type, SeriesType::Standard);
        assert_eq!(s.ratings, Ratings::default());
        assert!(s.monitored);
        assert!(s.seasons.is_empty());
    }

    #[test]
    fn daily_flag_sets_series_type() {
        let s = map_series(show(r#"{"tvdbId":1}"#), true).unwrap();
        assert_eq!(s.series_type, SeriesType::Daily);
    }

    #[test]
    fn air_time_is_zero_padded() {
        let s = map_series(
            show(r#"{"tvdbId":1,"timeOfDay":{"hours":9,"minutes":5}}"#),
            false,
        )
        .unwrap();
        assert_eq!(s.air_time.as_deref(), Some("09:05"));
    }

    #[test]
    fn blank_certification_is_none_and_value_upper_cased() {
        let s = map_series(show(r#"{"tvdbId":1,"contentRating":"  "}"#), false).unwrap();
        assert_eq!(s.certification, None);
        let s = map_series(show(r#"{"tvdbId":1,"contentRating":"tv-14"}"#), false).unwrap();
        assert_eq!(s.certification.as_deref(), Some("TV-14"));
    }

    #[test]
    fn original_title_comes_from_original_language_translation() {
        let s = map_series(
            show(
                r#"{"tvdbId":1,"title":"Attack on Titan","originalLanguage":"JPN",
                    "translations":[
                      {"language":"eng","title":"Attack on Titan"},
                      {"language":"JPN","title":"進撃の巨人","overview":"o"},
                      {"language":"fra","title":"  "},
                      {"title":"no language"}
                    ]}"#,
            ),
            false,
        )
        .unwrap();
        assert_eq!(s.original_title.as_deref(), Some("進撃の巨人"));
        assert_eq!(s.original_language.as_deref(), Some("jpn"));
        // Blank titles and missing languages are dropped.
        assert_eq!(s.translations.len(), 2);
        assert_eq!(s.translations[1].language, "JPN");
        assert_eq!(s.translations[1].overview.as_deref(), Some("o"));
    }

    #[test]
    fn dates_are_midnight_utc_and_set_year() {
        let s = map_series(
            show(r#"{"tvdbId":1,"firstAired":"2009-03-09","lastAired":"2016-05-16"}"#),
            false,
        )
        .unwrap();
        assert_eq!(
            s.first_aired.unwrap().to_rfc3339(),
            "2009-03-09T00:00:00+00:00"
        );
        assert_eq!(s.year, 2009);
        assert_eq!(
            s.last_aired.unwrap().to_rfc3339(),
            "2016-05-16T00:00:00+00:00"
        );
    }

    #[test]
    fn invalid_first_aired_is_a_parse_error() {
        let err = map_series(show(r#"{"tvdbId":1,"firstAired":"03/09/2009"}"#), false);
        assert!(matches!(err, Err(MetadataError::Parse(_))));
    }

    #[test]
    fn seasons_are_distinct_and_specials_unmonitored() {
        let s = map_series(
            show(
                r#"{"tvdbId":1,"seasons":[
                    {"seasonNumber":0},
                    {"seasonNumber":1,"title":"first","images":[{"coverType":"Poster","url":"p"}]},
                    {"seasonNumber":1,"title":"dupe"}
                ]}"#,
            ),
            false,
        )
        .unwrap();
        assert_eq!(s.seasons.len(), 2);
        assert!(!s.seasons[0].monitored);
        assert!(s.seasons[1].monitored);
        assert_eq!(s.seasons[1].title.as_deref(), Some("first"));
        assert_eq!(s.seasons[1].images[0].cover_type, MediaCoverType::Poster);
    }

    #[test]
    fn episode_image_is_screenshot_and_missing_rating_zeroed() {
        let e: EpisodeResource = serde_json::from_str(
            r#"{"tvdbId":5,"seasonNumber":1,"episodeNumber":2,"image":"http://x/e.jpg","runtime":null}"#,
        )
        .unwrap();
        let e = map_episode(e);
        assert_eq!(e.images.len(), 1);
        assert_eq!(e.images[0].cover_type, MediaCoverType::Screenshot);
        assert_eq!(e.runtime, 0);
        assert_eq!(e.ratings, Ratings::default());
    }
}
