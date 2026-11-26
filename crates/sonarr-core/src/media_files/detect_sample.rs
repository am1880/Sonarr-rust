//! Upstream `MediaFiles/EpisodeImport/DetectSample.cs`: decides whether a
//! video file is a sample from its runtime and the expected episode
//! runtime.

use std::time::Duration;

use crate::disk::path_ext::get_extension;
use crate::models::{LocalEpisode, Series};

use super::media_info::VideoFileInfoReader;

/// Upstream `DetectSampleResult`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DetectSampleResult {
    Indeterminate,
    Sample,
    NotSample,
}

/// The checks that need no runtime: specials and `.flv` / `.strm` files are
/// never samples. `Indeterminate` means the runtime must be checked.
pub fn is_sample_by_path(path: &str, is_special: bool) -> DetectSampleResult {
    if is_special {
        tracing::debug!("Special, skipping sample check");
        return DetectSampleResult::NotSample;
    }

    let extension = get_extension(path);

    if extension.eq_ignore_ascii_case(".flv") {
        tracing::debug!("Skipping sample check for .flv file");
        return DetectSampleResult::NotSample;
    }

    if extension.eq_ignore_ascii_case(".strm") {
        tracing::debug!("Skipping sample check for .strm file");
        return DetectSampleResult::NotSample;
    }

    DetectSampleResult::Indeterminate
}

/// Upstream `GetMinimumAllowedRuntime`: seconds a file must run for an
/// episode of `runtime` minutes.
pub fn minimum_allowed_runtime_seconds(runtime_minutes: i32) -> u64 {
    match runtime_minutes {
        // Anime short - 15 seconds
        r if r <= 3 => 15,
        // Webisodes - 90 seconds
        r if r <= 10 => 90,
        // 30 minute episodes - 5 minutes
        r if r <= 30 => 300,
        // 60 minute episodes - 10 minutes
        _ => 600,
    }
}

/// The runtime check (upstream private `IsSample(path, fileRuntime,
/// expectedRuntime)`).
pub fn is_sample_by_runtime(
    path: &str,
    file_runtime: Duration,
    expected_runtime_minutes: i32,
) -> DetectSampleResult {
    let minimum = minimum_allowed_runtime_seconds(expected_runtime_minutes);

    if file_runtime.is_zero() {
        tracing::error!("[{path}] has a runtime of 0, is it a valid video file?");
        return DetectSampleResult::Sample;
    }

    if file_runtime.as_secs_f64() < minimum as f64 {
        tracing::debug!("[{path}] appears to be a sample. Runtime: {file_runtime:?}. Expected at least: {minimum} seconds");
        return DetectSampleResult::Sample;
    }

    tracing::debug!("[{path}] does not appear to be a sample. Runtime {file_runtime:?} is more than minimum of {minimum} seconds");
    DetectSampleResult::NotSample
}

/// Upstream `IsSample(series, path, isSpecial)` with the file runtime
/// already read (`None` when ffprobe could not read it).
pub fn is_sample_with_runtime(
    series: &Series,
    path: &str,
    is_special: bool,
    file_runtime: impl FnOnce() -> Option<Duration>,
) -> DetectSampleResult {
    let by_path = is_sample_by_path(path, is_special);
    if by_path != DetectSampleResult::Indeterminate {
        return by_path;
    }

    let Some(runtime) = file_runtime() else {
        tracing::error!("Failed to get runtime from the file, make sure ffprobe is available");
        return DetectSampleResult::Indeterminate;
    };

    is_sample_by_runtime(path, runtime, series.runtime)
}

/// Upstream `IsSample(series, path, isSpecial)`, reading the runtime with
/// ffprobe when needed.
pub async fn is_sample(
    reader: &VideoFileInfoReader,
    series: &Series,
    path: &str,
    is_special: bool,
) -> DetectSampleResult {
    let by_path = is_sample_by_path(path, is_special);
    if by_path != DetectSampleResult::Indeterminate {
        return by_path;
    }

    let runtime = reader.get_run_time(path).await;
    is_sample_with_runtime(series, path, is_special, || runtime)
}

/// Upstream `IsSample(LocalEpisode)`: uses the already-read media info and
/// the episodes' runtimes (falling back to the series runtime, then 45
/// minutes).
pub fn is_local_episode_sample(local_episode: &LocalEpisode) -> DetectSampleResult {
    let by_path = is_sample_by_path(&local_episode.path, local_episode.is_special());
    if by_path != DetectSampleResult::Indeterminate {
        return by_path;
    }

    let series_runtime = local_episode.series.as_ref().map_or(0, |s| s.runtime);
    let mut runtime: i32 = local_episode
        .episodes
        .iter()
        .map(|e| {
            if e.runtime > 0 {
                e.runtime
            } else {
                series_runtime
            }
        })
        .sum();

    let Some(media_info) = &local_episode.media_info else {
        tracing::error!("Failed to get runtime from the file, make sure ffprobe is available");
        return DetectSampleResult::Indeterminate;
    };

    if runtime == 0 {
        tracing::debug!("Series runtime is 0, defaulting runtime to 45 minutes");
        runtime = 45;
    }

    is_sample_by_runtime(&local_episode.path, media_info.run_time, runtime)
}
