//! Release group extraction (upstream `ReleaseGroupParser.cs`).

use std::sync::LazyLock;

use super::common::{apply_first_pre_substitution, CLEAN_TORRENT_SUFFIX, WEBSITE_PREFIX};
use super::dotnet_regex::{compile, Regex};
use super::remove_file_extension;

static RELEASE_GROUP: LazyLock<Regex> = LazyLock::new(|| {
    compile(
        r"-(?<releasegroup>[A-Za-zÀ-ÖØ-öø-ÿ0-9]+(?<part2>-[A-Za-zÀ-ÖØ-öø-ÿ0-9]+)?(?!.+?(?:HDTV|SDTV|480p|576p|720p|1080p|2160p)))(?<!(?:HDTV|SDTV|WEB-DL|Blu-Ray|480p|576p|720p|1080p|2160p|DTS-HD|DTS-X|DTS-MA|DTS-ES|-ES|-EN|-CAT|-GER|-FRA|-FRE|-ITA|\d{1,2}-bit|[ ._]\d{4}-\d{2}|-\d{2})(?:\k<part2>)?)(?:\b|[-._ ]|$)|[-._ ]\[(?<releasegroup>[A-Za-zÀ-ÖØ-öø-ÿ0-9]+)\]$",
        true,
    )
});

static INVALID_RELEASE_GROUP: LazyLock<Regex> =
    LazyLock::new(|| compile(r"^([se]\d+|[0-9a-f]{8})$", true));

static ANIME_RELEASE_GROUP: LazyLock<Regex> = LazyLock::new(|| {
    compile(
        r"^(?:\[(?<subgroup>(?!\s).+?(?<!\s))\](?:_|-|\s|\.)?)",
        true,
    )
});

// Handle exception release groups that don't follow -RlsGrp; manual list.
// Name only... be very careful with this last; high chance of false positives.
static EXCEPTION_RELEASE_GROUP_EXACT: LazyLock<Regex> = LazyLock::new(|| {
    compile(
        r"(?:(?<releasegroup>Fight-BB|VARYG|E\.N\.D|KRaLiMaRKo|BluDragon|DarQ|KCRT|BEN[_. ]THE[_. ]MEN|TAoE|QxR|Vialle)\b)",
        true,
    )
});

// Groups whose releases end with RlsGroup) or RlsGroup]
static EXCEPTION_RELEASE_GROUP: LazyLock<Regex> = LazyLock::new(|| {
    compile(
        r"(?<=[._ \[])(?<releasegroup>(Joy|ImE|UTR|t3nzin|Anime Time|Project Angel|Hakata Ramen|HONE|Vyndros|SEV|Garshasp|Kappa|Natty|RCVR|SAMPA|YOGI|r00t|EDGE2020|Celdra)(?=\]|\)))",
        true,
    )
});

static CLEAN_RELEASE_GROUP: LazyLock<Regex> = LazyLock::new(|| {
    compile(
        r"^(.*?[-._ ](S\d+E\d+)[-._ ])|(-(RP|1|NZBGeek|\[N-Z-B\]|Obfuscated|Scrambled|sample|Pre|postbot|xpost|Rakuv[a-z0-9]*|WhiteRev|BUYMORE|AsRequested|AlternativeToRequested|GEROV|Z0iDS3N|Chamele0n|4P|4Planet|AlteZachen|RePACKPOST))+$",
        true,
    )
});

/// Extracts the release group from a title (upstream
/// `ReleaseGroupParser.ParseReleaseGroup`).
pub fn parse_release_group(title: &str) -> Option<String> {
    let title = remove_file_extension(title.trim());
    let title = apply_first_pre_substitution(&title);
    let title = WEBSITE_PREFIX.replace_all(&title, "");
    let title = CLEAN_TORRENT_SUFFIX.replace_all(&title, "");

    let chars: Vec<char> = title.chars().collect();
    if let Some(m) = ANIME_RELEASE_GROUP.captures(&chars) {
        return Some(m.name("subgroup").value());
    }

    let title = CLEAN_RELEASE_GROUP.replace_all(&title, "");
    let chars: Vec<char> = title.chars().collect();

    if let Some(m) = EXCEPTION_RELEASE_GROUP.captures_all(&chars).last() {
        return Some(m.name("releasegroup").value());
    }

    if let Some(m) = EXCEPTION_RELEASE_GROUP_EXACT.captures_all(&chars).last() {
        return Some(m.name("releasegroup").value());
    }

    let matches = RELEASE_GROUP.captures_all(&chars);
    let m = matches.last()?;
    let group = m.name("releasegroup").value();

    if group.trim().parse::<i32>().is_ok() {
        return None;
    }

    if INVALID_RELEASE_GROUP.is_match(&group) {
        return None;
    }

    Some(group)
}
