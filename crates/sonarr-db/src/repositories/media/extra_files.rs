//! `ExtraFiles`, `SubtitleFiles` and `MetadataFiles` (upstream
//! `Extras/Files/ExtraFileRepository.cs` and its three subclasses).

use chrono::{DateTime, Utc};

use super::common::{media_row, Repository};
use crate::encoding::StringList;
use crate::error::DbResult;

media_row! {
    /// An `ExtraFiles` row (upstream `Extras/Others/OtherExtraFile.cs`).
    ///
    /// `SeasonNumber` / `EpisodeFileId` are `int?` upstream but NOT NULL in
    /// the schema, so they are plain integers here.
    pub struct ExtraFileRow in "ExtraFiles" as "OtherExtraFile" {
        "SeriesId" => series_id: i32,
        "SeasonNumber" => season_number: i32,
        "EpisodeFileId" => episode_file_id: i32,
        "RelativePath" => relative_path: String,
        "Extension" => extension: String,
        "Added" => added: DateTime<Utc>,
        "LastUpdated" => last_updated: DateTime<Utc>,
    }
}

media_row! {
    /// A `SubtitleFiles` row (upstream `Extras/Subtitles/SubtitleFile.cs`).
    pub struct SubtitleFileRow in "SubtitleFiles" as "SubtitleFile" {
        "SeriesId" => series_id: i32,
        "SeasonNumber" => season_number: i32,
        "EpisodeFileId" => episode_file_id: i32,
        "RelativePath" => relative_path: String,
        "Extension" => extension: String,
        "Added" => added: DateTime<Utc>,
        "LastUpdated" => last_updated: DateTime<Utc>,
        /// Language id.
        "Language" => language: i32,
        /// e.g. `["forced", "sdh"]`.
        "LanguageTags" => language_tags: StringList,
        "Title" => title: Option<String>,
        "Copy" => copy: i32,
    }
}

media_row! {
    /// A `MetadataFiles` row (upstream `Extras/Metadata/Files/MetadataFile.cs`).
    /// Series-level files have no season / episode file.
    pub struct MetadataFileRow in "MetadataFiles" as "MetadataFile" {
        "SeriesId" => series_id: i32,
        /// Metadata consumer class name, e.g. `XbmcMetadata`.
        "Consumer" => consumer: String,
        /// `MetadataType`: Unknown=0, SeriesMetadata=1, EpisodeMetadata=2,
        /// SeriesImage=3, SeasonImage=4, EpisodeImage=5.
        "Type" => metadata_type: i32,
        "RelativePath" => relative_path: String,
        "LastUpdated" => last_updated: DateTime<Utc>,
        "SeasonNumber" => season_number: Option<i32>,
        "EpisodeFileId" => episode_file_id: Option<i32>,
        "Hash" => hash: Option<String>,
        "Added" => added: DateTime<Utc>,
        "Extension" => extension: String,
    }
}

/// `ExtraFiles` repository (`OtherExtraFileRepository`).
pub type ExtraFileRepository = Repository<ExtraFileRow>;
/// `SubtitleFiles` repository.
pub type SubtitleFileRepository = Repository<SubtitleFileRow>;
/// `MetadataFiles` repository.
pub type MetadataFileRepository = Repository<MetadataFileRow>;

macro_rules! extra_file_methods {
    ($row:ty, $table:literal) => {
        impl Repository<$row> {
            /// `DeleteForSeriesIds`.
            pub async fn delete_for_series(&self, series_ids: &[i32]) -> DbResult<()> {
                self.delete_for_series_ids(series_ids).await?;
                Ok(())
            }

            /// `DeleteForSeason`.
            pub async fn delete_for_season(
                &self,
                series_id: i32,
                season_number: i32,
            ) -> DbResult<()> {
                self.delete_where("\"SeriesId\" = ? AND \"SeasonNumber\" = ?", |q| {
                    q.bind(series_id).bind(season_number)
                })
                .await?;
                Ok(())
            }

            /// `DeleteForEpisodeFile`.
            pub async fn delete_for_episode_file(&self, episode_file_id: i32) -> DbResult<()> {
                self.delete_where("\"EpisodeFileId\" = ?", |q| q.bind(episode_file_id))
                    .await?;
                Ok(())
            }

            /// `GetFilesBySeries`.
            pub async fn get_files_by_series(&self, series_id: i32) -> DbResult<Vec<$row>> {
                self.query_where(concat!("\"", $table, "\".\"SeriesId\" = ?"), |q| {
                    q.bind(series_id)
                })
                .await
            }

            /// `GetFilesBySeason`.
            pub async fn get_files_by_season(
                &self,
                series_id: i32,
                season_number: i32,
            ) -> DbResult<Vec<$row>> {
                self.query_where(
                    concat!(
                        "\"",
                        $table,
                        "\".\"SeriesId\" = ? AND \"",
                        $table,
                        "\".\"SeasonNumber\" = ?"
                    ),
                    |q| q.bind(series_id).bind(season_number),
                )
                .await
            }

            /// `GetFilesByEpisodeFile`.
            pub async fn get_files_by_episode_file(
                &self,
                episode_file_id: i32,
            ) -> DbResult<Vec<$row>> {
                self.query_where(concat!("\"", $table, "\".\"EpisodeFileId\" = ?"), |q| {
                    q.bind(episode_file_id)
                })
                .await
            }

            /// `FindByPath`: the series' file with this relative path; an
            /// error if several match.
            pub async fn find_by_path(
                &self,
                series_id: i32,
                relative_path: &str,
            ) -> DbResult<Option<$row>> {
                let path = relative_path.to_owned();
                let mut rows = self
                    .query_where(
                        concat!(
                            "\"",
                            $table,
                            "\".\"SeriesId\" = ? AND \"",
                            $table,
                            "\".\"RelativePath\" = ?"
                        ),
                        |q| q.bind(series_id).bind(path),
                    )
                    .await?;
                match rows.len() {
                    0 => Ok(None),
                    1 => Ok(rows.pop()),
                    n => Err(crate::error::DbError::InvalidValue {
                        column: $table,
                        message: format!("expected one file for path, found {n}"),
                    }),
                }
            }
        }
    };
}

extra_file_methods!(ExtraFileRow, "ExtraFiles");
extra_file_methods!(SubtitleFileRow, "SubtitleFiles");
extra_file_methods!(MetadataFileRow, "MetadataFiles");
