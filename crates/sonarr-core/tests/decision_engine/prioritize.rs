//! Port of `PrioritizeDownloadDecisionFixture`.

use chrono::Duration;
use sonarr_core::decision::{
    prioritize_decisions, DownloadDecision, PrioritizationContext, ProperDownloadTypes,
};
use sonarr_core::ids::{EpisodeId, QualityProfileId};
use sonarr_core::models::{
    DelayProfile, DownloadProtocol, Episode, Language, ParsedEpisodeInfo, Quality, QualityModel,
    QualityProfile, ReleaseInfo, RemoteEpisode, Revision, Series, SeriesType,
};

use crate::common::{default_qualities, mb, now};

struct Fixture {
    series: Series,
    profile: QualityProfile,
    delay_profiles: Vec<DelayProfile>,
    propers: ProperDownloadTypes,
    next_guid: usize,
}

fn fixture() -> Fixture {
    let mut f = Fixture {
        series: Series {
            id: 1.into(),
            runtime: 60,
            quality_profile_id: QualityProfileId::new(1),
            ..Default::default()
        },
        profile: QualityProfile {
            id: QualityProfileId::new(1),
            items: default_qualities(&[]),
            ..Default::default()
        },
        delay_profiles: Vec::new(),
        propers: ProperDownloadTypes::PreferAndUpgrade,
        next_guid: 0,
    };
    f.given_preferred_protocol(DownloadProtocol::Usenet);
    f
}

fn episode(id: i32) -> Episode {
    Episode {
        id: EpisodeId::new(id),
        episode_number: id,
        runtime: 0,
        ..Default::default()
    }
}

fn q(quality: Quality, version: i32) -> QualityModel {
    QualityModel::new(quality, Revision::new(version, 0, false))
}

struct Release {
    age_days: i64,
    size: i64,
    protocol: DownloadProtocol,
    indexer_priority: i32,
}

impl Default for Release {
    fn default() -> Self {
        Self {
            age_days: 0,
            size: 0,
            protocol: DownloadProtocol::Usenet,
            indexer_priority: 25,
        }
    }
}

impl Fixture {
    fn given_preferred_protocol(&mut self, protocol: DownloadProtocol) {
        self.delay_profiles = vec![DelayProfile {
            preferred_protocol: protocol,
            ..Default::default()
        }];
    }

    fn given_preferred_size(&mut self, size: Option<f64>) {
        for item in &mut self.profile.items {
            if item.quality.is_some() {
                item.preferred_size = size;
            } else {
                item.items.iter_mut().for_each(|i| i.preferred_size = size);
            }
        }
    }

    fn remote(
        &mut self,
        episodes: Vec<Episode>,
        quality: QualityModel,
        language: Language,
        release: Release,
    ) -> RemoteEpisode {
        self.next_guid += 1;
        RemoteEpisode {
            parsed_episode_info: ParsedEpisodeInfo {
                quality,
                languages: vec![language],
                ..Default::default()
            },
            episodes,
            release: ReleaseInfo {
                guid: format!("release-{}", self.next_guid),
                publish_date: now() - Duration::days(release.age_days),
                size: release.size,
                download_protocol: release.protocol,
                indexer_priority: release.indexer_priority,
                ..Default::default()
            },
            series: Some(self.series.clone()),
            ..Default::default()
        }
    }

    fn simple(&mut self, ep: i32, quality: QualityModel) -> RemoteEpisode {
        self.remote(
            vec![episode(ep)],
            quality,
            Language::ENGLISH,
            Release::default(),
        )
    }

    fn prioritize(&self, remotes: &[&RemoteEpisode]) -> Vec<DownloadDecision> {
        let decisions = remotes
            .iter()
            .map(|r| DownloadDecision::approved_for((*r).clone()))
            .collect();
        prioritize_decisions(
            decisions,
            PrioritizationContext {
                download_propers_and_repacks: self.propers,
                delay_profiles: &self.delay_profiles,
                quality_profiles: std::slice::from_ref(&self.profile),
                now: now(),
            },
        )
    }
}

fn guid(d: &DownloadDecision) -> &str {
    &d.remote_episode.release.guid
}

fn torrent(remote: &mut RemoteEpisode, seeders: i32, peers: Option<i32>, size: i64) {
    remote.release.publish_date = now();
    remote.release.size = size;
    remote.release.download_protocol = DownloadProtocol::Torrent;
    remote.release.seeders = Some(seeders);
    remote.release.peers = peers;
}

#[test]
fn should_put_reals_before_non_reals() {
    let mut f = fixture();
    let r1 = f.simple(
        1,
        QualityModel::new(Quality::HDTV_720P, Revision::new(1, 0, false)),
    );
    let r2 = f.simple(
        1,
        QualityModel::new(Quality::HDTV_720P, Revision::new(1, 1, false)),
    );
    let result = f.prioritize(&[&r1, &r2]);
    assert_eq!(
        result[0]
            .remote_episode
            .parsed_episode_info
            .quality
            .revision
            .real,
        1
    );
}

#[test]
fn should_put_propers_before_non_propers() {
    let mut f = fixture();
    let r1 = f.simple(1, q(Quality::HDTV_720P, 1));
    let r2 = f.simple(1, q(Quality::HDTV_720P, 2));
    let result = f.prioritize(&[&r1, &r2]);
    assert_eq!(
        result[0]
            .remote_episode
            .parsed_episode_info
            .quality
            .revision
            .version,
        2
    );
}

#[test]
fn should_put_higher_quality_before_lower() {
    let mut f = fixture();
    let r1 = f.simple(1, QualityModel::from(Quality::SDTV));
    let r2 = f.simple(1, QualityModel::from(Quality::HDTV_720P));
    let result = f.prioritize(&[&r1, &r2]);
    assert_eq!(
        result[0].remote_episode.parsed_episode_info.quality.quality,
        Quality::HDTV_720P
    );
}

#[test]
fn should_order_by_lowest_number_of_episodes() {
    let mut f = fixture();
    let r1 = f.simple(2, QualityModel::from(Quality::HDTV_720P));
    let r2 = f.simple(1, QualityModel::from(Quality::HDTV_720P));
    let result = f.prioritize(&[&r1, &r2]);
    assert_eq!(result[0].remote_episode.episodes[0].episode_number, 1);
}

#[test]
fn should_order_by_lowest_number_of_episodes_with_multiple_episodes() {
    let mut f = fixture();
    let hd = QualityModel::from(Quality::HDTV_720P);
    let r1 = f.remote(
        vec![episode(2), episode(3)],
        hd,
        Language::ENGLISH,
        Release::default(),
    );
    let r2 = f.remote(
        vec![episode(1), episode(2)],
        hd,
        Language::ENGLISH,
        Release::default(),
    );
    let result = f.prioritize(&[&r1, &r2]);
    assert_eq!(result[0].remote_episode.episodes[0].episode_number, 1);
}

#[test]
fn should_order_by_age_then_largest_rounded_to_200mb() {
    let mut f = fixture();
    let sd = QualityModel::from(Quality::SDTV);
    let hd = QualityModel::from(Quality::HDTV_720P);
    let r_sd = f.remote(
        vec![episode(1)],
        sd,
        Language::ENGLISH,
        Release {
            size: mb(100),
            age_days: 1,
            ..Default::default()
        },
    );
    let r_small_old = f.remote(
        vec![episode(1)],
        hd,
        Language::ENGLISH,
        Release {
            size: mb(1200),
            age_days: 1000,
            ..Default::default()
        },
    );
    let r_small_young = f.remote(
        vec![episode(1)],
        hd,
        Language::ENGLISH,
        Release {
            size: mb(1250),
            age_days: 10,
            ..Default::default()
        },
    );
    let r_large_young = f.remote(
        vec![episode(1)],
        hd,
        Language::ENGLISH,
        Release {
            size: mb(3000),
            age_days: 1,
            ..Default::default()
        },
    );
    let result = f.prioritize(&[&r_sd, &r_small_old, &r_small_young, &r_large_young]);
    assert_eq!(guid(&result[0]), r_large_young.release.guid);
}

#[test]
fn should_order_by_closest_to_preferred_size_if_both_under() {
    // 200 MB/Min * 60 Min Runtime = 12000 MB
    let mut f = fixture();
    f.given_preferred_size(Some(200.0));
    let hd = QualityModel::from(Quality::HDTV_720P);
    let small = f.remote(
        vec![episode(1)],
        hd,
        Language::ENGLISH,
        Release {
            size: mb(1200),
            age_days: 1,
            ..Default::default()
        },
    );
    let large = f.remote(
        vec![episode(1)],
        hd,
        Language::ENGLISH,
        Release {
            size: mb(10000),
            age_days: 1,
            ..Default::default()
        },
    );
    let result = f.prioritize(&[&small, &large]);
    assert_eq!(guid(&result[0]), large.release.guid);
}

#[test]
fn should_order_by_closest_to_preferred_size_if_preferred_is_in_between() {
    // 46 MB/Min * 60 Min Runtime = 6900 MB
    let mut f = fixture();
    f.given_preferred_size(Some(46.0));
    let hd = QualityModel::from(Quality::HDTV_720P);
    let rs: Vec<RemoteEpisode> = [500, 2000, 3000, 5000]
        .iter()
        .map(|size| {
            f.remote(
                vec![episode(1)],
                hd,
                Language::ENGLISH,
                Release {
                    size: mb(*size),
                    age_days: 1,
                    ..Default::default()
                },
            )
        })
        .collect();
    let result = f.prioritize(&rs.iter().collect::<Vec<_>>());
    assert_eq!(guid(&result[0]), rs[2].release.guid);
}

#[test]
fn should_order_by_closest_to_preferred_size_of_the_whole_release() {
    // 46 MB/Min * (10 episodes * 60 Min Runtime) = 27600 MB
    let mut f = fixture();
    f.given_preferred_size(Some(46.0));
    let episodes: Vec<Episode> = (1..=10)
        .map(|i| Episode {
            runtime: 60,
            ..episode(i)
        })
        .collect();
    let hd = QualityModel::from(Quality::HDTV_720P);
    let small = f.remote(
        episodes.clone(),
        hd,
        Language::ENGLISH,
        Release {
            size: mb(12000),
            age_days: 1,
            ..Default::default()
        },
    );
    let large = f.remote(
        episodes,
        hd,
        Language::ENGLISH,
        Release {
            size: mb(26000),
            age_days: 1,
            ..Default::default()
        },
    );
    let result = f.prioritize(&[&small, &large]);
    assert_eq!(guid(&result[0]), large.release.guid);
}

#[test]
fn should_order_by_youngest() {
    let mut f = fixture();
    let hd = QualityModel::from(Quality::HDTV_720P);
    let r1 = f.remote(
        vec![episode(1)],
        hd,
        Language::ENGLISH,
        Release {
            age_days: 10,
            ..Default::default()
        },
    );
    let r2 = f.remote(
        vec![episode(1)],
        hd,
        Language::ENGLISH,
        Release {
            age_days: 5,
            ..Default::default()
        },
    );
    let result = f.prioritize(&[&r1, &r2]);
    assert_eq!(guid(&result[0]), r2.release.guid);
}

#[test]
fn should_not_throw_if_no_episodes_are_found() {
    let mut f = fixture();
    let hd = QualityModel::from(Quality::HDTV_720P);
    let mut r1 = f.remote(
        vec![episode(1)],
        hd,
        Language::ENGLISH,
        Release {
            size: mb(500),
            ..Default::default()
        },
    );
    let r2 = f.remote(
        vec![episode(1)],
        hd,
        Language::ENGLISH,
        Release {
            size: mb(500),
            ..Default::default()
        },
    );
    r1.episodes.clear();
    assert_eq!(f.prioritize(&[&r1, &r2]).len(), 2);
}

#[test]
fn should_put_usenet_above_torrent_when_usenet_is_preferred() {
    let mut f = fixture();
    f.given_preferred_protocol(DownloadProtocol::Usenet);
    let hd = QualityModel::from(Quality::HDTV_720P);
    let r1 = f.remote(
        vec![episode(1)],
        hd,
        Language::ENGLISH,
        Release {
            protocol: DownloadProtocol::Torrent,
            ..Default::default()
        },
    );
    let r2 = f.remote(
        vec![episode(1)],
        hd,
        Language::ENGLISH,
        Release {
            protocol: DownloadProtocol::Usenet,
            ..Default::default()
        },
    );
    let result = f.prioritize(&[&r1, &r2]);
    assert_eq!(
        result[0].remote_episode.release.download_protocol,
        DownloadProtocol::Usenet
    );
}

#[test]
fn should_put_torrent_above_usenet_when_torrent_is_preferred() {
    let mut f = fixture();
    f.given_preferred_protocol(DownloadProtocol::Torrent);
    let hd = QualityModel::from(Quality::HDTV_720P);
    let r1 = f.remote(
        vec![episode(1)],
        hd,
        Language::ENGLISH,
        Release {
            protocol: DownloadProtocol::Torrent,
            ..Default::default()
        },
    );
    let r2 = f.remote(
        vec![episode(1)],
        hd,
        Language::ENGLISH,
        Release {
            protocol: DownloadProtocol::Usenet,
            ..Default::default()
        },
    );
    let result = f.prioritize(&[&r1, &r2]);
    assert_eq!(
        result[0].remote_episode.release.download_protocol,
        DownloadProtocol::Torrent
    );
}

#[test]
fn should_prefer_season_pack_above_single_episode() {
    let mut f = fixture();
    let hd = QualityModel::from(Quality::HDTV_720P);
    let mut r1 = f.remote(
        vec![episode(1), episode(2)],
        hd,
        Language::ENGLISH,
        Release::default(),
    );
    let r2 = f.simple(1, hd);
    r1.parsed_episode_info.full_season = true;
    let result = f.prioritize(&[&r1, &r2]);
    assert!(result[0].remote_episode.parsed_episode_info.full_season);
}

#[test]
fn should_prefer_multiepisode_over_single_episode_for_anime() {
    let mut f = fixture();
    f.series.series_type = SeriesType::Anime;
    let hd = QualityModel::from(Quality::HDTV_720P);
    let r1 = f.remote(
        vec![episode(1), episode(2)],
        hd,
        Language::ENGLISH,
        Release::default(),
    );
    let r2 = f.simple(1, hd);
    let result = f.prioritize(&[&r1, &r2]);
    assert_eq!(result[0].remote_episode.episodes.len(), r1.episodes.len());
}

#[test]
fn should_prefer_single_episode_over_multi_episode_for_non_anime() {
    let mut f = fixture();
    let hd = QualityModel::from(Quality::HDTV_720P);
    let r1 = f.remote(
        vec![episode(1), episode(2)],
        hd,
        Language::ENGLISH,
        Release::default(),
    );
    let r2 = f.simple(1, hd);
    let result = f.prioritize(&[&r1, &r2]);
    assert_eq!(result[0].remote_episode.episodes.len(), r2.episodes.len());
}

#[test]
fn should_prefer_releases_with_more_seeders() {
    let mut f = fixture();
    let hd = QualityModel::from(Quality::HDTV_720P);
    let mut r1 = f.simple(1, hd);
    let mut r2 = f.simple(1, hd);
    torrent(&mut r1, 10, None, 0);
    torrent(&mut r2, 100, None, 0);
    let result = f.prioritize(&[&r1, &r2]);
    assert_eq!(result[0].remote_episode.release.seeders, Some(100));
}

#[test]
fn should_prefer_releases_with_more_peers_given_equal_number_of_seeds() {
    let mut f = fixture();
    let hd = QualityModel::from(Quality::HDTV_720P);
    let mut r1 = f.simple(1, hd);
    let mut r2 = f.simple(1, hd);
    torrent(&mut r1, 10, Some(10), 0);
    torrent(&mut r2, 10, Some(100), 0);
    let result = f.prioritize(&[&r1, &r2]);
    assert_eq!(result[0].remote_episode.release.peers, Some(100));
}

#[test]
fn should_prefer_releases_with_more_peers_no_seeds() {
    let mut f = fixture();
    let hd = QualityModel::from(Quality::HDTV_720P);
    let mut r1 = f.simple(1, hd);
    let mut r2 = f.simple(1, hd);
    torrent(&mut r1, 0, Some(10), 0);
    torrent(&mut r2, 0, Some(100), 0);
    let result = f.prioritize(&[&r1, &r2]);
    assert_eq!(result[0].remote_episode.release.peers, Some(100));
}

#[test]
fn should_prefer_first_release_if_peers_and_size_are_too_similar() {
    let mut f = fixture();
    let hd = QualityModel::from(Quality::HDTV_720P);
    let mut r1 = f.simple(1, hd);
    let mut r2 = f.simple(1, hd);
    torrent(&mut r1, 1000, Some(10), mb(250));
    torrent(&mut r2, 1100, Some(10), mb(200));
    let result = f.prioritize(&[&r1, &r2]);
    assert_eq!(guid(&result[0]), r1.release.guid);
}

#[test]
fn should_prefer_first_release_if_age_and_size_are_too_similar() {
    let mut f = fixture();
    let hd = QualityModel::from(Quality::HDTV_720P);
    let mut r1 = f.simple(1, hd);
    let mut r2 = f.simple(1, hd);
    r1.release.publish_date = now() - Duration::days(100);
    r1.release.size = mb(200);
    r2.release.publish_date = now() - Duration::days(150);
    r2.release.size = mb(250);
    let result = f.prioritize(&[&r1, &r2]);
    assert_eq!(guid(&result[0]), r1.release.guid);
}

#[test]
fn should_prefer_quality_over_the_number_of_peers() {
    let mut f = fixture();
    let mut r1 = f.simple(1, QualityModel::from(Quality::BLURAY_1080P));
    let mut r2 = f.simple(1, QualityModel::from(Quality::SDTV));
    torrent(&mut r1, 100, Some(10), mb(250));
    torrent(&mut r2, 1100, Some(10), mb(200));
    let result = f.prioritize(&[&r1, &r2]);
    assert_eq!(guid(&result[0]), r1.release.guid);
}

#[test]
fn should_put_higher_quality_before_lower_always() {
    let mut f = fixture();
    let r1 = f.remote(
        vec![episode(1)],
        QualityModel::from(Quality::SDTV),
        Language::FRENCH,
        Release::default(),
    );
    let r2 = f.remote(
        vec![episode(1)],
        QualityModel::from(Quality::HDTV_720P),
        Language::GERMAN,
        Release::default(),
    );
    let result = f.prioritize(&[&r1, &r2]);
    assert_eq!(
        result[0].remote_episode.parsed_episode_info.quality.quality,
        Quality::HDTV_720P
    );
}

#[test]
fn should_prefer_higher_score_over_lower_score() {
    let mut f = fixture();
    let mut r1 = f.simple(1, QualityModel::from(Quality::WEBDL_1080P));
    let mut r2 = f.simple(1, QualityModel::from(Quality::WEBDL_1080P));
    r1.custom_format_score = 10;
    r2.custom_format_score = 0;
    let result = f.prioritize(&[&r1, &r2]);
    assert_eq!(result[0].remote_episode.custom_format_score, 10);
}

fn proper_vs_score(propers: ProperDownloadTypes, second: Revision) -> DownloadDecision {
    let mut f = fixture();
    f.propers = propers;
    let mut r1 = f.simple(1, q(Quality::WEBDL_1080P, 1));
    let mut r2 = f.simple(1, QualityModel::new(Quality::WEBDL_1080P, second));
    r1.custom_format_score = 10;
    r2.custom_format_score = 0;
    f.prioritize(&[&r1, &r2]).remove(0)
}

#[test]
fn should_prefer_proper_over_score_when_download_propers_is_prefer_and_upgrade() {
    let first = proper_vs_score(
        ProperDownloadTypes::PreferAndUpgrade,
        Revision::new(2, 0, false),
    );
    assert_eq!(
        first
            .remote_episode
            .parsed_episode_info
            .quality
            .revision
            .version,
        2
    );
}

#[test]
fn should_prefer_proper_over_score_when_download_propers_is_do_not_upgrade() {
    let first = proper_vs_score(
        ProperDownloadTypes::DoNotUpgrade,
        Revision::new(2, 0, false),
    );
    assert_eq!(
        first
            .remote_episode
            .parsed_episode_info
            .quality
            .revision
            .version,
        2
    );
}

#[test]
fn should_prefer_score_over_proper_when_download_propers_is_do_not_prefer() {
    let first = proper_vs_score(ProperDownloadTypes::DoNotPrefer, Revision::new(2, 0, false));
    let quality = first.remote_episode.parsed_episode_info.quality;
    assert_eq!(quality.quality, Quality::WEBDL_1080P);
    assert_eq!(quality.revision.version, 1);
    assert_eq!(first.remote_episode.custom_format_score, 10);
}

#[test]
fn should_prefer_score_over_real_when_download_propers_is_do_not_prefer() {
    let first = proper_vs_score(ProperDownloadTypes::DoNotPrefer, Revision::new(1, 1, false));
    let quality = first.remote_episode.parsed_episode_info.quality;
    assert_eq!(quality.quality, Quality::WEBDL_1080P);
    assert_eq!(quality.revision.version, 1);
    assert_eq!(quality.revision.real, 0);
    assert_eq!(first.remote_episode.custom_format_score, 10);
}

#[test]
fn sort_download_decisions_based_on_indexer_priority() {
    let mut f = fixture();
    let web = q(Quality::WEBDL_1080P, 1);
    let rs: Vec<RemoteEpisode> = [25, 50, 1]
        .iter()
        .map(|p| {
            f.remote(
                vec![episode(1)],
                web,
                Language::ENGLISH,
                Release {
                    indexer_priority: *p,
                    ..Default::default()
                },
            )
        })
        .collect();
    let result = f.prioritize(&rs.iter().collect::<Vec<_>>());
    let order: Vec<&str> = result.iter().map(guid).collect();
    assert_eq!(
        order,
        vec![
            rs[2].release.guid.as_str(),
            rs[0].release.guid.as_str(),
            rs[1].release.guid.as_str()
        ]
    );
}

#[test]
fn ensure_download_decisions_indexer_priority_is_not_perfered_over_quality() {
    let mut f = fixture();
    let cases = [
        (q(Quality::HDTV_720P, 1), 25),
        (q(Quality::WEBDL_1080P, 1), 50),
        (q(Quality::SDTV, 1), 1),
        (q(Quality::WEBDL_1080P, 1), 25),
    ];
    let rs: Vec<RemoteEpisode> = cases
        .iter()
        .map(|(quality, p)| {
            f.remote(
                vec![episode(1)],
                *quality,
                Language::ENGLISH,
                Release {
                    indexer_priority: *p,
                    ..Default::default()
                },
            )
        })
        .collect();
    let result = f.prioritize(&rs.iter().collect::<Vec<_>>());
    let order: Vec<&str> = result.iter().map(guid).collect();
    assert_eq!(
        order,
        vec![
            rs[3].release.guid.as_str(),
            rs[1].release.guid.as_str(),
            rs[0].release.guid.as_str(),
            rs[2].release.guid.as_str()
        ]
    );
}

#[test]
fn decisions_without_series_come_last_and_groups_keep_first_seen_order() {
    // Not an upstream case: the grouping in PrioritizeDecisions.
    let mut f = fixture();
    let sd = QualityModel::from(Quality::SDTV);
    let mut no_series = f.simple(1, sd);
    no_series.series = None;
    let mut other = f.simple(1, sd);
    if let Some(s) = other.series.as_mut() {
        s.id = 2.into();
    }
    let low = f.simple(1, sd);
    let high = f.simple(1, QualityModel::from(Quality::HDTV_720P));
    let result = f.prioritize(&[&no_series, &low, &other, &high]);
    let order: Vec<&str> = result.iter().map(guid).collect();
    assert_eq!(
        order,
        vec![
            high.release.guid.as_str(),
            low.release.guid.as_str(),
            other.release.guid.as_str(),
            no_series.release.guid.as_str()
        ]
    );
}
