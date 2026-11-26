//! Ported from upstream `src/NzbDrone.Core.Test/ParserTests` (NormalizeEpisodeTitleFixture, NormalizeSeriesTitleFixture).
//! Case tables are converted mechanically from the NUnit `[TestCase]`s.

#[macro_use]
mod title_support;

#[allow(unused_imports)]
use chrono::{Duration, Local};
#[allow(unused_imports)]
use sonarr_parser::title::*;
#[allow(unused_imports)]
use title_support::*;

/// Upstream `NormalizeSeriesTitleFixture.should_normalize_series_title`.
const SHOULD_NORMALIZE_SERIES_TITLE: &[(&str, &str)] = &[
    ("Series", "series"),
    ("Series (2009)", "series2009"),
    ("Series.2010", "series2010"),
    ("Series_and_Title_Sonarr", "seriestitlesonarr"),
];

#[test]
fn should_normalize_series_title() {
    run(
        "NormalizeSeriesTitleFixture.should_normalize_series_title",
        SHOULD_NORMALIZE_SERIES_TITLE,
        |(t, expected)| {
            check!(clean_series_title(t), *expected);
            Ok(())
        },
    );
}

/// Upstream `NormalizeSeriesTitleFixture.should_remove_special_characters_and_casing`.
const SHOULD_REMOVE_SPECIAL_CHARACTERS_AND_CASING: &[(&str, &str)] = &[
    ("CaPitAl", "capital"),
    ("peri.od", "period"),
    ("this.^&%^**$%@#$!That", "thisthat"),
    ("test/test", "testtest"),
    ("90210", "90210"),
    ("24", "24"),
    ("Test: Something à Deux", "testsomethingdeux"),
    ("Parler à", "parlera"),
    ("Ríkið", "rikid"),
];

#[test]
fn should_remove_special_characters_and_casing() {
    run(
        "NormalizeSeriesTitleFixture.should_remove_special_characters_and_casing",
        SHOULD_REMOVE_SPECIAL_CHARACTERS_AND_CASING,
        |(t, expected)| {
            check!(clean_series_title(t), *expected);
            Ok(())
        },
    );
}

/// Upstream `NormalizeSeriesTitleFixture.should_remove_common_words_from_middle_of_title`.
const SHOULD_REMOVE_COMMON_WORDS_FROM_MIDDLE_OF_TITLE: &[&str] = &["the", "and", "or", "an", "of"];

#[test]
fn should_remove_common_words_from_middle_of_title() {
    run(
        "NormalizeSeriesTitleFixture.should_remove_common_words_from_middle_of_title",
        SHOULD_REMOVE_COMMON_WORDS_FROM_MIDDLE_OF_TITLE,
        |word| {
            check!(
                clean_series_title(&format!("word.{word}.word")),
                "wordword".to_string()
            );
            check!(
                clean_series_title(&format!("word {word} word")),
                "wordword".to_string()
            );
            check!(
                clean_series_title(&format!("word-{word}-word")),
                "wordword".to_string()
            );
            Ok(())
        },
    );
}

/// Upstream `NormalizeSeriesTitleFixture.should_not_remove_common_words_from_end_of_title`.
const SHOULD_NOT_REMOVE_COMMON_WORDS_FROM_END_OF_TITLE: &[&str] = &["the", "and", "or", "an", "of"];

#[test]
fn should_not_remove_common_words_from_end_of_title() {
    run(
        "NormalizeSeriesTitleFixture.should_not_remove_common_words_from_end_of_title",
        SHOULD_NOT_REMOVE_COMMON_WORDS_FROM_END_OF_TITLE,
        |word| {
            check!(
                clean_series_title(&format!("word.word.{word}")),
                format!("wordword{}", word.to_lowercase())
            );
            check!(
                clean_series_title(&format!("word-word-{word}")),
                format!("wordword{}", word.to_lowercase())
            );
            check!(
                clean_series_title(&format!("word-word {word}")),
                format!("wordword{}", word.to_lowercase())
            );
            Ok(())
        },
    );
}

/// Upstream `NormalizeSeriesTitleFixture.should_not_remove_common_words_in_the_middle_of_word`.
const SHOULD_NOT_REMOVE_COMMON_WORDS_IN_THE_MIDDLE_OF_WORD: &[&str] =
    &["the", "and", "or", "a", "an", "of"];

#[test]
fn should_not_remove_common_words_in_the_middle_of_word() {
    run(
        "NormalizeSeriesTitleFixture.should_not_remove_common_words_in_the_middle_of_word",
        SHOULD_NOT_REMOVE_COMMON_WORDS_IN_THE_MIDDLE_OF_WORD,
        |word| {
            check!(
                clean_series_title(&format!("word.{word}word")),
                format!("word{}word", word.to_lowercase())
            );
            check!(
                clean_series_title(&format!("word {word}word")),
                format!("word{}word", word.to_lowercase())
            );
            check!(
                clean_series_title(&format!("word-{word}word")),
                format!("word{}word", word.to_lowercase())
            );
            check!(
                clean_series_title(&format!("word{word}.word")),
                format!("word{}word", word.to_lowercase())
            );
            check!(
                clean_series_title(&format!("word{word}-word")),
                format!("word{}word", word.to_lowercase())
            );
            check!(
                clean_series_title(&format!("word{word}-word")),
                format!("word{}word", word.to_lowercase())
            );
            Ok(())
        },
    );
}

/// Upstream `NormalizeSeriesTitleFixture.should_not_clean_word_from_beginning_of_string`.
const SHOULD_NOT_CLEAN_WORD_FROM_BEGINNING_OF_STRING: &[&str] =
    &["the", "and", "or", "a", "an", "of"];

#[test]
fn should_not_clean_word_from_beginning_of_string() {
    run(
        "NormalizeSeriesTitleFixture.should_not_clean_word_from_beginning_of_string",
        SHOULD_NOT_CLEAN_WORD_FROM_BEGINNING_OF_STRING,
        |word| {
            check!(
                clean_series_title(&format!("{word}.word.word")),
                format!("{word}wordword")
            );
            check!(
                clean_series_title(&format!("{word}-word-word")),
                format!("{word}wordword")
            );
            check!(
                clean_series_title(&format!("{word} word word")),
                format!("{word}wordword")
            );
            Ok(())
        },
    );
}

/// Upstream `NormalizeSeriesTitleFixture.should_not_remove_from_the_beginning_of_the_title`.
const SHOULD_NOT_REMOVE_FROM_THE_BEGINNING_OF_THE_TITLE: &[(&str, &str)] = &[
    ("The Series", "theseries"),
    (
        "The Series Show With Sonarr Dev",
        "theseriesshowwithsonarrdev",
    ),
    ("The.Series.Show", "theseriesshow"),
];

#[test]
fn should_not_remove_from_the_beginning_of_the_title() {
    run(
        "NormalizeSeriesTitleFixture.should_not_remove_from_the_beginning_of_the_title",
        SHOULD_NOT_REMOVE_FROM_THE_BEGINNING_OF_THE_TITLE,
        |(t, expected)| {
            check!(clean_series_title(t), *expected);
            Ok(())
        },
    );
}

/// Upstream `NormalizeSeriesTitleFixture.should_replace_percent_sign_with_percent_following_numbers`.
const SHOULD_REPLACE_PERCENT_SIGN_WITH_PERCENT_FOLLOWING_NUMBERS: &[(&str, &str)] = &[
    ("3%", "3percent"),
    (
        "Series Top & 100% Coding Developers",
        "seriestop100percentcodingdevelopers",
    ),
    (
        "Series Title What's Your F@%king Deal?!",
        "seriestitlewhatsyourfkingdeal",
    ),
];

#[test]
fn should_replace_percent_sign_with_percent_following_numbers() {
    run(
        "NormalizeSeriesTitleFixture.should_replace_percent_sign_with_percent_following_numbers",
        SHOULD_REPLACE_PERCENT_SIGN_WITH_PERCENT_FOLLOWING_NUMBERS,
        |(t, expected)| {
            check!(clean_series_title(t), *expected);
            Ok(())
        },
    );
}

/// Upstream `NormalizeEpisodeTitleFixture.should_normalize_episode_title`.
const SHOULD_NORMALIZE_EPISODE_TITLE: &[(&str, &str)] = &[
    ("Episode Title", "episode title"),
    ("A.B,C;", "a b c"),
    ("Episode  Title", "episode title"),
    ("French Title (1)", "french title"),
    (
        "Series.Title.S01.Special.Episode.Title.720p.HDTV.x264-Sonarr",
        "episode title",
    ),
    (
        "Series.Title.S01E00.Episode.Title.720p.HDTV.x264-Sonarr",
        "episode title",
    ),
];

#[test]
fn should_normalize_episode_title() {
    run(
        "NormalizeEpisodeTitleFixture.should_normalize_episode_title",
        SHOULD_NORMALIZE_EPISODE_TITLE,
        |(t, expected)| {
            check!(normalize_episode_title(t), *expected);
            Ok(())
        },
    );
}
