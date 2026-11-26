//! Shared parser regexes (upstream `ParserCommon.cs`) and file extension
//! handling (upstream `FileExtensions.RemoveFileExtension`).

use std::sync::LazyLock;

use super::dotnet_regex::{compile, Regex};
use super::patterns;

pub(super) static PRE_SUBSTITUTION: LazyLock<Vec<(Regex, &'static str)>> = LazyLock::new(|| {
    patterns::PRE_SUBSTITUTION
        .iter()
        .map(|(p, r, ic)| (compile(p, *ic), *r))
        .collect()
});

pub(super) static PATH_PRE_SUBSTITUTION: LazyLock<Vec<(Regex, &'static str)>> =
    LazyLock::new(|| {
        patterns::PATH_PRE_SUBSTITUTION
            .iter()
            .map(|(p, r, ic)| (compile(p, *ic), *r))
            .collect()
    });

pub(super) static WEBSITE_PREFIX: LazyLock<Regex> = LazyLock::new(|| {
    compile(
        r"^(?:(?:\[|\()\s*)?(?:www\.)?[-a-z0-9-]{1,256}\.(?<!Naruto-Kun\.)(?:[a-z]{2,6}\.[a-z]{2,6}|xn--[a-z0-9-]{4,}|[a-z]{2,})\b(?:\s*(?:\]|\))|[ -]{2,})[ -]*",
        true,
    )
});

pub(super) static WEBSITE_POSTFIX: LazyLock<Regex> = LazyLock::new(|| {
    compile(
        r"(?:\[\s*)?(?:www\.)?[-a-z0-9-]{1,256}\.(?:xn--[a-z0-9-]{4,}|[a-z]{2,6})\b(?:\s*\])$",
        true,
    )
});

pub(super) static CLEAN_TORRENT_SUFFIX: LazyLock<Regex> =
    LazyLock::new(|| compile(r"\[(?:ettv|rartv|rarbg|cttv|publichd)\]$", true));

/// Applies every pre-substitution in order (as `ParseTitle` does).
pub(super) fn apply_pre_substitutions(title: &str) -> String {
    let mut title = title.to_string();
    for (re, replacement) in PRE_SUBSTITUTION.iter() {
        title = re.replace_all(&title, replacement);
    }
    title
}

/// Applies the first matching pre-substitution only (as
/// `ReleaseGroupParser` does).
pub(super) fn apply_first_pre_substitution(title: &str) -> String {
    for (re, replacement) in PRE_SUBSTITUTION.iter() {
        if re.is_match(title) {
            return re.replace_all(title, replacement);
        }
    }
    title.to_string()
}

static FILE_EXTENSION: LazyLock<Regex> = LazyLock::new(|| compile(r"\.[a-z0-9]{2,4}$", true));

/// Upstream `MediaFileExtensions.Extensions` plus the usenet extensions.
const REMOVABLE_EXTENSIONS: &[&str] = &[
    ".webm", ".m4v", ".3gp", ".nsv", ".ty", ".strm", ".rm", ".rmvb", ".m3u", ".ifo", ".mov", ".qt",
    ".divx", ".xvid", ".bivx", ".nrg", ".pva", ".wmv", ".asf", ".asx", ".ogm", ".ogv", ".m2v",
    ".avi", ".bin", ".dat", ".mpg", ".mpeg", ".mp4", ".avc", ".vp3", ".svq3", ".nuv", ".viv",
    ".dv", ".fli", ".flv", ".wpl", ".img", ".iso", ".vob", ".mkv", ".ts", ".wtv", ".m2ts", ".par2",
    ".nzb",
];

/// Removes a known media or usenet file extension (upstream
/// `Parser.RemoveFileExtension` / `FileExtensions.RemoveFileExtension`).
pub fn remove_file_extension(title: &str) -> String {
    FILE_EXTENSION.replace_all_with(title, |m| {
        let value = m.as_string();
        if REMOVABLE_EXTENSIONS.contains(&value.to_lowercase().as_str()) {
            String::new()
        } else {
            value
        }
    })
}
