//! OAuth 1.0a request signing (HMAC-SHA1), ported from upstream
//! `NzbDrone.Common/OAuth` (`OAuthRequest`, `OAuthTools`), itself from
//! Daniel Crenna's OAuth library. Only what the Twitter notification uses:
//! request token, access token and protected resource requests, with the
//! `Authorization: OAuth ...` header.

use base64::Engine as _;
use hmac::{Hmac, Mac};
use sha1::Sha1;

const UNRESERVED: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz1234567890-._~";

fn is_unreserved(b: u8) -> bool {
    UNRESERVED.contains(&b)
}

/// .NET `Uri.EscapeDataString`: every byte of the UTF-8 encoding except
/// the RFC 3986 unreserved characters as `%XX` (upper-case hex). Upstream's
/// `UrlEncodeRelaxed` and `EncodeRFC3986` both come down to this on .NET 6.
pub fn escape_data_string(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for b in value.bytes() {
        if is_unreserved(b) {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Upstream `OAuthTools.PercentEncode`: `%X` per UTF-8 byte, without zero
/// padding except for `\b \t \n \r`.
fn percent_encode(c: char) -> String {
    let mut buf = [0u8; 4];
    let mut out = String::new();
    for b in c.encode_utf8(&mut buf).bytes() {
        if (8..11).contains(&b) || b == 13 {
            out.push_str(&format!("%0{b:X}"));
        } else {
            out.push_str(&format!("%{b:X}"));
        }
    }
    out
}

/// Upstream `OAuthTools.UrlEncodeStrict`: every character that is neither
/// unreserved nor `%` percent-encoded (an already encoded value passes
/// through), then `%%` -> `%25%`.
pub fn url_encode_strict(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for c in value.chars() {
        if c == '%' || (c.is_ascii() && is_unreserved(c as u8)) {
            out.push(c);
        } else {
            out.push_str(&percent_encode(c));
        }
    }
    out.replace("%%", "%25%")
}

/// Upstream `OAuthTools.ConstructRequestUrl`: scheme, host, the port when
/// it is not the scheme's default, and the path (no query).
fn construct_request_url(url: &str) -> Result<String, url::ParseError> {
    let url = url::Url::parse(url)?;
    let mut out = format!("{}://{}", url.scheme(), url.host_str().unwrap_or_default());
    if let Some(port) = url.port() {
        out.push_str(&format!(":{port}"));
    }
    out.push_str(url.path());
    Ok(out)
}

/// Upstream `OAuthRequestType` (the ones used here).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OAuthRequestType {
    RequestToken,
    AccessToken,
    ProtectedResource,
}

/// Upstream `OAuthRequest`.
#[derive(Clone, PartialEq, Eq)]
pub struct OAuthRequest {
    pub kind: OAuthRequestType,
    pub method: String,
    pub consumer_key: String,
    pub consumer_secret: String,
    pub token: String,
    pub token_secret: String,
    pub verifier: String,
    pub callback_url: String,
    pub request_url: String,
}

impl std::fmt::Debug for OAuthRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OAuthRequest")
            .field("kind", &self.kind)
            .field("method", &self.method)
            .field("request_url", &self.request_url)
            .finish_non_exhaustive()
    }
}

/// A missing piece of the request (upstream `ArgumentException`).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct OAuthError(pub String);

fn blank(s: &str) -> bool {
    s.trim().is_empty()
}

impl OAuthRequest {
    fn new(
        kind: OAuthRequestType,
        method: &str,
        consumer_key: &str,
        consumer_secret: &str,
    ) -> Self {
        Self {
            kind,
            method: method.to_string(),
            consumer_key: consumer_key.to_string(),
            consumer_secret: consumer_secret.to_string(),
            token: String::new(),
            token_secret: String::new(),
            verifier: String::new(),
            callback_url: String::new(),
            request_url: String::new(),
        }
    }

    /// Upstream `ForRequestToken(consumerKey, consumerSecret, callbackUrl)`.
    pub fn for_request_token(
        consumer_key: &str,
        consumer_secret: &str,
        callback_url: &str,
    ) -> Self {
        Self {
            callback_url: callback_url.to_string(),
            ..Self::new(
                OAuthRequestType::RequestToken,
                "GET",
                consumer_key,
                consumer_secret,
            )
        }
    }

    /// Upstream `ForAccessToken(consumerKey, consumerSecret, requestToken,
    /// requestTokenSecret, verifier)`.
    pub fn for_access_token(
        consumer_key: &str,
        consumer_secret: &str,
        request_token: &str,
        request_token_secret: &str,
        verifier: &str,
    ) -> Self {
        Self {
            token: request_token.to_string(),
            token_secret: request_token_secret.to_string(),
            verifier: verifier.to_string(),
            ..Self::new(
                OAuthRequestType::AccessToken,
                "GET",
                consumer_key,
                consumer_secret,
            )
        }
    }

    /// Upstream `ForProtectedResource`.
    pub fn for_protected_resource(
        method: &str,
        consumer_key: &str,
        consumer_secret: &str,
        access_token: &str,
        access_token_secret: &str,
    ) -> Self {
        Self {
            token: access_token.to_string(),
            token_secret: access_token_secret.to_string(),
            ..Self::new(
                OAuthRequestType::ProtectedResource,
                method,
                consumer_key,
                consumer_secret,
            )
        }
    }

    fn validate(&self) -> Result<(), OAuthError> {
        let err = |m: &str| Err(OAuthError(m.to_string()));
        if blank(&self.method) {
            return err("You must specify an HTTP method");
        }
        match self.kind {
            OAuthRequestType::RequestToken if blank(&self.request_url) => {
                return err("You must specify a request token URL")
            }
            OAuthRequestType::AccessToken if blank(&self.request_url) => {
                return err("You must specify an access token URL")
            }
            _ => {}
        }
        if blank(&self.consumer_key) {
            return err("You must specify a consumer key");
        }
        if blank(&self.consumer_secret) {
            return err("You must specify a consumer secret");
        }
        if self.kind == OAuthRequestType::AccessToken && blank(&self.token) {
            return err("You must specify a token");
        }
        Ok(())
    }

    /// Upstream `GetAuthorizationHeader(parameters)` with a fresh nonce
    /// and the current time.
    pub fn authorization_header(
        &self,
        parameters: &[(String, String)],
    ) -> Result<String, OAuthError> {
        let timestamp = chrono::Utc::now().timestamp().to_string();
        self.authorization_header_with(parameters, &nonce(), &timestamp)
    }

    /// [`authorization_header`](Self::authorization_header) with a given
    /// nonce and timestamp.
    pub fn authorization_header_with(
        &self,
        parameters: &[(String, String)],
        nonce: &str,
        timestamp: &str,
    ) -> Result<String, OAuthError> {
        self.validate()?;
        let mut params: Vec<(String, String)> = parameters.to_vec();
        params.push(("oauth_consumer_key".into(), self.consumer_key.clone()));
        params.push(("oauth_nonce".into(), nonce.to_string()));
        params.push(("oauth_signature_method".into(), "HMAC-SHA1".into()));
        params.push(("oauth_timestamp".into(), timestamp.to_string()));
        params.push(("oauth_version".into(), "1.0".into()));
        for (name, value) in [
            ("oauth_token", &self.token),
            ("oauth_callback", &self.callback_url),
            ("oauth_verifier", &self.verifier),
        ] {
            if !blank(value) {
                params.push((name.into(), value.clone()));
            }
        }

        let base = self.signature_base(&params)?;
        let signature = escape_data_string(&sign(&base, &self.consumer_secret, &self.token_secret));
        params.push(("oauth_signature".into(), signature));

        // `WriteAuthorizationHeader`: oauth_* / x_auth_* parameters by name,
        // values as they are (only the signature is escaped).
        params.sort_by(|a, b| a.0.cmp(&b.0));
        let parts: Vec<String> = params
            .iter()
            .filter(|(n, v)| {
                !blank(n) && !blank(v) && (n.starts_with("oauth_") || n.starts_with("x_auth_"))
            })
            .map(|(n, v)| format!("{n}=\"{v}\""))
            .collect();
        Ok(format!("OAuth {}", parts.join(",")))
    }

    /// Upstream `OAuthTools.ConcatenateRequestElements`.
    pub fn signature_base(&self, params: &[(String, String)]) -> Result<String, OAuthError> {
        let url = construct_request_url(&self.request_url)
            .map_err(|e| OAuthError(format!("Invalid request URL: {e}")))?;
        let mut normalized: Vec<(String, String)> = params
            .iter()
            .filter(|(n, _)| !n.eq_ignore_ascii_case("oauth_signature"))
            .map(|(n, v)| (n.clone(), url_encode_strict(v)))
            .collect();
        normalized.sort();
        let normalized = normalized
            .iter()
            .map(|(n, v)| format!("{n}={v}"))
            .collect::<Vec<_>>()
            .join("&");
        Ok(format!(
            "{}&{}&{}",
            self.method.to_uppercase(),
            escape_data_string(&url),
            escape_data_string(&normalized)
        ))
    }
}

/// Upstream `OAuthTools.GetSignature` (HMAC-SHA1, base64, unescaped).
pub fn sign(signature_base: &str, consumer_secret: &str, token_secret: &str) -> String {
    let key = format!(
        "{}&{}",
        escape_data_string(consumer_secret),
        escape_data_string(token_secret)
    );
    // HMAC accepts keys of any length; `new_from_slice` cannot fail.
    let Ok(mut mac) = Hmac::<Sha1>::new_from_slice(key.as_bytes()) else {
        return String::new();
    };
    mac.update(signature_base.as_bytes());
    base64::engine::general_purpose::STANDARD.encode(mac.finalize().into_bytes())
}

/// Upstream `OAuthTools.GetNonce`: 16 random lower-case letters and digits.
fn nonce() -> String {
    const CHARS: &[u8] = b"abcdefghijklmnopqrstuvwxyz1234567890";
    let mut bytes = [0u8; 16];
    if getrandom::getrandom(&mut bytes).is_err() {
        // A nonce only has to be unique per timestamp; fall back to time.
        let nanos = chrono::Utc::now().timestamp_subsec_nanos().to_le_bytes();
        for (i, b) in bytes.iter_mut().enumerate() {
            *b = nanos[i % 4].wrapping_add(i as u8 * 37);
        }
    }
    bytes
        .iter()
        .map(|b| char::from(CHARS[usize::from(*b) % CHARS.len()]))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Twitter's "Creating a signature" worked example.
    #[test]
    fn twitter_documentation_example() {
        let mut request = OAuthRequest::for_protected_resource(
            "POST",
            "xvz1evFS4wEEPTGEFPHBog",
            "kAcSOqF21Fu85e7zjz7ZN2U4ZRhfV3WpwPAoE3Z7kBw",
            "370773112-GmHxMAgYyLbNEtIKZeRNFsMKPR9EyMZeS9weJAEb",
            "LswwdoUaIvS8ltyTt5jkRh4J50vUPVVHtR2YPi5kE",
        );
        request.request_url = "https://api.twitter.com/1.1/statuses/update.json".into();
        let params = vec![
            (
                "status".to_string(),
                "Hello Ladies + Gentlemen, a signed OAuth request!".to_string(),
            ),
            ("include_entities".to_string(), "true".to_string()),
        ];
        let header = request
            .authorization_header_with(
                &params,
                "kYjzVBB8Y0ZFabxSWbWovY3uYSQ2pTgmZeNu2VS4cg",
                "1318622958",
            )
            .unwrap();
        assert_eq!(
            header,
            "OAuth oauth_consumer_key=\"xvz1evFS4wEEPTGEFPHBog\",\
             oauth_nonce=\"kYjzVBB8Y0ZFabxSWbWovY3uYSQ2pTgmZeNu2VS4cg\",\
             oauth_signature=\"hCtSmYh%2BiHYCEqBWrE7C7hYmtUk%3D\",\
             oauth_signature_method=\"HMAC-SHA1\",\
             oauth_timestamp=\"1318622958\",\
             oauth_token=\"370773112-GmHxMAgYyLbNEtIKZeRNFsMKPR9EyMZeS9weJAEb\",\
             oauth_version=\"1.0\""
        );
    }

    #[test]
    fn pre_encoded_values_sign_the_same() {
        let raw = "Hello Ladies + Gentlemen, a signed OAuth request!";
        assert_eq!(url_encode_strict(raw), escape_data_string(raw));
        assert_eq!(
            url_encode_strict(&escape_data_string(raw)),
            escape_data_string(raw)
        );
        assert_eq!(url_encode_strict("\n"), "%0A");
        assert_eq!(url_encode_strict("é"), "%C3%A9");
    }

    #[test]
    fn request_url_keeps_non_default_ports_only() {
        assert_eq!(
            construct_request_url("https://api.twitter.com:443/oauth/request_token?x=1").unwrap(),
            "https://api.twitter.com/oauth/request_token"
        );
        assert_eq!(
            construct_request_url("http://127.0.0.1:8080/a").unwrap(),
            "http://127.0.0.1:8080/a"
        );
    }

    #[test]
    fn nonces_are_sixteen_lowercase_alphanumerics() {
        let n = nonce();
        assert_eq!(n.len(), 16);
        assert!(n
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit()));
    }

    #[test]
    fn missing_consumer_key_is_reported() {
        let mut r = OAuthRequest::for_request_token("", "s", "http://cb");
        r.request_url = "https://api.twitter.com/oauth/request_token".into();
        assert_eq!(
            r.authorization_header(&[]).unwrap_err().0,
            "You must specify a consumer key"
        );
    }
}
