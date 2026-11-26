//! Media file extensions and the quality implied by each
//! (upstream `NzbDrone.Core/MediaFiles/MediaFileExtensions.cs`).
//!
//! Extensions are given with their leading dot (`".mkv"`) and compared
//! case-insensitively, as upstream.

use super::types::Quality;

/// Every known media file extension and the quality it implies, in
/// upstream's order.
pub const MEDIA_FILE_EXTENSIONS: &[(&str, Quality)] = &[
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

/// Disk image extensions (`MediaFileExtensions.DiskExtensions`).
pub const DISK_EXTENSIONS: &[&str] = &[".img", ".iso", ".vob"];

/// Streaming playlist/stub extensions (`MediaFileExtensions.StreamingExtensions`).
pub const STREAMING_EXTENSIONS: &[&str] = &[".m3u", ".strm"];

fn contains_ignore_case(list: &[&str], extension: &str) -> bool {
    list.iter().any(|e| e.eq_ignore_ascii_case(extension))
}

/// All media file extensions (`MediaFileExtensions.Extensions`).
pub fn media_extensions() -> impl Iterator<Item = &'static str> {
    MEDIA_FILE_EXTENSIONS.iter().map(|(ext, _)| *ext)
}

/// Whether `extension` (with leading dot) is a known media file extension.
pub fn is_media_extension(extension: &str) -> bool {
    MEDIA_FILE_EXTENSIONS
        .iter()
        .any(|(ext, _)| ext.eq_ignore_ascii_case(extension))
}

/// Whether `extension` (with leading dot) is a disk image extension.
pub fn is_disk_extension(extension: &str) -> bool {
    contains_ignore_case(DISK_EXTENSIONS, extension)
}

/// Whether `extension` (with leading dot) is a streaming extension.
pub fn is_streaming_extension(extension: &str) -> bool {
    contains_ignore_case(STREAMING_EXTENSIONS, extension)
}

/// Whether the file at `path` has a known media file extension.
pub fn is_media_file(path: &str) -> bool {
    is_media_extension(file_extension(path))
}

/// The quality implied by a file extension (with leading dot), or
/// [`Quality::UNKNOWN`] (`MediaFileExtensions.GetQualityForExtension`).
pub fn quality_for_extension(extension: &str) -> Quality {
    MEDIA_FILE_EXTENSIONS
        .iter()
        .find(|(ext, _)| ext.eq_ignore_ascii_case(extension))
        .map_or(Quality::UNKNOWN, |(_, quality)| *quality)
}

/// The extension of the last path component, including the dot, or `""`
/// (.NET `Path.GetExtension`). Both `/` and `\` count as separators.
pub fn file_extension(path: &str) -> &str {
    let file_name_start = path.rfind(['/', '\\']).map_or(0, |i| i + 1);
    let file_name = &path[file_name_start..];
    match file_name.rfind('.') {
        Some(i) if i + 1 < file_name.len() => &file_name[i..],
        _ => "",
    }
}

/// The text from the last dot of the whole string, or `""` if there is no
/// dot or it is the last character (upstream `GetPathExtension`).
pub(crate) fn path_extension(path: &str) -> &str {
    match path.rfind('.') {
        Some(i) if i + 1 < path.len() => &path[i..],
        _ => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extension_lookup_is_case_insensitive() {
        assert_eq!(quality_for_extension(".MKV"), Quality::HDTV_720P);
        assert_eq!(quality_for_extension(".m2ts"), Quality::BLURAY_720P);
        assert_eq!(quality_for_extension(".iso"), Quality::DVD);
        assert_eq!(quality_for_extension(".nfo"), Quality::UNKNOWN);
        assert_eq!(quality_for_extension(""), Quality::UNKNOWN);
        assert!(is_media_extension(".WebM"));
        assert!(!is_media_extension(".srt"));
        assert!(is_disk_extension(".ISO"));
        assert!(is_streaming_extension(".strm"));
        assert!(is_media_file("/tv/Series/Season 1/ep.avi"));
        assert!(!is_media_file("/tv/Series.mkv/ep"));
    }

    #[test]
    fn file_extension_matches_dotnet() {
        assert_eq!(file_extension("a/b.c/file.mkv"), ".mkv");
        assert_eq!(file_extension("a/b.c/file"), "");
        assert_eq!(file_extension("file."), "");
        assert_eq!(file_extension(r"E:\x.y\file.avi"), ".avi");
        assert_eq!(path_extension("a/b.c/file"), ".c/file");
    }
}
