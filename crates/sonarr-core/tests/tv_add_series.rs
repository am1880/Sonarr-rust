//! Port of upstream `TvTests/AddSeriesFixture`, plus the path validators
//! `AddSeriesValidator` chains.

mod tv_common;

use std::sync::Arc;

use sonarr_core::ids::SeriesId;
use sonarr_core::models::{AddSeriesOptions, MonitorType, Series};
use sonarr_core::tv::add::{validate_series_path, AddSeriesService, AddSeriesValidationFailure};
use sonarr_core::tv::events::TvEvent;
use sonarr_core::tv::memory::{RecordingCommandQueue, StaticRootFolders};
use sonarr_core::tv::TvError;
use sonarr_metadata::SeriesInfo;
use sonarr_parser::Language;
use tv_common::*;

const FAKE_TITLE: &str = "Title1";

fn fake_info(tvdb_id: i32) -> MetadataAnswer {
    MetadataAnswer::Info(SeriesInfo {
        series: remote_series(tvdb_id, FAKE_TITLE, &[0, 1, 2]),
        episodes: Vec::new(),
    })
}

fn service(
    answer: MetadataAnswer,
    existing: Vec<Series>,
) -> (Harness, Arc<FakeMetadata>, AddSeriesService) {
    let h = Harness::build(
        existing,
        Vec::new(),
        RecordingCommandQueue::new(),
        StaticRootFolders {
            paths: vec!["/C/Test/TV".into()],
        },
    );
    let metadata = Arc::new(FakeMetadata::new(answer));
    let add = AddSeriesService {
        metadata: metadata.clone(),
        series_service: h.service.clone(),
        root_folders: h.roots.clone(),
        namer: title_namer(),
    };
    (h, metadata, add)
}

fn new_series() -> Series {
    Series {
        tvdb_id: 1,
        root_folder_path: Some("/C/Test/TV".into()),
        ..Default::default()
    }
}

#[tokio::test]
async fn should_be_able_to_add_a_series_without_passing_in_title() {
    let (_h, _m, add) = service(fake_info(1), Vec::new());

    let series = add
        .add_series(new_series(), Language::ENGLISH, now())
        .await
        .unwrap();

    assert_eq!(series.title, FAKE_TITLE);
}

#[tokio::test]
async fn should_have_proper_path() {
    let (h, _m, add) = service(fake_info(1), Vec::new());

    let series = add
        .add_series(new_series(), Language::ENGLISH, now())
        .await
        .unwrap();

    assert_eq!(series.path, format!("/C/Test/TV/{FAKE_TITLE}"));
    assert!(h
        .events
        .events()
        .iter()
        .any(|e| matches!(e, TvEvent::SeriesAdded(s) if s.id == series.id)));
}

#[tokio::test]
async fn should_throw_if_series_validation_fails() {
    // A path already used by another series fails validation.
    let other = Series {
        id: SeriesId::new(9),
        tvdb_id: 99,
        path: "/C/Test/TV/Title1".into(),
        ..Default::default()
    };
    let (_h, _m, add) = service(fake_info(1), vec![other]);
    let s = Series {
        tvdb_id: 1,
        path: "/C/Test/TV/Title1".into(),
        ..Default::default()
    };

    let err = add
        .add_series(s, Language::ENGLISH, now())
        .await
        .unwrap_err();

    assert!(matches!(
        err,
        TvError::Validation(ref f) if matches!(f.as_slice(), [AddSeriesValidationFailure::PathUsedByOtherSeries { .. }])
    ));
}

#[tokio::test]
async fn should_throw_if_series_cannot_be_found() {
    let (_h, _m, add) = service(MetadataAnswer::NotFound, Vec::new());
    let s = Series {
        tvdb_id: 1,
        path: "/C/Test/TV/Title1".into(),
        ..Default::default()
    };

    let err = add
        .add_series(s, Language::ENGLISH, now())
        .await
        .unwrap_err();

    match err {
        TvError::Validation(failures) => {
            assert_eq!(failures.len(), 1);
            assert_eq!(failures[0].property(), "TvdbId");
            assert_eq!(
                failures[0].to_string(),
                "A series with this ID was not found. Path: /C/Test/TV/Title1"
            );
        }
        other => panic!("unexpected {other:?}"),
    }
}

#[tokio::test]
async fn should_fetch_series_info_using_the_language_on_the_series() {
    let (_h, metadata, add) = service(fake_info(1), Vec::new());

    add.add_series(new_series(), Language::SPANISH, now())
        .await
        .unwrap();

    assert_eq!(
        metadata.calls(),
        vec![(1, "spa".to_string(), "official".to_string())]
    );
}

#[tokio::test]
async fn applies_add_defaults() {
    let (_h, _m, add) = service(fake_info(1), Vec::new());
    let mut s = new_series();
    s.monitored = true;
    s.add_options = Some(AddSeriesOptions {
        monitor: MonitorType::None,
        ..Default::default()
    });
    let now = fixed_now();

    let series = add.add_series(s, Language::ENGLISH, now).await.unwrap();

    assert!(!series.monitored);
    assert_eq!(series.added, now);
    assert_eq!(series.clean_title, "title1");
    assert_eq!(series.sort_title, "title1");
    // No seasons passed in: the metadata seasons are kept.
    assert_eq!(series.seasons.len(), 3);
    assert!(series.add_options.is_some());
}

#[tokio::test]
async fn rejects_series_already_in_library() {
    let existing = Series {
        id: SeriesId::new(3),
        tvdb_id: 1,
        path: "/C/Test/TV/Other".into(),
        ..Default::default()
    };
    let (_h, _m, add) = service(fake_info(1), vec![existing]);

    let err = add
        .add_series(new_series(), Language::ENGLISH, now())
        .await
        .unwrap_err();

    assert!(matches!(
        err,
        TvError::Validation(ref f) if f == &[AddSeriesValidationFailure::SeriesExists { tvdb_id: 1 }]
    ));
}

#[tokio::test]
async fn bulk_add_skips_existing_and_duplicates_and_ignores_errors() {
    let existing = Series {
        id: SeriesId::new(3),
        tvdb_id: 1,
        path: "/C/Test/TV/Other".into(),
        ..Default::default()
    };
    let (h, _m, add) = service(fake_info(1), vec![existing]);

    let added = add
        .add_many_series(
            vec![
                (new_series(), Language::ENGLISH),
                (new_series(), Language::ENGLISH),
            ],
            true,
            now(),
        )
        .await
        .unwrap();

    // tvdb 1 is already in the library (fake metadata always answers 1).
    assert!(added.is_empty());
    assert!(h
        .events
        .events()
        .iter()
        .any(|e| matches!(e, TvEvent::SeriesImported(ids) if ids.is_empty())));
}

#[tokio::test]
async fn bulk_add_propagates_validation_errors_unless_ignored() {
    let (_h, _m, add) = service(MetadataAnswer::NotFound, Vec::new());

    let err = add
        .add_many_series(vec![(new_series(), Language::ENGLISH)], false, now())
        .await
        .unwrap_err();
    assert!(matches!(err, TvError::Validation(_)));

    let added = add
        .add_many_series(vec![(new_series(), Language::ENGLISH)], true, now())
        .await
        .unwrap();
    assert!(added.is_empty());
}

// --- path validators ---------------------------------------------------------

#[test]
fn path_validation_rules_stop_at_first_failure() {
    let roots = vec!["/tv".to_string()];
    let existing = vec![
        (SeriesId::new(1), "/tv/Show".to_string()),
        (SeriesId::new(2), "/other/Deep/Show".to_string()),
    ];
    let id = SeriesId::new(0);

    assert_eq!(validate_series_path(id, "/tv/New", &roots, &existing), None);
    assert!(matches!(
        validate_series_path(id, "", &roots, &existing),
        Some(AddSeriesValidationFailure::InvalidPath { .. })
    ));
    assert!(matches!(
        validate_series_path(id, "/tv", &roots, &existing),
        Some(AddSeriesValidationFailure::PathIsRootFolder { .. })
    ));
    assert!(matches!(
        validate_series_path(id, "/tv/Show", &roots, &existing),
        Some(AddSeriesValidationFailure::PathUsedByOtherSeries { .. })
    ));
    // The series' own path is fine.
    assert_eq!(
        validate_series_path(SeriesId::new(1), "/tv/Show", &roots, &existing),
        None
    );
    assert!(matches!(
        validate_series_path(id, "/other", &roots, &existing),
        Some(AddSeriesValidationFailure::PathIsAncestorOfSeries { .. })
    ));
}
