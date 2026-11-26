//! Title normalisation helpers: `CleanSeriesTitle`, `NormalizeEpisodeTitle`,
//! `NormalizeTitle` and diacritic removal.

use std::sync::LazyLock;

use super::dotnet_regex::{compile, Regex};

static PERCENT: LazyLock<Regex> = LazyLock::new(|| compile(r"(?<=\b\d+)%", false));

static NORMALIZE: LazyLock<Regex> = LazyLock::new(|| {
    compile(
        r"((?:\b|_)(?<!^)([aà](?!$)|an|the|and|or|of)(?!$)(?:\b|_))|\W|_",
        true,
    )
});

static SPECIAL_EPISODE_TITLE: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    vec![
        compile(
            r"\.S\d+E00\.(?<episodetitle>.+?)(?:\.(?:720p|1080p|2160p|HDTV|WEB|WEBRip|WEB-DL)\.|$)",
            true,
        ),
        compile(
            r"\.S\d+\.Special\.(?<episodetitle>.+?)(?:\.(?:720p|1080p|2160p|HDTV|WEB|WEBRip|WEB-DL)\.|$)",
            true,
        ),
    ]
});

static PART: LazyLock<Regex> = LazyLock::new(|| compile(r"\(\d+\)$", false));
static PUNCTUATION: LazyLock<Regex> = LazyLock::new(|| compile(r"[^\w\s]", false));
static ARTICLE_WORD: LazyLock<Regex> = LazyLock::new(|| compile(r"^(a|an|the)\s", true));
pub(super) static DUPLICATE_SPACES: LazyLock<Regex> = LazyLock::new(|| compile(r"\s{2,}", false));

/// Normalises a series title for matching (upstream `Parser.CleanSeriesTitle`,
/// e.g. `"The Office (US)"` -> `"theofficeus"`).
pub fn clean_series_title(title: &str) -> String {
    if title.trim().is_empty() {
        return title.to_string();
    }

    // If the title only contains numbers return it as is.
    if title.trim().parse::<i64>().is_ok() {
        return title.to_string();
    }

    // Replace `%` with `percent` to deal with the 3% case.
    let title = PERCENT.replace_all(title, "percent");
    remove_diacritics(&NORMALIZE.replace_all(&title, "").to_lowercase())
}

/// Normalises an episode title for comparison (upstream
/// `Parser.NormalizeEpisodeTitle`).
pub fn normalize_episode_title(title: &str) -> String {
    let chars: Vec<char> = title.chars().collect();
    let special = SPECIAL_EPISODE_TITLE
        .iter()
        .find_map(|re| re.captures(&chars).map(|m| m.name("episodetitle").value()));
    let title = special.unwrap_or_else(|| title.to_string());

    let title = PART.replace_all(&title, "");
    let title = PUNCTUATION.replace_all(&title, " ");
    let title = DUPLICATE_SPACES.replace_all(&title, " ");
    title.trim().to_lowercase()
}

/// Upstream `Parser.NormalizeTitle`: strips punctuation and a leading
/// article.
pub fn normalize_title(title: &str) -> String {
    let title = PUNCTUATION.replace_all(title, "");
    let title = ARTICLE_WORD.replace_all(&title, "");
    let title = DUPLICATE_SPACES.replace_all(&title, " ");
    title.trim().to_lowercase()
}

/// Replaces accented Latin letters with their base letters (upstream
/// `StringExtensions.RemoveDiacritics`, from Diacritical.Net).
pub fn remove_diacritics(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match diacritic_base(c) {
            Some(base) => out.push_str(base),
            None => out.push(c),
        }
    }
    out
}

fn diacritic_base(c: char) -> Option<&'static str> {
    Some(match c {
        'À' | 'Á' | 'Â' | 'Ã' | 'Ä' | 'Å' | 'Ā' | 'Ă' | 'Ą' | 'Ǎ' | 'Ǻ' | 'Ạ' | 'Ả' | 'Ấ' | 'Ầ'
        | 'Ẩ' | 'Ẫ' | 'Ậ' | 'Ắ' | 'Ằ' | 'Ẳ' | 'Ẵ' | 'Ặ' => "A",
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' | 'ǎ' | 'ǻ' | 'ạ' | 'ả' | 'ấ' | 'ầ'
        | 'ẩ' | 'ẫ' | 'ậ' | 'ắ' | 'ằ' | 'ẳ' | 'ẵ' | 'ặ' => "a",
        'Æ' | 'Ǽ' => "AE",
        'æ' | 'ǽ' => "ae",
        'Ç' | 'Ć' | 'Ĉ' | 'Ċ' | 'Č' => "C",
        'ç' | 'ć' | 'ĉ' | 'ċ' | 'č' => "c",
        'Ð' | 'Ď' | 'Đ' => "D",
        'ð' | 'ď' | 'đ' => "d",
        'È' | 'É' | 'Ê' | 'Ë' | 'Ē' | 'Ĕ' | 'Ė' | 'Ę' | 'Ě' | 'Ẹ' | 'Ẻ' | 'Ẽ' | 'Ế' | 'Ề' | 'Ể'
        | 'Ễ' | 'Ệ' => "E",
        'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ĕ' | 'ė' | 'ę' | 'ě' | 'ẹ' | 'ẻ' | 'ẽ' | 'ế' | 'ề' | 'ể'
        | 'ễ' | 'ệ' => "e",
        'Ĝ' | 'Ğ' | 'Ġ' | 'Ģ' => "G",
        'ĝ' | 'ğ' | 'ġ' | 'ģ' => "g",
        'Ĥ' | 'Ħ' => "H",
        'ĥ' | 'ħ' => "h",
        'Ì' | 'Í' | 'Î' | 'Ï' | 'Ĩ' | 'Ī' | 'Ĭ' | 'Į' | 'İ' | 'Ǐ' | 'Ỉ' | 'Ị' => "I",
        'ì' | 'í' | 'î' | 'ï' | 'ĩ' | 'ī' | 'ĭ' | 'į' | 'ı' | 'ǐ' | 'ỉ' | 'ị' => "i",
        'Ĵ' => "J",
        'ĵ' => "j",
        'Ķ' => "K",
        'ķ' | 'ĸ' => "k",
        'Ĺ' | 'Ļ' | 'Ľ' | 'Ŀ' | 'Ł' => "L",
        'ĺ' | 'ļ' | 'ľ' | 'ŀ' | 'ł' => "l",
        'Ñ' | 'Ń' | 'Ņ' | 'Ň' | 'Ŋ' => "N",
        'ñ' | 'ń' | 'ņ' | 'ň' | 'ŉ' | 'ŋ' => "n",
        'Ò' | 'Ó' | 'Ô' | 'Õ' | 'Ö' | 'Ø' | 'Ō' | 'Ŏ' | 'Ő' | 'Ơ' | 'Ǒ' | 'Ǿ' | 'Ọ' | 'Ỏ' | 'Ố'
        | 'Ồ' | 'Ổ' | 'Ỗ' | 'Ộ' | 'Ớ' | 'Ờ' | 'Ở' | 'Ỡ' | 'Ợ' => "O",
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' | 'ŏ' | 'ő' | 'ơ' | 'ǒ' | 'ǿ' | 'ọ' | 'ỏ' | 'ố'
        | 'ồ' | 'ổ' | 'ỗ' | 'ộ' | 'ớ' | 'ờ' | 'ở' | 'ỡ' | 'ợ' => "o",
        'Œ' => "OE",
        'œ' => "oe",
        'Ŕ' | 'Ŗ' | 'Ř' => "R",
        'ŕ' | 'ŗ' | 'ř' => "r",
        'Ś' | 'Ŝ' | 'Ş' | 'Š' | 'Ș' => "S",
        'ś' | 'ŝ' | 'ş' | 'š' | 'ș' | 'ſ' => "s",
        'ß' => "ss",
        'Ţ' | 'Ť' | 'Ŧ' | 'Ț' => "T",
        'ţ' | 'ť' | 'ŧ' | 'ț' => "t",
        'Þ' => "TH",
        'þ' => "th",
        'Ù' | 'Ú' | 'Û' | 'Ü' | 'Ũ' | 'Ū' | 'Ŭ' | 'Ů' | 'Ű' | 'Ų' | 'Ư' | 'Ǔ' | 'Ǖ' | 'Ǘ' | 'Ǚ'
        | 'Ǜ' | 'Ụ' | 'Ủ' | 'Ứ' | 'Ừ' | 'Ử' | 'Ữ' | 'Ự' => "U",
        'ù' | 'ú' | 'û' | 'ü' | 'ũ' | 'ū' | 'ŭ' | 'ů' | 'ű' | 'ų' | 'ư' | 'ǔ' | 'ǖ' | 'ǘ' | 'ǚ'
        | 'ǜ' | 'ụ' | 'ủ' | 'ứ' | 'ừ' | 'ử' | 'ữ' | 'ự' => "u",
        'Ŵ' => "W",
        'ŵ' => "w",
        'Ý' | 'Ÿ' | 'Ŷ' | 'Ỳ' | 'Ỵ' | 'Ỷ' | 'Ỹ' => "Y",
        'ý' | 'ÿ' | 'ŷ' | 'ỳ' | 'ỵ' | 'ỷ' | 'ỹ' => "y",
        'Ź' | 'Ż' | 'Ž' => "Z",
        'ź' | 'ż' | 'ž' => "z",
        _ => return None,
    })
}
