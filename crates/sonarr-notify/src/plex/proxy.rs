//! Port of upstream `Plex/Server/PlexServerProxy.cs`.

use serde_json::Value;

use crate::common::transport;
use super::PlexServerSettings;
use crate::NotifyError;

/// A failure talking to Plex Media Server (upstream `PlexException` /
/// `PlexAuthenticationException`).
#[derive(Debug)]
pub(crate) enum PlexFailure {
    /// 401: the auth token is invalid.
    Auth,
    /// A Plex error (non-success status or error in the response).
    Plex {
        status: Option<u16>,
        message: String,
    },
    /// Anything else (transport, malformed response, ...).
    Unexpected(NotifyError),
}

impl From<PlexFailure> for NotifyError {
    fn from(f: PlexFailure) -> Self {
        match f {
            PlexFailure::Auth => NotifyError::Auth("Unauthorized - AuthToken is invalid".into()),
            PlexFailure::Plex {
                status: Some(status),
                message,
            } => NotifyError::HttpStatus { status, message },
            PlexFailure::Plex {
                status: None,
                message,
            } => NotifyError::Other(message),
            PlexFailure::Unexpected(e) => e,
        }
    }
}

/// A library section location.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PlexSectionLocation {
    pub id: i64,
    pub path: String,
}

/// A library section (`PlexSection`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PlexSection {
    pub id: i64,
    pub kind: String,
    pub language: Option<String>,
    pub locations: Vec<PlexSectionLocation>,
}

/// Case-insensitive object lookup (Newtonsoft deserialises
/// case-insensitively).
fn get<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
    let obj = value.as_object()?;
    obj.get(key).or_else(|| {
        obj.iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(key))
            .map(|(_, v)| v)
    })
}

fn as_int(value: Option<&Value>) -> i64 {
    match value {
        Some(Value::Number(n)) => n.as_i64().unwrap_or_default(),
        Some(Value::String(s)) => s.trim().parse().unwrap_or_default(),
        _ => 0,
    }
}

fn as_str(value: Option<&Value>) -> Option<String> {
    match value {
        Some(Value::String(s)) => Some(s.clone()),
        Some(Value::Number(n)) => Some(n.to_string()),
        _ => None,
    }
}

fn parse_json(body: &str) -> Result<Value, PlexFailure> {
    serde_json::from_str(body).map_err(|e| {
        PlexFailure::Unexpected(NotifyError::Other(format!(
            "Invalid response from Plex Media Server: {e}"
        )))
    })
}

fn parse_locations(value: Option<&Value>) -> Vec<PlexSectionLocation> {
    value
        .and_then(Value::as_array)
        .map(|locations| {
            locations
                .iter()
                .map(|l| PlexSectionLocation {
                    id: as_int(get(l, "id")),
                    path: as_str(get(l, "path")).unwrap_or_default(),
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Parses a `library/sections` response (current and legacy `_children`
/// formats), keeping only `show` sections.
pub(crate) fn parse_tv_sections(body: &str) -> Result<Vec<PlexSection>, PlexFailure> {
    let json = parse_json(body)?;
    let legacy = body.contains("_children");

    let sections = if legacy {
        get(&json, "_children")
    } else {
        get(&json, "MediaContainer").and_then(|c| get(c, "Directory"))
    };

    Ok(sections
        .and_then(Value::as_array)
        .map(|sections| {
            sections
                .iter()
                .map(|s| PlexSection {
                    id: as_int(get(s, "key")),
                    kind: as_str(get(s, "type")).unwrap_or_default(),
                    language: as_str(get(s, "language")),
                    locations: parse_locations(if legacy {
                        get(s, "_children")
                    } else {
                        get(s, "Location")
                    }),
                })
                .filter(|s| s.kind == "show")
                .collect()
        })
        .unwrap_or_default())
}

/// Parses an `identity` response's version.
pub(crate) fn parse_version(body: &str) -> Result<String, PlexFailure> {
    let json = parse_json(body)?;
    let container = if body.contains("_children") {
        Some(&json)
    } else {
        get(&json, "MediaContainer")
    };
    Ok(container
        .and_then(|c| as_str(get(c, "version")))
        .unwrap_or_default())
}

/// Upstream `CheckForError`.
pub(crate) fn check_for_error(body: &str) -> Result<(), PlexFailure> {
    if body.trim().is_empty() {
        return Ok(());
    }
    // Non-JSON bodies (e.g. empty XML replies to refresh) carry no error.
    let Ok(json) = serde_json::from_str::<Value>(body) else {
        return Ok(());
    };
    let container = if body.contains("_children") {
        Some(&json)
    } else {
        get(&json, "MediaContainer")
    };
    match container.and_then(|c| as_str(get(c, "error"))) {
        Some(error) if !error.trim().is_empty() => Err(PlexFailure::Plex {
            status: None,
            message: error,
        }),
        _ => Ok(()),
    }
}

/// HTTP access to a Plex Media Server.
#[derive(Debug, Clone)]
pub(crate) struct PlexServerProxy {
    pub client: reqwest::Client,
    pub client_identifier: String,
}

impl PlexServerProxy {
    fn request(
        &self,
        resource: &str,
        settings: &PlexServerSettings,
    ) -> Result<reqwest::RequestBuilder, PlexFailure> {
        let scheme = if settings.use_ssl { "https" } else { "http" };
        let url = format!(
            "{scheme}://{}:{}{}/{}",
            crate::common::to_url_host(&settings.host),
            settings.port,
            settings.url_base.trim_end_matches('/'),
            resource
        );
        let url = url::Url::parse(&url).map_err(|e| {
            PlexFailure::Unexpected(NotifyError::InvalidConfig(format!(
                "Invalid Plex Media Server URL: {e}"
            )))
        })?;

        let version = env!("CARGO_PKG_VERSION");
        let mut query: Vec<(&str, &str)> = vec![
            ("X-Plex-Client-Identifier", &self.client_identifier),
            ("X-Plex-Product", "Sonarr"),
            ("X-Plex-Platform", "Windows"),
            ("X-Plex-Platform-Version", "7"),
            ("X-Plex-Device-Name", "Sonarr"),
            ("X-Plex-Version", version),
        ];
        if !settings.auth_token.trim().is_empty() {
            query.push(("X-Plex-Token", &settings.auth_token));
        }

        Ok(self
            .client
            .get(url)
            .header(reqwest::header::ACCEPT, "application/json")
            .query(&query))
    }

    async fn process(&self, request: reqwest::RequestBuilder) -> Result<String, PlexFailure> {
        let response = request.send().await.map_err(|e| {
            let e = e.without_url();
            PlexFailure::Plex {
                status: None,
                message: format!("Unable to connect to Plex Media Server, {e}"),
            }
        })?;
        let status = response.status();
        if status == reqwest::StatusCode::UNAUTHORIZED {
            return Err(PlexFailure::Auth);
        }
        if !status.is_success() {
            return Err(PlexFailure::Plex {
                status: Some(status.as_u16()),
                message: format!(
                    "Unable to connect to Plex Media Server. Status Code: {}",
                    status.as_u16()
                ),
            });
        }
        response
            .text()
            .await
            .map_err(|e| PlexFailure::Unexpected(transport(e)))
    }

    pub(crate) async fn get_tv_sections(
        &self,
        settings: &PlexServerSettings,
    ) -> Result<Vec<PlexSection>, PlexFailure> {
        let body = self
            .process(self.request("library/sections", settings)?)
            .await?;
        check_for_error(&body)?;
        parse_tv_sections(&body)
    }

    pub(crate) async fn version(
        &self,
        settings: &PlexServerSettings,
    ) -> Result<String, PlexFailure> {
        let body = self.process(self.request("identity", settings)?).await?;
        check_for_error(&body)?;
        parse_version(&body)
    }

    pub(crate) async fn update(
        &self,
        section_id: i64,
        path: &str,
        settings: &PlexServerSettings,
    ) -> Result<(), PlexFailure> {
        let resource = format!("library/sections/{section_id}/refresh");
        let request = self.request(&resource, settings)?.query(&[("path", path)]);
        let body = self.process(request).await?;
        check_for_error(&body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_sections() {
        let body = r#"{"MediaContainer":{"size":2,"Directory":[
            {"key":"1","type":"show","language":"en","Location":[{"id":1,"path":"/tv"}]},
            {"key":"2","type":"movie","Location":[{"id":2,"path":"/movies"}]}]}}"#;
        let sections = parse_tv_sections(body).unwrap();
        assert_eq!(sections.len(), 1);
        assert_eq!(sections[0].id, 1);
        assert_eq!(sections[0].locations[0].path, "/tv");
    }

    #[test]
    fn parses_legacy_sections() {
        let body =
            r#"{"_children":[{"key":3,"type":"show","_children":[{"id":5,"path":"C:\\TV"}]}]}"#;
        let sections = parse_tv_sections(body).unwrap();
        assert_eq!(sections[0].id, 3);
        assert_eq!(sections[0].locations[0].path, "C:\\TV");
    }

    #[test]
    fn detects_errors() {
        assert!(check_for_error(r#"{"MediaContainer":{"error":"bad"}}"#).is_err());
        assert!(check_for_error(r#"{"MediaContainer":{"size":0}}"#).is_ok());
        assert!(check_for_error("").is_ok());
    }

    #[test]
    fn parses_identity() {
        let body =
            r#"{"MediaContainer":{"machineIdentifier":"x","version":"1.20.0.12345-abcdef"}}"#;
        assert_eq!(parse_version(body).unwrap(), "1.20.0.12345-abcdef");
    }
}
