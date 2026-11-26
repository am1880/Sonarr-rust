//! `insta` JSON snapshots of resources built from representative values.
//! Reviewed against `openapi.json` and the upstream resource classes.

use std::collections::BTreeSet;
use std::time::Duration;

use chrono::{TimeZone, Utc};
use insta::assert_json_snapshot;
use sonarr_core::ids::*;
use sonarr_core::models as core;

use super::mappers::*;
use super::*;
use crate::paging::PagingSpec;

fn date(y: i32, m: u32, d: u32, h: u32) -> chrono::DateTime<Utc> {
    Utc.with_ymd_and_hms(y, m, d, h, 0, 0)
        .single()
        .unwrap_or_default()
}

fn sample_series() -> core::Series {
    core::Series {
        id: SeriesId::new(1),
        tvdb_id: 81189,
        tv_rage_id: 18164,
        tv_maze_id: 169,
        imdb_id: Some("tt0903747".into()),
        tmdb_id: 1396,
        title: "Breaking Bad".into(),
        clean_title: "breakingbad".into(),
        sort_title: "breaking bad".into(),
        status: core::SeriesStatus::Ended,
        overview: Some("A chemistry teacher...".into()),
        air_time: Some("21:00".into()),
        monitored: true,
        monitor_new_items: core::NewItemMonitorType::All,
        quality_profile_id: QualityProfileId::new(4),
        season_folder: true,
        runtime: 47,
        images: vec![core::MediaCover {
            cover_type: core::MediaCoverType::Poster,
            url: Some("/MediaCover/1/poster.jpg?lastWrite=638".into()),
            remote_url: Some("https://artworks.thetvdb.com/banners/posters/81189-10.jpg".into()),
        }],
        series_type: core::SeriesType::Standard,
        network: Some("AMC".into()),
        title_slug: "breaking-bad".into(),
        path: "/tv/Breaking Bad".into(),
        year: 2008,
        ratings: core::Ratings {
            votes: 31714,
            value: 9.0,
        },
        genres: vec!["Crime".into(), "Drama".into()],
        certification: Some("TV-MA".into()),
        added: date(2024, 1, 2, 3),
        first_aired: Some(date(2008, 1, 20, 0)),
        last_aired: Some(date(2013, 9, 29, 0)),
        original_language: core::Language::ENGLISH,
        season_type: Some("official".into()),
        seasons: vec![
            core::Season {
                season_number: 0,
                monitored: false,
                ..Default::default()
            },
            core::Season {
                season_number: 1,
                monitored: true,
                ..Default::default()
            },
        ],
        tags: BTreeSet::from([TagId::new(2)]),
        ..Default::default()
    }
}

#[test]
fn series_resource_snapshot() {
    assert_json_snapshot!(series_resource(&sample_series(), false));
}

#[test]
fn series_resource_round_trips_through_to_model() {
    let resource = series_resource(&sample_series(), false);
    let model = series_from_resource(&resource).unwrap_or_default();
    assert_eq!(model.title, "Breaking Bad");
    assert_eq!(model.tags, BTreeSet::from([TagId::new(2)]));
    assert_eq!(model.status, core::SeriesStatus::Ended);
    assert_eq!(model.original_language, core::Language::ENGLISH);
}

#[test]
fn episode_resource_snapshot() {
    let episode = core::Episode {
        id: EpisodeId::new(10),
        series_id: SeriesId::new(1),
        tvdb_id: 349232,
        episode_file_id: EpisodeFileId::new(7),
        season_number: 1,
        episode_number: 1,
        title: "Pilot".into(),
        air_date: Some("2008-01-20".into()),
        air_date_utc: Some(date(2008, 1, 21, 2)),
        overview: Some("Walter White...".into()),
        monitored: true,
        absolute_episode_number: Some(1),
        runtime: 58,
        finale_type: None,
        ..Default::default()
    };
    assert_json_snapshot!(episode_resource(&episode));
}

#[test]
fn episode_file_resource_snapshot() {
    let file = core::EpisodeFile {
        id: EpisodeFileId::new(7),
        series_id: SeriesId::new(1),
        season_number: 1,
        relative_path: "Season 01/Breaking Bad - S01E01 - Pilot Bluray-1080p.mkv".into(),
        size: 2_400_000_000,
        date_added: date(2024, 1, 2, 4),
        scene_name: Some("Breaking.Bad.S01E01.1080p.BluRay.x264-GRP".into()),
        release_group: Some("GRP".into()),
        quality: core::QualityModel::new(
            core::Quality::BLURAY_1080P,
            core::Revision::new(1, 0, false),
        ),
        languages: vec![core::Language::ENGLISH],
        release_type: core::ReleaseType::SingleEpisode,
        media_info: Some(core::MediaInfo {
            video_bit_depth: 8,
            video_bitrate: 8_000_000,
            width: 1920,
            height: 1080,
            run_time: Duration::from_secs(58 * 60 + 3),
            video_fps: 23.976023,
            scan_type: Some("Progressive".into()),
            audio_streams: vec![core::MediaInfoAudioStream {
                language: Some("eng".into()),
                bitrate: 640_000,
                channels: 6,
                ..Default::default()
            }],
            subtitle_streams: vec![
                core::MediaInfoSubtitleStream {
                    language: Some("eng".into()),
                    ..Default::default()
                },
                core::MediaInfoSubtitleStream {
                    language: Some("spa".into()),
                    ..Default::default()
                },
            ],
            ..Default::default()
        }),
        ..Default::default()
    };
    let extras = EpisodeFileExtras {
        quality_cutoff_not_met: false,
        custom_formats: vec![CustomFormatResource {
            id: 3,
            name: Some("x264".into()),
            ..Default::default()
        }],
        custom_format_score: 10,
        media_info: Some(MediaInfoFormats {
            audio_channels: 5.1,
            audio_codec: Some("AC3".into()),
            video_codec: Some("x264".into()),
            video_dynamic_range: Some(String::new()),
            video_dynamic_range_type: Some(String::new()),
        }),
    };
    assert_json_snapshot!(episode_file_resource(&file, "/tv/Breaking Bad", &extras));
}

fn sample_profile() -> core::QualityProfile {
    let single = |q: core::Quality, allowed: bool| core::QualityProfileQualityItem {
        quality: Some(q),
        allowed,
        ..Default::default()
    };
    core::QualityProfile {
        id: QualityProfileId::new(4),
        name: "HD-1080p".into(),
        upgrade_allowed: true,
        cutoff: 7,
        min_format_score: 0,
        cutoff_format_score: 100,
        min_upgrade_format_score: 1,
        format_items: vec![core::ProfileFormatItem {
            format: CustomFormatId::new(3),
            score: 10,
        }],
        items: vec![
            single(core::Quality::SDTV, false),
            core::QualityProfileQualityItem {
                id: 1000,
                name: Some("WEB 1080p".into()),
                items: vec![
                    single(core::Quality::WEBRIP_1080P, true),
                    single(core::Quality::WEBDL_1080P, true),
                ],
                allowed: true,
                ..Default::default()
            },
            single(core::Quality::BLURAY_1080P, true),
        ],
    }
}

#[test]
fn quality_profile_resource_snapshot() {
    let res = quality_profile_resource(&sample_profile(), |id| {
        (id.get() == 3).then(|| "x264".to_string())
    });
    assert_json_snapshot!(res);
    let back = quality_profile_from_resource(&res).unwrap_or_default();
    assert_eq!(back, sample_profile());
}

#[test]
fn quality_definition_resource_snapshot() {
    let def = core::QualityDefinition {
        id: QualityDefinitionId::new(8),
        quality: core::Quality::WEBDL_1080P,
        title: "WEBDL-1080p".into(),
        weight: 15,
        min_size: Some(4.0),
        max_size: None,
        preferred_size: Some(95.0),
        ..Default::default()
    };
    let res = quality_definition_resource(&def);
    assert_json_snapshot!(res);
    assert_eq!(
        quality_definition_from_resource(&res)
            .unwrap_or_default()
            .quality,
        core::Quality::WEBDL_1080P
    );
}

#[test]
fn naming_config_resource_snapshot() {
    let n = core::NamingConfig {
        id: NamingConfigId::new(1),
        ..Default::default()
    };
    let res = naming_config_resource(&n);
    assert_json_snapshot!(res);
    assert_eq!(naming_config_from_resource(&res).unwrap_or_default(), n);
}

#[test]
fn delay_profile_resource_snapshot() {
    let d = core::DelayProfile {
        id: DelayProfileId::new(1),
        enable_usenet: true,
        enable_torrent: true,
        preferred_protocol: core::DownloadProtocol::Usenet,
        usenet_delay: 0,
        torrent_delay: 60,
        order: 2147483647,
        bypass_if_highest_quality: true,
        bypass_if_above_custom_format_score: false,
        minimum_custom_format_score: 0,
        tags: BTreeSet::new(),
    };
    let res = delay_profile_resource(&d);
    assert_json_snapshot!(res);
    assert_eq!(delay_profile_from_resource(&res), d);
}

#[test]
fn release_profile_resource_snapshot() {
    let p = core::ReleaseProfile {
        id: ReleaseProfileId::new(2),
        name: Some("No x265".into()),
        required: vec![],
        ignored: vec!["x265".into(), "/hevc/i".into()],
        indexer_ids: vec![IndexerId::new(5)],
        tags: BTreeSet::from([TagId::new(1)]),
        ..Default::default()
    };
    let res = release_profile_resource(&p);
    assert_json_snapshot!(res);
    assert_eq!(release_profile_from_resource(&res).unwrap_or_default(), p);
}

#[test]
fn custom_format_resource_snapshot() {
    let spec = sonarr_core::custom_formats::Specification::from_stored_json(&serde_json::json!({
        "type": "ReleaseTitleSpecification",
        "body": {"name": "x264", "negate": false, "required": true, "value": "[xh][ .]?264"},
    }))
    .unwrap();
    let cf = core::CustomFormat {
        id: CustomFormatId::new(3),
        name: "x264".into(),
        include_custom_format_when_renaming: false,
        specifications: vec![spec],
    };
    let describe = |spec: &sonarr_core::custom_formats::Specification| SpecificationSchema {
        implementation_name: Some("Release Title".into()),
        info_link: Some("https://wiki.servarr.com/sonarr/settings#custom-formats-2".into()),
        fields: vec![Field {
            order: 0,
            name: Some("value".into()),
            label: Some("Regular Expression".into()),
            help_text: Some("Custom Format RegEx is Case Insensitive".into()),
            value: spec.to_stored_json()["body"].get("value").cloned(),
            r#type: Some("textbox".into()),
            ..Default::default()
        }],
    };
    assert_json_snapshot!(
        "custom_format_with_details",
        custom_format_resource(&cf, true, &describe)
    );
    // Without details only id and name are written; id is written even when 0.
    let mut bare = cf.clone();
    bare.id = CustomFormatId::new(0);
    assert_json_snapshot!(
        "custom_format_bare",
        custom_format_resource(&bare, false, &describe)
    );
}

#[test]
fn system_resource_snapshot() {
    let info = crate::services::SystemInfo {
        app_name: "Sonarr".into(),
        startup_path: "/app/bin".into(),
        app_data: "/config".into(),
        os_name: "alpine".into(),
        os_version: "3.20".into(),
        is_linux: true,
        is_osx: false,
        is_windows: false,
        is_docker: true,
        is_containerized: true,
        runtime_version: "1.85.0".into(),
        start_time: date(2024, 5, 1, 12),
        database_version: Some("3.45.1".into()),
        migration_version: 215,
        package_version: Some("4.0.15.2941-ls1".into()),
        package_author: Some("linuxserver.io".into()),
        package_update_mechanism: UpdateMechanism::Docker,
        ..Default::default()
    };
    let config = crate::ApiConfig {
        version: "4.0.15.2941".into(),
        build_time: date(2024, 4, 30, 0),
        is_debug: false,
        ..Default::default()
    };
    assert_json_snapshot!(crate::controllers::system::system_resource(&info, &config));
}

#[test]
fn language_resources_snapshot() {
    let list = crate::controllers::language::all_language_resources();
    assert_json_snapshot!(&list[..4]);
}

#[test]
fn paging_resource_snapshot() {
    let spec = PagingSpec {
        page: 1,
        page_size: 20,
        sort_key: "airDateUtc".into(),
        sort_direction: SortDirection::Descending,
    };
    let ep = EpisodeResource {
        id: 10,
        series_id: 1,
        title: Some("Pilot".into()),
        ..Default::default()
    };
    assert_json_snapshot!(spec.into_resource(1, vec![ep]));
}

/// Default-valued resources: shows every member upstream always writes
/// (value types) and confirms nullable members are omitted.
#[test]
fn default_resource_shapes() {
    assert_json_snapshot!("default_queue", QueueResource::default());
    assert_json_snapshot!("default_history", HistoryResource::default());
    assert_json_snapshot!("default_command", CommandResource::default());
    assert_json_snapshot!("default_indexer", IndexerResource::default());
    assert_json_snapshot!("default_download_client", DownloadClientResource::default());
    assert_json_snapshot!("default_notification", NotificationResource::default());
    assert_json_snapshot!("default_import_list", ImportListResource::default());
    assert_json_snapshot!("default_release", ReleaseResource::default());
    assert_json_snapshot!("default_blocklist", BlocklistResource::default());
    assert_json_snapshot!("default_root_folder", RootFolderResource::default());
    assert_json_snapshot!("default_tag", TagResource::default());
    assert_json_snapshot!("default_disk_space", DiskSpaceResource::default());
    assert_json_snapshot!("default_log", LogResource::default());
    assert_json_snapshot!("default_update", UpdateResource::default());
    assert_json_snapshot!("default_backup", BackupResource::default());
    assert_json_snapshot!("default_host_config", HostConfigResource::default());
    assert_json_snapshot!("default_ui_config", UiConfigResource::default());
    assert_json_snapshot!(
        "default_media_management_config",
        MediaManagementConfigResource::default()
    );
    assert_json_snapshot!("default_indexer_config", IndexerConfigResource::default());
    assert_json_snapshot!(
        "default_download_client_config",
        DownloadClientConfigResource::default()
    );
    assert_json_snapshot!("default_queue_status", QueueStatusResource::default());
    assert_json_snapshot!("default_health", HealthResource::default());
}

#[test]
fn resources_deserialise_leniently() {
    // Enums by any case or integer, unknown members ignored, nulls accepted.
    let json = r#"{"id": 5, "label": "4k", "extra": true}"#;
    let tag: TagResource = serde_json::from_str(json).unwrap_or_default();
    assert_eq!(tag.id, 5);
    let json = r#"{"enableUsenet": true, "preferredProtocol": 2, "tags": null}"#;
    let d: DelayProfileResource = serde_json::from_str(json).unwrap_or_default();
    assert_eq!(d.preferred_protocol, DownloadProtocol::Torrent);
    assert_eq!(d.tags, None);
    let json =
        r#"{"seriesType": "ANIME", "added": "2024-01-02T03:04:05.123Z", "nextAiring": null}"#;
    let s: SeriesResource = serde_json::from_str(json).unwrap_or_default();
    assert_eq!(s.series_type, SeriesTypes::Anime);
    assert_eq!(
        s.added,
        Utc.with_ymd_and_hms(2024, 1, 2, 3, 4, 5)
            .single()
            .unwrap_or_default()
            + chrono::Duration::milliseconds(123)
    );
}
