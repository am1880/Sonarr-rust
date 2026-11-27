//! The OAuth pieces Trakt, Simkl and MyAnimeList share: the sign-in URL
//! (`startOAuth`), the token hand-back (`getOAuthToken`) and the token
//! renewal through Servarr's auth service.

use std::collections::HashMap;

use chrono::{DateTime, Duration, Utc};
use reqwest::Url;
use serde::Deserialize;
use serde_json::{json, Value};

use super::http::{execute, ListRequest, ACCEPT_JSON};
use super::model::{ImportListError, ImportListResult};

/// A query parameter (case-insensitive name, like upstream's routing).
pub(crate) fn query<'a>(query: &'a HashMap<String, String>, key: &str) -> Option<&'a str> {
    query
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(key))
        .map(|(_, v)| v.as_str())
}

pub(crate) fn required<'a>(q: &'a HashMap<String, String>, key: &str) -> ImportListResult<&'a str> {
    query(q, key).ok_or_else(|| ImportListError::BadRequest(format!("QueryParam {key} invalid.")))
}

/// `startOAuth`: `{ "oauthUrl": .. }` with the UI's callback URL as `state`.
pub(crate) fn start(
    authorize_url: &str,
    client_id: Option<&str>,
    redirect_uri: &str,
    q: &HashMap<String, String>,
) -> ImportListResult<Value> {
    let mut url = Url::parse(authorize_url)
        .map_err(|e| ImportListError::Other(format!("Invalid URL: {e}")))?;
    {
        let mut pairs = url.query_pairs_mut();
        if let Some(id) = client_id {
            pairs
                .append_pair("client_id", id)
                .append_pair("response_type", "code");
            pairs.append_pair("redirect_uri", redirect_uri);
            pairs.append_pair("state", query(q, "callbackUrl").unwrap_or_default());
        } else {
            pairs.append_pair("state", query(q, "callbackUrl").unwrap_or_default());
            pairs.append_pair("redirect_uri", redirect_uri);
        }
    }
    Ok(json!({ "oauthUrl": url.as_str() }))
}

/// The tokens the auth service redirected back with (`getOAuthToken`).
pub(crate) struct ReturnedToken {
    pub access_token: String,
    pub refresh_token: Option<String>,
    pub expires: DateTime<Utc>,
}

pub(crate) fn returned_token(q: &HashMap<String, String>) -> ImportListResult<ReturnedToken> {
    let expires_in: i64 = required(q, "expires_in")?
        .trim()
        .parse()
        .map_err(|_| ImportListError::BadRequest("QueryParam expires_in invalid.".into()))?;
    Ok(ReturnedToken {
        access_token: required(q, "access_token")?.to_string(),
        refresh_token: query(q, "refresh_token").map(str::to_string),
        expires: Utc::now() + Duration::seconds(expires_in),
    })
}

/// A `DateTime` as upstream's JSON writes it.
pub(crate) fn json_date(dt: DateTime<Utc>) -> String {
    dt.format("%Y-%m-%dT%H:%M:%S%.7fZ").to_string()
}

/// Upstream `RefreshRequestResponse`.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct Renewed {
    pub access_token: Option<String>,
    pub expires_in: i64,
    pub refresh_token: Option<String>,
}

/// `GET {renew_url}?refresh_token=..`; HTTP failures are logged and give
/// `None`, as upstream ignores them.
pub(crate) async fn renew(
    client: &reqwest::Client,
    renew_url: Url,
    refresh_token: &str,
    service: &str,
) -> ImportListResult<Option<Renewed>> {
    let mut url = renew_url;
    url.query_pairs_mut()
        .append_pair("refresh_token", refresh_token);
    match execute(client, &ListRequest::get(url, ACCEPT_JSON)).await {
        Ok(response) => Ok(serde_json::from_str(&response.content).ok()),
        Err(ImportListError::Http { .. } | ImportListError::TooManyRequests { .. }) => {
            tracing::warn!("Error refreshing {service} access token");
            Ok(None)
        }
        Err(e) => Err(e),
    }
}
