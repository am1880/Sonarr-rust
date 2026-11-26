//! Release title and file path parsing, ported from upstream
//! `NzbDrone.Core/Parser/Parser.cs` (the report-title regex table, series
//! title cleaning, release group extraction, episode title normalisation),
//! `ReleaseGroupParser.cs` and `SceneChecker.cs`.
//!
//! Upstream's patterns rely on .NET regex features (capture history,
//! variable-length lookbehind, backreferences), so they run on the small
//! .NET-compatible engine in [`dotnet_regex`] rather than the `regex` crate.

mod common;
pub mod dotnet_regex;
mod patterns;
mod release_group;
mod text;

use std::sync::LazyLock;

use chrono::{Duration, Local, NaiveDate};

use crate::model::{ParsedEpisodeInfo, SeriesTitleInfo};
use crate::quality::{parse_quality, Quality};

use common::{
    apply_pre_substitutions, CLEAN_TORRENT_SUFFIX, PATH_PRE_SUBSTITUTION, WEBSITE_POSTFIX,
    WEBSITE_PREFIX,
};
use dotnet_regex::{compile, Match, Regex};
use text::DUPLICATE_SPACES;

pub use common::remove_file_extension;
pub use release_group::parse_release_group;
pub use text::{clean_series_title, normalize_episode_title, normalize_title, remove_diacritics};

static REPORT_TITLE: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    patterns::REPORT_TITLE
        .iter()
        .map(|(p, ic)| compile(p, *ic))
        .collect()
});

static REJECT_HASHED_RELEASES: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    vec![
        // Generic match for md5 and mixed-case hashes.
        compile(r"^[0-9a-zA-Z]{32}", false),
        // Generic match for shorter lower-case hashes.
        compile(r"^[a-z0-9]{24}$", false),
        // Format seen on some NZBGeek releases. Be very strict with these
        // coz they are very close to the valid 101 ep numbering.
        compile(r"^[A-Z]{11}\d{3}$", false),
        compile(r"^[a-z]{12}\d{3}$", false),
        // Backup filename (Unknown origins)
        compile(r"^Backup_\d{5,}S\d{2}-\d{2}$", false),
        // 123 - Started appearing December 2014
        compile(r"^123$", false),
        // abc - Started appearing January 2015
        compile(r"^abc$", true),
        // abc - Started appearing 2020
        compile(r"^abc[-_. ]xyz", true),
        // b00bs - Started appearing January 2015
        compile(r"^b00bs$", true),
        // 170424_26 - Started appearing August 2018
        compile(r"^\d{6}_\d{2}$", false),
        // Additional generic matches for mixed-case hashes (2020/2021).
        compile(r"^[0-9a-zA-Z]{30}", false),
        compile(r"^[0-9a-zA-Z]{26}", false),
        compile(r"^[0-9a-zA-Z]{39}", false),
        compile(r"^[0-9a-zA-Z]{24}", false),
    ]
});

static SEASON_FOLDER_REJECT: LazyLock<Regex> =
    LazyLock::new(|| compile(r"^(Season[ ._-]*\d+|Specials)$", false));

// Detects whether the title was reversed.
static REVERSED_TITLE: LazyLock<Regex> =
    LazyLock::new(|| compile(r"(?:^|[-._ ])(p027|p0801|\d{2,3}E-?\d{2}S)[-._ ]", false));

static ANIME_SEASON_RELEASE_METADATA: LazyLock<Regex> =
    LazyLock::new(|| compile(r"\[[^\[\]]+\]|\([^()]+\)|\{[^{}]+\}", false));

static ANIME_SPECIAL_MARKER: LazyLock<Regex> =
    LazyLock::new(|| compile(r"\b(special|ova|ovd|ncop|nced)\b", true));

static SIMPLE_TITLE: LazyLock<Regex> = LazyLock::new(|| {
    compile(
        r"(?:(480|540|576|720|1080|1440|2160)[ip]|(?<![a-z0-9])[248]k(?![a-z0-9])|[xh][\W_]?26[456]|DD\W?5\W1|[<>?*]|848x480|1280x720|1920x1080|3840x2160|4096x2160|(?<![a-f0-9])(8|10)[ -]?(b(?![a-z0-9])|bit))\s*?",
        true,
    )
});

static SIX_DIGIT_AIR_DATE: LazyLock<Regex> = LazyLock::new(|| {
    compile(
        r"(?<=[_.-])(?<airdate>(?<!\d)(?<airyear>[1-9]\d{1})(?<airmonth>[0-1][0-9])(?<airday>[0-3][0-9]))(?=[_.-])",
        true,
    )
});

static CLEAN_QUALITY_BRACKETS: LazyLock<Regex> =
    LazyLock::new(|| compile(r"\[[a-z0-9 ._-]+\]$", true));

static YEAR_IN_TITLE: LazyLock<Regex> =
    LazyLock::new(|| compile(r"^(?<title>.+?)[-_. ]+?[\(\[]?(?<year>\d{4})[\]\)]?", true));

static TITLE_COMPONENTS: LazyLock<Regex> = LazyLock::new(|| {
    compile(
        r"^(?:(?<title>.+?) \((?<title>.+?)\)|(?<title>.+?) \| (?<title>.+?)|(?<title>.+?) AKA (?<title>.+?)|(?<title>.+?) / (?<title>.+?))$",
        true,
    )
});

static SEASON_FOLDER: LazyLock<Regex> = LazyLock::new(|| {
    compile(
        r"^(?:S|Season|Saison|Series|Stagione|Sezon)[-_. ]*(?<season>(?<!\d+)\d{1,4}(?!\d+))(?:[_. ]+(?!\d+)|$)",
        true,
    )
});

static SIMPLE_EPISODE_NUMBER: LazyLock<Regex> = LazyLock::new(|| {
    compile(
        r"^[ex]?(?<episode>(?<!\d+)\d{1,3}(?!\d+))(?:[ex-](?<episode>(?<!\d+)\d{1,3}(?!\d+)))?(?:[_. ](?!\d+)(?<remaining>.+)|$)",
        true,
    )
});

static REQUEST_INFO: LazyLock<Regex> = LazyLock::new(|| compile(r"^(?:\[.+?\])+", false));

static MULTI: LazyLock<Regex> = LazyLock::new(|| {
    compile(
        r"[-_. \[](?<multi>multi|multilang|multilanguage)[-_. \]]",
        true,
    )
});

static IMDB_ID: LazyLock<Regex> = LazyLock::new(|| compile(r"^(\d{1,10}|(tt)\d{1,10})$", false));

const NUMBERS: [&str; 10] = [
    "zero", "one", "two", "three", "four", "five", "six", "seven", "eight", "nine",
];

const SHORT_MONTHS: [&str; 12] = [
    "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
];

/// Why a match could not be turned into a result (upstream exceptions).
enum ParseError {
    /// `InvalidDateException`: stop trying further patterns.
    InvalidDate,
    /// Any other exception (e.g. `FormatException`): the whole parse fails.
    Other,
}

fn to_chars(s: &str) -> Vec<char> {
    s.chars().collect()
}

fn substring_from(s: &str, char_index: usize) -> String {
    s.chars().skip(char_index).collect()
}

/// `title` with its extension removed and the rest reversed, when it was
/// posted reversed.
fn unreverse(title: &str) -> String {
    if !REVERSED_TITLE.is_match(title) {
        return title.to_string();
    }
    let without_ext = remove_file_extension(title);
    let len = without_ext.chars().count();
    let mut out: String = without_ext.chars().rev().collect();
    out.push_str(&substring_from(title, len));
    out
}

/// Upstream `Parser.ValidateBeforeParsing`.
pub fn validate_before_parsing(title: &str) -> bool {
    let lower = title.to_lowercase();
    if lower.contains("password") && lower.contains("yenc") {
        return false;
    }

    if !title.chars().any(char::is_alphanumeric) {
        return false;
    }

    let without_ext = remove_file_extension(title);

    if REJECT_HASHED_RELEASES
        .iter()
        .any(|re| re.is_match(&without_ext))
    {
        return false;
    }

    if SEASON_FOLDER_REJECT.is_match(&without_ext) {
        return false;
    }

    true
}

/// Parses a release title (upstream `Parser.ParseTitle`).
pub fn parse_title(title: &str) -> Option<ParsedEpisodeInfo> {
    if !validate_before_parsing(title) {
        return None;
    }

    let title = unreverse(title);

    let release_title = remove_file_extension(&title)
        .replace('【', "[")
        .replace('】', "]");
    let release_title = apply_pre_substitutions(&release_title);

    let simple_title = SIMPLE_TITLE.replace_all(&release_title, "");

    // TODO (upstream): quick fix stripping [url] - prefixes and postfixes.
    let simple_title = WEBSITE_PREFIX.replace_all(&simple_title, "");
    let simple_title = WEBSITE_POSTFIX.replace_all(&simple_title, "");
    let simple_title = CLEAN_TORRENT_SUFFIX.replace_all(&simple_title, "");

    let simple_title = CLEAN_QUALITY_BRACKETS.replace_all_with(&simple_title, |m| {
        let value = m.as_string();
        if parse_quality(&value).quality != Quality::UNKNOWN {
            String::new()
        } else {
            value
        }
    });

    let mut simple_title = simple_title;
    {
        let chars = to_chars(&simple_title);
        if let Some(m) = SIX_DIGIT_AIR_DATE.captures(&chars) {
            let air_year = m.name("airyear").value();
            let air_month = m.name("airmonth").value();
            let air_day = m.name("airday").value();

            if air_month != "00" || air_day != "00" {
                let fixed = format!("20{air_year}.{air_month}.{air_day}");
                let air_date = m.name("airdate").value();
                simple_title = simple_title.replace(&air_date, &fixed);
            }
        }
    }

    let chars = to_chars(&simple_title);
    for regex in REPORT_TITLE.iter() {
        let matches = regex.captures_all(&chars);
        if matches.is_empty() {
            continue;
        }

        match parse_match_collection(&matches, &release_title) {
            Ok(Some(mut result)) => {
                let tokens = result.release_tokens.clone().unwrap_or_default();
                if result.full_season && tokens.to_lowercase().contains("special") {
                    result.full_season = false;
                    result.special = true;
                }

                result.languages = crate::language::parse_languages(&tokens);
                result.quality = parse_quality(&title);
                result.release_group = parse_release_group(&release_title);

                let sub_group = matches[0].name("subgroup");
                if sub_group.success() && !sub_group.value().trim().is_empty() {
                    result.release_group = Some(sub_group.value());
                }

                result.release_hash = release_hash(&matches[0]);
                return Some(result);
            }
            Ok(None) => continue,
            Err(ParseError::InvalidDate) => break,
            Err(ParseError::Other) => return None,
        }
    }

    None
}

fn release_hash(m: &Match<'_, '_>) -> Option<String> {
    let hash = m.name("hash");
    if !hash.success() {
        return None;
    }
    let value = hash.value();
    let value = value.trim_matches(|c| matches!(c, '[' | ']' | '(' | ')'));
    if value == "1280x720" || value.trim().is_empty() {
        return None;
    }
    Some(value.to_string())
}

/// Converts non-ASCII digits (e.g. full-width) to ASCII, like upstream's
/// `Normalize(FormKC)` + `ConvertToNumerals`.
fn convert_to_numerals(value: &str) -> String {
    value
        .chars()
        .map(|c| {
            if c.is_ascii() {
                c
            } else if c == '\u{FF0E}' {
                // Full-width full stop (NFKC).
                '.'
            } else if dotnet_regex::is_digit(c) {
                // Unicode decimal digits come in runs starting at zero.
                let mut start = c as u32;
                while start > 0 && char::from_u32(start - 1).is_some_and(dotnet_regex::is_digit) {
                    start -= 1;
                }
                char::from_digit((c as u32 - start) % 10, 10).unwrap_or(c)
            } else {
                c
            }
        })
        .collect()
}

fn parse_number(value: &str) -> Result<i32, ParseError> {
    let normalized = convert_to_numerals(value);
    if let Ok(n) = normalized.trim().parse::<i32>() {
        return Ok(n);
    }
    let lower = value.to_lowercase();
    NUMBERS
        .iter()
        .position(|n| *n == lower)
        .map(|i| i as i32)
        .ok_or(ParseError::Other)
}

fn parse_decimal(value: &str) -> Result<f64, ParseError> {
    convert_to_numerals(value)
        .trim()
        .parse::<f64>()
        .map_err(|_| ParseError::Other)
}

fn get_series_title_info(title: &str, first: &Match<'_, '_>) -> SeriesTitleInfo {
    let mut info = SeriesTitleInfo {
        title: title.to_string(),
        ..Default::default()
    };

    let chars = to_chars(title);
    match YEAR_IN_TITLE.captures(&chars) {
        None => info.title_without_year = title.to_string(),
        Some(m) => {
            info.title_without_year = m.name("title").value();
            info.year = m.name("year").value().parse().unwrap_or(0);
        }
    }

    let chars = to_chars(&info.title_without_year);
    if let Some(m) = TITLE_COMPONENTS.captures(&chars) {
        info.all_titles = m
            .name("title")
            .captures()
            .into_iter()
            .map(|c| c.value)
            .collect();
    } else {
        let captures = first.name("title").captures();
        if captures.len() > 1 {
            info.all_titles = captures
                .into_iter()
                .map(|c| c.value.replace(['.', '_'], " "))
                .collect();
        }
    }

    info
}

fn parse_match_collection(
    matches: &[Match<'_, '_>],
    release_title: &str,
) -> Result<Option<ParsedEpisodeInfo>, ParseError> {
    let first_match = &matches[0];
    let series_name = first_match.name("title").value().replace(['.', '_'], " ");
    let series_name = REQUEST_INFO
        .replace_all(&series_name, "")
        .trim_matches(' ')
        .to_string();

    let air_year: i32 = first_match
        .name("airyear")
        .value()
        .trim()
        .parse()
        .unwrap_or(0);

    let mut last_index = first_match.name("title").end_index();

    let mut result;

    if air_year < 1900 {
        result = ParsedEpisodeInfo {
            release_title: release_title.to_string(),
            season_numbers: vec![0],
            ..Default::default()
        };

        for m in matches {
            let episode_captures = m.name("episode").captures();
            let absolute_captures = m.name("absoluteepisode").captures();

            // Allows us to return a list of 0 episodes (we can handle that
            // as a full season release).
            if let (Some(f), Some(l)) = (episode_captures.first(), episode_captures.last()) {
                let first = parse_number(&f.value)?;
                let last = parse_number(&l.value)?;

                if first > last {
                    return Ok(None);
                }

                result.episode_numbers = (first..=last).collect();
                last_index = last_index.max(l.end);

                if m.name("special").success() {
                    result.special = true;
                }

                if m.name("splitepisode").success() {
                    result.is_split_episode = true;
                }
            }

            if let (Some(f), Some(l)) = (absolute_captures.first(), absolute_captures.last()) {
                let first = parse_decimal(&f.value)?;
                let last = parse_decimal(&l.value)?;

                if first > last {
                    return Ok(None);
                }

                if first.fract() != 0.0 || last.fract() != 0.0 {
                    if absolute_captures.len() != 1 {
                        // Multiple matches not allowed for specials.
                        return Ok(None);
                    }

                    result.special_absolute_episode_numbers = vec![first];
                    result.special = true;
                    last_index = last_index.max(f.end);
                } else {
                    if last > i32::MAX as f64 || first < i32::MIN as f64 {
                        return Err(ParseError::Other);
                    }
                    result.absolute_episode_numbers = (first as i32..=last as i32).collect();

                    if m.name("special").success() {
                        result.special = true;
                    }

                    last_index = last_index.max(l.end);
                }
            }

            if episode_captures.is_empty() && absolute_captures.is_empty() {
                // Check to see if this is an "Extras" or "SUBPACK" release,
                // if it is, set IsSeasonExtra so they can be filtered out.
                if !first_match.name("extras").value().trim().is_empty() {
                    result.is_season_extra = true;
                }

                // Partial season packs will have a seasonpart group so they
                // can be differentiated from a full season/single episode
                // release.
                let season_part = first_match.name("seasonpart").value();

                if !season_part.trim().is_empty() {
                    result.season_part =
                        season_part.trim().parse().map_err(|_| ParseError::Other)?;
                    result.is_partial_season = true;
                } else if first_match.name("special").success() {
                    result.special = true;
                } else {
                    result.full_season = true;
                }
            }

            let episode_count = first_match.name("episodecount");
            if episode_captures.len() == 2
                && episode_count.success()
                && episode_captures.last().map(|c| c.value.as_str())
                    == Some(episode_count.value().as_str())
            {
                result.episode_numbers = Vec::new();
                result.full_season = true;
            }
        }

        let mut seasons = Vec::new();
        for capture in first_match.name("season").captures() {
            if let Ok(season) = capture.value.trim().parse::<i32>() {
                seasons.push(season);
                last_index = last_index.max(capture.end);
            }
        }

        seasons.sort_unstable();
        seasons.dedup();

        if seasons.len() == 1 || seasons.len() > 2 {
            result.season_numbers = seasons;
        } else if seasons.len() == 2 {
            result.season_numbers = (seasons[0]..=seasons[1]).collect();
        } else if result.absolute_episode_numbers.is_empty() && !result.episode_numbers.is_empty() {
            // If no season was found and it's not an absolute only release
            // it should be treated as a mini series and season 1.
            result.season_numbers = vec![1];
            result.is_mini_series = true;
        }
    } else {
        // Try to parse as a daily show.
        let (mut air_month, mut air_day);

        let ambiguous_month = first_match.name("ambiguousairmonth");
        let ambiguous_day = first_match.name("ambiguousairday");
        let short_month = first_match.name("shortairmonth");

        if ambiguous_month.success() && ambiguous_day.success() {
            let month: i32 = ambiguous_month
                .value()
                .parse()
                .map_err(|_| ParseError::Other)?;
            let day: i32 = ambiguous_day
                .value()
                .parse()
                .map_err(|_| ParseError::Other)?;

            if day <= 12 && month <= 12 {
                // Ambiguous date, cannot validate month and day.
                return Err(ParseError::InvalidDate);
            }

            air_month = month;
            air_day = day;
        } else if short_month.success() {
            let value = short_month.value().to_lowercase();
            let Some(index) = SHORT_MONTHS.iter().position(|m| *m == value) else {
                return Err(ParseError::InvalidDate);
            };
            air_month = index as i32 + 1;
            air_day = first_match
                .name("airday")
                .value()
                .parse()
                .map_err(|_| ParseError::Other)?;
        } else {
            air_month = first_match
                .name("airmonth")
                .value()
                .parse()
                .map_err(|_| ParseError::Other)?;
            air_day = first_match
                .name("airday")
                .value()
                .parse()
                .map_err(|_| ParseError::Other)?;
        }

        // Swap day and month if month is bigger than 12 (scene fail).
        if air_month > 12 {
            std::mem::swap(&mut air_month, &mut air_day);
        }

        let air_date = u32::try_from(air_month)
            .ok()
            .zip(u32::try_from(air_day).ok())
            .and_then(|(m, d)| NaiveDate::from_ymd_opt(air_year, m, d))
            .ok_or(ParseError::InvalidDate)?;

        // Allow early releases, but reject dates too far in the future
        // (most likely a parse error).
        let latest = Local::now().date_naive() + Duration::days(14);
        if air_date > latest {
            return Err(ParseError::InvalidDate);
        }

        // If the parsed air date is before 1970 and the title year wasn't
        // matched (not a match for the Plex DVR format) throw an error.
        let epoch = NaiveDate::from_ymd_opt(1970, 1, 1).ok_or(ParseError::Other)?;
        if air_date < epoch && first_match.name("titleyear").value().trim().is_empty() {
            return Err(ParseError::InvalidDate);
        }

        last_index = last_index
            .max(first_match.name("airyear").end_index())
            .max(first_match.name("airmonth").end_index())
            .max(first_match.name("airday").end_index());

        result = ParsedEpisodeInfo {
            release_title: release_title.to_string(),
            season_numbers: vec![0],
            air_date: Some(air_date.format("%Y-%m-%d").to_string()),
            ..Default::default()
        };

        let part = first_match.name("part");
        if part.success() {
            result.daily_part = Some(part.value().parse().map_err(|_| ParseError::Other)?);
        }
    }

    if last_index < release_title.chars().count() {
        result.release_tokens = Some(substring_from(release_title, last_index));
    } else {
        result.release_tokens = Some(release_title.to_string());
    }

    result.series_title_info = get_series_title_info(&series_name, first_match);
    result.series_title = series_name;

    Ok(Some(result))
}

/// Splits a path into (directory name, file name), accepting both `/` and
/// `\` as separators.
fn split_path(path: &str) -> (Option<String>, String) {
    let trimmed = path;
    let mut parts: Vec<&str> = trimmed.split(['/', '\\']).collect();
    let file = parts.pop().unwrap_or_default().to_string();
    let dir = parts
        .iter()
        .rev()
        .find(|p| !p.is_empty())
        .map(|p| p.to_string());
    (dir, file)
}

/// `Path.GetExtension`: the extension including the dot, or `""`.
fn extension(file_name: &str) -> &str {
    match file_name.rfind('.') {
        Some(i) => &file_name[i..],
        None => "",
    }
}

/// `Path.GetFileNameWithoutExtension`.
fn file_stem(file_name: &str) -> &str {
    match file_name.rfind('.') {
        Some(i) => &file_name[..i],
        None => file_name,
    }
}

/// Parses a file path, falling back to the parent folder name
/// (upstream `Parser.ParsePath`).
pub fn parse_path(path: &str) -> Option<ParsedEpisodeInfo> {
    let (directory, file_name) = split_path(path);
    let mut file_name = file_name;

    for (re, replacement) in PATH_PRE_SUBSTITUTION.iter() {
        file_name = re.replace_all(&file_name, replacement);
    }

    let mut result = parse_title(&file_name);

    // Parse using the folder and file separately, but combine if they both
    // parse correctly.
    let file_chars = to_chars(&file_name);
    if let (Some(episode_match), Some(dir)) = (
        SIMPLE_EPISODE_NUMBER.captures(&file_chars),
        directory.as_deref(),
    ) {
        let eligible = result
            .as_ref()
            .is_none_or(|r| r.is_mini_series || !r.absolute_episode_numbers.is_empty());
        if eligible {
            let dir_chars = to_chars(dir);
            if let Some(season_match) = SEASON_FOLDER.captures(&dir_chars) {
                let season = season_match.name("season");
                if season.success() {
                    let captures = episode_match.name("episode").captures();
                    let (Some(f), Some(l)) = (captures.first(), captures.last()) else {
                        return None;
                    };
                    let first = parse_number(&f.value).ok()?;
                    let last = parse_number(&l.value).ok()?;
                    let mut path_title = format!("S{}E{first:02}", season.value());

                    if first != last {
                        path_title.push_str(&format!("-E{last:02}"));
                    }

                    let remaining = episode_match.name("remaining");
                    if remaining.success() {
                        path_title.push(' ');
                        path_title.push_str(&remaining.value());
                    }

                    return parse_title(&path_title);
                }
            }
        }
    }

    let dir = directory.unwrap_or_default();

    if result.is_none() {
        if let Ok(number) = file_stem(&file_name).trim().parse::<i32>() {
            result = parse_title(&dir);
            result = match result {
                Some(mut r) if r.absolute_episode_numbers.contains(&number) => {
                    r.absolute_episode_numbers = vec![number];
                    Some(r)
                }
                Some(mut r) if r.episode_numbers.contains(&number) => {
                    r.episode_numbers = vec![number];
                    Some(r)
                }
                _ => None,
            };
        }
    }

    if result.is_none() {
        result = parse_title(&format!("{dir} {file_name}"));
    }

    if result.is_none() {
        result = parse_title(&format!("{dir}{}", extension(&file_name)));
    }

    result
}

/// Upstream `Parser.SimplifyTitle`: removes website prefixes/postfixes and
/// torrent suffixes.
pub fn simplify_title(title: &str) -> String {
    if !validate_before_parsing(title) {
        return title.to_string();
    }

    let title = unreverse(title);
    let simple = WEBSITE_PREFIX.replace_all(&title, "");
    let simple = WEBSITE_POSTFIX.replace_all(&simple, "");
    CLEAN_TORRENT_SUFFIX.replace_all(&simple, "")
}

/// Upstream `Parser.ParseSeasonFolder`: the season number of a season
/// folder name (`"Season 1"`, `"S01"`, or a full-season release name).
pub fn parse_season_folder(folder_name: &str) -> Option<i32> {
    let chars = to_chars(folder_name);
    if let Some(m) = SEASON_FOLDER.captures(&chars) {
        let season = m.name("season");
        if season.success() {
            return parse_number(&season.value()).ok();
        }
    }

    let info = parse_title(folder_name)?;
    if info.full_season && info.season_numbers.len() == 1 {
        return info.season_numbers.first().copied();
    }
    None
}

/// Upstream `Parser.ParseSeasonTitle`: treats a title without season or
/// episode numbers as a full season named after the season's own title
/// (common for anime season packs).
pub fn parse_season_title(title: &str) -> Option<ParsedEpisodeInfo> {
    let release_title = remove_file_extension(title);

    if ANIME_SPECIAL_MARKER.is_match(&release_title) {
        return None;
    }

    let series_title = ANIME_SEASON_RELEASE_METADATA.replace_all(&release_title, " ");
    let series_title = DUPLICATE_SPACES.replace_all(&series_title, " ");
    let series_title = series_title.trim().to_string();

    // If any brackets remain we were unable to extract the season title
    // correctly.
    if series_title.is_empty() || series_title.contains(['[', ']', '(', ')', '{', '}']) {
        return None;
    }

    Some(ParsedEpisodeInfo {
        release_title: release_title.clone(),
        series_title: series_title.clone(),
        series_title_info: SeriesTitleInfo {
            title: series_title.clone(),
            title_without_year: series_title,
            ..Default::default()
        },
        full_season: true,
        is_season_title: true,
        languages: crate::language::parse_languages(&release_title),
        quality: parse_quality(title),
        release_group: parse_release_group(&release_title),
        ..Default::default()
    })
}

/// Upstream `Parser.ParseSeriesName`: the parsed series title, or the
/// cleaned title when the release cannot be parsed.
pub fn parse_series_name(title: &str) -> String {
    match parse_title(title) {
        Some(result) => result.series_title,
        None => clean_series_title(title),
    }
}

/// Upstream `Parser.HasMultipleLanguages`.
pub fn has_multiple_languages(title: &str) -> bool {
    MULTI.is_match(title)
}

/// Upstream `Parser.NormalizeImdbId`: `"tt0123456"` form, or `None`.
pub fn normalize_imdb_id(imdb_id: &str) -> Option<String> {
    if !IMDB_ID.is_match(imdb_id) || imdb_id.chars().count() <= 2 {
        return None;
    }
    let digits = imdb_id.replace("tt", "");
    Some(format!("tt{digits:0>7}"))
}

/// Upstream `SceneChecker.IsSceneTitle`. Prefers false negatives over false
/// positives: it's better not to use a title that might be scene than to use
/// one that isn't.
pub fn is_scene_title(title: &str) -> bool {
    if !title.contains('.') || title.contains(' ') {
        return false;
    }

    match parse_title(title) {
        Some(parsed) => {
            parsed.release_group.is_some()
                && parsed.quality.quality != Quality::UNKNOWN
                && !parsed.series_title.trim().is_empty()
        }
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_static_patterns_compile() {
        assert_eq!(REPORT_TITLE.len(), 109);
        assert!(!common::PRE_SUBSTITUTION.is_empty());
        assert!(!REJECT_HASHED_RELEASES.is_empty());
        let _ = (
            &*SIMPLE_TITLE,
            &*SIX_DIGIT_AIR_DATE,
            &*YEAR_IN_TITLE,
            &*TITLE_COMPONENTS,
            &*SEASON_FOLDER,
            &*SIMPLE_EPISODE_NUMBER,
            &*MULTI,
        );
    }

    #[test]
    fn parses_simple_title() {
        let r = parse_title("Series.Title.S01E05.720p.HDTV.x264-LOL").expect("parse");
        assert_eq!(r.series_title, "Series Title");
        assert_eq!(r.season_numbers, vec![1]);
        assert_eq!(r.episode_numbers, vec![5]);
        assert_eq!(r.release_group.as_deref(), Some("LOL"));
    }
}
