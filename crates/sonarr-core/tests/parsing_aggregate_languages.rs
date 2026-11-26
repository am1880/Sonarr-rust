//! Port of upstream
//! `Download/Aggregation/Aggregators/AggregateLanguagesFixture.cs`.

mod parsing_support;

use std::sync::Arc;

use parsing_support::*;
use sonarr_core::ids::IndexerId;
use sonarr_core::models::{Language, ParsedEpisodeInfo, ReleaseInfo, RemoteEpisode, Series};
use sonarr_core::parsing::{aggregate_languages, IndexerLanguageSettings, RemoteEpisodeAggregator};

const SIMPLE_RELEASE_TITLE: &str = "Series.Title.S01E01.xyz-RlsGroup";

const MULTI_TITLES: [&str; 4] = [
    "Series.Title.S01E01.MULTi.1080p.WEB.H265-RlsGroup",
    "Series Title (2025) [COMPLETA] [1080p H265 EAC3 MultiLang MultiSub][RlsGroup]",
    "Series Title - Stagione 1 (2025) [COMPLETA] 720p H264 MULTILANG AAC 2.0 MULTISUB-RlsGroup",
    "Series Title (2007) S01E01 [Multilang AC3 Sub Spa Eng Rus]",
];

struct Aggregate {
    indexers: Arc<FakeIndexers>,
    subject: RemoteEpisodeAggregator,
    series: Series,
    remote: RemoteEpisode,
}

impl Aggregate {
    fn new() -> Self {
        let series = Series {
            original_language: Language::ENGLISH,
            ..nbuilder_series()
        };
        let remote = RemoteEpisode {
            episodes: nbuilder_episodes(1),
            series: Some(series.clone()),
            release: ReleaseInfo::default(),
            ..Default::default()
        };
        let indexers = Arc::new(FakeIndexers::default());
        Self {
            subject: RemoteEpisodeAggregator::new(indexers.clone()),
            indexers,
            series,
            remote,
        }
    }

    fn parsed(&mut self, languages: Vec<Language>, release_title: &str, release_tokens: &str) {
        self.remote.parsed_episode_info = ParsedEpisodeInfo {
            languages,
            release_title: release_title.to_string(),
            release_tokens: Some(release_tokens.to_string()),
            ..Default::default()
        };
    }

    async fn aggregate(&mut self) -> Vec<Language> {
        self.subject
            .aggregate_languages(&mut self.remote)
            .await
            .unwrap();
        self.remote.languages.clone()
    }

    fn indexer_calls(&self) -> Vec<IndexerCall> {
        self.indexers.calls.all()
    }
}

fn settings(languages: &[Language]) -> Option<IndexerLanguageSettings> {
    Some(IndexerLanguageSettings {
        multi_languages: languages.iter().map(|l| l.id).collect(),
    })
}

/// FluentAssertions `BeEquivalentTo`: same items, any order.
fn assert_equivalent(actual: &[Language], expected: &[Language]) {
    let mut actual: Vec<i32> = actual.iter().map(|l| l.id).collect();
    let mut expected: Vec<i32> = expected.iter().map(|l| l.id).collect();
    actual.sort_unstable();
    expected.sort_unstable();
    assert_eq!(actual, expected);
}

#[tokio::test]
async fn should_return_existing_language_if_episode_title_does_not_have_language() {
    let mut t = Aggregate::new();
    t.parsed(vec![Language::ORIGINAL], SIMPLE_RELEASE_TITLE, "");

    let languages = t.aggregate().await;

    assert!(languages.contains(&t.series.original_language));
}

#[tokio::test]
async fn should_return_parsed_language() {
    let mut t = Aggregate::new();
    t.parsed(vec![Language::FRENCH], SIMPLE_RELEASE_TITLE, "");

    let languages = t.aggregate().await;

    assert_eq!(languages, t.remote.parsed_episode_info.languages);
}

/// The shared shape of the `[TestCase]` multi-language tests: indexer 1
/// has `MultiLanguages = [Original, French]`.
async fn multi_language_case(
    release_title: &str,
    parsed: Vec<Language>,
) -> (Vec<Language>, Vec<IndexerCall>, Series) {
    let mut t = Aggregate::new();
    t.indexers.find.set(|id| {
        if id == 1 {
            settings(&[Language::ORIGINAL, Language::FRENCH])
        } else {
            None
        }
    });
    t.parsed(parsed, release_title, "");
    t.remote.release.indexer_id = IndexerId::new(1);
    t.remote.release.title = release_title.to_string();

    let languages = t.aggregate().await;
    (languages, t.indexer_calls(), t.series)
}

#[tokio::test]
async fn should_return_multi_languages_when_indexer_id_has_multi_languages_configuration() {
    for title in MULTI_TITLES {
        let (languages, calls, series) = multi_language_case(title, Vec::new()).await;

        assert_equivalent(&languages, &[series.original_language, Language::FRENCH]);
        assert_eq!(calls, vec![IndexerCall::Find(1)], "{title}");
    }
}

#[tokio::test]
async fn should_return_multi_languages_from_indexer_with_id_when_indexer_id_and_name_are_set() {
    for title in MULTI_TITLES {
        let mut t = Aggregate::new();
        t.indexers.find.set(|id| {
            if id == 1 {
                settings(&[Language::ORIGINAL, Language::FRENCH])
            } else {
                None
            }
        });
        t.indexers.find_by_name.set(|name| {
            if name == "MyIndexer2" {
                settings(&[Language::ORIGINAL, Language::GERMAN])
            } else {
                None
            }
        });
        t.parsed(Vec::new(), title, "");
        t.remote.release.indexer_id = IndexerId::new(1);
        t.remote.release.indexer = "MyIndexer2".to_string();
        t.remote.release.title = title.to_string();

        let languages = t.aggregate().await;

        assert_equivalent(&languages, &[t.series.original_language, Language::FRENCH]);
        assert_eq!(t.indexer_calls(), vec![IndexerCall::Find(1)], "{title}");
    }
}

#[tokio::test]
async fn should_return_multi_languages_when_indexer_name_has_multi_languages_configuration() {
    for title in MULTI_TITLES {
        let mut t = Aggregate::new();
        t.indexers.find_by_name.set(|name| {
            if name == "MyIndexer (Prowlarr)" {
                settings(&[Language::ORIGINAL, Language::FRENCH])
            } else {
                None
            }
        });
        t.parsed(Vec::new(), title, "");
        t.remote.release.indexer = "MyIndexer (Prowlarr)".to_string();
        t.remote.release.title = title.to_string();

        let languages = t.aggregate().await;

        assert_equivalent(&languages, &[t.series.original_language, Language::FRENCH]);
        assert_eq!(
            t.indexer_calls(),
            vec![IndexerCall::FindByName("MyIndexer (Prowlarr)".to_string())],
            "{title}"
        );
    }
}

#[tokio::test]
async fn should_return_multi_languages_when_release_as_unknown_as_default_language_and_indexer_has_multi_languages_configuration(
) {
    for title in MULTI_TITLES {
        let (languages, calls, series) = multi_language_case(title, vec![Language::UNKNOWN]).await;

        assert_equivalent(&languages, &[series.original_language, Language::FRENCH]);
        assert_eq!(calls, vec![IndexerCall::Find(1)], "{title}");
    }
}

#[tokio::test]
async fn should_return_multi_languages_when_release_as_specified_language_and_indexer_has_multi_languages_configuration(
) {
    for title in MULTI_TITLES {
        let (languages, calls, series) = multi_language_case(title, vec![Language::FRENCH]).await;

        assert_equivalent(&languages, &[series.original_language, Language::FRENCH]);
        assert_eq!(calls, vec![IndexerCall::Find(1)], "{title}");
    }
}

#[tokio::test]
async fn should_return_multi_languages_when_release_as_other_language_and_indexer_has_multi_languages_configuration(
) {
    for title in MULTI_TITLES {
        let (languages, calls, series) = multi_language_case(title, vec![Language::GERMAN]).await;

        assert_equivalent(
            &languages,
            &[series.original_language, Language::FRENCH, Language::GERMAN],
        );
        assert_eq!(calls, vec![IndexerCall::Find(1)], "{title}");
    }
}

#[tokio::test]
async fn should_return_original_when_indexer_has_no_multi_languages_configuration() {
    for title in MULTI_TITLES {
        let mut t = Aggregate::new();
        t.indexers
            .find
            .set(|id| (id == 1).then(IndexerLanguageSettings::default));
        t.parsed(Vec::new(), title, "");
        t.remote.release.indexer_id = IndexerId::new(1);
        t.remote.release.title = title.to_string();

        let languages = t.aggregate().await;

        assert_equivalent(&languages, &[t.series.original_language]);
        assert_eq!(t.indexer_calls(), vec![IndexerCall::Find(1)], "{title}");
    }
}

#[tokio::test]
async fn should_return_original_when_no_indexer_value() {
    for title in MULTI_TITLES {
        let mut t = Aggregate::new();
        t.parsed(Vec::new(), title, "");
        t.remote.release.title = title.to_string();

        let languages = t.aggregate().await;

        assert_equivalent(&languages, &[t.series.original_language]);
        assert!(t.indexer_calls().is_empty(), "{title}");
    }
}

#[tokio::test]
async fn should_exclude_language_that_is_part_of_episode_title_when_release_tokens_contains_episode_title(
) {
    let mut t = Aggregate::new();
    t.remote.episodes[0].title = "Jimmy The Greek".to_string();
    t.parsed(
        vec![Language::GREEK],
        "Series.Title.S01E01.Jimmy.The.Greek.xyz-RlsGroup",
        ".Jimmy.The.Greek.xyz-RlsGroup",
    );

    let languages = t.aggregate().await;

    assert_eq!(languages, vec![t.series.original_language]);
}

#[tokio::test]
async fn should_remove_parsed_language_that_is_part_of_episode_title_when_release_tokens_contains_episode_title(
) {
    let mut t = Aggregate::new();
    t.remote.episodes[0].title = "Jimmy The Greek".to_string();
    t.parsed(
        vec![Language::GREEK, Language::FRENCH],
        "Series.Title.S01E01.Jimmy.The.Greek.French.xyz-RlsGroup",
        ".Jimmy.The.Greek.French.xyz-RlsGroup",
    );

    let languages = t.aggregate().await;

    assert_eq!(languages, vec![Language::FRENCH]);
}

#[tokio::test]
async fn should_not_exclude_language_that_is_part_of_episode_title_when_release_tokens_does_not_contain_episode_title(
) {
    let mut t = Aggregate::new();
    t.remote.episodes[0].title = "Jimmy The Greek".to_string();
    t.parsed(
        vec![Language::GREEK],
        "Series.Title.S01E01.xyz-RlsGroup",
        ".xyz-RlsGroup",
    );

    let languages = t.aggregate().await;

    assert_eq!(languages, vec![Language::GREEK]);
}

#[tokio::test]
async fn should_use_reparse_language_after_determining_languages_that_are_in_episode_titles() {
    let mut t = Aggregate::new();
    t.remote.episodes[0].title = "Jimmy The Greek".to_string();
    t.parsed(
        vec![Language::GREEK],
        "Series.Title.S01E01.Jimmy.The.Greek.Greek.xyz-RlsGroup",
        ".Jimmy.The.Greek.Greek.xyz-RlsGroup",
    );

    let languages = t.aggregate().await;

    assert_eq!(languages, vec![Language::GREEK]);
}

fn given_two_named_indexers(t: &Aggregate) {
    t.indexers.find.set(|_| None);
    t.indexers.find_by_name.set(|name| match name.as_str() {
        "MyIndexer1" => settings(&[Language::ORIGINAL, Language::FRENCH]),
        "MyIndexer2" => settings(&[Language::ORIGINAL, Language::GERMAN]),
        _ => None,
    });
}

#[tokio::test]
async fn should_return_multi_languages_from_indexer_with_name_when_indexer_id_does_not_exist() {
    let title = "Series.Title.S01E01.MULTi.1080p.WEB.H265-RlsGroup";
    let mut t = Aggregate::new();
    given_two_named_indexers(&t);
    t.parsed(Vec::new(), title, "");
    t.remote.release.indexer_id = IndexerId::new(10);
    t.remote.release.indexer = "MyIndexer1".to_string();
    t.remote.release.title = title.to_string();

    let languages = t.aggregate().await;

    assert_equivalent(&languages, &[t.series.original_language, Language::FRENCH]);
    assert_eq!(
        t.indexer_calls(),
        vec![
            IndexerCall::Find(10),
            IndexerCall::FindByName("MyIndexer1".to_string())
        ]
    );
}

#[tokio::test]
async fn should_return_multi_languages_from_indexer_with_name_when_indexer_id_not_available() {
    let title = "Series.Title.S01E01.MULTi.1080p.WEB.H265-RlsGroup";
    let mut t = Aggregate::new();
    given_two_named_indexers(&t);
    t.parsed(Vec::new(), title, "");
    t.remote.release.indexer_id = IndexerId::new(0);
    t.remote.release.indexer = "MyIndexer1".to_string();
    t.remote.release.title = title.to_string();

    let languages = t.aggregate().await;

    assert_equivalent(&languages, &[t.series.original_language, Language::FRENCH]);
    assert_eq!(
        t.indexer_calls(),
        vec![IndexerCall::FindByName("MyIndexer1".to_string())]
    );
}

// Not in upstream's fixture: without a series the indexer-reported or
// parsed languages are used as-is, and indexer languages win over parsed
// ones.
#[test]
fn should_use_release_languages_without_series_and_prefer_indexer_languages() {
    let mut remote = RemoteEpisode {
        parsed_episode_info: ParsedEpisodeInfo {
            languages: vec![Language::ORIGINAL],
            ..Default::default()
        },
        ..Default::default()
    };
    assert_eq!(
        aggregate_languages(&remote, &[]),
        Ok(vec![Language::ORIGINAL])
    );

    remote.release.languages = vec![Language::DUTCH];
    assert_eq!(aggregate_languages(&remote, &[]), Ok(vec![Language::DUTCH]));

    remote.series = Some(Series {
        original_language: Language::JAPANESE,
        ..Default::default()
    });
    remote.parsed_episode_info.languages = vec![Language::FRENCH];
    assert_eq!(aggregate_languages(&remote, &[]), Ok(vec![Language::DUTCH]));
}

// Not in upstream's fixture: `Original` when the series' original language
// is already present becomes `Unknown`.
#[test]
fn should_replace_original_with_unknown_when_original_language_already_present() {
    let remote = RemoteEpisode {
        parsed_episode_info: ParsedEpisodeInfo {
            languages: vec![Language::ENGLISH, Language::ORIGINAL],
            ..Default::default()
        },
        series: Some(Series {
            original_language: Language::ENGLISH,
            ..Default::default()
        }),
        ..Default::default()
    };

    assert_eq!(
        aggregate_languages(&remote, &[]),
        Ok(vec![Language::ENGLISH, Language::UNKNOWN])
    );
}
