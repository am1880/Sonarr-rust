//! Sample notification messages shared by the webhook, Discord, Slack,
//! Telegram, email and custom-script tests (included with `#[path]`).

#![allow(dead_code)]

use chrono::{TimeZone, Utc};
use sonarr_notify::*;

pub fn series() -> SeriesInfo {
    SeriesInfo {
        id: 12,
        title: "The Office (US)".into(),
        title_slug: "the-office-us".into(),
        path: "/tv/The Office (US)".into(),
        tvdb_id: 73244,
        tv_maze_id: 526,
        tmdb_id: 2316,
        imdb_id: Some("tt0386676".into()),
        mal_ids: vec![],
        ani_list_ids: vec![],
        series_type: SeriesType::Standard,
        year: 2005,
        overview: Some("A mockumentary.".into()),
        network: Some("NBC".into()),
        genres: vec!["Comedy".into(), "Sitcom".into()],
        images: vec![
            ImageInfo {
                cover_type: ImageType::Poster,
                url: Some("/MediaCover/12/poster.jpg".into()),
                remote_url: Some("https://artworks.thetvdb.com/poster.jpg".into()),
            },
            ImageInfo {
                cover_type: ImageType::Fanart,
                url: Some("/MediaCover/12/fanart.jpg".into()),
                remote_url: Some("https://artworks.thetvdb.com/fanart.jpg".into()),
            },
        ],
        tags: vec!["zeta".into(), " ".into(), "alpha".into()],
        original_language: Some("English".into()),
        original_country: Some("us".into()),
        tv_rage_id: 6061,
        ratings: RatingsInfo {
            votes: 1000,
            value: 8.6,
        },
        root_folder_path: Some("/tv".into()),
    }
}

pub fn episode(number: i32) -> EpisodeInfo {
    EpisodeInfo {
        id: 100 + number,
        series_id: 12,
        tvdb_id: 300_000 + number,
        season_number: 2,
        episode_number: number,
        absolute_episode_number: Some(6 + number),
        title: format!("Episode {number}"),
        overview: Some(format!("Overview {number}")),
        air_date: Some(format!("2005-09-{:02}", 19 + number)),
        air_date_utc: Some(
            Utc.with_ymd_and_hms(2005, 9, 20 + number as u32, 1, 0, 0)
                .unwrap(),
        ),
        finale_type: None,
    }
}

pub fn quality() -> QualityInfo {
    QualityInfo {
        name: "WEBDL-1080p".into(),
        version: 2,
        real: 0,
        resolution: 1080,
        source: Some("web".into()),
    }
}

pub fn download_client() -> DownloadClientSummary {
    DownloadClientSummary {
        name: "My SAB".into(),
        type_name: "SABnzbd".into(),
    }
}

pub fn grab() -> GrabMessage {
    GrabMessage {
        message: "The Office (US) - 2x01 - Episode 1 [WEBDL-1080p v2]".into(),
        series: series(),
        episodes: vec![episode(1)],
        release: ReleaseSummary {
            release_title: "The.Office.US.S02E01.1080p.WEB-DL.PROPER-GRP".into(),
            indexer: "NZBgeek".into(),
            size: 1_610_612_736,
            quality: quality(),
            release_group: Some("GRP".into()),
            custom_formats: vec![CustomFormatInfo {
                id: 3,
                name: "Proper".into(),
            }],
            custom_format_score: 10,
            languages: vec!["English".into()],
            indexer_flags: vec!["Halfleech".into(), "Freeleech".into()],
            release_type: Some("singleEpisode".into()),
            info_url: None,
            publish_date: None,
            seeders: None,
            peers: None,
        },
        quality: quality(),
        download_client: Some(download_client()),
        download_id: Some("SABnzbd_nzo_abc".into()),
    }
}

pub fn episode_file() -> EpisodeFileInfo {
    EpisodeFileInfo {
        id: 55,
        relative_path: "Season 02/The Office (US) - S02E01.mkv".into(),
        path: "/tv/The Office (US)/Season 02/The Office (US) - S02E01.mkv".into(),
        quality: quality(),
        release_group: Some("GRP".into()),
        scene_name: Some("The.Office.US.S02E01.1080p.WEB-DL.PROPER-GRP".into()),
        size: 1_288_490_189,
        date_added: Some(Utc.with_ymd_and_hms(2024, 3, 4, 5, 6, 7).unwrap()),
        languages: vec!["English".into()],
        media_info: Some(MediaInfoSummary {
            audio_channels: 5.1,
            audio_codec: Some("EAC3".into()),
            audio_languages: vec!["eng".into(), "eng".into(), "fre".into()],
            height: 1080,
            width: 1920,
            subtitles: vec!["eng".into()],
            video_codec: Some("h264".into()),
            video_dynamic_range: Some("".into()),
            video_dynamic_range_type: Some("".into()),
            scan_type: Some("Progressive".into()),
            video_hdr_format: None,
        }),
        source_path: None,
        recycle_bin_path: None,
        indexer_flags: vec!["Freeleech".into()],
        release_type: Some("singleEpisode".into()),
        episode_ids: vec![101],
    }
}

pub fn grabbed_release() -> GrabbedReleaseSummary {
    GrabbedReleaseSummary {
        release_title: "The.Office.US.S02E01.1080p.WEB-DL.PROPER-GRP".into(),
        indexer: "NZBgeek".into(),
        size: Some(1_610_612_736),
        indexer_flags: vec!["Freeleech".into()],
        release_type: Some("singleEpisode".into()),
        custom_formats: vec![],
        custom_format_score: 0,
    }
}

pub fn download(upgrade: bool) -> DownloadMessage {
    let old_files = if upgrade {
        vec![EpisodeFileInfo {
            id: 40,
            relative_path: "Season 02/old.avi".into(),
            path: String::new(),
            quality: QualityInfo {
                name: "SDTV".into(),
                version: 1,
                real: 0,
                resolution: 480,
                source: Some("television".into()),
            },
            size: 350_000_000,
            date_added: Some(Utc.with_ymd_and_hms(2020, 1, 2, 3, 4, 5).unwrap()),
            recycle_bin_path: Some("/recycle/old.avi".into()),
            ..EpisodeFileInfo::default()
        }]
    } else {
        vec![]
    };
    DownloadMessage {
        message: "The Office (US) - 2x01 - Episode 1 [WEBDL-1080p v2]".into(),
        series: series(),
        episodes: vec![episode(1)],
        episode_file: episode_file(),
        old_files,
        source_path: Some("/downloads/complete/The.Office/file.mkv".into()),
        download_client: Some(download_client()),
        download_id: Some("SABnzbd_nzo_abc".into()),
        release: Some(grabbed_release()),
        custom_formats: vec![CustomFormatInfo {
            id: 3,
            name: "Proper".into(),
        }],
        custom_format_score: 10,
    }
}

pub fn import_complete() -> ImportCompleteMessage {
    let mut second = episode_file();
    second.id = 56;
    second.relative_path = "Season 02/The Office (US) - S02E02.mkv".into();
    second.path = "/tv/The Office (US)/Season 02/The Office (US) - S02E02.mkv".into();
    second.media_info = None;
    ImportCompleteMessage {
        message: "The Office (US) - 2x01-2x02".into(),
        series: series(),
        episodes: vec![episode(1), episode(2)],
        episode_files: vec![episode_file(), second],
        source_path: Some("/downloads/complete/The.Office.S02".into()),
        source_title: Some("The.Office.US.S02.1080p.WEB-DL-GRP".into()),
        destination_path: Some("/tv/The Office (US)/Season 02".into()),
        download_client: Some(download_client()),
        download_id: Some("SABnzbd_nzo_abc".into()),
        release: None,
        release_group: Some("GRP".into()),
        release_quality: Some(quality()),
    }
}

pub fn rename() -> RenameMessage {
    RenameMessage {
        series: series(),
        renamed_files: vec![RenamedEpisodeFileInfo {
            episode_file: episode_file(),
            previous_path: "/tv/The Office (US)/Season 02/old name.mkv".into(),
            previous_relative_path: "Season 02/old name.mkv".into(),
        }],
    }
}

pub fn episode_delete() -> EpisodeDeleteMessage {
    EpisodeDeleteMessage {
        message: "The Office (US) - 2x01 - Episode 1".into(),
        series: series(),
        episodes: vec![episode(1)],
        episode_file: episode_file(),
        reason: DeleteMediaFileReason::Manual,
    }
}

pub fn series_add() -> SeriesAddMessage {
    SeriesAddMessage {
        message: "The Office (US) (2005) added".into(),
        series: series(),
    }
}

pub fn series_delete() -> SeriesDeleteMessage {
    SeriesDeleteMessage {
        message: "The Office (US) (2005) deleted".into(),
        series: series(),
        deleted_files: true,
        deleted_files_message: "Series removed and all files were deleted".into(),
    }
}

pub fn health() -> HealthCheck {
    HealthCheck {
        source: "IndexerStatusCheck".into(),
        kind: HealthCheckResult::Warning,
        message: "Indexers unavailable due to failures: NZBgeek".into(),
        wiki_url: Some(
            "https://wiki.servarr.com/sonarr/system#indexers-are-unavailable-due-to-failures"
                .into(),
        ),
    }
}

pub fn application_update() -> ApplicationUpdateMessage {
    ApplicationUpdateMessage {
        message: "Sonarr updated from 4.0.0.1 to 4.0.1.2".into(),
        previous_version: "4.0.0.1".into(),
        new_version: "4.0.1.2".into(),
    }
}

pub fn manual_interaction() -> ManualInteractionRequiredMessage {
    ManualInteractionRequiredMessage {
        message: "The Office (US) - 2x01 - Episode 1 [WEBDL-1080p v2]".into(),
        series: Some(series()),
        episodes: vec![episode(1)],
        quality: Some(quality()),
        download_client: Some(download_client()),
        download_id: Some("SABnzbd_nzo_abc".into()),
        download_title: "The.Office.US.S02E01.1080p.WEB-DL.PROPER-GRP".into(),
        download_size: 1_610_612_736,
        indexer: Some("NZBgeek".into()),
        release_group: Some("GRP".into()),
        download_status: "warning".into(),
        download_status_messages: vec![DownloadStatusMessage {
            title: "file.mkv".into(),
            messages: vec!["Unable to determine if file is a sample".into()],
        }],
        custom_formats: vec![CustomFormatInfo {
            id: 3,
            name: "Proper".into(),
        }],
        custom_format_score: 10,
        release: Some(grabbed_release()),
    }
}
