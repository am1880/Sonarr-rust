//! Credential redaction for log and error messages, after the indexer rules
//! of upstream `CleanseLogMessage` (Rust's regex has no look-around, so the
//! rules keep their prefix in a group instead).

use std::sync::LazyLock;

use regex::Regex;

struct Rule {
    regex: Regex,
    /// Replacement keeping the non-secret groups.
    replacement: &'static str,
}

fn rule(pattern: &str, replacement: &'static str) -> Rule {
    Rule {
        regex: Regex::new(pattern).unwrap_or_else(|_| unreachable!("static regex is valid")),
        replacement,
    }
}

static RULES: LazyLock<Vec<Rule>> = LazyLock::new(|| {
    vec![
        // Query parameters holding keys or credentials (also inside HTML
        // escaped URLs, where the separator is `&amp;`).
        rule(
            r#"(?i)([?&;])((?:apikey|api_key|token|passkey|auth|authkey|user|uid|api|[a-z_]*apikey|account|passwd|password|username|torrent_pass|tp|u|r)=)[^&=;"'<>\s]+"#,
            "${1}${2}(removed)",
        ),
        // TorrentLeech puts the RSS key in the path.
        rule(
            r"(?i)(rss(?:24h)?\.torrentleech\.org/)[0-9a-z]+",
            "${1}(removed)",
        ),
        rule(
            r"(?i)(torrentleech\.org/rss/download/[0-9]+/)[0-9a-z]+",
            "${1}(removed)",
        ),
        // BroadcasTheNet JSON-RPC bodies and summaries.
        rule(
            r#"(?i)("?method"?\s*:\s*"getTorrents",\s*"?params"?\s*:\s*\[\s*")[^"]+"#,
            "${1}(removed)",
        ),
        rule(r#"(?i)(getTorrents\(")[^"]+"#, "${1}(removed)"),
        // HDBits / JSON bodies.
        rule(
            r#"(?i)("(?:passkey|api_?key|password)"\s*:\s*")[^"]+"#,
            "${1}(removed)",
        ),
    ]
});

/// Removes API keys, passkeys and passwords from a URL, request body or
/// response excerpt so it can be logged.
pub fn redact(text: &str) -> String {
    let mut out = text.to_string();
    for rule in RULES.iter() {
        if rule.regex.is_match(&out) {
            out = rule.regex.replace_all(&out, rule.replacement).into_owned();
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_query_keys() {
        assert_eq!(
            redact("http://x/api?t=caps&apikey=secret&o=1"),
            "http://x/api?t=caps&apikey=(removed)&o=1"
        );
        assert_eq!(
            redact("<link>http://x/get?id=1&amp;apikey=secret&amp;x=1</link>"),
            "<link>http://x/get?id=1&amp;apikey=(removed)&amp;x=1</link>"
        );
        assert_eq!(
            redact("https://filelist.io/download.php?id=1&passkey=abc"),
            "https://filelist.io/download.php?id=1&passkey=(removed)"
        );
        assert_eq!(
            redact("https://iptorrents.com/t.rss?u=1234;tp=abcd;5;download"),
            "https://iptorrents.com/t.rss?u=(removed);tp=(removed);5;download"
        );
    }

    #[test]
    fn redacts_paths_and_bodies() {
        assert_eq!(
            redact("http://rss.torrentleech.org/abc123"),
            "http://rss.torrentleech.org/(removed)"
        );
        assert_eq!(
            redact(r#"{"jsonrpc":"2.0","method":"getTorrents","params":["key",{}]}"#),
            r#"{"jsonrpc":"2.0","method":"getTorrents","params":["(removed)",{}]}"#
        );
        assert_eq!(
            redact(r#"{"username":"u","passkey":"secret"}"#),
            r#"{"username":"u","passkey":"(removed)"}"#
        );
        assert_eq!(redact("nothing here"), "nothing here");
    }
}
