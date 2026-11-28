//! `Sonarr.Api.V3/Calendar/CalendarController.cs` (`GET /calendar`,
//! `GET /calendar/{id}`) and `CalendarFeedController.cs`
//! (`GET /feed/v3/calendar/sonarr.ics`).

use std::collections::BTreeMap;
use std::fmt::Write as _;

use axum::extract::State;
use axum::http::{header, HeaderMap, HeaderValue, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::Router;
use chrono::{DateTime, Duration, Local, NaiveTime, TimeZone, Utc};
use sonarr_core::ids::{EpisodeId, SeriesId};
use sonarr_core::models::{Episode, Series, SeriesType};
use sonarr_core::services::episodes::EpisodeService;

use super::common::{episode_resource_with, episode_resources, Includes};
use crate::auth::has_valid_api_key;
use crate::error::{ApiError, ApiResult};
use crate::extract::IdPath;
use crate::json::{parse_utc, ApiJson};
use crate::query::{invalid_value, QueryParams};
use crate::resources::EpisodeResource;
use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/calendar", get(list))
        .route("/calendar/{id}", get(get_by_id))
}

/// The iCal feed; mounted without the API-key route layer because it lives
/// outside `/api`; the key (query `apikey` or `X-Api-Key`) is checked here.
pub fn feed_routes() -> Router<AppState> {
    Router::new()
        .route("/feed/v3/calendar/sonarr.ics", get(feed))
        .route("/feed/v3/calendar/Sonarr.ics", get(feed))
}

/// `DateTime.Today` (local midnight) as UTC.
fn today() -> DateTime<Utc> {
    let now = Local::now();
    let midnight = now.date_naive().and_time(NaiveTime::MIN);
    Local
        .from_local_datetime(&midnight)
        .earliest()
        .map(|d| d.with_timezone(&Utc))
        .unwrap_or_else(|| now.with_timezone(&Utc))
}

fn date_param(q: &QueryParams, key: &str) -> ApiResult<Option<DateTime<Utc>>> {
    match q.get(key).map(str::trim) {
        None | Some("") => Ok(None),
        Some(v) => parse_utc(v).map(Some).ok_or_else(|| invalid_value(key, v)),
    }
}

/// Episodes between the dates whose series exist and match the tags.
async fn calendar_episodes(
    service: &EpisodeService,
    start: DateTime<Utc>,
    end: DateTime<Utc>,
    unmonitored: bool,
    tags: Option<&str>,
) -> ApiResult<(Vec<Episode>, BTreeMap<SeriesId, Series>)> {
    let episodes = service.between_dates(start, end, unmonitored).await?;
    let series_ids: Vec<SeriesId> = episodes.iter().map(|e| e.series_id).collect();
    let series = service.series_for(&series_ids).await?;
    let tags = service.parse_tags(tags).await?;
    let result = episodes
        .into_iter()
        .filter(|e| {
            series.get(&e.series_id).is_some_and(|s| {
                tags.is_empty() || tags.iter().any(|t| s.tags.iter().any(|st| st.get() == *t))
            })
        })
        .collect();
    Ok((result, series))
}

async fn list(
    State(state): State<AppState>,
    q: QueryParams,
) -> ApiResult<ApiJson<Vec<EpisodeResource>>> {
    let ctx = state.core()?;
    let start = date_param(&q, "start")?.unwrap_or_else(today);
    let end = date_param(&q, "end")?.unwrap_or_else(|| today() + Duration::days(2));
    let unmonitored = q.bool("unmonitored", false)?;
    let includes = Includes {
        series: q.bool("includeSeries", false)?,
        episode_file: q.bool("includeEpisodeFile", false)?,
        images: q.bool("includeEpisodeImages", false)?,
    };
    let service = EpisodeService::new(ctx);
    let (episodes, series) =
        calendar_episodes(&service, start, end, unmonitored, q.get("tags")).await?;
    let mut resources =
        episode_resources(ctx, &episodes, series, BTreeMap::new(), includes).await?;
    resources.sort_by_key(|r| r.air_date_utc);
    Ok(ApiJson::ok(resources))
}

async fn get_by_id(
    State(state): State<AppState>,
    IdPath(id): IdPath,
) -> ApiResult<ApiJson<EpisodeResource>> {
    let ctx = state.core()?;
    let episode = EpisodeService::new(ctx).get(EpisodeId::new(id)).await?;
    Ok(ApiJson::ok(
        episode_resource_with(ctx, &episode, Includes::ALL).await?,
    ))
}

async fn feed(
    State(state): State<AppState>,
    uri: Uri,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    if !has_valid_api_key(&state.config(), uri.query(), &headers) {
        return Ok(StatusCode::UNAUTHORIZED.into_response());
    }
    let ctx = state.core()?;
    let q = QueryParams::parse(uri.query());
    let past_days: i64 = q.parse_opt("pastDays")?.unwrap_or(7);
    let future_days: i64 = q.parse_opt("futureDays")?.unwrap_or(28);
    let unmonitored = q.bool("unmonitored", false)?;
    let premieres_only = q.bool("premieresOnly", false)?;
    let as_all_day = q.bool("asAllDay", false)?;

    let start = today() - Duration::days(past_days);
    let end = today() + Duration::days(future_days);
    let service = EpisodeService::new(ctx);
    let (episodes, series) =
        calendar_episodes(&service, start, end, unmonitored, q.get("tags")).await?;

    let body = ical_feed(&episodes, &series, premieres_only, as_all_day, Utc::now());
    let mut response = body.into_response();
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/calendar; charset=utf-8"),
    );
    Ok(response)
}

/// RFC 5545 TEXT escaping.
fn escape_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            ';' => out.push_str("\\;"),
            ',' => out.push_str("\\,"),
            '\n' => out.push_str("\\n"),
            '\r' => {}
            other => out.push(other),
        }
    }
    out
}

/// Appends a content line folded as Ical.Net 4 (upstream's serialiser)
/// folds it: every physical line, the continuation's leading space
/// included, holds at most 74 UTF-16 code units (counted in characters,
/// not octets, as a real Sonarr 4.0.20 writes its feed). A line of up to
/// 75 units is left whole.
fn push_line(out: &mut String, line: &str) {
    const LIMIT: usize = 74;
    if line.encode_utf16().count() <= LIMIT + 1 {
        out.push_str(line);
        out.push_str("\r\n");
        return;
    }
    let mut current = 0;
    for c in line.chars() {
        if current + c.len_utf16() > LIMIT {
            out.push_str("\r\n ");
            current = 1;
        }
        out.push(c);
        current += c.len_utf16();
    }
    out.push_str("\r\n");
}

fn ical_utc(dt: &DateTime<Utc>) -> String {
    dt.format("%Y%m%dT%H%M%SZ").to_string()
}

/// Builds the calendar upstream builds with Ical.Net.
pub fn ical_feed(
    episodes: &[Episode],
    series: &BTreeMap<SeriesId, Series>,
    premieres_only: bool,
    as_all_day: bool,
    now: DateTime<Utc>,
) -> String {
    let mut out = String::new();
    let name = "Sonarr TV Schedule";
    // Upstream's header, Ical.Net's default product id included.
    push_line(&mut out, "BEGIN:VCALENDAR");
    push_line(&mut out, &format!("NAME:{name}"));
    push_line(
        &mut out,
        "PRODID:-//github.com/ical-org/ical.net//NONSGML ical.net 4.0//EN",
    );
    push_line(&mut out, "VERSION:2.0");
    push_line(&mut out, &format!("X-WR-CALNAME:{name}"));

    let mut ordered: Vec<&Episode> = episodes
        .iter()
        .filter(|e| e.air_date_utc.is_some())
        .collect();
    ordered.sort_by_key(|e| e.air_date_utc);

    for episode in ordered {
        let (Some(series), Some(air)) = (series.get(&episode.series_id), episode.air_date_utc)
        else {
            continue;
        };
        if premieres_only && (episode.season_number == 0 || episode.episode_number != 1) {
            continue;
        }

        push_line(&mut out, "BEGIN:VEVENT");
        if let Some(network) = series.network.as_deref().filter(|n| !n.is_empty()) {
            push_line(&mut out, &format!("CATEGORIES:{}", escape_text(network)));
        }
        if let Some(overview) = episode.overview.as_deref().filter(|o| !o.is_empty()) {
            push_line(&mut out, &format!("DESCRIPTION:{}", escape_text(overview)));
        }
        if as_all_day {
            let local = air.with_timezone(&Local).date_naive();
            push_line(
                &mut out,
                &format!("DTSTART;VALUE=DATE:{}", local.format("%Y%m%d")),
            );
        } else {
            let end = air + Duration::minutes(i64::from(series.runtime));
            push_line(&mut out, &format!("DTEND:{}", ical_utc(&end)));
        }
        push_line(&mut out, &format!("DTSTAMP:{}", ical_utc(&now)));
        if !as_all_day {
            push_line(&mut out, &format!("DTSTART:{}", ical_utc(&air)));
        }
        push_line(&mut out, "SEQUENCE:0");
        push_line(
            &mut out,
            if episode.has_file() {
                "STATUS:CONFIRMED"
            } else {
                "STATUS:TENTATIVE"
            },
        );
        let mut summary = String::new();
        match series.series_type {
            SeriesType::Daily => {
                let _ = write!(summary, "{} - {}", series.title, episode.title);
            }
            _ => {
                let _ = write!(
                    summary,
                    "{} - {}x{:02} - {}",
                    series.title, episode.season_number, episode.episode_number, episode.title
                );
            }
        }
        push_line(&mut out, &format!("SUMMARY:{}", escape_text(&summary)));
        push_line(&mut out, &format!("UID:NzbDrone_episode_{}", episode.id));
        push_line(&mut out, "END:VEVENT");
    }

    push_line(&mut out, "END:VCALENDAR");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folds_long_lines_and_escapes() {
        let mut out = String::new();
        push_line(&mut out, &"a".repeat(80));
        assert_eq!(out, format!("{}\r\n {}\r\n", "a".repeat(74), "a".repeat(6)));
        // Folded by characters, not octets, as in a real Sonarr 4.0.20 feed
        // (where a line holding a right single quote is 76 octets long).
        let mut out = String::new();
        let line = format!("DESCRIPTION:{}\u{2019}{}", "x".repeat(60), "y".repeat(20));
        push_line(&mut out, &line);
        let first = out.split("\r\n").next().unwrap();
        assert_eq!(first.chars().count(), 74);
        assert_eq!(first.len(), 76);
        // Exactly 75 characters stay on one line.
        let mut out = String::new();
        push_line(&mut out, &"b".repeat(75));
        assert_eq!(out, format!("{}\r\n", "b".repeat(75)));
        assert_eq!(escape_text("a,b;c\\d\ne"), "a\\,b\\;c\\\\d\\ne");
    }
}
