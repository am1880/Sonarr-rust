//! Port of upstream `TvTests/SeriesFolderPathBuilderFixture`.

mod tv_common;

use std::sync::Arc;

use sonarr_core::models::Series;
use sonarr_core::tv::memory::StaticRootFolders;
use sonarr_core::tv::path_builder::SeriesPathBuilder;
use sonarr_core::tv::TvError;
use tv_common::*;

fn setup() -> Series {
    Series {
        title: "Series Title".into(),
        path: "/C/Test/TV/Series.Title".into(),
        root_folder_path: None,
        ..series()
    }
}

fn builder(existing_root: Option<&str>) -> SeriesPathBuilder {
    SeriesPathBuilder::new(
        title_namer(),
        Arc::new(StaticRootFolders {
            paths: existing_root
                .map(|r| vec![r.to_string()])
                .unwrap_or_default(),
        }),
    )
}

#[tokio::test]
async fn should_create_new_series_path() {
    let mut s = setup();
    s.root_folder_path = Some("/C/Test/TV2".into());

    let path = builder(None).build_path(&s, false).await.unwrap();

    assert_eq!(path, "/C/Test/TV2/Series Title");
}

#[tokio::test]
async fn should_reuse_existing_relative_folder_name() {
    let mut s = setup();
    s.root_folder_path = Some("/C/Test/TV2".into());

    let path = builder(Some("/C/Test/TV"))
        .build_path(&s, true)
        .await
        .unwrap();

    assert_eq!(path, "/C/Test/TV2/Series.Title");
}

#[tokio::test]
async fn should_reuse_existing_relative_folder_structure() {
    let mut s = setup();
    s.root_folder_path = Some("/C/Test/TV2".into());
    s.path = "/C/Test/TV/S/Series.Title".into();

    let path = builder(Some("/C/Test/TV"))
        .build_path(&s, true)
        .await
        .unwrap();

    assert_eq!(path, "/C/Test/TV2/S/Series.Title");
}

#[tokio::test]
async fn should_use_built_path_for_new_series() {
    let mut s = setup();
    s.root_folder_path = Some("/C/Test/TV2".into());
    s.path = String::new();

    let path = builder(None).build_path(&s, true).await.unwrap();

    assert_eq!(path, "/C/Test/TV2/Series Title");
}

#[tokio::test]
async fn should_fall_back_to_folder_name_without_matching_root_folder() {
    let mut s = setup();
    s.root_folder_path = Some("/C/Test/TV2".into());
    s.path = "/elsewhere/S/Series.Title".into();

    let path = builder(Some("/C/Test/TV"))
        .build_path(&s, true)
        .await
        .unwrap();

    assert_eq!(path, "/C/Test/TV2/Series.Title");
}

#[tokio::test]
async fn should_require_root_folder() {
    let s = setup();
    assert!(matches!(
        builder(None).build_path(&s, false).await,
        Err(TvError::RootFolderNotProvided)
    ));
}
