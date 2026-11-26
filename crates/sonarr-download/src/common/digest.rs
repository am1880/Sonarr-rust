//! HTTP Digest access authentication (RFC 2617 / RFC 7616, MD5 and
//! MD5-sess, `qop=auth` or no qop).
//!
//! Upstream passes a `NetworkCredential` to the request, and .NET answers
//! either a Basic or a Digest challenge with it; rTorrent behind a web
//! server configured for Digest auth needs this.

use md5::{Digest as _, Md5};

/// A parsed `WWW-Authenticate: Digest ...` challenge.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DigestChallenge {
    pub realm: String,
    pub nonce: String,
    pub opaque: Option<String>,
    /// `MD5` (default) or `MD5-sess`.
    pub algorithm: Option<String>,
    /// The offered qop options (e.g. `["auth", "auth-int"]`).
    pub qop: Vec<String>,
}

impl DigestChallenge {
    /// Finds and parses the Digest challenge among `WWW-Authenticate`
    /// header values; `None` when there is none or it is unusable (no
    /// nonce, unsupported algorithm or only `auth-int`).
    pub fn from_headers<'a>(values: impl IntoIterator<Item = &'a str>) -> Option<Self> {
        values.into_iter().find_map(Self::parse)
    }

    /// Parses one `WWW-Authenticate` header value.
    pub fn parse(header: &str) -> Option<Self> {
        let header = header.trim();
        let scheme_end = header.find(char::is_whitespace).unwrap_or(header.len());
        if !header[..scheme_end].eq_ignore_ascii_case("digest") {
            return None;
        }

        let mut challenge = DigestChallenge::default();
        let mut have_nonce = false;
        for (key, value) in parse_params(&header[scheme_end..]) {
            match key.to_ascii_lowercase().as_str() {
                "realm" => challenge.realm = value,
                "nonce" => {
                    challenge.nonce = value;
                    have_nonce = true;
                }
                "opaque" => challenge.opaque = Some(value),
                "algorithm" => challenge.algorithm = Some(value),
                "qop" => {
                    challenge.qop = value
                        .split(',')
                        .map(|q| q.trim().to_ascii_lowercase())
                        .filter(|q| !q.is_empty())
                        .collect();
                }
                _ => {}
            }
        }

        let algorithm_ok = match challenge.algorithm.as_deref() {
            None => true,
            Some(a) => a.eq_ignore_ascii_case("MD5") || a.eq_ignore_ascii_case("MD5-sess"),
        };
        let qop_ok = challenge.qop.is_empty() || challenge.qop.iter().any(|q| q == "auth");
        (have_nonce && algorithm_ok && qop_ok).then_some(challenge)
    }

    fn is_sess(&self) -> bool {
        self.algorithm
            .as_deref()
            .is_some_and(|a| a.eq_ignore_ascii_case("MD5-sess"))
    }

    /// Builds the `Authorization` header value answering this challenge.
    ///
    /// `uri` is the request target (path and query); `nc` the nonce count
    /// (1 for the first request with this nonce); `cnonce` a client nonce.
    pub fn authorization(
        &self,
        username: &str,
        password: &str,
        method: &str,
        uri: &str,
        nc: u32,
        cnonce: &str,
    ) -> String {
        let use_qop = self.qop.iter().any(|q| q == "auth");
        let nc = format!("{nc:08x}");

        let mut ha1 = md5_hex(&format!("{username}:{}:{password}", self.realm));
        if self.is_sess() {
            ha1 = md5_hex(&format!("{ha1}:{}:{cnonce}", self.nonce));
        }
        let ha2 = md5_hex(&format!("{method}:{uri}"));
        let response = if use_qop {
            md5_hex(&format!("{ha1}:{}:{nc}:{cnonce}:auth:{ha2}", self.nonce))
        } else {
            md5_hex(&format!("{ha1}:{}:{ha2}", self.nonce))
        };

        let mut header = format!(
            "Digest username=\"{}\", realm=\"{}\", nonce=\"{}\", uri=\"{}\"",
            quote(username),
            quote(&self.realm),
            quote(&self.nonce),
            quote(uri)
        );
        if let Some(algorithm) = &self.algorithm {
            header.push_str(&format!(", algorithm={algorithm}"));
        }
        header.push_str(&format!(", response=\"{response}\""));
        if use_qop {
            header.push_str(&format!(
                ", qop=auth, nc={nc}, cnonce=\"{}\"",
                quote(cnonce)
            ));
        }
        if let Some(opaque) = &self.opaque {
            header.push_str(&format!(", opaque=\"{}\"", quote(opaque)));
        }
        header
    }
}

/// A random client nonce.
pub fn new_cnonce() -> String {
    super::new_guid_n()[..16].to_string()
}

fn md5_hex(input: &str) -> String {
    Md5::digest(input.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn quote(value: &str) -> String {
    value.replace('\\', "\\\\").replace('"', "\\\"")
}

/// Parses `key=value, key="quoted, \"value\""` auth-params.
fn parse_params(input: &str) -> Vec<(String, String)> {
    let mut params = Vec::new();
    let mut chars = input.chars().peekable();

    loop {
        while chars.peek().is_some_and(|c| c.is_whitespace() || *c == ',') {
            chars.next();
        }
        let mut key = String::new();
        while let Some(&c) = chars.peek() {
            if c == '=' || c == ',' || c.is_whitespace() {
                break;
            }
            key.push(c);
            chars.next();
        }
        if key.is_empty() {
            break;
        }
        while chars.peek().is_some_and(|c| c.is_whitespace()) {
            chars.next();
        }
        if chars.peek() != Some(&'=') {
            continue;
        }
        chars.next();
        while chars.peek().is_some_and(|c| c.is_whitespace()) {
            chars.next();
        }

        let mut value = String::new();
        if chars.peek() == Some(&'"') {
            chars.next();
            while let Some(c) = chars.next() {
                match c {
                    '\\' => {
                        if let Some(escaped) = chars.next() {
                            value.push(escaped);
                        }
                    }
                    '"' => break,
                    c => value.push(c),
                }
            }
        } else {
            while let Some(&c) = chars.peek() {
                if c == ',' {
                    break;
                }
                value.push(c);
                chars.next();
            }
            value = value.trim().to_string();
        }
        params.push((key, value));
    }

    params
}

#[cfg(test)]
mod tests {
    use super::*;

    const RFC2617_CHALLENGE: &str = r#"Digest realm="testrealm@host.com", qop="auth,auth-int", nonce="dcd98b7102dd2f0e8b11d0f600bfb0c093", opaque="5ccc069c403ebaf9f0171e9517f40e41""#;

    #[test]
    fn parses_challenge() {
        let c = DigestChallenge::parse(RFC2617_CHALLENGE).unwrap();
        assert_eq!(c.realm, "testrealm@host.com");
        assert_eq!(c.nonce, "dcd98b7102dd2f0e8b11d0f600bfb0c093");
        assert_eq!(
            c.opaque.as_deref(),
            Some("5ccc069c403ebaf9f0171e9517f40e41")
        );
        assert_eq!(c.qop, vec!["auth", "auth-int"]);

        assert!(DigestChallenge::parse(r#"Basic realm="x""#).is_none());
        assert!(DigestChallenge::parse(r#"Digest realm="x""#).is_none());
        assert!(DigestChallenge::parse(r#"Digest realm="x", nonce="n", qop="auth-int""#).is_none());
        assert!(
            DigestChallenge::parse(r#"Digest realm="x", nonce="n", algorithm=SHA-256"#).is_none()
        );
        let found = DigestChallenge::from_headers([r#"Basic realm="x""#, RFC2617_CHALLENGE]);
        assert!(found.is_some());

        let escaped = DigestChallenge::parse(r#"digest nonce=abc, realm="a \"b\", c""#).unwrap();
        assert_eq!(escaped.nonce, "abc");
        assert_eq!(escaped.realm, r#"a "b", c"#);
    }

    #[test]
    fn answers_rfc2617_example() {
        let c = DigestChallenge::parse(RFC2617_CHALLENGE).unwrap();
        let header = c.authorization(
            "Mufasa",
            "Circle Of Life",
            "GET",
            "/dir/index.html",
            1,
            "0a4f113b",
        );
        assert!(
            header.contains(r#"response="6629fae49393a05397450978507c4ef1""#),
            "{header}"
        );
        assert!(header.starts_with(r#"Digest username="Mufasa", realm="testrealm@host.com""#));
        assert!(header.contains(r#"uri="/dir/index.html""#));
        assert!(header.contains(r#"qop=auth, nc=00000001, cnonce="0a4f113b""#));
        assert!(header.contains(r#"opaque="5ccc069c403ebaf9f0171e9517f40e41""#));
    }

    #[test]
    fn answers_without_qop_and_with_md5_sess() {
        // RFC 2069 style: response = MD5(HA1:nonce:HA2).
        let c = DigestChallenge::parse(r#"Digest realm="r", nonce="n""#).unwrap();
        let header = c.authorization("u", "p", "POST", "/RPC2", 1, "c");
        let ha1 = md5_hex("u:r:p");
        let ha2 = md5_hex("POST:/RPC2");
        let expected = md5_hex(&format!("{ha1}:n:{ha2}"));
        assert!(header.contains(&format!("response=\"{expected}\"")));
        assert!(!header.contains("qop="));

        let sess =
            DigestChallenge::parse(r#"Digest realm="r", nonce="n", algorithm=MD5-sess, qop=auth"#)
                .unwrap();
        let header = sess.authorization("u", "p", "POST", "/RPC2", 2, "c");
        let ha1 = md5_hex(&format!("{}:n:c", md5_hex("u:r:p")));
        let expected = md5_hex(&format!("{ha1}:n:00000002:c:auth:{ha2}"));
        assert!(header.contains(&format!("response=\"{expected}\"")));
        assert!(header.contains("algorithm=MD5-sess"));
    }
}
