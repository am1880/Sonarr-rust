//! Port of `DownloadDecisionMakerFixture`.
//!
//! Upstream runs the real title parser; here the parser sits behind the
//! `ReleaseMapper` port, so the mock below "parses" exactly the titles the
//! upstream cases use (the parser's own results are tested in
//! `sonarr-parser`).

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use regex::Regex;
use sonarr_core::decision::ports::{PortResult, QualityProfileLookup, ReleaseMapper};
use sonarr_core::decision::specifications::EpisodeRequestedSpecification;
use sonarr_core::decision::{
    DecisionPorts, DecisionSettings, DownloadDecisionMaker, DownloadRejectionReason,
    DownloadSpecDecision, DownloadSpecification, SearchCriteria, SpecContext,
    SpecificationPriority,
};
use sonarr_core::ids::{EpisodeId, QualityProfileId};
use sonarr_core::models::{
    Episode, ParsedEpisodeInfo, QualityProfile, ReleaseInfo, RemoteEpisode, Series,
};

use crate::common::{arc, now};

// ---- mocks ----

struct MockSpec {
    priority: SpecificationPriority,
    result: DownloadSpecDecision,
    calls: AtomicUsize,
}

impl MockSpec {
    fn pass() -> Arc<Self> {
        Arc::new(Self {
            priority: SpecificationPriority::Default,
            result: DownloadSpecDecision::Accept,
            calls: AtomicUsize::new(0),
        })
    }

    fn fail(message: &str) -> Arc<Self> {
        Arc::new(Self {
            priority: SpecificationPriority::Default,
            result: DownloadSpecDecision::reject(DownloadRejectionReason::Unknown, message),
            calls: AtomicUsize::new(0),
        })
    }

    fn fail_delayed() -> Arc<Self> {
        Arc::new(Self {
            priority: SpecificationPriority::Disk,
            result: DownloadSpecDecision::reject(
                DownloadRejectionReason::MinimumAgeDelay,
                "failDelayed1",
            ),
            calls: AtomicUsize::new(0),
        })
    }

    fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}

#[async_trait]
impl DownloadSpecification for MockSpec {
    fn name(&self) -> &'static str {
        "MockSpec"
    }

    fn priority(&self) -> SpecificationPriority {
        self.priority
    }

    async fn is_satisfied_by(
        &self,
        _: &SpecContext<'_>,
    ) -> Result<DownloadSpecDecision, sonarr_core::decision::DecisionError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(self.result.clone())
    }
}

type MapFn = dyn Fn(&ParsedEpisodeInfo) -> PortResult<RemoteEpisode> + Send + Sync;

struct MockMapper {
    map: Box<MapFn>,
    map_calls: AtomicUsize,
    tvdb_id: Mutex<Option<i32>>,
}

impl MockMapper {
    fn returning(remote: RemoteEpisode) -> Arc<Self> {
        Self::with(move |_| Ok(remote.clone()))
    }

    fn with(
        map: impl Fn(&ParsedEpisodeInfo) -> PortResult<RemoteEpisode> + Send + Sync + 'static,
    ) -> Arc<Self> {
        Arc::new(Self {
            map: Box::new(map),
            map_calls: AtomicUsize::new(0),
            tvdb_id: Mutex::new(None),
        })
    }

    fn map_calls(&self) -> usize {
        self.map_calls.load(Ordering::SeqCst)
    }
}

/// Stands in for `Parser.ParseTitle` on the titles the fixture uses.
fn parse_title(title: &str) -> Option<ParsedEpisodeInfo> {
    if title.starts_with('[') {
        // "[Not][parsable][1080p][x265(10bit)]": nothing to recover.
        return None;
    }
    if title.starts_with("1937") {
        // "1937 - Snow White and the Seven Dwarves": parses, but without a series title.
        return Some(ParsedEpisodeInfo {
            release_title: title.to_string(),
            ..Default::default()
        });
    }
    let episode = Regex::new(r"^(?<series>.+?)\.S(?<season>\d+)E(?<episode>\d+)")
        .ok()
        .and_then(|r| r.captures(title))
        .map(|c| {
            (
                c["series"].to_string(),
                c["season"].parse::<i32>().unwrap_or_default(),
                c["episode"].parse::<i32>().unwrap_or_default(),
            )
        });
    Some(match episode {
        Some((series, season, episode)) => ParsedEpisodeInfo {
            release_title: title.to_string(),
            series_title: series,
            season_numbers: vec![season],
            episode_numbers: vec![episode],
            ..Default::default()
        },
        // "Not parsable": the parser recovers a series title only.
        None => ParsedEpisodeInfo {
            release_title: title.to_string(),
            series_title: title.to_string(),
            special: true,
            ..Default::default()
        },
    })
}

#[async_trait]
impl ReleaseMapper for MockMapper {
    fn parse_title(&self, title: &str) -> Option<ParsedEpisodeInfo> {
        parse_title(title)
    }

    async fn parse_special_episode_title(
        &self,
        _: Option<&ParsedEpisodeInfo>,
        _: &ReleaseInfo,
        _: Option<&SearchCriteria>,
    ) -> PortResult<Option<ParsedEpisodeInfo>> {
        Ok(None)
    }

    async fn map(
        &self,
        parsed: &ParsedEpisodeInfo,
        _: &ReleaseInfo,
        _: Option<&SearchCriteria>,
    ) -> PortResult<RemoteEpisode> {
        self.map_calls.fetch_add(1, Ordering::SeqCst);
        (self.map)(parsed)
    }

    async fn find_tvdb_id(&self, _: &str, _: &str, _: i32) -> PortResult<Option<i32>> {
        Ok(self.tvdb_id.lock().map(|v| *v).unwrap_or_default())
    }

    async fn augment(&self, _: &mut RemoteEpisode) -> PortResult<()> {
        Ok(())
    }
}

struct AnyProfile;

#[async_trait]
impl QualityProfileLookup for AnyProfile {
    async fn quality_profile(&self, id: QualityProfileId) -> PortResult<Option<QualityProfile>> {
        Ok(Some(QualityProfile {
            id,
            ..Default::default()
        }))
    }
}

// ---- fixture ----

const TITLE: &str = "The.Office.S03E115.DVDRip.XviD-OSiTV";

fn reports(titles: &[&str]) -> Vec<ReleaseInfo> {
    titles
        .iter()
        .map(|t| ReleaseInfo {
            title: t.to_string(),
            ..Default::default()
        })
        .collect()
}

fn remote_episode() -> RemoteEpisode {
    RemoteEpisode {
        series: Some(Series::default()),
        episodes: vec![Episode::default()],
        ..Default::default()
    }
}

fn settings() -> DecisionSettings {
    DecisionSettings {
        now: now(),
        ..Default::default()
    }
}

fn maker(specs: &[&Arc<MockSpec>], mapper: Arc<MockMapper>) -> DownloadDecisionMaker {
    let ports = DecisionPorts {
        release_mapper: mapper,
        quality_profiles: arc(AnyProfile),
        ..Default::default()
    };
    DownloadDecisionMaker::new(
        specs
            .iter()
            .map(|s| Arc::clone(*s) as Arc<dyn DownloadSpecification>)
            .collect(),
        ports,
    )
}

#[tokio::test]
async fn should_call_all_specifications() {
    let specs = [
        MockSpec::pass(),
        MockSpec::pass(),
        MockSpec::pass(),
        MockSpec::fail("fail1"),
        MockSpec::fail("fail2"),
        MockSpec::fail("fail3"),
    ];
    let m = maker(
        &specs.iter().collect::<Vec<_>>(),
        MockMapper::returning(remote_episode()),
    );
    m.rss_decisions(reports(&[TITLE]), false, &settings()).await;
    for spec in &specs {
        assert_eq!(spec.calls(), 1);
    }
}

#[tokio::test]
async fn should_call_delayed_specifications_if_non_delayed_passed() {
    let pass = MockSpec::pass();
    let delayed = MockSpec::fail_delayed();
    let m = maker(&[&pass, &delayed], MockMapper::returning(remote_episode()));
    m.rss_decisions(reports(&[TITLE]), false, &settings()).await;
    assert_eq!(delayed.calls(), 1);
}

#[tokio::test]
async fn should_not_call_delayed_specifications_if_non_delayed_failed() {
    let fail = MockSpec::fail("fail1");
    let delayed = MockSpec::fail_delayed();
    let m = maker(&[&fail, &delayed], MockMapper::returning(remote_episode()));
    m.rss_decisions(reports(&[TITLE]), false, &settings()).await;
    assert_eq!(delayed.calls(), 0);
}

#[tokio::test]
async fn should_return_rejected_if_single_specs_fail() {
    let fail = MockSpec::fail("fail1");
    let m = maker(&[&fail], MockMapper::returning(remote_episode()));
    let result = m.rss_decisions(reports(&[TITLE]), false, &settings()).await;
    assert_eq!(result.len(), 1);
    assert!(!result[0].approved());
}

#[tokio::test]
async fn should_return_rejected_if_one_of_specs_fail() {
    let specs = [
        MockSpec::pass(),
        MockSpec::fail("fail1"),
        MockSpec::pass(),
        MockSpec::pass(),
    ];
    let m = maker(
        &specs.iter().collect::<Vec<_>>(),
        MockMapper::returning(remote_episode()),
    );
    let result = m.rss_decisions(reports(&[TITLE]), false, &settings()).await;
    assert_eq!(result.len(), 1);
    assert!(!result[0].approved());
}

#[tokio::test]
async fn should_return_pass_if_all_specs_pass() {
    let specs = [MockSpec::pass(), MockSpec::pass(), MockSpec::pass()];
    let m = maker(
        &specs.iter().collect::<Vec<_>>(),
        MockMapper::returning(remote_episode()),
    );
    let result = m.rss_decisions(reports(&[TITLE]), false, &settings()).await;
    assert_eq!(result.len(), 1);
    assert!(result[0].approved());
}

#[tokio::test]
async fn should_have_same_number_of_rejections_as_specs_that_failed() {
    let specs = [
        MockSpec::pass(),
        MockSpec::pass(),
        MockSpec::pass(),
        MockSpec::fail("fail1"),
        MockSpec::fail("fail2"),
        MockSpec::fail("fail3"),
    ];
    let m = maker(
        &specs.iter().collect::<Vec<_>>(),
        MockMapper::returning(remote_episode()),
    );
    let result = m.rss_decisions(reports(&[TITLE]), false, &settings()).await;
    assert_eq!(result[0].rejections.len(), 3);
}

fn passes() -> [Arc<MockSpec>; 3] {
    [MockSpec::pass(), MockSpec::pass(), MockSpec::pass()]
}

#[tokio::test]
async fn should_not_attempt_to_map_episode_if_not_parsable() {
    let specs = passes();
    let mapper = MockMapper::returning(remote_episode());
    let m = maker(&specs.iter().collect::<Vec<_>>(), mapper.clone());
    m.rss_decisions(
        reports(&["[Not][parsable][1080p][x265(10bit)]"]),
        false,
        &settings(),
    )
    .await;
    assert_eq!(mapper.map_calls(), 0);
    assert!(specs.iter().all(|s| s.calls() == 0));
}

#[tokio::test]
async fn should_map_a_title_the_regexes_cannot_parse() {
    let specs = passes();
    let mapper = MockMapper::returning(remote_episode());
    let m = maker(&specs.iter().collect::<Vec<_>>(), mapper.clone());
    m.rss_decisions(reports(&["Not parsable"]), false, &settings())
        .await;
    assert_eq!(mapper.map_calls(), 1);
}

#[tokio::test]
async fn should_not_attempt_to_map_episode_if_series_title_is_blank() {
    let specs = passes();
    let mapper = MockMapper::returning(remote_episode());
    let m = maker(&specs.iter().collect::<Vec<_>>(), mapper.clone());
    let results = m
        .rss_decisions(
            reports(&["1937 - Snow White and the Seven Dwarves"]),
            false,
            &settings(),
        )
        .await;
    assert_eq!(mapper.map_calls(), 0);
    assert!(specs.iter().all(|s| s.calls() == 0));
    assert!(results.is_empty());
}

#[tokio::test]
async fn should_return_rejected_result_for_unparsable_search() {
    let specs = passes();
    let mapper = MockMapper::returning(remote_episode());
    let m = maker(&specs.iter().collect::<Vec<_>>(), mapper.clone());
    let results = m
        .search_decisions(
            reports(&["1937 - Snow White and the Seven Dwarves"]),
            &SearchCriteria::single_episode(0, 0),
            &settings(),
        )
        .await;
    assert_eq!(mapper.map_calls(), 0);
    assert!(specs.iter().all(|s| s.calls() == 0));
    assert_eq!(results.len(), 1);
    assert_eq!(
        results[0].rejections[0].reason,
        DownloadRejectionReason::UnableToParse
    );
}

fn unknown_series() -> RemoteEpisode {
    RemoteEpisode {
        series: None,
        ..remote_episode()
    }
}

#[tokio::test]
async fn should_not_attempt_to_make_decision_if_series_is_unknown() {
    let specs = passes();
    let m = maker(
        &specs.iter().collect::<Vec<_>>(),
        MockMapper::returning(unknown_series()),
    );
    m.rss_decisions(reports(&[TITLE]), false, &settings()).await;
    assert!(specs.iter().all(|s| s.calls() == 0));
}

#[tokio::test]
async fn broken_report_shouldnt_blowup_the_process() {
    let pass = MockSpec::pass();
    let mapper = MockMapper::with(|_| Err("TestException".into()));
    let m = maker(&[&pass], mapper.clone());
    let results = m
        .rss_decisions(reports(&[TITLE, TITLE, TITLE]), false, &settings())
        .await;
    assert_eq!(mapper.map_calls(), 3);
    assert_eq!(results.len(), 3);
    assert!(results
        .iter()
        .all(|d| d.rejections[0].reason == DownloadRejectionReason::Error));
}

#[tokio::test]
async fn should_return_unknown_series_rejection_if_series_is_unknown() {
    let specs = passes();
    let m = maker(
        &specs.iter().collect::<Vec<_>>(),
        MockMapper::returning(unknown_series()),
    );
    let result = m.rss_decisions(reports(&[TITLE]), false, &settings()).await;
    assert_eq!(result.len(), 1);
    assert_eq!(
        result[0].rejections[0].reason,
        DownloadRejectionReason::UnknownSeries
    );
    assert_eq!(result[0].rejections[0].message, "Unknown Series");
}

#[tokio::test]
async fn should_only_include_reports_for_requested_episodes() {
    let series = Series {
        id: 1.into(),
        title: "Title1".to_string(),
        quality_profile_id: QualityProfileId::new(1),
        ..Default::default()
    };
    let episodes: Vec<Episode> = (1..=2)
        .map(|i| Episode {
            id: EpisodeId::new(i),
            series_id: series.id,
            season_number: 1,
            episode_number: i,
            scene_season_number: Some(2),
            scene_episode_number: Some(i),
            ..Default::default()
        })
        .collect();

    let mut criteria = SearchCriteria::season(1);
    criteria.episodes = episodes[..1].to_vec();

    let reports: Vec<ReleaseInfo> = episodes
        .iter()
        .map(|e| ReleaseInfo {
            title: format!(
                "{}.S{:02}E{:02}.720p.WEB-DL-DRONE",
                series.title,
                e.scene_season_number.unwrap_or_default(),
                e.scene_episode_number.unwrap_or_default()
            ),
            ..Default::default()
        })
        .collect();

    let mapper = {
        let series = series.clone();
        let episodes = episodes.clone();
        MockMapper::with(move |p| {
            Ok(RemoteEpisode {
                download_allowed: true,
                parsed_episode_info: p.clone(),
                series: Some(series.clone()),
                episodes: episodes
                    .iter()
                    .filter(|e| e.scene_episode_number == p.episode_numbers.first().copied())
                    .cloned()
                    .collect(),
                ..Default::default()
            })
        })
    };

    let ports = DecisionPorts {
        release_mapper: mapper,
        quality_profiles: arc(AnyProfile),
        ..Default::default()
    };
    let m = DownloadDecisionMaker::new(vec![Arc::new(EpisodeRequestedSpecification)], ports);
    let decisions = m.search_decisions(reports, &criteria, &settings()).await;
    assert_eq!(decisions.iter().filter(|d| d.approved()).count(), 1);
}

#[tokio::test]
async fn should_not_allow_download_if_series_is_unknown() {
    let specs = passes();
    let m = maker(
        &specs.iter().collect::<Vec<_>>(),
        MockMapper::returning(unknown_series()),
    );
    let result = m.rss_decisions(reports(&[TITLE]), false, &settings()).await;
    assert_eq!(result.len(), 1);
    assert!(!result[0].remote_episode.download_allowed);
}

#[tokio::test]
async fn should_not_allow_download_if_no_episodes_found() {
    let specs = passes();
    let remote = RemoteEpisode {
        episodes: Vec::new(),
        ..remote_episode()
    };
    let m = maker(
        &specs.iter().collect::<Vec<_>>(),
        MockMapper::returning(remote),
    );
    let result = m.rss_decisions(reports(&[TITLE]), false, &settings()).await;
    assert_eq!(result.len(), 1);
    assert!(!result[0].remote_episode.download_allowed);
    assert_eq!(
        result[0].rejections[0].reason,
        DownloadRejectionReason::UnknownEpisode
    );
}

#[tokio::test]
async fn should_return_a_decision_when_exception_is_caught() {
    let pass = MockSpec::pass();
    let m = maker(&[&pass], MockMapper::with(|_| Err("TestException".into())));
    assert_eq!(
        m.rss_decisions(reports(&[TITLE]), false, &settings())
            .await
            .len(),
        1
    );
}

#[tokio::test]
async fn should_include_parsed_episode_info_when_exception_is_caught() {
    let pass = MockSpec::pass();
    let m = maker(&[&pass], MockMapper::with(|_| Err("TestException".into())));
    let result = m.rss_decisions(reports(&[TITLE]), false, &settings()).await;
    assert_eq!(result.len(), 1);
    assert_eq!(
        result[0].remote_episode.parsed_episode_info.series_title,
        "The.Office"
    );
}

#[tokio::test]
async fn should_return_unknown_series_rejection_if_series_title_is_an_alias_for_another_series() {
    let specs = passes();
    let mapper = MockMapper::returning(unknown_series());
    if let Ok(mut id) = mapper.tvdb_id.lock() {
        *id = Some(12345);
    }
    let m = maker(&specs.iter().collect::<Vec<_>>(), mapper);
    let result = m.rss_decisions(reports(&[TITLE]), false, &settings()).await;
    assert_eq!(result.len(), 1);
    assert_eq!(
        result[0].rejections[0].reason,
        DownloadRejectionReason::MatchesAnotherSeries
    );
    assert!(result[0].rejections[0].message.contains("12345"));
}

#[tokio::test]
async fn should_return_multiple_series_rejection_if_title_matches_multiple_series() {
    let specs = passes();
    let remote = RemoteEpisode {
        ambiguous_series: vec![
            Series {
                title: "Series A".to_string(),
                ..Default::default()
            },
            Series {
                title: "Series B".to_string(),
                ..Default::default()
            },
        ],
        ..unknown_series()
    };
    let m = maker(
        &specs.iter().collect::<Vec<_>>(),
        MockMapper::returning(remote),
    );
    let result = m.rss_decisions(reports(&[TITLE]), false, &settings()).await;
    assert_eq!(result.len(), 1);
    let rejection = &result[0].rejections[0];
    assert_eq!(rejection.reason, DownloadRejectionReason::MultipleSeries);
    assert!(rejection.message.contains("Series A") && rejection.message.contains("Series B"));
}

#[tokio::test]
async fn spec_errors_become_decision_error_rejections() {
    // Not an upstream case: EvaluateSpec's catch block.
    struct Failing;

    #[async_trait]
    impl DownloadSpecification for Failing {
        fn name(&self) -> &'static str {
            "FailingSpecification"
        }

        async fn is_satisfied_by(
            &self,
            _: &SpecContext<'_>,
        ) -> Result<DownloadSpecDecision, sonarr_core::decision::DecisionError> {
            Err(sonarr_core::decision::DecisionError::InvalidData(
                "boom".to_string(),
            ))
        }
    }

    let ports = DecisionPorts {
        release_mapper: MockMapper::returning(remote_episode()),
        quality_profiles: arc(AnyProfile),
        ..Default::default()
    };
    let m = DownloadDecisionMaker::new(vec![Arc::new(Failing)], ports);
    let result = m.rss_decisions(reports(&[TITLE]), false, &settings()).await;
    let rejection = &result[0].rejections[0];
    assert_eq!(rejection.reason, DownloadRejectionReason::DecisionError);
    assert_eq!(rejection.message, "FailingSpecification: boom");
}
