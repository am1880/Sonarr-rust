//! Upstream `MediaFiles/MediaFileExtensions.cs` and `FileExtensions.cs`.
//!
//! NOTE: `sonarr-parser` also carries the media extension table (it needs
//! it for quality-from-extension parsing). This private copy keeps the
//! media-files module independent of that work; the two must stay in sync
//! with upstream `MediaFileExtensions.cs` and should be merged once the
//! parser's table is published.

use std::collections::HashSet;
use std::sync::LazyLock;

use regex::Regex;
use sonarr_parser::Quality;

use crate::disk::path_ext::get_extension;

/// `(extension, quality)` pairs, lower-case, from upstream.
const FILE_EXTENSIONS: &[(&str, Quality)] = &[
    // Unknown
    (".webm", Quality::UNKNOWN),
    // SDTV
    (".m4v", Quality::SDTV),
    (".3gp", Quality::SDTV),
    (".nsv", Quality::SDTV),
    (".ty", Quality::SDTV),
    (".strm", Quality::SDTV),
    (".rm", Quality::SDTV),
    (".rmvb", Quality::SDTV),
    (".m3u", Quality::SDTV),
    (".ifo", Quality::SDTV),
    (".mov", Quality::SDTV),
    (".qt", Quality::SDTV),
    (".divx", Quality::SDTV),
    (".xvid", Quality::SDTV),
    (".bivx", Quality::SDTV),
    (".nrg", Quality::SDTV),
    (".pva", Quality::SDTV),
    (".wmv", Quality::SDTV),
    (".asf", Quality::SDTV),
    (".asx", Quality::SDTV),
    (".ogm", Quality::SDTV),
    (".ogv", Quality::SDTV),
    (".m2v", Quality::SDTV),
    (".avi", Quality::SDTV),
    (".bin", Quality::SDTV),
    (".dat", Quality::SDTV),
    (".dvr-ms", Quality::SDTV),
    (".mpg", Quality::SDTV),
    (".mpeg", Quality::SDTV),
    (".mp4", Quality::SDTV),
    (".avc", Quality::SDTV),
    (".vp3", Quality::SDTV),
    (".svq3", Quality::SDTV),
    (".nuv", Quality::SDTV),
    (".viv", Quality::SDTV),
    (".dv", Quality::SDTV),
    (".fli", Quality::SDTV),
    (".flv", Quality::SDTV),
    (".wpl", Quality::SDTV),
    // DVD
    (".img", Quality::DVD),
    (".iso", Quality::DVD),
    (".vob", Quality::DVD),
    // HD
    (".mkv", Quality::HDTV_720P),
    (".ts", Quality::HDTV_720P),
    (".wtv", Quality::HDTV_720P),
    // Bluray
    (".m2ts", Quality::BLURAY_720P),
];

const DISK_EXTENSIONS: &[&str] = &[".img", ".iso", ".vob"];
const STREAMING_EXTENSIONS: &[&str] = &[".m3u", ".strm"];
const USENET_EXTENSIONS: &[&str] = &[".par2", ".nzb"];

/// Upstream `FileExtensions.ArchiveExtensions`.
pub const ARCHIVE_EXTENSIONS: &[&str] = &[
    ".7z", ".bz2", ".gz", ".r00", ".rar", ".tar.bz2", ".tar.gz", ".tar", ".tb2", ".tbz2", ".tgz",
    ".zip",
];

/// Upstream `FileExtensions.DangerousExtensions`.
pub const DANGEROUS_EXTENSIONS: &[&str] =
    &[".arj", ".lnk", ".lzh", ".ps1", ".scr", ".vbs", ".zipx"];

/// Upstream `FileExtensions.ExecutableExtensions`.
pub const EXECUTABLE_EXTENSIONS: &[&str] = &[".bat", ".cmd", ".exe", ".sh"];

/// All video extensions (upstream `MediaFileExtensions.Extensions`),
/// lower-case with the leading dot.
pub fn video_extensions() -> impl Iterator<Item = &'static str> {
    FILE_EXTENSIONS.iter().map(|(ext, _)| *ext)
}

/// Whether `extension` (with the dot, any case) is a video extension.
pub fn is_video_extension(extension: &str) -> bool {
    let lower = extension.to_lowercase();
    FILE_EXTENSIONS.iter().any(|(ext, _)| *ext == lower)
}

/// Whether the file at `path` has a video extension.
pub fn is_video_file(path: &str) -> bool {
    is_video_extension(get_extension(path))
}

/// Upstream `MediaFileExtensions.DiskExtensions` membership (disc images).
pub fn is_disk_extension(extension: &str) -> bool {
    contains_ignore_case(DISK_EXTENSIONS, extension)
}

/// Upstream `MediaFileExtensions.StreamingExtensions` membership.
pub fn is_streaming_extension(extension: &str) -> bool {
    contains_ignore_case(STREAMING_EXTENSIONS, extension)
}

/// Whether `extension` is an archive extension.
pub fn is_archive_extension(extension: &str) -> bool {
    contains_ignore_case(ARCHIVE_EXTENSIONS, extension)
}

/// Whether `extension` is a dangerous extension.
pub fn is_dangerous_extension(extension: &str) -> bool {
    contains_ignore_case(DANGEROUS_EXTENSIONS, extension)
}

/// Whether `extension` is an executable extension.
pub fn is_executable_extension(extension: &str) -> bool {
    contains_ignore_case(EXECUTABLE_EXTENSIONS, extension)
}

fn contains_ignore_case(list: &[&str], extension: &str) -> bool {
    let lower = extension.to_lowercase();
    list.contains(&lower.as_str())
}

/// Upstream `MediaFileExtensions.GetQualityForExtension`.
pub fn get_quality_for_extension(extension: &str) -> Quality {
    let lower = extension.to_lowercase();
    FILE_EXTENSIONS
        .iter()
        .find(|(ext, _)| *ext == lower)
        .map(|(_, quality)| *quality)
        .unwrap_or(Quality::UNKNOWN)
}

/// Upstream `FileExtensions.ParseExtensions`: a comma-separated user list
/// (`"nfo, .srt,txt"`) as dotted extensions.
pub fn parse_extensions(input: &str) -> Vec<String> {
    input
        .split(',')
        .filter(|e| !e.is_empty())
        .map(|e| format!(".{}", e.trim_matches([' ', '.'])))
        .collect()
}

/// Upstream `FileExtensions.ParseUserRejectedExtensions` (lower-cased for
/// case-insensitive lookups).
pub fn parse_user_rejected_extensions(input: &str) -> HashSet<String> {
    parse_extensions(input)
        .into_iter()
        .map(|e| e.to_lowercase())
        .collect()
}

static FILE_EXTENSION_REGEX: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"(?i)\.[a-z0-9]{2,4}$").ok());

/// Upstream `FileExtensions.RemoveFileExtension`: strips a trailing video
/// or usenet extension from a title.
pub fn remove_file_extension(title: &str) -> String {
    let Some(regex) = FILE_EXTENSION_REGEX.as_ref() else {
        return title.to_string();
    };
    regex
        .replace(title, |caps: &regex::Captures<'_>| {
            let extension = caps[0].to_lowercase();
            if is_video_extension(&extension) || USENET_EXTENSIONS.contains(&extension.as_str()) {
                String::new()
            } else {
                caps[0].to_string()
            }
        })
        .into_owned()
}
