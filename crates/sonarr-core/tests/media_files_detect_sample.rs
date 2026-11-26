//! Port of upstream `NzbDrone.Core.Test/MediaFiles/EpisodeImport/DetectSampleFixture.cs`.
//!
//! Upstream mocks `IVideoFileInfoReader.GetRunTime`; here the runtime is
//! supplied to [`is_sample_with_runtime`] and the "was the reader called"
//! checks count closure calls.

use std::cell::Cell;
use std::time::Duration;

use sonarr_core::media_files::detect_sample::{
    is_local_episode_sample, is_sample, is_sample_by_path, is_sample_with_runtime,
    minimum_allowed_runtime_seconds,
};
use sonarr_core::media_files::{DetectSampleResult, VideoFileInfoReader};
use sonarr_core::models::{Episode, LocalEpisode, MediaInfo, Series, SeriesType};

struct Fixture {
    series: Series,
    local_episode: LocalEpisode,
}

fn setup() -> Fixture {
    let series = Series {
        series_type: SeriesType::Standard,
        runtime: 30,
        ..Series::default()
    };
    let episodes = vec![Episode {
        season_number: 1,
        // NBuilder fills ints with 1.
        runtime: 1,
        ..Episode::default()
    }];
    let local_episode = LocalEpisode {
        path: r"C:\Test\30 Rock\30.rock.s01e01.avi".to_string(),
        episodes,
        series: Some(series.clone()),
        ..LocalEpisode::default()
    };
    Fixture {
        series,
        local_episode,
    }
}

impl Fixture {
    fn given_runtime(&mut self, seconds: u64) -> Duration {
        let runtime = Duration::from_secs(seconds);
        self.local_episode.media_info = Some(MediaInfo {
            run_time: runtime,
            ..MediaInfo::default()
        });
        runtime
    }

    fn is_sample(&self, runtime: Option<Duration>) -> (DetectSampleResult, usize) {
        let calls = Cell::new(0);
        let result = is_sample_with_runtime(
            &self.series,
            &self.local_episode.path,
            self.local_episode.is_special(),
            || {
                calls.set(calls.get() + 1);
                runtime
            },
        );
        (result, calls.get())
    }
}

#[test]
fn should_return_false_if_season_zero() {
    let mut f = setup();
    f.local_episode.episodes[0].season_number = 0;
    assert_eq!(f.is_sample(None).0, DetectSampleResult::NotSample);
}

#[test]
fn should_return_false_for_flv() {
    let mut f = setup();
    f.local_episode.path = r"C:\Test\some.show.s01e01.flv".to_string();
    let (result, calls) = f.is_sample(None);
    assert_eq!(result, DetectSampleResult::NotSample);
    assert_eq!(calls, 0);
}

#[test]
fn should_return_false_for_strm() {
    let mut f = setup();
    f.local_episode.path = r"C:\Test\some.show.s01e01.strm".to_string();
    let (result, calls) = f.is_sample(None);
    assert_eq!(result, DetectSampleResult::NotSample);
    assert_eq!(calls, 0);
}

#[test]
fn should_use_runtime() {
    let mut f = setup();
    let runtime = f.given_runtime(120);
    let (_, calls) = f.is_sample(Some(runtime));
    assert_eq!(calls, 1);
}

#[test]
fn should_return_true_if_runtime_is_less_than_minimum() {
    let mut f = setup();
    let runtime = f.given_runtime(60);
    assert_eq!(f.is_sample(Some(runtime)).0, DetectSampleResult::Sample);
}

#[test]
fn should_return_false_if_runtime_greater_than_minimum() {
    let mut f = setup();
    let runtime = f.given_runtime(600);
    assert_eq!(f.is_sample(Some(runtime)).0, DetectSampleResult::NotSample);
}

#[test]
fn should_return_false_if_runtime_greater_than_webisode_minimum() {
    let mut f = setup();
    f.series.runtime = 6;
    let runtime = f.given_runtime(299);
    assert_eq!(f.is_sample(Some(runtime)).0, DetectSampleResult::NotSample);
}

#[test]
fn should_return_false_if_runtime_greater_than_anime_short_minimum() {
    let mut f = setup();
    f.series.runtime = 2;
    let runtime = f.given_runtime(60);
    assert_eq!(f.is_sample(Some(runtime)).0, DetectSampleResult::NotSample);
}

#[test]
fn should_return_true_if_runtime_less_than_anime_short_minimum() {
    let mut f = setup();
    f.series.runtime = 2;
    let runtime = f.given_runtime(10);
    assert_eq!(f.is_sample(Some(runtime)).0, DetectSampleResult::Sample);
}

#[test]
fn should_return_indeterminate_if_mediainfo_result_is_null() {
    let f = setup();
    assert_eq!(f.is_sample(None).0, DetectSampleResult::Indeterminate);
}

#[test]
fn should_not_treat_daily_episode_a_special() {
    let mut f = setup();
    let runtime = f.given_runtime(600);
    f.series.series_type = SeriesType::Daily;
    f.local_episode.episodes[0].season_number = 0;
    assert_eq!(f.is_sample(Some(runtime)).0, DetectSampleResult::NotSample);
}

#[test]
fn should_return_false_for_anime_special() {
    let mut f = setup();
    f.series.series_type = SeriesType::Anime;
    f.local_episode.episodes[0].season_number = 0;
    assert_eq!(f.is_sample(None).0, DetectSampleResult::NotSample);
}

fn set_runtimes(f: &mut Fixture, series_runtime: i32, episode_runtime: i32) {
    if let Some(series) = f.local_episode.series.as_mut() {
        series.runtime = series_runtime;
    }
    f.local_episode.episodes[0].runtime = episode_runtime;
}

#[test]
fn should_use_runtime_from_media_info() {
    let mut f = setup();
    f.given_runtime(120);
    set_runtimes(&mut f, 30, 30);
    assert_eq!(
        is_local_episode_sample(&f.local_episode),
        DetectSampleResult::Sample
    );
}

#[test]
fn should_use_runtime_from_episode_over_series() {
    let mut f = setup();
    f.given_runtime(120);
    set_runtimes(&mut f, 5, 30);
    assert_eq!(
        is_local_episode_sample(&f.local_episode),
        DetectSampleResult::Sample
    );
}

#[test]
fn should_default_to_45_minutes_if_runtime_is_zero() {
    let mut f = setup();
    f.given_runtime(120);
    set_runtimes(&mut f, 0, 0);
    assert_eq!(
        is_local_episode_sample(&f.local_episode),
        DetectSampleResult::Sample
    );
}

#[test]
fn local_episode_without_media_info_is_indeterminate() {
    let f = setup();
    assert_eq!(
        is_local_episode_sample(&f.local_episode),
        DetectSampleResult::Indeterminate
    );
}

#[test]
fn zero_runtime_is_a_sample() {
    let f = setup();
    assert_eq!(
        f.is_sample(Some(Duration::ZERO)).0,
        DetectSampleResult::Sample
    );
}

#[test]
fn minimum_runtime_thresholds() {
    assert_eq!(minimum_allowed_runtime_seconds(3), 15);
    assert_eq!(minimum_allowed_runtime_seconds(4), 90);
    assert_eq!(minimum_allowed_runtime_seconds(10), 90);
    assert_eq!(minimum_allowed_runtime_seconds(30), 300);
    assert_eq!(minimum_allowed_runtime_seconds(31), 600);
    assert_eq!(
        is_sample_by_path("/a/b.FLV", false),
        DetectSampleResult::NotSample
    );
    assert_eq!(
        is_sample_by_path("/a/b.mkv", false),
        DetectSampleResult::Indeterminate
    );
}

#[tokio::test]
async fn reader_backed_check_skips_probe_for_flv() {
    let f = setup();
    let reader = VideoFileInfoReader::new("/nonexistent/ffprobe");
    assert_eq!(
        is_sample(&reader, &f.series, "/tv/show.flv", false).await,
        DetectSampleResult::NotSample
    );
    // ffprobe unavailable / file missing -> indeterminate.
    assert_eq!(
        is_sample(&reader, &f.series, "/tv/missing.mkv", false).await,
        DetectSampleResult::Indeterminate
    );
}
