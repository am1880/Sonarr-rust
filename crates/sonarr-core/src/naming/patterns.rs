//! Episode-numbering pattern detection: upstream `EpisodeRegex`,
//! `SeasonRegex`, `AbsoluteEpisodeRegex`, `SeasonEpisodePatternRegex`,
//! `AbsoluteEpisodePatternRegex`, `AirDateRegex`, `SeriesTitleRegex` and the
//! `EpisodeFormat` / `AbsoluteEpisodeFormat` records.

use std::sync::LazyLock;

use regex::Regex;

// Static patterns below are verified by the naming tests.

/// Upstream `EpisodeRegex`.
pub static EPISODE_REGEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)(?P<episode>\{episode(?::0+)?\})").expect("valid regex"));

/// Upstream `SeasonRegex`.
pub static SEASON_REGEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)(?P<season>\{season(?::0+)?\})").expect("valid regex"));

/// Upstream `AbsoluteEpisodeRegex`.
pub static ABSOLUTE_EPISODE_REGEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)(?P<absolute>\{absolute(?::0+)?\})").expect("valid regex"));

/// Upstream `AirDateRegex`.
pub static AIR_DATE_REGEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\{Air(\s|\W|_)Date\}").expect("valid regex"));

/// Upstream `SeriesTitleRegex`.
pub static SERIES_TITLE_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)(?P<token>\{(?:Series)(?P<separator>[- ._])(Clean)?Title(The)?(Without)?(Year)?(?::(?P<customFormat>[0-9-]+))?\})",
    )
    .expect("valid regex")
});

/// The core of upstream `SeasonEpisodePatternRegex` (without its
/// separator lookarounds, which [`season_episode_formats`] applies).
static SEASON_EPISODE_CORE_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)(?P<seasonEpisode>s?\{season(?::0+)?\}(?P<episodeSeparator>[- ._]?[ex])(?P<episode>\{episode(?::0+)?\}))",
    )
    .expect("valid regex")
});

/// Upstream `EpisodeFormat`: one season/episode pattern found in a naming
/// format, e.g. `S{season:00}E{episode:00}`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EpisodeFormat {
    /// Separator around the pattern (`" - "`), used by the duplicate style.
    pub separator: String,
    /// The episode part, e.g. `{episode:00}`.
    pub episode_pattern: String,
    /// The text between season and episode, e.g. `E` or `x`.
    pub episode_separator: String,
    /// The whole pattern, e.g. `S{season:00}E{episode:00}`.
    pub season_episode_pattern: String,
}

/// Upstream `AbsoluteEpisodeFormat`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AbsoluteEpisodeFormat {
    /// Separator around the pattern; `"-"` when there is none.
    pub separator: String,
    /// The absolute pattern, e.g. `{absolute:000}`.
    pub absolute_episode_pattern: String,
}

fn is_separator(c: char) -> bool {
    matches!(c, '-' | ' ' | '.' | '_')
}

/// A match of `(?<sep>(?<=})[- ._]+?)?<core>(?<sep>[- ._]+?(?={))?`
/// evaluated with .NET semantics; `separator` is the last captured one.
struct SeparatedMatch<'p> {
    core: regex::Captures<'p>,
    separator: String,
}

fn separated_matches<'p>(pattern: &'p str, core: &Regex) -> Vec<SeparatedMatch<'p>> {
    let mut results = Vec::new();
    let mut pos = 0usize;

    while pos <= pattern.len() {
        let Some(caps) = core.captures_at(pattern, pos) else {
            break;
        };
        let Some(whole) = caps.get(0) else {
            break;
        };

        // Leading separator: the run of separator characters right before
        // the core, which must directly follow a `}`.
        let before = &pattern[pos..whole.start()];
        let run_len: usize = before
            .chars()
            .rev()
            .take_while(|c| is_separator(*c))
            .map(char::len_utf8)
            .sum();
        let run_start = whole.start() - run_len;
        let leading = (run_len > 0 && pattern[..run_start].ends_with('}'))
            .then(|| pattern[run_start..whole.start()].to_string());

        // Trailing separator: the run of separator characters right after
        // the core, which must be directly followed by a `{`.
        let after = &pattern[whole.end()..];
        let trail_len: usize = after
            .chars()
            .take_while(|c| is_separator(*c))
            .map(char::len_utf8)
            .sum();
        let trailing = (trail_len > 0 && after[trail_len..].starts_with('{'))
            .then(|| after[..trail_len].to_string());

        let end = whole.end() + trailing.as_ref().map_or(0, String::len);
        let separator = trailing.or(leading).unwrap_or_default();

        results.push(SeparatedMatch {
            core: caps,
            separator,
        });

        pos = if end > whole.start() { end } else { end + 1 };
    }

    results
}

/// Upstream `GetEpisodeFormat`: the season/episode patterns in a format.
pub fn season_episode_formats(pattern: &str) -> Vec<EpisodeFormat> {
    separated_matches(pattern, &SEASON_EPISODE_CORE_REGEX)
        .into_iter()
        .map(|m| {
            let group = |n: &str| m.core.name(n).map_or("", |g| g.as_str()).to_string();
            EpisodeFormat {
                separator: m.separator.clone(),
                episode_pattern: group("episode"),
                episode_separator: group("episodeSeparator"),
                season_episode_pattern: group("seasonEpisode"),
            }
        })
        .collect()
}

/// Upstream `GetAbsoluteFormat`: the absolute-number patterns in a format.
pub fn absolute_episode_formats(pattern: &str) -> Vec<AbsoluteEpisodeFormat> {
    separated_matches(pattern, &ABSOLUTE_EPISODE_REGEX)
        .into_iter()
        .map(|m| AbsoluteEpisodeFormat {
            separator: if m.separator.trim().is_empty() {
                "-".to_string()
            } else {
                m.separator.clone()
            },
            absolute_episode_pattern: m
                .core
                .name("absolute")
                .map_or("", |g| g.as_str())
                .to_string(),
        })
        .collect()
}

/// `SeasonEpisodePatternRegex.IsMatch`.
pub fn has_season_episode_pattern(pattern: &str) -> bool {
    SEASON_EPISODE_CORE_REGEX.is_match(pattern)
}

/// `AbsoluteEpisodePatternRegex.IsMatch`.
pub fn has_absolute_episode_pattern(pattern: &str) -> bool {
    ABSOLUTE_EPISODE_REGEX.is_match(pattern)
}

/// Upstream `GetPatternHasEpisodeIdentifier`.
pub fn has_episode_identifier(pattern: &str) -> bool {
    has_season_episode_pattern(pattern)
        || has_absolute_episode_pattern(pattern)
        || AIR_DATE_REGEX.is_match(pattern)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn season_episode_separators() {
        let f =
            season_episode_formats("{Series Title} - S{season:00}E{episode:00} - {Episode Title}");
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].separator, " - ");
        assert_eq!(f[0].season_episode_pattern, "S{season:00}E{episode:00}");
        assert_eq!(f[0].episode_separator, "E");
        assert_eq!(f[0].episode_pattern, "{episode:00}");

        let f = season_episode_formats("{Series Title} - {season}x{episode:00} - [{absolute}]");
        assert_eq!(f[0].separator, " - ");

        let f = season_episode_formats("Title - S{season}E{episode}");
        assert_eq!(f[0].separator, "");
    }

    #[test]
    fn absolute_separators() {
        let f = absolute_episode_formats("{Series Title} - {absolute:000} - {Episode Title}");
        assert_eq!(f[0].separator, " - ");
        let f = absolute_episode_formats("{Series Title} - [{absolute:000}] - {Episode Title}");
        assert_eq!(f[0].separator, "-");
    }
}
