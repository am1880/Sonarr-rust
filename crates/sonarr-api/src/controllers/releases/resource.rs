//! `ReleaseResourceMapper` (`ToResource` / `ToModel`) and the weights
//! `ReleaseControllerBase.MapDecision` adds.

use chrono::{DateTime, Utc};
use sonarr_core::decision::DownloadDecision;
use sonarr_core::ids::IndexerId;
use sonarr_core::models::{
    DownloadProtocol, IndexerFlags, QualityProfile, ReleaseInfo, SceneMapping,
};

use crate::resources::mappers::{self, SpecificationSchema};
use crate::resources::{
    self as api, AlternateTitleResource, ReleaseEpisodeResource, ReleaseResource,
};

fn scene_mapping_resource(m: &SceneMapping) -> AlternateTitleResource {
    AlternateTitleResource {
        title: Some(m.title.clone()),
        season_number: m.season_number,
        scene_season_number: m.scene_season_number,
        scene_origin: m.scene_origin.clone(),
        comment: m.comment.clone(),
    }
}

fn protocol(p: DownloadProtocol) -> api::DownloadProtocol {
    api::DownloadProtocol::from_i32(p.as_i32()).unwrap_or_default()
}

/// `DownloadDecision.ToResource()` plus `ReleaseWeight` (the position in
/// the prioritised list) and `QualityWeight` (the quality's index in the
/// default profile).
pub fn release_resource(
    decision: &DownloadDecision,
    default_profile: &QualityProfile,
    release_weight: i32,
    now: DateTime<Utc>,
) -> ReleaseResource {
    let remote = &decision.remote_episode;
    let release = &remote.release;
    let parsed = &remote.parsed_episode_info;
    let quality = &parsed.quality;
    let describe = |_: &sonarr_core::custom_formats::Specification| SpecificationSchema::default();

    let index = default_profile.get_index(quality.quality.id, false).index;
    let quality_weight = i32::try_from(index).unwrap_or(0).saturating_mul(100)
        + quality.revision.real * 10
        + quality.revision.version;

    let is_torrent = release.download_protocol == DownloadProtocol::Torrent;

    ReleaseResource {
        id: 0,
        guid: Some(release.guid.clone()),
        quality: Some(mappers::quality_model_resource(quality)),
        quality_weight,
        age: i32::try_from(release.age_days(now)).unwrap_or(i32::MAX),
        age_hours: release.age_hours(now),
        age_minutes: release.age_minutes(now),
        size: release.size,
        indexer_id: release.indexer_id.get(),
        indexer: Some(release.indexer.clone()),
        release_group: parsed.release_group.clone(),
        sub_group: None,
        release_hash: parsed.release_hash.clone(),
        title: Some(release.title.clone()),
        full_season: parsed.full_season,
        scene_source: false,
        season_number: parsed.season_number(),
        season_numbers: None,
        languages: Some(remote.languages.iter().map(mappers::language).collect()),
        language_weight: 0,
        air_date: parsed.air_date.clone(),
        series_title: Some(parsed.series_title.clone()),
        episode_numbers: Some(parsed.episode_numbers.clone()),
        absolute_episode_numbers: Some(parsed.absolute_episode_numbers.clone()),
        mapped_season_number: remote.episodes.first().map(|e| e.season_number),
        mapped_episode_numbers: Some(remote.episodes.iter().map(|e| e.episode_number).collect()),
        mapped_absolute_episode_numbers: Some(
            remote
                .episodes
                .iter()
                .filter_map(|e| e.absolute_episode_number)
                .collect(),
        ),
        mapped_series_id: remote.series.as_ref().map(|s| s.id.get()),
        mapped_episode_info: Some(
            remote
                .episodes
                .iter()
                .map(|e| ReleaseEpisodeResource {
                    id: e.id.get(),
                    season_number: e.season_number,
                    episode_number: e.episode_number,
                    absolute_episode_number: e.absolute_episode_number,
                    title: Some(e.title.clone()),
                })
                .collect(),
        ),
        approved: decision.approved(),
        temporarily_rejected: decision.temporarily_rejected(),
        rejected: decision.rejected(),
        tvdb_id: release.tvdb_id,
        tv_rage_id: release.tv_rage_id,
        imdb_id: release.imdb_id.clone(),
        rejections: Some(
            decision
                .rejections
                .iter()
                .map(|r| r.message.clone())
                .collect(),
        ),
        publish_date: release.publish_date,
        comment_url: release.comment_url.clone(),
        download_url: Some(release.download_url.clone()),
        info_url: release.info_url.clone(),
        episode_requested: remote.episode_requested,
        download_allowed: remote.download_allowed,
        release_weight,
        custom_formats: Some(
            remote
                .custom_formats
                .iter()
                .map(|cf| mappers::custom_format_resource(cf, false, &describe))
                .collect(),
        ),
        custom_format_score: remote.custom_format_score,
        scene_mapping: remote.scene_mapping.as_ref().map(scene_mapping_resource),
        magnet_url: release.magnet_url.clone(),
        info_hash: release.info_hash.clone(),
        seeders: release.seeders,
        leechers: match (release.peers, release.seeders) {
            (Some(peers), Some(seeders)) => Some(peers - seeders),
            _ => None,
        },
        protocol: protocol(release.download_protocol),
        // Upstream reads the flags from `TorrentInfo` only.
        indexer_flags: if is_torrent {
            release.indexer_flags.0
        } else {
            0
        },
        is_daily: parsed.is_daily(),
        is_absolute_numbering: parsed.is_absolute_numbering(),
        is_possible_special_episode: parsed.is_possible_special_episode(),
        special: parsed.special,
        series_id: None,
        episode_id: None,
        episode_ids: None,
        download_client_id: None,
        download_client: None,
        should_override: None,
    }
}

/// `ReleaseResource.ToModel()` (pushed releases).
pub fn release_info_from_resource(r: &ReleaseResource) -> ReleaseInfo {
    let protocol = match r.protocol.as_i32() {
        1 => DownloadProtocol::Usenet,
        2 => DownloadProtocol::Torrent,
        _ => DownloadProtocol::Unknown,
    };
    let mut info = ReleaseInfo {
        guid: r.guid.clone().unwrap_or_default(),
        title: r.title.clone().unwrap_or_default(),
        size: r.size,
        download_url: r.download_url.clone().unwrap_or_default(),
        info_url: r.info_url.clone(),
        comment_url: r.comment_url.clone(),
        indexer_id: IndexerId::new(r.indexer_id),
        indexer: r.indexer.clone().unwrap_or_default(),
        download_protocol: protocol,
        tvdb_id: r.tvdb_id,
        tv_rage_id: r.tv_rage_id,
        imdb_id: r.imdb_id.clone(),
        publish_date: r.publish_date,
        ..Default::default()
    };
    if protocol == DownloadProtocol::Torrent {
        info.magnet_url = r.magnet_url.clone();
        info.info_hash = r.info_hash.clone();
        info.seeders = r.seeders;
        info.peers = match (r.seeders, r.leechers) {
            (Some(s), Some(l)) => Some(s + l),
            _ => None,
        };
        info.indexer_flags = IndexerFlags(r.indexer_flags);
    }
    info
}
