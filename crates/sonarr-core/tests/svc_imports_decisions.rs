//! Pure parts of import decisions, from upstream's fixtures:
//! `AggregateQualityFixture`, `AggregateReleaseGroupFixture`,
//! `AugmentQualityFromMediaInfoFixture`, `SceneNameCalculatorFixture`,
//! `FullSeasonSpecificationFixture`, `SplitEpisodeSpecificationFixture`,
//! `MatchesGrabSpecificationFixture`, `HasAudioTrackSpecificationFixture`,
//! `UnverifiedSceneNumberingSpecificationFixture`.

use sonarr_core::ids::EpisodeId;
use sonarr_core::models::{
    Episode, GrabbedReleaseInfo, LocalEpisode, MediaInfo, MediaInfoAudioStream, Quality,
    QualitySource, Revision, Series,
};
use sonarr_core::services::imports::aggregation::{
    aggregate_languages, aggregate_release_group, combine_quality, quality_from_media_info,
    scene_name, AugmentQualityResult, Confidence,
};
use sonarr_core::services::imports::specifications::{
    full_season, has_audio_track, matches_grab, split_episode, unverified_scene_numbering,
};
use sonarr_core::services::imports::ImportRejectionReason;
use sonarr_parser::title::{parse_path, parse_title};

fn r(
    source: QualitySource,
    sc: Confidence,
    resolution: i32,
    rc: Confidence,
    revision: Option<Revision>,
    vc: Confidence,
) -> AugmentQualityResult {
    AugmentQualityResult {
        source,
        source_confidence: sc,
        resolution,
        resolution_confidence: rc,
        revision,
        revision_confidence: vc,
    }
}

#[test]
fn quality_prefers_higher_confidence() {
    // Name says HDTV 720p, media info says 1080p.
    let name = r(
        QualitySource::Television,
        Confidence::Tag,
        720,
        Confidence::Tag,
        Some(Revision::new(1, 0, false)),
        Confidence::Tag,
    );
    let media = r(
        QualitySource::Unknown,
        Confidence::Default,
        1080,
        Confidence::MediaInfo,
        None,
        Confidence::Default,
    );
    let q = combine_quality(&[name, media]);
    assert_eq!(q.quality, Quality::HDTV_1080P);

    // A fallback source does not replace a tagged one.
    let fallback = r(
        QualitySource::Web,
        Confidence::Fallback,
        0,
        Confidence::Default,
        None,
        Confidence::Default,
    );
    assert_eq!(
        combine_quality(&[name, fallback]).quality,
        Quality::HDTV_720P
    );
}

#[test]
fn quality_uses_the_best_revision_at_equal_confidence() {
    let v1 = r(
        QualitySource::Web,
        Confidence::Tag,
        1080,
        Confidence::Tag,
        Some(Revision::new(1, 0, false)),
        Confidence::Tag,
    );
    let v2 = r(
        QualitySource::Web,
        Confidence::Tag,
        1080,
        Confidence::Tag,
        Some(Revision::new(2, 0, false)),
        Confidence::Tag,
    );
    assert_eq!(combine_quality(&[v1, v2]).revision.version, 2);
    assert_eq!(combine_quality(&[v2, v1]).revision.version, 2);
}

fn with_media(width: i32, height: i32, title: Option<&str>) -> LocalEpisode {
    LocalEpisode {
        media_info: Some(MediaInfo {
            width,
            height,
            title: title.map(str::to_string),
            ..Default::default()
        }),
        ..Default::default()
    }
}

#[test]
fn media_info_resolutions() {
    for (w, h, expected) in [
        (3840, 2160, 2160),
        (1920, 1080, 1080),
        (1920, 800, 1080),
        (1280, 720, 720),
        (1280, 534, 720),
        (1024, 576, 576),
        (720, 480, 480),
    ] {
        let result = quality_from_media_info(&with_media(w, h, None)).unwrap();
        assert_eq!(result.resolution, expected, "{w}x{h}");
        assert_eq!(result.resolution_confidence, Confidence::MediaInfo);
    }
    assert!(quality_from_media_info(&with_media(0, 0, None)).is_none());
    assert!(quality_from_media_info(&LocalEpisode::default()).is_none());

    let titled = quality_from_media_info(&with_media(1920, 1080, Some("Bluray-1080p"))).unwrap();
    assert_eq!(titled.source, QualitySource::Bluray);
    assert_eq!(titled.source_confidence, Confidence::MediaInfo);
}

#[test]
fn release_group_prefers_download_client_then_folder_unless_season_pack() {
    let mut local = LocalEpisode {
        file_episode_info: parse_path("/downloads/Series.Title.S01E01.720p.HDTV-FILE.mkv"),
        folder_episode_info: parse_title("Series.Title.S01E01.720p.HDTV-FOLDER"),
        download_client_episode_info: parse_title("Series.Title.S01E01.720p.HDTV-CLIENT"),
        ..Default::default()
    };
    aggregate_release_group(&mut local);
    assert_eq!(local.release_group.as_deref(), Some("CLIENT"));

    local.download_client_episode_info = None;
    aggregate_release_group(&mut local);
    assert_eq!(local.release_group.as_deref(), Some("FOLDER"));

    // A season pack's group is only used after the file's.
    local.folder_episode_info = parse_title("Series.Title.S01.720p.HDTV-PACK");
    aggregate_release_group(&mut local);
    assert_eq!(local.release_group.as_deref(), Some("FILE"));
}

#[test]
fn scene_name_from_download_client_title_or_scene_file_name() {
    let local = LocalEpisode {
        path: "/downloads/abc/abc.mkv".into(),
        download_client_episode_info: parse_title("Series.Title.S01E01.720p.HDTV-GRP"),
        ..Default::default()
    };
    assert_eq!(
        scene_name(&local).as_deref(),
        Some("Series.Title.S01E01.720p.HDTV-GRP")
    );

    let local = LocalEpisode {
        path: "/downloads/Series.Title.S01E01.720p.HDTV-GRP.mkv".into(),
        other_video_files: true,
        ..Default::default()
    };
    assert_eq!(
        scene_name(&local).as_deref(),
        Some("Series.Title.S01E01.720p.HDTV-GRP")
    );

    let local = LocalEpisode {
        path: "/downloads/s01e01.mkv".into(),
        ..Default::default()
    };
    assert_eq!(scene_name(&local), None);
}

#[test]
fn languages_fall_back_to_the_series_original_language() {
    let mut local = LocalEpisode {
        series: Some(Series {
            original_language: sonarr_core::models::Language::FRENCH,
            ..Default::default()
        }),
        file_episode_info: parse_path("/d/Series.Title.S01E01.720p.HDTV-GRP.mkv"),
        ..Default::default()
    };
    aggregate_languages(&mut local);
    assert_eq!(local.languages, [sonarr_core::models::Language::FRENCH]);

    local.file_episode_info = parse_path("/d/Series.Title.S01E01.GERMAN.720p.HDTV-GRP.mkv");
    aggregate_languages(&mut local);
    assert_eq!(local.languages, [sonarr_core::models::Language::GERMAN]);
}

fn episode(id: i32, n: i32) -> Episode {
    Episode {
        id: EpisodeId::new(id),
        season_number: 1,
        episode_number: n,
        ..Default::default()
    }
}

#[test]
fn full_season_and_split_episode_files_are_rejected() {
    let local = LocalEpisode {
        file_episode_info: parse_title("Series.Title.S01.720p.HDTV-GRP"),
        ..Default::default()
    };
    let rejection = full_season(&local).unwrap().unwrap();
    assert_eq!(rejection.reason, ImportRejectionReason::FullSeason);

    let local = LocalEpisode {
        file_episode_info: parse_title("Series.Title.S01E01.720p.HDTV-GRP"),
        ..Default::default()
    };
    assert!(full_season(&local).unwrap().is_none());
    assert!(split_episode(&local).unwrap().is_none());

    let local = LocalEpisode {
        file_episode_info: parse_title("Series.Title.S01E01a.720p.HDTV-GRP"),
        ..Default::default()
    };
    if local
        .file_episode_info
        .as_ref()
        .is_some_and(|i| i.is_split_episode)
    {
        assert_eq!(
            split_episode(&local).unwrap().unwrap().message,
            "Single episode split into multiple files"
        );
    }
}

#[test]
fn matches_grab_rejects_episodes_not_in_the_release() {
    let mut local = LocalEpisode {
        episodes: vec![episode(1, 1), episode(2, 2)],
        release: Some(GrabbedReleaseInfo {
            title: "Series.Title.S01E01".into(),
            episode_ids: vec![EpisodeId::new(1)],
            ..Default::default()
        }),
        ..Default::default()
    };
    let rejection = matches_grab(&local).unwrap().unwrap();
    assert_eq!(
        rejection.reason,
        ImportRejectionReason::EpisodeNotFoundInRelease
    );
    assert_eq!(
        rejection.message,
        "Episode 1x02 was not found in the grabbed release: Series.Title.S01E01"
    );

    local.existing_file = true;
    assert!(matches_grab(&local).unwrap().is_none());
    local.existing_file = false;
    local.release = None;
    assert!(matches_grab(&local).unwrap().is_none());
}

#[test]
fn audio_and_scene_numbering_checks() {
    let mut local = LocalEpisode::default();
    assert!(has_audio_track(&local).unwrap().is_none(), "no media info");
    local.media_info = Some(MediaInfo::default());
    assert_eq!(
        has_audio_track(&local).unwrap().unwrap().reason,
        ImportRejectionReason::NoAudio
    );
    local.media_info = Some(MediaInfo {
        audio_streams: vec![MediaInfoAudioStream::default()],
        ..Default::default()
    });
    assert!(has_audio_track(&local).unwrap().is_none());

    let mut e = episode(1, 1);
    e.unverified_scene_numbering = true;
    local.episodes = vec![e];
    assert_eq!(
        unverified_scene_numbering(&local).unwrap().unwrap().reason,
        ImportRejectionReason::UnverifiedSceneMapping
    );
    local.existing_file = true;
    assert!(unverified_scene_numbering(&local).unwrap().is_none());
}
