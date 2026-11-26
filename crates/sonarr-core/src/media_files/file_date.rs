//! Upstream `MediaFiles/UpdateEpisodeFileService.cs` and `FileDateType.cs`:
//! setting an episode file's modification time to the episode's air date.

use chrono::{DateTime, Local, TimeZone, Utc};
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
    let air_date_utc = episodes.first().and_then(|e| e.air_date_utc);
    change_file_date(disk, &path, air_date_utc, file_date)
}

/// Upstream private `ChangeFileDate` for one path.
pub fn change_file_date(
    disk: &dyn DiskProvider,
    path: &str,
    air_date_utc: Option<DateTime<Utc>>,
    file_date: FileDateType,
) -> bool {
    let Some(air_date_utc) = air_date_utc else {
        return false;
    };

    match file_date {
        FileDateType::LocalAirDate => change_file_date_to(disk, path, air_date_utc),
        // Intentionally treat the UTC wall-clock time as local time, per user
        // preference (the file shows the UTC air time in a local listing).
        FileDateType::UtcAirDate => {
            let as_local = Local
                .from_local_datetime(&air_date_utc.naive_utc())
                .earliest()
                .map(|d| d.with_timezone(&Utc))
                .unwrap_or(air_date_utc);
            change_file_date_to(disk, path, as_local)
        }
        FileDateType::None => false,
    }
}

/// Upstream `ChangeFileDateToLocalDate`, with instants instead of local
/// `DateTime`s: compares at second precision and keeps the old mtime's
/// sub-second part (Sonarr issue 7228).
fn change_file_date_to(disk: &dyn DiskProvider, path: &str, date: DateTime<Utc>) -> bool {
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

    let mtime = with_subseconds_from(date, old_last_write);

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
