//! Ports of upstream `OrganizerTests/FileNameBuilderTests/` series-title
//! fixtures: `TitleTheFixture`, `CleanTitleFixture`, `CleanTitleTheFixture`,
//! `TitleYearFixture`, `CleanTitleYearFixture`, `TitleWithoutYearFixture`,
//! `CleanTitleWithoutYearFixture`, `TitleTheYearFixture`,
//! `CleanTitleTheYearFixture`, `TitleTheWithoutYearFixture`,
//! `CleanTitleTheWithoutYearFixture`, `SeriesTitleFirstCharacterFixture`,
//! `SeriesYearFixture`, `TruncatedSeriesTitleFixture`, `IdFixture` and
//! `ReplaceCharacterFixure`.

mod naming_common;

use naming_common::*;
use pretty_assertions::assert_eq;
use sonarr_core::models::{NamingConfig, Series};
use sonarr_core::naming::FileNameBuilder;

/// Builds `format` for a series titled `title` (NBuilder defaults otherwise).
fn file_name(format: &str, title: &str, year: Option<i32>) -> String {
    let mut series = nb_series(title);
    if let Some(year) = year {
        series.year = year;
    }
    let mut config = renaming_config();
    config.standard_episode_format = format.into();
    build(
        &config,
        &[nb_episode("City Sushi", 15, 6, Some(100))],
        &series,
        &hdtv720_file(),
    )
}

fn check(format: &str, cases: &[(&str, i32, &str)]) {
    for (title, year, expected) in cases {
        assert_eq!(
            file_name(format, title, Some(*year)),
            *expected,
            "{format} {title} {year}"
        );
    }
}

fn check_unchanged(format: &str) {
    for title in ["A", "Anne", "Theodore", "3%"] {
        assert_eq!(file_name(format, title, None), title, "{format}");
    }
}

#[test]
fn title_the() {
    for (title, expected) in [
        ("The Mist", "Mist, The"),
        ("A Place to Call Home", "Place to Call Home, A"),
        (
            "An Adventure in Space and Time",
            "Adventure in Space and Time, An",
        ),
        ("The Flash (2010)", "Flash, The (2010)"),
        ("A League Of Their Own (AU)", "League Of Their Own, A (AU)"),
        ("The Fixer (ZH) (2015)", "Fixer, The (ZH) (2015)"),
        ("The Sixth Sense 2 (Thai)", "Sixth Sense 2, The (Thai)"),
        (
            "The Amazing Race (Latin America)",
            "Amazing Race, The (Latin America)",
        ),
        ("The Rat Pack (A&E)", "Rat Pack, The (A&E)"),
        (
            "The Climax: I (Almost) Got Away With It (2016)",
            "Climax - I (Almost) Got Away With It, The (2016)",
        ),
    ] {
        assert_eq!(file_name("{Series TitleThe}", title, None), expected);
    }
    check_unchanged("{Series TitleThe}");
}

#[test]
fn clean_title() {
    for (title, expected) in [
        ("Florence + the Machine", "Florence + the Machine"),
        ("Beyoncé X10", "Beyoncé X10"),
        ("Shōgun", "Shōgun"),
        (
            "Girlfriends' Guide to Divorce",
            "Girlfriends Guide to Divorce",
        ),
        (
            "Rule #23: Never Lie to the Kids",
            "Rule #23 Never Lie to the Kids",
        ),
        (
            "Anne Hathaway/Florence + The Machine",
            "Anne Hathaway Florence + The Machine",
        ),
        ("Chris Rock/Prince", "Chris Rock Prince"),
        ("Karma's a B*tch!", "Karmas a B-tch!"),
        (
            "Ke$ha: My Crazy Beautiful Life",
            "Ke$ha My Crazy Beautiful Life",
        ),
        ("$#*! My Dad Says", "$#-! My Dad Says"),
        ("Free! - Iwatobi Swim Club", "Free! Iwatobi Swim Club"),
        (
            "Tamara Ecclestone: Billion $$ Girl",
            "Tamara Ecclestone Billion $$ Girl",
        ),
        (
            "Marvel's Agents of S.H.I.E.L.D.",
            "Marvels Agents of S.H.I.E.L.D",
        ),
        ("Castle (2009)", "Castle 2009"),
        ("Law & Order (UK)", "Law and Order UK"),
        ("Is this okay?", "Is this okay"),
        ("[a] title", "a title"),
        ("backslash \\ backlash", "backslash backlash"),
        ("I'm the Boss", "Im the Boss"),
        ("The Title's", "The Title's"),
        ("I'm after I'm", "Im after I'm"),
        ("I've Been Caught", "Ive Been Caught"),
        ("I'm Lost", "Im Lost"),
        ("That'll Be The Day", "Thatll Be The Day"),
        ("I'd Rather Be Alone", "Id Rather Be Alone"),
        ("I Can't Die", "I Cant Die"),
        ("Won`t Get Fooled Again", "Wont Get Fooled Again"),
        ("Don’t Blink", "Dont Blink"),
        ("The ` Legend of Kings", "The Legend of Kings"),
        ("Joker: Folie à deux", "Joker Folie à deux"),
    ] {
        assert_eq!(
            file_name("{Series CleanTitle}", title, None),
            expected,
            "{title}"
        );
    }
}

#[test]
fn should_use_and_as_separator_for_multiple_episodes() {
    let mut config = renaming_config();
    config.standard_episode_format = "{Episode CleanTitle}".into();
    let episodes = [
        nb_episode("Surrender Benson", 1, 1, Some(1)),
        nb_episode("Imprisoned Lives", 2, 2, Some(2)),
    ];
    assert_eq!(
        build(
            &config,
            &episodes,
            &nb_series("South Park"),
            &hdtv720_file()
        ),
        "Surrender Benson and Imprisoned Lives"
    );
}

#[test]
fn clean_title_the() {
    for (title, expected) in [
        ("The Mist", "Mist, The"),
        ("A Place to Call Home", "Place to Call Home, A"),
        (
            "An Adventure in Space and Time",
            "Adventure in Space and Time, An",
        ),
        ("The Flash (2010)", "Flash, The 2010"),
        ("A League Of Their Own (AU)", "League Of Their Own, A AU"),
        ("The Fixer (ZH) (2015)", "Fixer, The ZH 2015"),
        ("The Sixth Sense 2 (Thai)", "Sixth Sense 2, The Thai"),
        (
            "The Amazing Race (Latin America)",
            "Amazing Race, The Latin America",
        ),
        ("The Rat Pack (A&E)", "Rat Pack, The AandE"),
        (
            "The Climax: I (Almost) Got Away With It (2016)",
            "Climax I Almost Got Away With It, The 2016",
        ),
    ] {
        assert_eq!(file_name("{Series CleanTitleThe}", title, None), expected);
    }
    check_unchanged("{Series CleanTitleThe}");
}

#[test]
fn title_year() {
    check(
        "{Series TitleYear}",
        &[
            ("The Mist", 2018, "The Mist (2018)"),
            ("The Rat Pack (A&E)", 1999, "The Rat Pack (A&E) (1999)"),
            (
                "The Climax: I (Almost) Got Away With It (2016)",
                2016,
                "The Climax - I (Almost) Got Away With It (2016)",
            ),
            ("The Alienist", 0, "The Alienist"),
        ],
    );
}

#[test]
fn clean_title_year() {
    check(
        "{Series CleanTitleYear}",
        &[
            ("The Mist", 2018, "The Mist 2018"),
            ("The Rat Pack (A&E)", 1999, "The Rat Pack AandE 1999"),
            (
                "The Climax: I (Almost) Got Away With It (2016)",
                2016,
                "The Climax I Almost Got Away With It 2016",
            ),
            ("The Series Title's", 2016, "The Series Titles 2016"),
            ("The Alienist", 0, "The Alienist"),
        ],
    );
}

#[test]
fn title_without_year() {
    check(
        "{Series TitleWithoutYear}",
        &[
            ("The Mist", 2018, "The Mist"),
            ("The Rat Pack (A&E)", 1999, "The Rat Pack (A&E)"),
            (
                "The Climax: I (Almost) Got Away With It (2016)",
                2016,
                "The Climax - I (Almost) Got Away With It",
            ),
            ("The Alienist", 0, "The Alienist"),
        ],
    );
}

#[test]
fn clean_title_without_year() {
    check(
        "{Series CleanTitleWithoutYear}",
        &[
            ("The Mist", 2018, "The Mist"),
            ("The Rat Pack (A&E)", 1999, "The Rat Pack AandE"),
            (
                "The Climax: I (Almost) Got Away With It (2016)",
                2016,
                "The Climax I Almost Got Away With It",
            ),
            ("The Series Title's (2016)", 2016, "The Series Titles"),
            ("The Series Title's", 2016, "The Series Title's"),
            ("The Alienist", 0, "The Alienist"),
        ],
    );
}

#[test]
fn title_the_year() {
    check(
        "{Series TitleTheYear}",
        &[
            ("The Mist", 2018, "Mist, The (2018)"),
            ("The Rat Pack (A&E)", 1999, "Rat Pack, The (A&E) (1999)"),
            (
                "The Climax: I (Almost) Got Away With It (2016)",
                2016,
                "Climax - I (Almost) Got Away With It, The (2016)",
            ),
            ("A", 2017, "A (2017)"),
            ("The Alienist", 0, "Alienist, The"),
        ],
    );
}

#[test]
fn clean_title_the_year() {
    check(
        "{Series CleanTitleTheYear}",
        &[
            ("The Mist", 2018, "Mist, The 2018"),
            ("The Rat Pack (A&E)", 1999, "Rat Pack, The AandE 1999"),
            (
                "The Climax: I (Almost) Got Away With It (2016)",
                2016,
                "Climax I Almost Got Away With It, The 2016",
            ),
            (
                "The Climax: I (Almost) Got Away With It (2016)",
                0,
                "Climax I Almost Got Away With It, The 2016",
            ),
            (
                "The Climax: I (Almost) Got Away With It",
                0,
                "Climax I Almost Got Away With It, The",
            ),
            ("A", 2017, "A 2017"),
        ],
    );
    // Upstream's `should_not_include_0_for_year` in this fixture uses
    // `{Series TitleTheYear}`.
    check(
        "{Series TitleTheYear}",
        &[("The Alienist", 0, "Alienist, The")],
    );
}

#[test]
fn title_the_without_year() {
    check(
        "{Series TitleTheWithoutYear}",
        &[
            ("The Mist", 2018, "Mist, The"),
            ("The Rat Pack (A&E)", 1999, "Rat Pack, The (A&E)"),
            (
                "The Climax: I (Almost) Got Away With It (2016)",
                2016,
                "Climax - I (Almost) Got Away With It, The",
            ),
            ("A", 2017, "A"),
            ("The Alienist", 0, "Alienist, The"),
        ],
    );
}

#[test]
fn clean_title_the_without_year() {
    check(
        "{Series CleanTitleTheWithoutYear}",
        &[
            ("The Mist", 2018, "Mist, The"),
            ("The Rat Pack (A&E)", 1999, "Rat Pack, The AandE"),
            (
                "The Climax: I (Almost) Got Away With It (2016)",
                2016,
                "Climax I Almost Got Away With It, The",
            ),
            ("A", 2017, "A"),
            ("The Alienist", 0, "Alienist, The"),
        ],
    );
}

fn series_folder(config: &NamingConfig, series: &Series) -> String {
    FileNameBuilder::new(config).get_series_folder(series)
}

#[test]
fn series_title_first_character() {
    let mut config = renaming_config();
    config.series_folder_format = "{Series TitleFirstCharacter}\\{Series Title}".into();
    for (title, expected) in [
        ("The Mist", "M\\The Mist"),
        ("A", "A\\A"),
        ("30 Rock", "3\\30 Rock"),
        ("The '80s Greatest", "8\\The '80s Greatest"),
        ("좀비버스", "좀\\좀비버스"),
        ("¡Mucha Lucha!", "M\\¡Mucha Lucha!"),
        (".hack", "H\\hack"),
        ("Ütopya", "U\\Ütopya"),
        ("Æon Flux", "A\\Æon Flux"),
    ] {
        assert_eq!(
            series_folder(&config, &nb_series(title)),
            expected,
            "{title}"
        );
    }
}

#[test]
fn should_be_able_to_use_lower_case_first_character() {
    let mut config = renaming_config();
    config.series_folder_format = "{series titlefirstcharacter}\\{series title}".into();
    assert_eq!(
        series_folder(&config, &nb_series("Westworld")),
        "w\\westworld"
    );
}

#[test]
fn series_year() {
    let mut config = renaming_config();
    config.series_folder_format = "{Series Year}\\{Series Title}".into();
    for (title, year, expected) in [
        ("The Mist", 2017, "2017\\The Mist"),
        ("A", 2021, "2021\\A"),
        ("30 Rock", 2006, "2006\\30 Rock"),
    ] {
        let mut series = nb_series(title);
        series.year = year;
        assert_eq!(series_folder(&config, &series), expected);
    }
}

#[test]
fn should_truncate_series_title() {
    for (format, expected) in [
        ("{Series Title:16}", "The Fantastic..."),
        ("{Series TitleThe:17}", "Fantastic Life..."),
        ("{Series CleanTitle:-13}", "...Mr. Sisko"),
    ] {
        let mut config = renaming_config();
        config.multi_episode_style = sonarr_core::models::MultiEpisodeStyle::Extend;
        config.series_folder_format = format.into();
        assert_eq!(
            series_folder(&config, &nb_series("The Fantastic Life of Mr. Sisko")),
            expected,
            "{format}"
        );
    }
}

#[test]
fn id_tokens() {
    let mut series = nb_series("Series Title");
    series.imdb_id = Some("tt12345".into());
    series.tvdb_id = 12345;
    series.tv_rage_id = 54321;

    for (format, expected) in [
        ("{Series Title} ({ImdbId})", "Series Title (tt12345)"),
        ("{Series Title} ({TvdbId})", "Series Title (12345)"),
        ("{Series Title} ({TvMazeId})", "Series Title (1)"),
        ("{Series Title} ({TmdbId})", "Series Title (1)"),
    ] {
        let config = NamingConfig {
            series_folder_format: format.into(),
            ..Default::default()
        };
        assert_eq!(series_folder(&config, &series), expected, "{format}");
    }
}

#[test]
fn should_replace_illegal_characters() {
    for (title, expected) in [
        (
            "CSI: Crime Scene Investigation",
            "CSI - Crime Scene Investigation",
        ),
        ("Code:Breaker", "Code-Breaker"),
        ("Back Slash\\", "Back Slash+"),
        ("Forward Slash/", "Forward Slash+"),
        ("Greater Than>", "Greater Than"),
        ("Less Than<", "Less Than"),
        ("Question Mark?", "Question Mark!"),
        ("Aster*sk", "Aster-sk"),
        ("Colon: Two Periods", "Colon - Two Periods"),
        ("Pipe|", "Pipe"),
        ("Quotes\"", "Quotes"),
    ] {
        assert_eq!(
            file_name("{Series Title}", title, None),
            expected,
            "{title}"
        );
    }
}
