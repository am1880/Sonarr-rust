//! Upstream `MediaFiles/MediaInfo/VideoFileInfoReader.cs`: runs `ffprobe`
//! and turns its output into [`MediaInfo`].

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use tokio::process::Command;
use tokio::sync::OnceCell;

use crate::disk::path_ext::get_extension;
use crate::media_files::extensions::{is_disk_extension, is_streaming_extension};
use crate::models::MediaInfo;

use super::ffprobe::{media_info_from_analysis, FfprobeFrames, FfprobeOutput};
use super::pix_fmt::PixelFormats;

/// Errors from reading media info.
#[derive(Debug, thiserror::Error)]
pub enum MediaInfoError {
    /// Upstream `FileNotFoundException`.
    #[error("Media file does not exist: {0}")]
    FileNotFound(String),
    #[error("Unable to run ffprobe ({0}): {1}")]
    Spawn(String, #[source] std::io::Error),
    #[error("ffprobe failed for {path}: {message}")]
    Probe { path: String, message: String },
    #[error("ffprobe timed out after {0:?}")]
    Timeout(Duration),
    #[error("Unable to parse ffprobe output: {0}")]
    Parse(#[from] serde_json::Error),
}

/// Reads media info with `ffprobe` (upstream bundles ffprobe; here its path
/// is configurable, defaulting to `ffprobe` on `PATH`).
#[derive(Debug)]
pub struct VideoFileInfoReader {
    ffprobe: PathBuf,
    timeout: Option<Duration>,
    pixel_formats: OnceCell<PixelFormats>,
}

impl Default for VideoFileInfoReader {
    fn default() -> Self {
        Self::new("ffprobe")
    }
}

impl VideoFileInfoReader {
    /// A reader using the given ffprobe binary.
    pub fn new(ffprobe: impl Into<PathBuf>) -> Self {
        Self {
            ffprobe: ffprobe.into(),
            timeout: Some(Duration::from_secs(300)),
            pixel_formats: OnceCell::new(),
        }
    }

    /// Kills ffprobe runs that take longer than this (`None`: no limit).
    pub fn with_timeout(mut self, timeout: Option<Duration>) -> Self {
        self.timeout = timeout;
        self
    }

    /// The configured ffprobe binary.
    pub fn ffprobe_path(&self) -> &Path {
        &self.ffprobe
    }

    /// Upstream `GetMediaInfo`: `Ok(None)` for disc images / streaming
    /// stubs and when ffprobe fails (logged, as upstream); an error only
    /// when the file does not exist.
    pub async fn get_media_info(&self, path: &str) -> Result<Option<MediaInfo>, MediaInfoError> {
        let is_file = tokio::fs::metadata(path)
            .await
            .map(|m| !m.is_dir())
            .unwrap_or(false);
        if !is_file {
            return Err(MediaInfoError::FileNotFound(path.to_string()));
        }

        let extension = get_extension(path);
        if is_disk_extension(extension) || is_streaming_extension(extension) {
            return Ok(None);
        }

        match self.probe(path).await {
            Ok(info) => Ok(Some(info)),
            Err(e) => {
                tracing::error!("Unable to parse media info from file: {path}: {e}");
                Ok(None)
            }
        }
    }

    /// Upstream `GetRunTime`.
    pub async fn get_run_time(&self, path: &str) -> Option<Duration> {
        self.get_media_info(path)
            .await
            .ok()
            .flatten()
            .map(|info| info.run_time)
    }

    /// Runs the analysis, returning errors instead of logging them.
    pub async fn probe(&self, path: &str) -> Result<MediaInfo, MediaInfoError> {
        tracing::debug!("Getting media info from {path}");

        let mut raw = self.analyse(path, &["-probesize", "50000000"]).await?;
        let mut analysis = FfprobeOutput::parse(&raw)?;

        if analysis.needs_deeper_probe() {
            raw = self
                .analyse(
                    path,
                    &["-probesize", "150000000", "-analyzeduration", "150000000"],
                )
                .await?;
            analysis = FfprobeOutput::parse(&raw)?;
        }

        let frame_side_data = match analysis.frame_analysis_video_index() {
            Some(index) => self.first_frame_side_data(path, index).await?,
            None => Vec::new(),
        };

        let pixel_formats = self.pixel_formats().await;

        Ok(media_info_from_analysis(
            &analysis,
            &raw,
            pixel_formats,
            &frame_side_data,
        ))
    }

    /// FFMpegCore `FFProbe.Analyse` arguments.
    async fn analyse(&self, path: &str, extra: &[&str]) -> Result<String, MediaInfoError> {
        let mut args: Vec<&str> = vec![
            "-loglevel",
            "error",
            "-print_format",
            "json",
            "-show_format",
            "-sexagesimal",
            "-show_streams",
            "-show_chapters",
        ];
        args.extend_from_slice(extra);
        args.push(path);
        self.run(path, &args).await
    }

    /// FFMpegCore `FFProbe.GetFrames` for the first frame of one video
    /// stream.
    async fn first_frame_side_data(
        &self,
        path: &str,
        video_index: usize,
    ) -> Result<Vec<super::ffprobe::SideData>, MediaInfoError> {
        let select = format!("v:{video_index}");
        let args = [
            "-loglevel",
            "error",
            "-print_format",
            "json",
            "-show_frames",
            "-v",
            "quiet",
            "-sexagesimal",
            "-read_intervals",
            "%+#1",
            "-select_streams",
            &select,
            path,
        ];
        let raw = self.run(path, &args).await?;
        let frames: FfprobeFrames = serde_json::from_str(&raw)?;
        Ok(frames
            .frames
            .into_iter()
            .next()
            .map(|f| f.side_data_list)
            .unwrap_or_default())
    }

    async fn pixel_formats(&self) -> &PixelFormats {
        self.pixel_formats
            .get_or_init(|| async {
                match self
                    .run("-pix_fmts", &["-loglevel", "error", "-pix_fmts"])
                    .await
                {
                    Ok(output) => PixelFormats::parse(&output),
                    Err(e) => {
                        tracing::debug!("Unable to list ffprobe pixel formats: {e}");
                        PixelFormats::default()
                    }
                }
            })
            .await
    }

    async fn run(&self, path: &str, args: &[&str]) -> Result<String, MediaInfoError> {
        let child = Command::new(&self.ffprobe)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| MediaInfoError::Spawn(self.ffprobe.display().to_string(), e))?;

        let output = match self.timeout {
            Some(limit) => tokio::time::timeout(limit, child.wait_with_output())
                .await
                .map_err(|_| MediaInfoError::Timeout(limit))?,
            None => child.wait_with_output().await,
        }
        .map_err(|e| MediaInfoError::Spawn(self.ffprobe.display().to_string(), e))?;

        if !output.status.success() {
            return Err(MediaInfoError::Probe {
                path: path.to_string(),
                message: String::from_utf8_lossy(&output.stderr).trim().to_string(),
            });
        }

        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    }
}
