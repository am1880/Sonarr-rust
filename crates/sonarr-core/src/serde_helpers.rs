//! Serde helpers for upstream's embedded-document JSON encodings.

/// .NET `TimeSpan` as `"[d.]hh:mm:ss[.fffffff]"` (upstream
/// `STJTimeSpanConverter`), mapped to [`std::time::Duration`].
///
/// Use with `#[serde(with = "crate::serde_helpers::timespan")]`.
pub mod timespan {
    use std::time::Duration;

    use serde::{Deserialize, Deserializer, Serializer};

    /// Formats a duration like .NET's `TimeSpan.ToString()` ("c" format).
    pub fn format(d: &Duration) -> String {
        let total = d.as_secs();
        let days = total / 86_400;
        let hours = (total % 86_400) / 3_600;
        let minutes = (total % 3_600) / 60;
        let seconds = total % 60;
        let ticks = d.subsec_nanos() / 100;
        let mut out = String::new();
        if days > 0 {
            out.push_str(&format!("{days}."));
        }
        out.push_str(&format!("{hours:02}:{minutes:02}:{seconds:02}"));
        if ticks > 0 {
            out.push_str(&format!(".{ticks:07}"));
        }
        out
    }

    /// Parses .NET's `TimeSpan` "c" format. Returns `None` when malformed.
    pub fn parse(s: &str) -> Option<Duration> {
        let s = s.trim();
        let (days, rest) = match s.split_once('.') {
            Some((d, rest)) if !d.contains(':') => (d.parse::<u64>().ok()?, rest),
            _ => (0, s),
        };
        let (hms, fraction) = match rest.split_once('.') {
            Some((hms, f)) => (hms, Some(f)),
            None => (rest, None),
        };
        let mut parts = hms.split(':');
        let hours: u64 = parts.next()?.parse().ok()?;
        let minutes: u64 = parts.next()?.parse().ok()?;
        let seconds: u64 = parts.next()?.parse().ok()?;
        if parts.next().is_some() {
            return None;
        }
        let nanos = match fraction {
            Some(f) if !f.is_empty() && f.len() <= 7 && f.chars().all(|c| c.is_ascii_digit()) => {
                let ticks: u32 = format!("{f:0<7}").parse().ok()?;
                ticks * 100
            }
            Some(_) => return None,
            None => 0,
        };
        let secs = days * 86_400 + hours * 3_600 + minutes * 60 + seconds;
        Some(Duration::new(secs, nanos))
    }

    pub fn serialize<S: Serializer>(d: &Duration, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&format(d))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Duration, D::Error> {
        let s = String::deserialize(deserializer)?;
        parse(&s).ok_or_else(|| serde::de::Error::custom(format!("invalid TimeSpan {s:?}")))
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn round_trips() {
            let d = Duration::new(2 * 3600 + 3 * 60 + 4, 500_000_000);
            assert_eq!(format(&d), "02:03:04.5000000");
            assert_eq!(parse("02:03:04.5000000"), Some(d));
            assert_eq!(parse("00:42:10"), Some(Duration::from_secs(2530)));
            assert_eq!(parse("1.00:00:00"), Some(Duration::from_secs(86_400)));
            assert_eq!(format(&Duration::from_secs(86_401)), "1.00:00:01");
            assert_eq!(parse("garbage"), None);
        }
    }
}
