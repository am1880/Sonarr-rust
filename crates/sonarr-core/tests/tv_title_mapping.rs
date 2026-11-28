//! Ports of upstream `TvTests/SeriesTitleNormalizerFixture`, plus the
//! metadata -> domain mapping core does for `SkyHookProxy.MapSeries`.

mod tv_common;

use sonarr_core::models::{SeriesStatus, SeriesType};
use sonarr_core::tv::mapping::{
    map_episode, map_series, map_series_info, map_translations, metadata_language_code,
    resolve_original_language, IncomingEpisode,
};
use sonarr_core::tv::title::{clean_original_title, normalize_sort_title};
use sonarr_metadata::{SeriesInfo, SeriesTranslation};
use sonarr_parser::Language;
use tv_common::*;

#[test]
fn should_use_precomputed_title() {
    assert_eq!(normalize_sort_title("A to Z", 281588), "a to z");
}

#[test]
fn should_normalize_title() {
    let cases = [
        ("2 Broke Girls", "2 broke girls"),
        ("Archer (2009)", "archer 2009"),
        ("The Office (US)", "office us"),
        ("The Mentalist", "mentalist"),
        ("The Good Wife", "good wife"),
        ("The Newsroom (2012)", "newsroom 2012"),
        ("Special Agent Oso", "special agent oso"),
        ("A.N.T. Farm", "ant farm"),
        ("A.I.C.O. -Incarnation-", "aico incarnation"),
        ("A.D. The Bible Continues", "ad the bible continues"),
        ("A.P. Bio", "ap bio"),
        ("A-Team", "ateam"),
        ("The A-Team", "ateam"),
        ("And Just Like That", "and just like that"),
    ];
    for (title, expected) in cases {
        assert_eq!(normalize_sort_title(title, 0), expected, "{title}");
    }
}

#[test]
fn maps_titles_languages_and_translations() {
    let mut remote = remote_series(281588, "A to Z", &[0, 1, 1, 2]);
    remote.original_language = Some("JA".into());
    remote.original_title = Some("Shingeki no Kyojin".into());
    remote.status = sonarr_metadata::SeriesStatus::Ended;
    remote.series_type = sonarr_metadata::SeriesType::Daily;
    remote.mal_ids = vec![3, 1];
    remote.translations = vec![
        SeriesTranslation {
            language: "eng".into(),
            title: "The Title".into(),
            overview: Some("o".into()),
        },
        SeriesTranslation {
            language: "xx".into(),
            title: "Dropped".into(),
            overview: None,
        },
        SeriesTranslation {
            language: "fra".into(),
            title: "  ".into(),
            overview: None,
        },
    ];

    let series = map_series(&remote);
    // A lookup result's `added` is .NET's default(DateTime), as a real
    // Sonarr 4.0.20 shows it (`0001-01-01T00:00:00Z`), not the Unix epoch.
    assert_eq!(series.added.to_rfc3339(), "0001-01-01T00:00:00+00:00");
    assert_eq!(series.clean_title, "atoz");
    assert_eq!(series.sort_title, "a to z");
    assert_eq!(
        series.clean_original_title.as_deref(),
        Some("shingekinokyojin")
    );
    assert_eq!(series.original_language, Language::JAPANESE);
    assert_eq!(series.status, SeriesStatus::Ended);
    assert_eq!(series.series_type, SeriesType::Daily);
    assert_eq!(series.title_slug, "a-to-z");
    assert_eq!(
        series
            .seasons
            .iter()
            .map(|s| s.season_number)
            .collect::<Vec<_>>(),
        vec![0, 1, 2]
    );
    assert!(!series.seasons[0].monitored);
    assert_eq!(
        series.mal_ids.iter().copied().collect::<Vec<_>>(),
        vec![1, 3]
    );
    assert_eq!(series.translations.len(), 1);
    assert_eq!(series.translations[0].language, Language::ENGLISH);
    assert_eq!(series.translations[0].clean_title, "thetitle");
}

#[test]
fn original_language_falls_back_to_english() {
    assert_eq!(resolve_original_language(None), Language::ENGLISH);
    assert_eq!(resolve_original_language(Some("")), Language::ENGLISH);
    assert_eq!(resolve_original_language(Some("zz")), Language::ENGLISH);
    assert_eq!(resolve_original_language(Some("de")), Language::GERMAN);
}

#[test]
fn clean_original_title_is_none_when_blank() {
    assert_eq!(clean_original_title(None), None);
    assert_eq!(clean_original_title(Some(" ")), None);
    assert_eq!(clean_original_title(Some("!!!")), None);
}

#[test]
fn unknown_translation_codes_are_dropped() {
    let translations = map_translations(&[SeriesTranslation {
        language: "pt-br".into(),
        title: "Título".into(),
        overview: None,
    }]);
    assert_eq!(translations.len(), 1);
    assert_eq!(translations[0].language, Language::PORTUGUESE_BRAZIL);
}

#[test]
fn metadata_language_code_uses_three_letter_code() {
    assert_eq!(metadata_language_code(Language::ENGLISH), "eng");
    assert_eq!(metadata_language_code(Language::SPANISH), "spa");
    assert_eq!(metadata_language_code(Language::UNKNOWN), "eng");
}

#[test]
fn maps_episodes_keeping_null_titles_distinct() {
    let mut with_title = remote_episode(1, 2);
    with_title.absolute_episode_number = Some(5);
    let mut without_title = remote_episode(1, 3);
    without_title.title = None;

    let info = map_series_info(&SeriesInfo {
        series: remote_series(1, "Show", &[1]),
        episodes: vec![with_title.clone(), without_title],
    });

    assert_eq!(map_episode(&with_title).absolute_episode_number, Some(5));
    assert!(info.episodes[0].has_title);
    assert!(!info.episodes[1].has_title);
    assert_eq!(
        IncomingEpisode::from(map_episode(&with_title))
            .episode
            .title,
        "S1E2"
    );
}
