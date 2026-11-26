//! Ports of upstream develop's migrations that stable Sonarr v4 (schema 217)
//! does not have: 207, 208 and 218..=241 (`MainDbUpgrade` only; none of them
//! touches `logs.db`).
//!
//! Each function reproduces the FluentMigrator expressions of the C# class
//! named after it, in order, including its `Execute.WithConnection` /
//! `Execute.Sql` data conversions. Where upstream's C# would throw on a
//! malformed row (and so abort its own upgrade), we return an error and the
//! whole upgrade is rolled back.

use std::collections::HashMap;

use sqlx::{Row, SqliteConnection};

use super::json::{self, Object, Value};
use super::schema_ops::{add_column, alter_column, create_index, delete_column, exec, Column};
use crate::error::{DbError, DbResult};

fn bad(column: &'static str, message: String) -> DbError {
    DbError::InvalidValue { column, message }
}

fn parse_object(text: &str, column: &'static str, id: i64) -> DbResult<Object> {
    match json::parse(text) {
        Ok(Value::Object(o)) => Ok(o),
        Ok(_) => Err(bad(column, format!("row {id}: JSON is not an object"))),
        Err(e) => Err(bad(column, format!("row {id}: invalid JSON: {e}"))),
    }
}

/// Newtonsoft `JToken.Value<int?>()`.
fn newtonsoft_int(value: &Value, column: &'static str, id: i64) -> DbResult<Option<i64>> {
    let fail = || bad(column, format!("row {id}: {value:?} is not an integer"));
    match value {
        Value::Null => Ok(None),
        Value::Bool(b) => Ok(Some(i64::from(*b))),
        Value::Number(raw) => match value.as_integer() {
            Some(n) => Ok(Some(n)),
            None => {
                // Convert.ToInt32(double): banker's rounding.
                let f: f64 = raw.parse().map_err(|_| fail())?;
                let r = f.round_ties_even();
                if r >= f64::from(i32::MIN) && r <= f64::from(i32::MAX) {
                    // In range by the check above.
                    #[allow(clippy::cast_possible_truncation)]
                    Ok(Some(r as i64))
                } else {
                    Err(fail())
                }
            }
        },
        Value::String(s) => s
            .trim()
            .parse::<i32>()
            .map(|n| Some(i64::from(n)))
            .map_err(|_| fail()),
        Value::Array(_) | Value::Object(_) => Err(fail()),
    }
}

// ---------------------------------------------------------------- 207

/// `add_size_to_quality_profiles`: copy each quality's Min/Max/Preferred size
/// from `QualityDefinitions` into every quality profile item, then drop the
/// three columns from `QualityDefinitions`.
pub(crate) async fn add_size_to_quality_profiles(conn: &mut SqliteConnection) -> DbResult<()> {
    const COLUMN: &str = "QualityProfiles.Items";

    let mut sizes: HashMap<i64, [Option<f64>; 3]> = HashMap::new();
    let rows = sqlx::query(
        r#"SELECT "Quality", "MinSize", "MaxSize", "PreferredSize" FROM "QualityDefinitions""#,
    )
    .fetch_all(&mut *conn)
    .await?;
    for row in rows {
        let quality: i64 = row.try_get(0)?;
        let mut s = [None; 3];
        for (n, slot) in s.iter_mut().enumerate() {
            *slot = read_nullable_double(&row, n + 1)?;
        }
        if sizes.insert(quality, s).is_some() {
            return Err(bad(
                "QualityDefinitions.Quality",
                format!("quality {quality} is defined twice"),
            ));
        }
    }

    let profiles = sqlx::query(r#"SELECT "Id", "Items" FROM "QualityProfiles""#)
        .fetch_all(&mut *conn)
        .await?;
    let mut updates = Vec::with_capacity(profiles.len());
    for row in profiles {
        let id: i64 = row.try_get(0)?;
        let items: Option<String> = row.try_get(1)?;
        let items = items.ok_or_else(|| bad(COLUMN, format!("row {id}: NULL")))?;
        let items = match json::parse(&items) {
            Ok(Value::Array(a)) => a,
            Ok(_) => return Err(bad(COLUMN, format!("row {id}: not a JSON array"))),
            Err(e) => return Err(bad(COLUMN, format!("row {id}: invalid JSON: {e}"))),
        };
        let mut out = Vec::with_capacity(items.len());
        for item in &items {
            let mut item = ProfileItem207::read(item, id)?;
            item.set_sizes(&sizes);
            if let Some(children) = item.items.as_mut() {
                for child in children {
                    child.set_sizes(&sizes);
                }
            }
            out.push(item.to_value());
        }
        updates.push((id, json::to_newtonsoft_indented(&Value::Array(out))));
    }
    for (id, items) in updates {
        sqlx::query(r#"UPDATE "QualityProfiles" SET "Items" = ? WHERE "Id" = ?"#)
            .bind(items)
            .bind(id)
            .execute(&mut *conn)
            .await?;
    }

    for column in ["MinSize", "MaxSize", "PreferredSize"] {
        delete_column(conn, "QualityDefinitions", column).await?;
    }
    Ok(())
}

/// `double.TryParse(reader.GetValue(i).ToString(), out v) ? v : null`.
fn read_nullable_double(row: &sqlx::sqlite::SqliteRow, index: usize) -> DbResult<Option<f64>> {
    use sqlx::{TypeInfo, ValueRef};
    let raw = row.try_get_raw(index)?;
    if raw.is_null() {
        return Ok(None);
    }
    let kind = raw.type_info().name().to_owned();
    Ok(match kind.as_str() {
        "INTEGER" => {
            let v: i64 = row.try_get(index)?;
            // Sizes are small; the conversion is exact for them.
            #[allow(clippy::cast_precision_loss)]
            Some(v as f64)
        }
        "REAL" => Some(row.try_get::<f64, _>(index)?),
        _ => row
            .try_get::<String, _>(index)
            .ok()
            .and_then(|s| s.trim().parse::<f64>().ok()),
    })
}

/// Upstream's `ProfileItem207`, which items are deserialised into and
/// serialised back from (so unknown properties are dropped and the property
/// order becomes the class's).
struct ProfileItem207 {
    id: i64,
    name: Option<String>,
    quality: Option<i64>,
    items: Option<Vec<ProfileItem207>>,
    allowed: bool,
    min_size: Option<f64>,
    max_size: Option<f64>,
    preferred_size: Option<f64>,
}

impl ProfileItem207 {
    fn read(value: &Value, profile: i64) -> DbResult<Self> {
        const COLUMN: &str = "QualityProfiles.Items";
        let fail = |what: &str| bad(COLUMN, format!("profile {profile}: {what}"));
        let Value::Object(obj) = value else {
            return Err(fail("item is not an object"));
        };
        // Newtonsoft matches property names case-insensitively.
        let get = |k: &str| obj.get_ci(k).filter(|v| **v != Value::Null);
        let int = |k: &str| -> DbResult<Option<i64>> {
            match get(k) {
                None => Ok(None),
                Some(v) => v
                    .as_integer()
                    .map(Some)
                    .ok_or_else(|| fail(&format!("{k} is not an integer"))),
            }
        };
        let double = |k: &str| -> DbResult<Option<f64>> {
            match get(k) {
                None => Ok(None),
                Some(Value::Number(raw)) => raw
                    .parse()
                    .map(Some)
                    .map_err(|_| fail(&format!("{k} is not a number"))),
                Some(_) => Err(fail(&format!("{k} is not a number"))),
            }
        };
        let name = match get("name") {
            None => None,
            Some(Value::String(s)) => Some(s.clone()),
            Some(_) => return Err(fail("name is not a string")),
        };
        let allowed = match get("allowed") {
            None => false,
            Some(Value::Bool(b)) => *b,
            Some(_) => return Err(fail("allowed is not a boolean")),
        };
        let items = match get("items") {
            None => None,
            Some(Value::Array(children)) => Some(
                children
                    .iter()
                    .map(|c| ProfileItem207::read(c, profile))
                    .collect::<DbResult<Vec<_>>>()?,
            ),
            Some(_) => return Err(fail("items is not an array")),
        };
        Ok(ProfileItem207 {
            id: int("id")?.unwrap_or(0),
            name,
            quality: int("quality")?,
            items,
            allowed,
            min_size: double("minSize")?,
            max_size: double("maxSize")?,
            preferred_size: double("preferredSize")?,
        })
    }

    fn set_sizes(&mut self, sizes: &HashMap<i64, [Option<f64>; 3]>) {
        if let Some([min, max, preferred]) = self.quality.and_then(|q| sizes.get(&q)) {
            self.min_size = *min;
            self.max_size = *max;
            self.preferred_size = *preferred;
        }
    }

    /// Newtonsoft with `NullValueHandling.Ignore`; `Id` additionally has
    /// `DefaultValueHandling.Ignore`.
    fn to_value(&self) -> Value {
        let mut o = Object::default();
        if self.id != 0 {
            o.set("id", Value::int(self.id));
        }
        if let Some(n) = &self.name {
            o.set("name", Value::String(n.clone()));
        }
        if let Some(q) = self.quality {
            o.set("quality", Value::int(q));
        }
        if let Some(items) = &self.items {
            o.set(
                "items",
                Value::Array(items.iter().map(ProfileItem207::to_value).collect()),
            );
        }
        o.set("allowed", Value::Bool(self.allowed));
        for (key, v) in [
            ("minSize", self.min_size),
            ("maxSize", self.max_size),
            ("preferredSize", self.preferred_size),
        ] {
            if let Some(v) = v {
                o.set(key, Value::Number(json::newtonsoft_double(v)));
            }
        }
        Value::Object(o)
    }
}

// ---------------------------------------------------------------- 208

/// `metadata_translations`: series language / original title columns, the
/// `SeriesTranslations` table, and a forced metadata refresh of every series.
pub(crate) async fn metadata_translations(conn: &mut SqliteConnection) -> DbResult<()> {
    add_column(conn, "ImportLists", r#""Language" INTEGER DEFAULT 1"#).await?;
    add_column(conn, "Series", r#""Language" INTEGER DEFAULT 1"#).await?;
    add_column(conn, "Series", r#""OriginalTitle" TEXT"#).await?;
    add_column(conn, "Series", r#""CleanOriginalTitle" TEXT"#).await?;
    add_column(conn, "Series", r#""SeasonType" TEXT DEFAULT 'official'"#).await?;
    add_column(conn, "Series", r#""SeasonTypes" TEXT DEFAULT '[]'"#).await?;
    create_index(
        conn,
        "IX_Series_CleanOriginalTitle",
        "Series",
        &[("CleanOriginalTitle", false)],
        false,
    )
    .await?;
    exec(
        conn,
        r#"CREATE TABLE "SeriesTranslations" ("Id" INTEGER PRIMARY KEY AUTOINCREMENT NOT NULL, "SeriesId" INTEGER NOT NULL, "Title" TEXT, "CleanTitle" TEXT, "Overview" TEXT, "Language" INTEGER NOT NULL)"#,
    )
    .await?;
    create_index(
        conn,
        "IX_SeriesTranslations_SeriesId",
        "SeriesTranslations",
        &[("SeriesId", false)],
        false,
    )
    .await?;
    exec(
        conn,
        r#"UPDATE "Series" SET "LastInfoSync" = '2026-01-01 00:00:00'"#,
    )
    .await
}

// ---------------------------------------------------------------- 218

/// `telegram_link_preview`: derive the new `linkPreview` setting of every
/// Telegram connection from its `metadataLinks`: the first link that is not
/// TheTVDB (1), else None (-1).
pub(crate) async fn telegram_link_preview(conn: &mut SqliteConnection) -> DbResult<()> {
    const COLUMN: &str = "Notifications.Settings";
    let rows = sqlx::query(
        r#"SELECT "Id", "Settings" FROM "Notifications" WHERE "Implementation" = 'Telegram'"#,
    )
    .fetch_all(&mut *conn)
    .await?;
    let mut updates = Vec::with_capacity(rows.len());
    for row in rows {
        let id: i64 = row.try_get(0)?;
        let settings: Option<String> = row.try_get(1)?;
        let settings = settings.ok_or_else(|| bad(COLUMN, format!("row {id}: NULL")))?;
        let mut settings = parse_object(&settings, COLUMN, id)?;
        let preview = match settings.get("metadataLinks") {
            Some(Value::Array(links)) => {
                let mut found = None;
                for link in links {
                    if newtonsoft_int(link, COLUMN, id)? != Some(1) {
                        found = Some(link.clone());
                        break;
                    }
                }
                found.unwrap_or_else(|| Value::int(-1))
            }
            _ => Value::int(-1),
        };
        settings.set("linkPreview", preview);
        updates.push((id, json::to_newtonsoft_indented(&Value::Object(settings))));
    }
    for (id, settings) in updates {
        sqlx::query(r#"UPDATE "Notifications" SET "Settings" = ? WHERE "Id" = ?"#)
            .bind(settings)
            .bind(id)
            .execute(&mut *conn)
            .await?;
    }
    Ok(())
}

// ---------------------------------------------------------------- 219

/// `nzb_su_url_to_nzb_life`: the nzb.su indexer moved to nzb.life.
pub(crate) async fn nzb_su_url_to_nzb_life(conn: &mut SqliteConnection) -> DbResult<()> {
    // Verbatim, including upstream's missing spaces before WHERE / AND.
    exec(
        conn,
        "UPDATE \"Indexers\" SET \"Settings\" = replace(\"Settings\", '//api.nzb.su', '//api.nzb.life')\
         WHERE \"Implementation\" = 'Newznab'\
         AND \"Settings\" LIKE '%//api.nzb.su%'",
    )
    .await
}

// ---------------------------------------------------------------- 220

/// `enable_season_pack_seeding_goal`: indexers that already had a season-pack
/// seed time get `seasonPackSeedGoal = 1` (ratio) and their seed ratio copied
/// to `seasonPackSeedRatio`.
pub(crate) async fn enable_season_pack_seeding_goal(conn: &mut SqliteConnection) -> DbResult<()> {
    const COLUMN: &str = "Indexers.Settings";
    let rows = sqlx::query(r#"SELECT "Id", "Settings" FROM "Indexers""#)
        .fetch_all(&mut *conn)
        .await?;
    let mut updates = Vec::new();
    for row in rows {
        let id: i64 = row.try_get(0)?;
        let settings: Option<String> = row.try_get(1)?;
        let settings = settings.ok_or_else(|| bad(COLUMN, format!("row {id}: NULL")))?;
        // Json.Deserialize<Dictionary<string, object>>: nested objects become
        // JObjects; ToJson() camel-cases the dictionary's own keys.
        let mut settings = parse_object(&settings, COLUMN, id)?;
        let Some(Value::Object(seed)) = settings.get_mut("seedCriteria") else {
            continue;
        };
        // `seedCriteria["x"] != null` is true for a property holding JSON null.
        if seed.get("seasonPackSeedTime").is_none() {
            continue;
        }
        seed.set("seasonPackSeedGoal", Value::int(1));
        if let Some(ratio) = seed.get("seedRatio").cloned() {
            seed.set("seasonPackSeedRatio", ratio);
        }
        let camel = Object(
            settings
                .0
                .into_iter()
                .map(|(k, v)| (json::newtonsoft_camel_case(&k), v))
                .collect(),
        );
        updates.push((id, json::to_newtonsoft_indented(&Value::Object(camel))));
    }
    for (id, settings) in updates {
        sqlx::query(r#"UPDATE "Indexers" SET "Settings" = ? WHERE "Id" = ?"#)
            .bind(settings)
            .bind(id)
            .execute(&mut *conn)
            .await?;
    }
    Ok(())
}

// ---------------------------------------------------------------- 221, 223

/// `add_exclusion_tags_to_release_profiles`.
pub(crate) async fn add_exclusion_tags_to_release_profiles(
    conn: &mut SqliteConnection,
) -> DbResult<()> {
    add_column(
        conn,
        "ReleaseProfiles",
        r#""ExcludedTags" TEXT NOT NULL DEFAULT '[]'"#,
    )
    .await
}

/// `add_source_to_blocklist`.
pub(crate) async fn add_source_to_blocklist(conn: &mut SqliteConnection) -> DbResult<()> {
    add_column(conn, "Blocklist", r#""Source" TEXT"#).await
}

// ---------------------------------------------------------------- 224

/// `release_profile_indexer_ids`: the single `IndexerId` (0 = any) becomes
/// the `IndexerIds` list.
pub(crate) async fn release_profile_indexer_ids(conn: &mut SqliteConnection) -> DbResult<()> {
    add_column(
        conn,
        "ReleaseProfiles",
        r#""IndexerIds" TEXT NOT NULL DEFAULT '[]'"#,
    )
    .await?;

    let rows = sqlx::query(r#"SELECT "Id", "IndexerId" FROM "ReleaseProfiles""#)
        .fetch_all(&mut *conn)
        .await?;
    let mut updates = Vec::with_capacity(rows.len());
    for row in rows {
        let id: i64 = row.try_get(0)?;
        let indexer: Option<i64> = row.try_get(1)?;
        let indexer =
            indexer.ok_or_else(|| bad("ReleaseProfiles.IndexerId", format!("row {id}: NULL")))?;
        let ids = if indexer > 0 {
            vec![Value::int(indexer)]
        } else {
            Vec::new()
        };
        updates.push((id, json::to_newtonsoft_indented(&Value::Array(ids))));
    }
    for (id, ids) in updates {
        sqlx::query(r#"UPDATE "ReleaseProfiles" SET "IndexerIds" = ? WHERE "Id" = ?"#)
            .bind(ids)
            .bind(id)
            .execute(&mut *conn)
            .await?;
    }

    delete_column(conn, "ReleaseProfiles", "IndexerId").await
}

// ---------------------------------------------------------------- 225

const MEDIA_INFO: &str = "EpisodeFiles.MediaInfo";

enum MediaInfoChange {
    Keep,
    Clear,
    Set(String),
}

/// `mediainfo_multiple_streams`: the single audio track's fields and the
/// language lists become `audioStreams` / `subtitleStreams` arrays.
pub(crate) async fn mediainfo_multiple_streams(conn: &mut SqliteConnection) -> DbResult<()> {
    let mut last_id = 0i64;
    loop {
        let rows = sqlx::query(
            r#"SELECT "Id", "MediaInfo" FROM "EpisodeFiles" WHERE "MediaInfo" IS NOT NULL AND "Id" > ? ORDER BY "Id" LIMIT 1000"#,
        )
        .bind(last_id)
        .fetch_all(&mut *conn)
        .await?;
        let Some(last) = rows.last() else {
            break;
        };
        last_id = last.try_get(0)?;

        let mut updates = Vec::new();
        for row in &rows {
            let id: i64 = row.try_get(0)?;
            let text: String = row.try_get(1)?;
            if text.trim().is_empty() {
                continue;
            }
            match migrate_media_info(&text, id)? {
                MediaInfoChange::Keep => {}
                MediaInfoChange::Clear => updates.push((id, None)),
                MediaInfoChange::Set(s) => updates.push((id, Some(s))),
            }
        }
        for (id, media_info) in updates {
            sqlx::query(r#"UPDATE "EpisodeFiles" SET "MediaInfo" = ? WHERE "Id" = ?"#)
                .bind(media_info)
                .bind(id)
                .execute(&mut *conn)
                .await?;
        }
    }
    Ok(())
}

fn migrate_media_info(text: &str, id: i64) -> DbResult<MediaInfoChange> {
    let mut info = match json::parse(text) {
        Ok(Value::Object(o)) => o,
        // JsonSerializer.Deserialize<JsonObject>("null") returns null, and
        // upstream then dereferences it.
        Ok(Value::Null) => {
            return Err(bad(
                MEDIA_INFO,
                format!("episode file {id}: MediaInfo is JSON null"),
            ))
        }
        Ok(_) | Err(_) => {
            tracing::warn!(
                episode_file = id,
                "episode file contains invalid media info JSON; clearing it"
            );
            return Ok(MediaInfoChange::Clear);
        }
    };

    // `JsonObject["x"]` is null both when missing and when JSON null.
    let present = |o: &Object, k: &str| o.get_ci(k).filter(|v| **v != Value::Null).cloned();

    if matches!(present(&info, "audioStreams"), Some(Value::Array(_)))
        && matches!(present(&info, "subtitleStreams"), Some(Value::Array(_)))
    {
        tracing::warn!(
            episode_file = id,
            "media info already has stream lists; skipping"
        );
        return Ok(MediaInfoChange::Keep);
    }
    let audio = present(&info, "audioLanguages");
    let subtitles = present(&info, "subtitles");
    if audio.is_none() && subtitles.is_none() {
        tracing::warn!(
            episode_file = id,
            "media info has no language lists; skipping"
        );
        return Ok(MediaInfoChange::Keep);
    }
    let (Some(Value::Array(audio)), Some(Value::Array(subtitles))) = (audio, subtitles) else {
        tracing::warn!(
            episode_file = id,
            "media info has invalid audioLanguages/subtitles; clearing it"
        );
        return Ok(MediaInfoChange::Clear);
    };

    let language = |v: &Value| -> DbResult<Value> {
        match v {
            Value::String(s) => {
                let mut o = Object::default();
                o.set("language", Value::String(s.clone()));
                Ok(Value::Object(o))
            }
            other => Err(bad(
                MEDIA_INFO,
                format!("episode file {id}: language {other:?} is not a string"),
            )),
        }
    };
    let mut audio_streams = audio.iter().map(language).collect::<DbResult<Vec<_>>>()?;
    if audio_streams.is_empty() {
        let mut o = Object::default();
        o.set("language", Value::String("und".to_owned()));
        audio_streams.push(Value::Object(o));
    }
    if let Some(Value::Object(first)) = audio_streams.first_mut() {
        first.set("format", string_value(&info, "audioFormat", id)?);
        first.set("codecId", string_value(&info, "audioCodecID", id)?);
        first.set("profile", string_value(&info, "audioProfile", id)?);
        first.set("bitrate", int_value(&info, "audioBitrate", false, id)?);
        first.set("channels", int_value(&info, "audioChannels", true, id)?);
        first.set(
            "channelPositions",
            string_value(&info, "audioChannelPositions", id)?,
        );
    }
    let subtitle_streams = subtitles
        .iter()
        .map(language)
        .collect::<DbResult<Vec<_>>>()?;

    info.set_ci("audioStreams", Value::Array(audio_streams));
    info.set_ci("subtitleStreams", Value::Array(subtitle_streams));
    for key in [
        "audioLanguages",
        "audioFormat",
        "audioCodecID",
        "audioProfile",
        "audioBitrate",
        "audioChannels",
        "audioChannelPositions",
        "subtitles",
    ] {
        info.remove_ci(key);
    }
    Ok(MediaInfoChange::Set(json::to_stj_compact(&Value::Object(
        info,
    ))))
}

/// `mediaInfo[key]?.GetValue<string>()`.
fn string_value(info: &Object, key: &str, id: i64) -> DbResult<Value> {
    match info.get_ci(key) {
        None | Some(Value::Null) => Ok(Value::Null),
        Some(Value::String(s)) => Ok(Value::String(s.clone())),
        Some(other) => Err(bad(
            MEDIA_INFO,
            format!("episode file {id}: {key} {other:?} is not a string"),
        )),
    }
}

/// `mediaInfo[key]?.GetValue<long>()` / `GetValue<int>()`.
fn int_value(info: &Object, key: &str, int32: bool, id: i64) -> DbResult<Value> {
    match info.get_ci(key) {
        None | Some(Value::Null) => Ok(Value::Null),
        Some(v) => match v.as_integer() {
            Some(n) if !int32 || i32::try_from(n).is_ok() => Ok(Value::int(n)),
            _ => Err(bad(
                MEDIA_INFO,
                format!("episode file {id}: {key} {v:?} is not an integer"),
            )),
        },
    }
}

// ---------------------------------------------------------------- 226..234

/// `add_air_date_filtering_to_release_profiles`.
pub(crate) async fn add_air_date_filtering_to_release_profiles(
    conn: &mut SqliteConnection,
) -> DbResult<()> {
    add_column(
        conn,
        "ReleaseProfiles",
        r#""AirDateRestriction" INTEGER NOT NULL DEFAULT 0"#,
    )
    .await?;
    add_column(
        conn,
        "ReleaseProfiles",
        r#""AirDateGracePeriod" INTEGER NOT NULL DEFAULT 0"#,
    )
    .await
}

/// `original_country`.
pub(crate) async fn original_country(conn: &mut SqliteConnection) -> DbResult<()> {
    add_column(conn, "Series", r#""OriginalCountry" TEXT"#).await
}

/// `add_mapping_id_to_scene_mappings`.
pub(crate) async fn add_mapping_id_to_scene_mappings(conn: &mut SqliteConnection) -> DbResult<()> {
    add_column(conn, "SceneMappings", r#""MappingId" TEXT"#).await
}

/// `add_tag_existing_to_importlists`.
pub(crate) async fn add_tag_existing_to_importlists(conn: &mut SqliteConnection) -> DbResult<()> {
    add_column(
        conn,
        "ImportLists",
        r#""TagExisting" INTEGER NOT NULL DEFAULT 0"#,
    )
    .await
}

/// `add_season_pack_air_date_to_release_profiles`.
pub(crate) async fn add_season_pack_air_date_to_release_profiles(
    conn: &mut SqliteConnection,
) -> DbResult<()> {
    add_column(
        conn,
        "ReleaseProfiles",
        r#""AllowSeasonPackWithoutAllEpisodesAired" INTEGER NOT NULL DEFAULT 0"#,
    )
    .await
}

/// `quality_profile_quality_ranks`: a new table plus expression indexes on
/// the quality id inside the `Quality` JSON of History, EpisodeFiles and
/// Blocklist.
pub(crate) async fn quality_profile_quality_ranks(conn: &mut SqliteConnection) -> DbResult<()> {
    exec(
        conn,
        r#"CREATE TABLE "QualityProfileQualityRanks" ("Id" INTEGER PRIMARY KEY AUTOINCREMENT NOT NULL, "ProfileId" INTEGER NOT NULL, "QualityId" INTEGER NOT NULL, "Score" NUMERIC NOT NULL)"#,
    )
    .await?;
    create_index(
        conn,
        "IX_QualityProfileQualityRanks_ProfileId_QualityId",
        "QualityProfileQualityRanks",
        &[("ProfileId", false), ("QualityId", false)],
        true,
    )
    .await?;
    for table in ["History", "EpisodeFiles", "Blocklist"] {
        exec(
            conn,
            &format!(
                r#"CREATE INDEX "IX_{table}_QualityId" ON "{table}" (json_extract("Quality", '$.quality'));"#
            ),
        )
        .await?;
    }
    Ok(())
}

/// `add_pending_path_to_series`.
pub(crate) async fn add_pending_path_to_series(conn: &mut SqliteConnection) -> DbResult<()> {
    add_column(conn, "Series", r#""PendingPath" TEXT"#).await
}

// ---------------------------------------------------------------- 236

/// `import_list_tag_existing_type`: `TagExisting` becomes an integer enum
/// (0/1 values are unchanged; the table is rebuilt).
pub(crate) async fn import_list_tag_existing_type(conn: &mut SqliteConnection) -> DbResult<()> {
    alter_column(
        conn,
        "ImportLists",
        Column {
            name: "TagExisting".to_owned(),
            sql_type: Some("INTEGER".to_owned()),
            nullable: false,
            default: Some("0".to_owned()),
            primary_key: false,
            identity: false,
        },
    )
    .await
}

// ---------------------------------------------------------------- 237

/// `pending_releases_season_numbers`: pending releases' parsed `seasonNumber`
/// becomes the `seasonNumbers` list (re-parsing the title for multi-season
/// packs).
pub(crate) async fn pending_releases_season_numbers(conn: &mut SqliteConnection) -> DbResult<()> {
    const COLUMN: &str = "PendingReleases.ParsedEpisodeInfo";
    let rows = sqlx::query(r#"SELECT "Id", "Title", "ParsedEpisodeInfo" FROM "PendingReleases""#)
        .fetch_all(&mut *conn)
        .await?;
    let mut updates = Vec::new();
    for row in rows {
        let id: i64 = row.try_get(0)?;
        let title: Option<String> = row.try_get(1)?;
        let info: Option<String> = row.try_get(2)?;
        let (Some(title), Some(info)) = (title, info) else {
            return Err(bad(
                COLUMN,
                format!("row {id}: NULL Title or ParsedEpisodeInfo"),
            ));
        };
        let mut info = parse_object(&info, COLUMN, id)?;
        let Some(season) = info.get("seasonNumber").cloned() else {
            continue;
        };
        if info.get("seasonNumbers").is_none() {
            let parsed = sonarr_parser::title::parse_title(&title)
                .map(|p| p.season_numbers)
                .filter(|list| !list.is_empty());
            // `parsed[0] == seasonNumber.Value<int?>()`, evaluated only when
            // the title parsed to at least one season.
            let from_title = match parsed {
                Some(list) if Some(i64::from(list[0])) == newtonsoft_int(&season, COLUMN, id)? => {
                    Some(list)
                }
                _ => None,
            };
            let numbers = match from_title {
                Some(list) => list.into_iter().map(|n| Value::int(i64::from(n))).collect(),
                // `seasonNumber.Type == JTokenType.Integer ? [seasonNumber] : []`
                None => match season.as_integer() {
                    Some(n) => vec![Value::int(n)],
                    None => Vec::new(),
                },
            };
            info.set("seasonNumbers", Value::Array(numbers));
        }
        info.remove("seasonNumber");
        updates.push((id, json::to_newtonsoft_indented(&Value::Object(info))));
    }
    for (id, info) in updates {
        sqlx::query(r#"UPDATE "PendingReleases" SET "ParsedEpisodeInfo" = ? WHERE "Id" = ?"#)
            .bind(info)
            .bind(id)
            .execute(&mut *conn)
            .await?;
    }
    Ok(())
}

// ---------------------------------------------------------------- 240, 241

/// `series_title_slug_not_unique`: the `TitleSlug` index stops being unique.
pub(crate) async fn series_title_slug_not_unique(conn: &mut SqliteConnection) -> DbResult<()> {
    exec(conn, r#"DROP INDEX "IX_Series_TitleSlug""#).await?;
    create_index(
        conn,
        "IX_Series_TitleSlug",
        "Series",
        &[("TitleSlug", false)],
        false,
    )
    .await
}

/// `add_oidc_logouts`.
pub(crate) async fn add_oidc_logouts(conn: &mut SqliteConnection) -> DbResult<()> {
    exec(
        conn,
        r#"CREATE TABLE "OidcLogouts" ("Id" INTEGER PRIMARY KEY AUTOINCREMENT NOT NULL, "SessionId" TEXT, "Subject" TEXT, "Timestamp" DATETIME NOT NULL)"#,
    )
    .await
}
