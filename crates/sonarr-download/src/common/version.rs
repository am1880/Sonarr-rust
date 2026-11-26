//! A `System.Version`-like version number.

use std::cmp::Ordering;
use std::fmt;

/// Up to four numeric components; missing components compare as 0.
#[derive(Debug, Clone, Copy, Default)]
pub struct Version {
    parts: [u32; 4],
    len: usize,
}

impl Version {
    pub const fn new(major: u32, minor: u32, build: u32) -> Self {
        Self {
            parts: [major, minor, build, 0],
            len: 3,
        }
    }

    pub const fn new2(major: u32, minor: u32) -> Self {
        Self {
            parts: [major, minor, 0, 0],
            len: 2,
        }
    }

    pub fn major(&self) -> u32 {
        self.parts[0]
    }

    pub fn minor(&self) -> u32 {
        self.parts[1]
    }

    /// Parses `"2.8.19"`-style strings: 1 to 4 numeric components (upstream
    /// `Version.Parse` needs at least 2; a bare major number is accepted
    /// too).
    pub fn parse(s: &str) -> Option<Self> {
        let s = s.trim();
        if s.is_empty() {
            return None;
        }
        let mut parts = [0u32; 4];
        let mut len = 0;
        for piece in s.split('.') {
            if len == 4 {
                return None;
            }
            parts[len] = piece.trim().parse().ok()?;
            len += 1;
        }
        Some(Self { parts, len })
    }

    /// Parses a version leniently: each component's leading digits, other
    /// characters ignored (`"0.9.8-rc1"` is 0.9.8), at most 4 components.
    pub fn parse_lenient(s: &str) -> Self {
        let mut parts = [0u32; 4];
        let mut len = 0;
        for piece in s.trim().split('.').take(4) {
            let digits: String = piece.chars().take_while(char::is_ascii_digit).collect();
            parts[len] = digits.parse().unwrap_or(0);
            len += 1;
        }
        Self {
            parts,
            len: len.max(1),
        }
    }
}

impl PartialEq for Version {
    fn eq(&self, other: &Self) -> bool {
        self.parts == other.parts
    }
}

impl Eq for Version {}

impl std::hash::Hash for Version {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.parts.hash(state);
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> Ordering {
        self.parts.cmp(&other.parts)
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let len = self.len.max(1);
        let parts: Vec<String> = self.parts[..len].iter().map(u32::to_string).collect();
        f.write_str(&parts.join("."))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_like_system_version() {
        let v = Version::parse("2.8.19").unwrap();
        assert!(v > Version::new(2, 8, 1));
        assert!(v < Version::new(2, 9, 2));
        assert_eq!(Version::parse("2.0").unwrap(), Version::new2(2, 0));
        assert_eq!(Version::parse("2.0").unwrap().to_string(), "2.0");
        assert!(Version::parse("abc").is_none());
        assert!(Version::parse("1.2.3.4.5").is_none());
        assert!(Version::parse("1.33.1").unwrap() < Version::new(1, 34, 0));
        assert!(Version::parse("1.34").unwrap() >= Version::new(1, 34, 0));
    }

    #[test]
    fn lenient_parse() {
        assert!(Version::parse_lenient("0.9.8") >= Version::new(0, 9, 0));
        assert!(Version::parse_lenient("0.10.1") >= Version::new(0, 9, 0));
        assert!(Version::parse_lenient("0.8.9") < Version::new(0, 9, 0));
        assert!(Version::parse_lenient("0.9.8-rc1") >= Version::new(0, 9, 8));
        assert_eq!(Version::parse_lenient(""), Version::default());
    }
}
