//! Shared helpers for the ported upstream parser fixtures.
#![allow(dead_code, unused_macros)]

use sonarr_parser::title::parse_title;
use sonarr_parser::ParsedEpisodeInfo;

/// Returns an `Err` describing the mismatch when `$actual != $expected`.
macro_rules! check {
    ($actual:expr, $expected:expr) => {
        match (&$actual, &$expected) {
            (actual, expected) => {
                if actual != expected {
                    return Err(format!(
                        "{}: got {:?}, expected {:?}",
                        stringify!($actual),
                        actual,
                        expected
                    ));
                }
            }
        }
    };
}

/// Runs every case, collecting all failures before asserting.
pub fn run<T: std::fmt::Debug>(name: &str, cases: &[T], f: impl Fn(&T) -> Result<(), String>) {
    let failures: Vec<String> = cases
        .iter()
        .filter_map(|case| f(case).err().map(|e| format!("  {case:?}\n      {e}")))
        .collect();
    assert!(
        failures.is_empty(),
        "{name}: {} of {} cases failed:\n{}",
        failures.len(),
        cases.len(),
        failures.join("\n")
    );
}

/// `Parser.ParseTitle`, as an error when it returns null.
pub fn parse(title: &str) -> Result<ParsedEpisodeInfo, String> {
    parse_title(title).ok_or_else(|| "ParseTitle returned None".to_string())
}

/// Asserts `Parser.ParseTitle` returns null.
pub fn check_none(title: &str) -> Result<(), String> {
    match parse_title(title) {
        None => Ok(()),
        Some(r) => Err(format!("expected None, got {r}")),
    }
}

pub fn sorted(v: &[i32]) -> Vec<i32> {
    let mut v = v.to_vec();
    v.sort_unstable();
    v
}

pub fn sorted_str<S: AsRef<str>>(v: &[S]) -> Vec<String> {
    let mut v: Vec<String> = v.iter().map(|s| s.as_ref().to_string()).collect();
    v.sort();
    v
}

/// LINQ `SingleOrDefault()` on an int sequence.
pub fn single_or_default(v: &[i32]) -> Result<i32, String> {
    match v {
        [] => Ok(0),
        [x] => Ok(*x),
        _ => Err(format!("expected at most one element, got {v:?}")),
    }
}

/// Upstream test helper `string.Expand(new { year, month, day })`.
pub fn expand_date(template: &str, year: &str, month: &str, day: &str) -> String {
    template
        .replace("{year}", year)
        .replace("{month}", month)
        .replace("{day}", day)
}

/// Upstream test helper `AsOsAgnostic()` on a non-Windows OS.
pub fn os_agnostic(path: &str) -> String {
    let mut path = path.to_string();
    if path.chars().count() > 2 && path.chars().nth(1) == Some(':') {
        path = format!("/{}", path.replace(':', ""));
    }
    path.replace('\\', "/")
}

/// Upstream `XmlCleaner.ReplaceUnicode`: drops characters that are invalid
/// in XML.
pub fn replace_unicode(content: &str) -> String {
    content
        .chars()
        .filter(|&c| {
            matches!(c, '\u{9}' | '\u{A}' | '\u{D}')
                || ('\u{20}'..='\u{D7FF}').contains(&c)
                || ('\u{E000}'..='\u{FFFD}').contains(&c)
        })
        .collect()
}

/// Small deterministic PRNG for the random-hash fixture.
pub struct Lcg(pub u64);

impl Lcg {
    pub fn next(&mut self) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) as usize
    }
}
