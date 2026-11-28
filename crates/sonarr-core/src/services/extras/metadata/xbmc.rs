//! Upstream `Consumers/Xbmc/XbmcMetadata.cs` ("Kodi (XBMC) / Emby"):
//! `tvshow.nfo`, `<episode>.nfo`, `poster.jpg` & co., season images and
//! `<episode>-thumb.jpg`; plus `XbmcNfoDetector` and `KodiEpisodeGuide`.

use std::sync::LazyLock;

use regex::Regex;
use serde_json::Value;

use super::xml::{Double, Element, Float};
use super::{
    change_extension, setting, ConsumerContext, ImageFileResult, MetadataConsumer,
    MetadataFileResult, SeriesMetadataReason,
};
use crate::disk::path_ext::{combine, get_extension, get_file_name, get_relative_path};
use crate::disk::DiskProvider;
use crate::models::{MediaCoverType, Season, Series, SeriesStatus};
use crate::naming::media_info_format::{format_audio_codec, format_video_codec};
use crate::services::extras::files::{MetadataFile, MetadataType};
use crate::services::extras::FileWithEpisodes;
use crate::services::series::media_covers::cover_type_name;

static SERIES_IMAGES: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"(?i)^(?P<type>poster|banner|fanart)\.(?:png|jpg)").ok());
static SEASON_IMAGES: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(
        r"(?i)^season(?P<season>\d{2,}|-all|-specials)-(?P<type>poster|banner|fanart)\.(?:png|jpg)",
    )
    .ok()
});
static EPISODE_IMAGE: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"(?i)-thumb\.(?:png|jpg)").ok());
static NFO_TAGS: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new("<(movie|tvshow|episodedetails|artist|album|musicvideo)>").ok());
static WATCHED: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new("<watched>true</watched>").ok());

fn is_match(re: &LazyLock<Option<Regex>>, text: &str) -> bool {
    re.as_ref().is_some_and(|r| r.is_match(text))
}

/// Upstream `XbmcMetadataSettings`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct XbmcSettings {
    pub series_metadata: bool,
    pub series_metadata_episode_guide: bool,
    pub series_metadata_url: bool,
    pub episode_metadata: bool,
    pub episode_image_thumb: bool,
    pub series_images: bool,
    pub season_images: bool,
    pub episode_images: bool,
}

impl Default for XbmcSettings {
    fn default() -> Self {
        Self {
            series_metadata: true,
            series_metadata_episode_guide: false,
            series_metadata_url: false,
            episode_metadata: true,
            episode_image_thumb: false,
            series_images: true,
            season_images: true,
            episode_images: true,
        }
    }
}

/// The Kodi / XBMC / Emby consumer.
#[derive(Debug, Clone, Default)]
pub struct XbmcMetadata {
    pub settings: XbmcSettings,
}

impl XbmcMetadata {
    pub fn from_settings(v: &Value) -> Self {
        let d = XbmcSettings::default();
        Self {
            settings: XbmcSettings {
                series_metadata: setting(v, "seriesMetadata", d.series_metadata),
                series_metadata_episode_guide: setting(
                    v,
                    "seriesMetadataEpisodeGuide",
                    d.series_metadata_episode_guide,
                ),
                series_metadata_url: setting(v, "seriesMetadataUrl", d.series_metadata_url),
                episode_metadata: setting(v, "episodeMetadata", d.episode_metadata),
                episode_image_thumb: setting(v, "episodeImageThumb", d.episode_image_thumb),
                series_images: setting(v, "seriesImages", d.series_images),
                season_images: setting(v, "seasonImages", d.season_images),
                episode_images: setting(v, "episodeImages", d.episode_images),
            },
        }
    }
}

fn episode_metadata_filename(episode_file_path: &str) -> String {
    change_extension(episode_file_path, "nfo")
}

fn episode_image_filename(episode_file_path: &str) -> String {
    format!(
        "{}-thumb.jpg",
        change_extension(episode_file_path, "").trim_matches('.')
    )
}

/// `SeriesStatusType.ToString()`.
pub(crate) fn status_name(status: SeriesStatus) -> &'static str {
    match status {
        SeriesStatus::Deleted => "Deleted",
        SeriesStatus::Continuing => "Continuing",
        SeriesStatus::Ended => "Ended",
        SeriesStatus::Upcoming => "Upcoming",
    }
}

/// Upstream `KodiEpisodeGuide` serialised as STJson does (nulls omitted,
/// not indented). Upstream fills `tvrage` with the TVMaze id.
pub fn episode_guide_json(series: &Series) -> String {
    let mut fields: Vec<(&str, String)> = vec![("tvdb", series.tvdb_id.to_string())];
    if series.tv_maze_id > 0 {
        fields.push(("tvmaze", series.tv_maze_id.to_string()));
    }
    if series.tv_rage_id > 0 {
        fields.push(("tvrage", series.tv_maze_id.to_string()));
    }
    if series.tmdb_id > 0 {
        fields.push(("tmdb", series.tmdb_id.to_string()));
    }
    if let Some(imdb) = &series.imdb_id {
        fields.push(("imdb", imdb.clone()));
    }
    let body: Vec<String> = fields
        .iter()
        .map(|(k, v)| format!("\"{k}\":{}", Value::String(v.clone())))
        .collect();
    format!("{{{}}}", body.join(","))
}

impl XbmcMetadata {
    /// The `tvshow.nfo` XML document (when `SeriesMetadata` is on).
    pub fn tvshow_xml(&self, cx_tags: &[String], series: &Series) -> String {
        let mut tv_show = Element::new("tvshow");
        tv_show.add("title", series.title.as_str());
        if series.ratings.votes > 0 {
            tv_show.add("rating", Double(series.ratings.value));
        }
        tv_show.add("plot", series.overview.clone());
        tv_show.add("mpaa", series.certification.clone());
        tv_show.add("id", series.tvdb_id);
        tv_show.push(
            Element::with_value("uniqueid", series.tvdb_id)
                .attr("type", "tvdb")
                .attr("default", true),
        );
        if let Some(imdb) = series.imdb_id.as_deref().filter(|i| !i.trim().is_empty()) {
            tv_show.push(Element::with_value("uniqueid", imdb).attr("type", "imdb"));
        }
        if series.tmdb_id > 0 {
            tv_show.push(Element::with_value("uniqueid", series.tmdb_id).attr("type", "tmdb"));
        }
        if series.tv_maze_id > 0 {
            tv_show.push(Element::with_value("uniqueid", series.tv_maze_id).attr("type", "tvmaze"));
        }
        for genre in &series.genres {
            tv_show.add("genre", genre.as_str());
        }
        for tag in cx_tags {
            tv_show.add("tag", tag.as_str());
        }
        tv_show.add("status", status_name(series.status));
        if let Some(first) = series.first_aired {
            tv_show.add("premiered", first.format("%Y-%m-%d").to_string());
        }
        // Add support for Jellyfin's "enddate" tag
        if series.status == SeriesStatus::Ended {
            if let Some(last) = series.last_aired {
                tv_show.add("enddate", last.format("%Y-%m-%d").to_string());
            }
        }
        tv_show.add("studio", series.network.clone());
        for actor in &series.actors {
            let mut xml_actor = Element::new("actor");
            xml_actor.add("name", actor.name.as_str());
            xml_actor.add("role", actor.character.clone());
            if let Some(image) = actor.images.first() {
                xml_actor.add("thumb", image.remote_url.clone());
            }
            tv_show.push(xml_actor);
        }
        if self.settings.series_metadata_episode_guide {
            tv_show.add("episodeguide", episode_guide_json(series));
        }

        let mut out =
            String::from("<?xml version=\"1.0\" encoding=\"utf-8\" standalone=\"yes\"?>\n");
        tv_show.write(&mut out, 0);
        out
    }

    /// The episode `.nfo` contents for `file`.
    pub fn episode_xml(&self, file: &FileWithEpisodes, watched: bool) -> String {
        let mut out = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>");
        let episode_file = &file.file;
        for episode in &file.episodes {
            let screenshots: Vec<_> = episode
                .images
                .iter()
                .filter(|i| i.cover_type == MediaCoverType::Screenshot)
                .collect();
            // `SingleOrDefault`: several screenshots throw upstream.
            let image = if screenshots.len() == 1 {
                Some(screenshots[0])
            } else {
                None
            };

            let mut details = Element::new("episodedetails");
            details.add("title", episode.title.as_str());
            details.add("season", episode.season_number);
            details.add("episode", episode.episode_number);
            details.add("aired", episode.air_date.clone());
            details.add("plot", episode.overview.clone());

            if episode.season_number == 0 && episode.aired_after_season_number.is_some() {
                details.add("displayafterseason", episode.aired_after_season_number);
            } else if episode.season_number == 0 && episode.aired_before_season_number.is_some() {
                details.add("displayseason", episode.aired_before_season_number);
                details.add(
                    "displayepisode",
                    episode.aired_before_episode_number.unwrap_or(-1),
                );
            }

            details.push(
                Element::with_value("uniqueid", episode.tvdb_id)
                    .attr("type", "tvdb")
                    .attr("default", true),
            );
            details.push(Element::with_value("uniqueid", episode.id.get()).attr("type", "sonarr"));

            match image {
                None => details.push(Element::new("thumb")),
                Some(image) if self.settings.episode_image_thumb => {
                    details.add("thumb", image.remote_url.clone())
                }
                Some(_) => {}
            }

            details.add("watched", watched);

            if episode.ratings.votes > 0 {
                details.add("rating", Double(episode.ratings.value));
            }

            if let Some(media_info) = &episode_file.media_info {
                let scene_name = episode_file.scene_or_file_name();
                let mut stream_details = Element::new("streamdetails");

                let mut video = Element::new("video");
                video.add(
                    "aspect",
                    Float(media_info.width as f32 / media_info.height as f32),
                );
                video.add("bitrate", media_info.video_bitrate);
                video.add(
                    "codec",
                    format_video_codec(Some(media_info), Some(&scene_name)),
                );
                video.add("framerate", Double(media_info.video_fps));
                video.add("height", media_info.height);
                video.add("scantype", media_info.scan_type.clone());
                video.add("width", media_info.width);
                let run_time = media_info.run_time.as_secs_f64();
                video.add("duration", Double(run_time / 60.0));
                video.add("durationinseconds", Double(run_time.round_ties_even()));
                stream_details.push(video);

                let primary = media_info.primary_audio_stream();
                let mut audio = Element::new("audio");
                audio.add("bitrate", primary.map(|a| a.bitrate).unwrap_or(0));
                audio.add("channels", primary.map(|a| a.channels).unwrap_or(0));
                audio.add("codec", format_audio_codec(primary, &scene_name));
                // `new XElement("language", List<string>)` concatenates; an
                // empty list (no stream has a language) gives no content at
                // all, `<language />`, as upstream 4.0.20 writes it.
                let languages: String = media_info
                    .audio_streams
                    .iter()
                    .filter_map(|s| s.language.as_deref())
                    .collect();
                let languages = (!languages.is_empty()).then_some(languages);
                audio.add("language", languages);
                stream_details.push(audio);

                for s in &media_info.subtitle_streams {
                    let mut subtitle = Element::new("subtitle");
                    subtitle.add("language", s.language.clone());
                    stream_details.push(subtitle);
                }

                let mut file_info = Element::new("fileinfo");
                file_info.push(stream_details);
                details.push(file_info);
            }

            out.push('\n');
            details.write(&mut out, 0);
        }
        out.trim_matches('\n').to_string()
    }
}

impl MetadataConsumer for XbmcMetadata {
    fn implementation(&self) -> &'static str {
        "XbmcMetadata"
    }

    fn filename_after_move(
        &self,
        series: &Series,
        episode_file: &crate::models::EpisodeFile,
        metadata_file: &MetadataFile,
    ) -> String {
        let episode_file_path = combine(&series.path, &episode_file.relative_path);
        match metadata_file.metadata_type {
            MetadataType::EpisodeImage => episode_image_filename(&episode_file_path),
            MetadataType::EpisodeMetadata => episode_metadata_filename(&episode_file_path),
            _ => {
                tracing::debug!(
                    "Unknown episode file metadata: {}",
                    metadata_file.relative_path
                );
                combine(&series.path, &metadata_file.relative_path)
            }
        }
    }

    fn find_metadata_file(
        &self,
        disk: &dyn DiskProvider,
        series: &Series,
        path: &str,
    ) -> Option<MetadataFile> {
        let filename = get_file_name(path);
        if filename.is_empty() {
            return None;
        }
        let mut metadata = MetadataFile {
            series_id: series.id,
            consumer: self.implementation().to_string(),
            relative_path: get_relative_path(&series.path, path).ok()?,
            ..Default::default()
        };

        if is_match(&SERIES_IMAGES, filename) {
            metadata.metadata_type = MetadataType::SeriesImage;
            return Some(metadata);
        }

        if let Some(caps) = SEASON_IMAGES.as_ref().and_then(|r| r.captures(filename)) {
            metadata.metadata_type = MetadataType::SeasonImage;
            let season = caps.name("season").map_or("", |m| m.as_str());
            if season.contains("specials") {
                metadata.season_number = Some(0);
            } else if let Ok(n) = season.parse::<i32>() {
                metadata.season_number = Some(n);
            } else {
                return None;
            }
            return Some(metadata);
        }

        if is_match(&EPISODE_IMAGE, filename) {
            metadata.metadata_type = MetadataType::EpisodeImage;
            return Some(metadata);
        }

        if filename.eq_ignore_ascii_case("tvshow.nfo") {
            metadata.metadata_type = MetadataType::SeriesMetadata;
            return Some(metadata);
        }

        let parsed = sonarr_parser::title::parse_title(filename);
        if parsed.is_some_and(|p| !p.full_season)
            && get_extension(filename).eq_ignore_ascii_case(".nfo")
            && is_xbmc_nfo_file(disk, path)
        {
            metadata.metadata_type = MetadataType::EpisodeMetadata;
            return Some(metadata);
        }
        None
    }

    fn series_metadata(
        &self,
        cx: &ConsumerContext,
        series: &Series,
        reason: SeriesMetadataReason,
    ) -> Option<MetadataFileResult> {
        if reason == SeriesMetadataReason::EpisodesImported {
            return None;
        }
        let mut xml = String::new();
        if self.settings.series_metadata {
            tracing::debug!("Generating Series Metadata for: {}", series.title);
            xml.push_str(&self.tvshow_xml(&cx.tag_labels, series));
        }
        if self.settings.series_metadata_url {
            if self.settings.series_metadata {
                xml.push('\n');
            }
            xml.push_str(&format!(
                "https://www.thetvdb.com/?tab=series&id={}",
                series.tvdb_id
            ));
        }
        if xml.trim().is_empty() {
            return None;
        }
        Some(MetadataFileResult {
            relative_path: "tvshow.nfo".into(),
            contents: xml,
        })
    }

    fn episode_metadata(
        &self,
        cx: &ConsumerContext,
        series: &Series,
        file: &FileWithEpisodes,
    ) -> Option<MetadataFileResult> {
        if !self.settings.episode_metadata {
            return None;
        }
        tracing::debug!(
            "Generating Episode Metadata for: {}",
            combine(&series.path, &file.file.relative_path)
        );
        let watched = existing_watched_status(cx.disk.as_ref(), series, &file.file.relative_path);
        Some(MetadataFileResult {
            relative_path: episode_metadata_filename(&file.file.relative_path),
            contents: self.episode_xml(file, watched),
        })
    }

    fn series_images(&self, cx: &ConsumerContext, series: &Series) -> Vec<ImageFileResult> {
        if !self.settings.series_images {
            return Vec::new();
        }
        series
            .images
            .iter()
            .map(|image| {
                let source = cx.cover_path(series, image.cover_type);
                let destination = format!(
                    "{}{}",
                    cover_type_name(image.cover_type),
                    get_extension(&source)
                );
                ImageFileResult {
                    relative_path: destination,
                    url: source,
                }
            })
            .collect()
    }

    fn season_images(
        &self,
        _cx: &ConsumerContext,
        _series: &Series,
        season: &Season,
    ) -> Vec<ImageFileResult> {
        if !self.settings.season_images {
            return Vec::new();
        }
        season
            .images
            .iter()
            .filter_map(|image| {
                let kind = cover_type_name(image.cover_type);
                let filename = if season.season_number == 0 {
                    format!("season-specials-{kind}.jpg")
                } else {
                    format!("season{:02}-{kind}.jpg", season.season_number)
                };
                Some(ImageFileResult {
                    relative_path: filename,
                    url: image.remote_url.clone()?,
                })
            })
            .collect()
    }

    fn episode_images(
        &self,
        _cx: &ConsumerContext,
        _series: &Series,
        file: &FileWithEpisodes,
    ) -> Vec<ImageFileResult> {
        if !self.settings.episode_images {
            return Vec::new();
        }
        let Some(first) = file.episodes.first() else {
            tracing::debug!(
                "Episode file has no associated episodes, potentially a duplicate file"
            );
            return Vec::new();
        };
        let screenshots: Vec<_> = first
            .images
            .iter()
            .filter(|i| i.cover_type == MediaCoverType::Screenshot)
            .collect();
        let Some(url) = (match screenshots.as_slice() {
            [one] => one.remote_url.clone(),
            _ => None,
        }) else {
            tracing::debug!("Episode screenshot not available");
            return Vec::new();
        };
        vec![ImageFileResult {
            relative_path: episode_image_filename(&file.file.relative_path),
            url,
        }]
    }
}

/// Upstream `XbmcNfoDetector.IsXbmcNfoFile`: at most 10 MB and containing
/// a Kodi root element.
pub fn is_xbmc_nfo_file(disk: &dyn DiskProvider, path: &str) -> bool {
    // Lets make sure we're not reading huge files.
    match disk.get_file_size(path) {
        Ok(size) if size <= 10 * 1024 * 1024 => {}
        _ => return false,
    }
    disk.read_all_text(path)
        .map(|content| is_match(&NFO_TAGS, &content))
        .unwrap_or(false)
}

/// Upstream `GetExistingWatchedStatus`.
fn existing_watched_status(
    disk: &dyn DiskProvider,
    series: &Series,
    episode_file_path: &str,
) -> bool {
    let full_path = combine(&series.path, &episode_metadata_filename(episode_file_path));
    if !disk.file_exists(&full_path) {
        return false;
    }
    disk.read_all_text(&full_path)
        .map(|c| is_match(&WATCHED, &c))
        .unwrap_or(false)
}
