//! Ported from upstream `src/NzbDrone.Core.Test/ParserTests` (CrapParserFixture).
//! Case tables are converted mechanically from the NUnit `[TestCase]`s.

#[macro_use]
mod title_support;

#[allow(unused_imports)]
use chrono::{Duration, Local};
#[allow(unused_imports)]
use sonarr_parser::title::*;
#[allow(unused_imports)]
use title_support::*;

/// Upstream `CrapParserFixture.should_not_parse_crap`.
const SHOULD_NOT_PARSE_CRAP: &[&str] = &[
    "76El6LcgLzqb426WoVFg1vVVVGx4uCYopQkfjmLe",
    "Vrq6e1Aba3U amCjuEgV5R2QvdsLEGYF3YQAQkw8",
    "TDAsqTea7k4o6iofVx3MQGuDK116FSjPobMuh8oB",
    "yp4nFodAAzoeoRc467HRh1mzuT17qeekmuJ3zFnL",
    "oxXo8S2272KE1 lfppvxo3iwEJBrBmhlQVK1gqGc",
    "dPBAtu681Ycy3A4NpJDH6kNVQooLxqtnsW1Umfiv",
    r#"password - "bdc435cb-93c4-4902-97ea-ca00568c3887.337" yEnc"#,
    "185d86a343e39f3341e35c4dad3f9959",
    "ba27283b17c00d01193eacc02a8ba98eeb523a76",
    "45a55debe3856da318cc35882ad07e43cd32fd15",
    "86420f8ee425340d8894bf3bc636b66404b95f18",
    "ce39afb7da6cf7c04eba3090f0a309f609883862",
    "THIS SHOULD NEVER PARSE",
    "Vh1FvU3bJXw6zs8EEUX4bMo5vbbMdHghxHirc.mkv",
    "0e895c37245186812cb08aab1529cf8ee389dd05.mkv",
    "08bbc153931ce3ca5fcafe1b92d3297285feb061.mkv",
    "185d86a343e39f3341e35c4dad3ff159",
    "ah63jka93jf0jh26ahjas961.mkv",
    "qrdSD3rYzWb7cPdVIGSn4E7",
    "QZC4HDl7ncmzyUj9amucWe1ddKU1oFMZDd8r0dEDUsTd",
    "abc.xyz.af6021c37f7852",
    "e096aeb3c2c0483a96f5b32fc6d10ff5",
    "_unpack e096aeb3c2c0483a96f5b32fc6d10ff5.mkv",
];

#[test]
fn should_not_parse_crap() {
    run(
        "CrapParserFixture.should_not_parse_crap",
        SHOULD_NOT_PARSE_CRAP,
        |t| {
            check_none(t)?;
            Ok(())
        },
    );
}

/// Upstream `CrapParserFixture.should_not_parse_file_name_without_proper_spacing`.
const SHOULD_NOT_PARSE_FILE_NAME_WITHOUT_PROPER_SPACING: &[&str] = &["theseriestitle1618finale"];

#[test]
fn should_not_parse_file_name_without_proper_spacing() {
    run(
        "CrapParserFixture.should_not_parse_file_name_without_proper_spacing",
        SHOULD_NOT_PARSE_FILE_NAME_WITHOUT_PROPER_SPACING,
        |t| {
            check_none(t)?;
            Ok(())
        },
    );
}

/// Upstream `CrapParserFixture.should_not_parse_invalid_release_name`.
const SHOULD_NOT_PARSE_INVALID_RELEASE_NAME: &[&str] =
    &["Series Title (2018) Complete 360p HDTV AAC H.264-NEXT"];

#[test]
fn should_not_parse_invalid_release_name() {
    run(
        "CrapParserFixture.should_not_parse_invalid_release_name",
        SHOULD_NOT_PARSE_INVALID_RELEASE_NAME,
        |t| {
            check_none(t)?;
            Ok(())
        },
    );
}

/// Upstream `CrapParserFixture.should_not_parse_special_with_part_number`.
const SHOULD_NOT_PARSE_SPECIAL_WITH_PART_NUMBER: &[&str] =
    &["Specials/Series - Episode Title (part 1)"];

#[test]
fn should_not_parse_special_with_part_number() {
    run(
        "CrapParserFixture.should_not_parse_special_with_part_number",
        SHOULD_NOT_PARSE_SPECIAL_WITH_PART_NUMBER,
        |t| {
            check_none(t)?;
            Ok(())
        },
    );
}

/// Upstream `CrapParserFixture.should_parse_unknown_formats_without_error`.
const SHOULD_PARSE_UNKNOWN_FORMATS_WITHOUT_ERROR: &[&str] =
    &["علم نف) أ.دعادل الأبيض ٢٠٢٤ ٣ ٣", "ror-240618_1007-1022-"];

#[test]
fn should_parse_unknown_formats_without_error() {
    run(
        "CrapParserFixture.should_parse_unknown_formats_without_error",
        SHOULD_PARSE_UNKNOWN_FORMATS_WITHOUT_ERROR,
        |t| {
            parse(t)?;
            Ok(())
        },
    );
}

/// Upstream `CrapParserFixture.should_not_parse_random`.
const SHOULD_NOT_PARSE_RANDOM: &[usize] = &[32, 40];

#[test]
fn should_not_parse_random() {
    run(
        "CrapParserFixture.should_not_parse_random",
        SHOULD_NOT_PARSE_RANDOM,
        |length| {
            let charset: Vec<char> =
                "0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ"
                    .chars()
                    .collect();
            let mut rng = Lcg(0x5eed_1234 ^ *length as u64);
            for _ in 0..500 {
                let hash: String = (0..*length)
                    .map(|_| charset[rng.next() % charset.len()])
                    .collect();
                check_none(&hash)?;
            }
            Ok(())
        },
    );
}
