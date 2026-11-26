//! Ported from upstream `src/NzbDrone.Core.Test/ParserTests` (PathParserFixture).
//! Case tables are converted mechanically from the NUnit `[TestCase]`s.

#[macro_use]
mod title_support;

#[allow(unused_imports)]
use chrono::{Duration, Local};
#[allow(unused_imports)]
use sonarr_parser::title::*;
#[allow(unused_imports)]
use title_support::*;

/// Upstream `PathParserFixture.should_parse_from_path`.
const SHOULD_PARSE_FROM_PATH: &[(&str, i32, i32)] = &[
    (r#"z:\tv shows\series title (2003)\Season 3\S03E05 - Title.mkv"#, 3, 5),
    (r#"z:\tv showsseries title\Season 16\S16E03 - The Title.mkv"#, 16, 3),
    (r#"z:\tv shows\series title\Specials\S00E16 - Dear Title - SD TV.avi"#, 0, 16),
    (r#"D:\shares\TV Shows\series title\Season 2\S02E21 - 94 Title - 720p TV.mkv"#, 2, 21),
    (r#"D:\shares\TV Shows\Series (2003)\Season 2\S02E21.avi"#, 2, 21),
    ("C:/Test/TV/Series.4x05.HDTV.XviD-LOL", 4, 5),
    (r#"P:\TV Shows\Series\Season 6\S06E13 - 5 to 9 - 720p BluRay.mkv"#, 6, 13),
    (r#"S:\TV Drop\Series - 10x11 - Title [SDTV]\1011 - Title.avi"#, 10, 11),
    ("/TV Drop/Series - 10x11 - Title [SDTV]/1011 - Title.avi", 10, 11),
    (r#"S:\TV Drop\Series Title - 10x12 - 24 Hours of Development [SDTV]\1012 - Hours of Development.avi"#, 10, 12),
    ("/TV Drop/Series Title - 10x12 - 24 Hours of Development [SDTV]/1012 - Hours of Development.avi", 10, 12),
    (r#"S:\TV Drop\Series Title - 10x12 - 24 Hours of Development [SDTV]\Hours of Development.avi"#, 10, 12),
    ("/TV Drop/Series Title - 10x12 - 24 Hours of Development [SDTV]/Hours of Development.avi", 10, 12),
    (r#"E:\Downloads\tv\Series.Title.S01E01.720p.HDTV\ajifajjjeaeaeqwer_eppj.avi"#, 1, 1),
    (r#"C:\Test\Unsorted\Series.Title.S01E01.720p.HDTV\tbbt101.avi"#, 1, 1),
    (r#"C:\Test\Unsorted\Series.Title.S02E19.720p.BluRay.x264-SiNNERS-RP\ba27283b17c00d01193eacc02a8ba98eeb523a76.mkv"#, 2, 19),
    (r#"C:\Test\Unsorted\Series.Title.S02E18.720p.BluRay.x264-SiNNERS-RP\45a55debe3856da318cc35882ad07e43cd32fd15.mkv"#, 2, 18),
    (r#"C:\Test\Series\Season 01\01 Pilot (1080p HD).mkv"#, 1, 1),
    (r#"C:\Test\Series\Season 01\1 Pilot (1080p HD).mkv"#, 1, 1),
    (r#"C:\Test\Series\Season 1\02 Honor Thy Father (1080p HD).m4v"#, 1, 2),
    (r#"C:\Test\Series\Season 1\2 Honor Thy Developer (1080p HD).m4v"#, 1, 2),
    (r#"C:\Test\Series\Season 2 - Total Series Action\01. Total Series Action - Episode 1 - Monster Cash.mkv"#, 2, 1),
    (r#"C:\Test\Series\Season 2\01. Total Series Action - Episode 1 - Monster Cash.mkv"#, 2, 1),
    (r#"C:\Test\Series\Season 1\02.04.24 - S01E01 - The Rabbit Hole"#, 1, 1),
    (r#"C:\Test\Series\Season 1\8 Series Rules - S01E01 - Pilot"#, 1, 1),
    (r#"C:\Test\Series Title\Series Title S02 01.mkv"#, 2, 1),
    (r#"C:\Test\Series Title\Series Title S2 1.mkv"#, 2, 1),
    (r#"C:\Test\Series Title\Series Title S2 10.mkv"#, 2, 10),
    (r#"C:\Test\Series Title\S02 01.mkv"#, 2, 1),
    (r#"C:\Test\Series Title\Series Title S02 10.mkv"#, 2, 10),
    (r#"C:\Test\Series Title S01 02\Series Title S02 01 1080p WEB-DL.mkv"#, 2, 1),
];

#[test]
fn should_parse_from_path() {
    run(
        "PathParserFixture.should_parse_from_path",
        SHOULD_PARSE_FROM_PATH,
        |(path, season, episode)| {
            let r = parse_path(&os_agnostic(path)).ok_or("ParsePath returned None")?;
            check!(r.episode_numbers.len(), 1);
            check!(r.season_numbers, vec![*season]);
            check!(r.episode_numbers[0], *episode);
            check!(r.absolute_episode_numbers.is_empty(), true);
            check!(r.full_season, false);
            Ok(())
        },
    );
}

/// Upstream `PathParserFixture.should_parse_multi_episode_from_path`.
const SHOULD_PARSE_MULTI_EPISODE_FROM_PATH: &[(&str, &str, i32, &[i32])] = &[
    (
        r#"01-03\The Series Title (2010) - 1x01-02-03 - Episode Title HDTV-720p Proper"#,
        "The Series Title (2010)",
        1,
        &[1, 2, 3],
    ),
    (
        r#"Season 2\E05-06 - Episode Title HDTV-720p Proper"#,
        "",
        2,
        &[5, 6],
    ),
];

#[test]
fn should_parse_multi_episode_from_path() {
    run(
        "PathParserFixture.should_parse_multi_episode_from_path",
        SHOULD_PARSE_MULTI_EPISODE_FROM_PATH,
        |(path, title, season, episodes)| {
            let r = parse_path(&os_agnostic(path)).ok_or("ParsePath returned None")?;
            check!(r.series_title, *title);
            check!(r.season_numbers, vec![*season]);
            check!(sorted(&r.episode_numbers), sorted(episodes));
            check!(r.absolute_episode_numbers.is_empty(), true);
            check!(r.full_season, false);
            Ok(())
        },
    );
}
