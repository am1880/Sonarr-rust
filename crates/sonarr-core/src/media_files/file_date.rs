//! Upstream `MediaFiles/UpdateEpisodeFileService.cs` and `FileDateType.cs`:
//! setting an episode file's modification time to the episode's air date.

use chrono::{DateTime, Local, NaiveDate, NaiveDateTime, NaiveTime, TimeZone, Utc};
use serde::{Deserialize, Serialize};

use crate::disk::path_ext::combine;
use crate::disk::DiskProvider;
use crate::models::{Episode, EpisodeFile, Series};

int_enum! {
    /// `FileDateType` (config `FileDate`).
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub enum FileDateType {
        #[default]
        None = 0,
        LocalAirDate = 1,
        UtcAirDate = 2,
    }
}

/// Upstream `ChangeFileDateForFile`: sets the file's mtime from the first
/// episode's air date. Returns whether the date was changed.
pub fn change_file_date_for_file(
    disk: &dyn DiskProvider,
    file_date: FileDateType,
    episode_file: &EpisodeFile,
    series: &Series,
    episodes: &[Episode],
) -> bool {
    let path = combine(&series.path, &episode_file.relative_path);
    let first = episodes.first();
    let air = AirDate {
        local: local_air_date(
            first.and_then(|e| e.air_date.as_deref()),
            series.air_time.as_deref(),
        ),
        utc: first.and_then(|e| e.air_date_utc),
    };
    change_file_date(disk, &path, air, file_date)
}

/// The air date of the first episode of a file, as the two `FileDate`
/// modes use it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct AirDate {
    /// `Episode.AirDate` + `Series.AirTime`, a wall-clock time without a
    /// zone (see [`local_air_date`]).
    pub local: Option<NaiveDateTime>,
    /// `Episode.AirDateUtc`.
    pub utc: Option<DateTime<Utc>>,
}

/// Upstream v4 `DateTime.TryParse(airDate + ' ' + airTime)`: the episode's
/// local air date and the series' air time (`"21:00"`). `None` when either
/// is missing or unreadable.
pub fn local_air_date(air_date: Option<&str>, air_time: Option<&str>) -> Option<NaiveDateTime> {
    let air_date = air_date.map(str::trim).filter(|d| !d.is_empty())?;
    let air_time = air_time.map(str::trim).filter(|t| !t.is_empty())?;
    let date = NaiveDate::parse_from_str(air_date, "%Y-%m-%d").ok()?;
    let time = ["%H:%M", "%H:%M:%S", "%I:%M %p", "%I:%M%p"]
        .iter()
        .find_map(|f| NaiveTime::parse_from_str(&air_time.to_uppercase(), f).ok())?;
    Some(date.and_time(time))
}

/// Upstream v4 private `ChangeFileDate` for one path.
///
/// - `LocalAirDate`: the local air date and air time, read as the server's
///   local time (`File.SetLastWriteTime` with an unspecified `DateTime`),
///   to the second.
/// - `UtcAirDate`: the UTC air date, keeping the old mtime's milliseconds.
pub fn change_file_date(
    disk: &dyn DiskProvider,
    path: &str,
    air: AirDate,
    file_date: FileDateType,
) -> bool {
    match file_date {
        FileDateType::LocalAirDate => {
            let Some(local) = air.local else {
                return false;
            };
            let date = Local
                .from_local_datetime(&local)
                .earliest()
                .map(|d| d.with_timezone(&Utc))
                .unwrap_or_else(|| Utc.from_utc_datetime(&local));
            change_file_date_to(disk, path, date, false)
        }
        FileDateType::UtcAirDate => match air.utc {
            Some(utc) => change_file_date_to(disk, path, utc, true),
            None => false,
        },
        FileDateType::None => false,
    }
}

/// Upstream `ChangeFileDateToLocalAirDate` / `ChangeFileDateToUtcAirDate`:
/// compares at second precision (`WithoutTicks`); the UTC variant keeps the
/// old mtime's milliseconds (`AddMilliseconds(oldLastWrite.Millisecond)`).
fn change_file_date_to(
    disk: &dyn DiskProvider,
    path: &str,
    date: DateTime<Utc>,
    keep_milliseconds: bool,
) -> bool {
    let old_last_write = match disk.file_get_last_write(path) {
        Ok(t) => t,
        Err(e) => {
            tracing::warn!("Unable to read date of file [{path}]: {e}");
            return false;
        }
    };

    let mut date = date;
    if !cfg!(windows) && date < DateTime::UNIX_EPOCH {
        tracing::debug!("Setting date of file to 1970-01-01 as actual airdate is before that time and will not be set properly");
        date = DateTime::UNIX_EPOCH;
    }

    if date.timestamp() == old_last_write.timestamp() {
        return false;
    }

    let mtime = if keep_milliseconds {
        let millis = old_last_write.timestamp_subsec_millis();
        DateTime::from_timestamp(date.timestamp(), millis * 1_000_000).unwrap_or(date)
    } else {
        DateTime::from_timestamp(date.timestamp(), 0).unwrap_or(date)
    };

    match disk.file_set_last_write_time(path, mtime) {
        Ok(()) => {
            tracing::debug!("Date of file [{path}] changed from '{old_last_write}' to '{mtime}'");
            true
        }
        Err(e) => {
            tracing::warn!("Unable to set date of file [{path}]: {e}");
            false
        }
    }
}

/// Upstream `WithTicksFrom`: `date` truncated to the second plus the
/// sub-second part of `other`.
pub fn with_subseconds_from(date: DateTime<Utc>, other: DateTime<Utc>) -> DateTime<Utc> {
    DateTime::from_timestamp(date.timestamp(), other.timestamp_subsec_nanos()).unwrap_or(date)
}
