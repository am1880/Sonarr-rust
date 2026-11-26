//! Config, profiles, quality definitions, custom formats, tags and root folders.
//!
//! Every table here gets a [`Repository<Row>`] (upstream's generic
//! `BasicRepository<T>`: `all`, `count`, `find`, `get`, `get_many`,
//! `insert`, `insert_many`, `update`, `update_many`, `upsert`, `set_fields`,
//! `delete`, `delete_many`, `purge`, `single_or_default`, plus the seeding
//! helper `insert_many_if_empty`) and the extra queries of the matching
//! upstream repository class. Row structs are plain data: integer enums are
//! `i32`, tag sets `BTreeSet<i32>`, and JSON columns are typed where the
//! shape is small and fixed, raw `serde_json::Value` where sonarr-core owns
//! the model:
//!
//! | Column | Rust type |
//! |---|---|
//! | `QualityProfiles.Items` | `Vec<serde_json::Value>` (core owns `QualityProfileQualityItem`) |
//! | `QualityProfiles.FormatItems` | `Vec<ProfileFormatItemRow>` (typed) |
//! | `CustomFormats.Specifications`, `AutoTagging.Specifications` | `Vec<SpecificationRow>`: typed `{type, body}` wrapper, `body` is `Value` |
//! | `*.Tags`, `ReleaseProfiles.ExcludedTags` | `BTreeSet<i32>` |
//! | `ReleaseProfiles.IndexerIds` | `Vec<i32>` |
//! | `ReleaseProfiles.Required` / `Ignored` | `Vec<String>` (`StringList` rules) |
//! | `CustomFilters.Filters` | `String` (opaque frontend JSON, a plain string column upstream) |
//!
//! No default values live here: seeding helpers take the rows to insert.

mod auto_tagging;
mod config;
mod crud;
mod custom_formats;
mod delay_profiles;
mod naming_config;
mod quality_definitions;
mod quality_profiles;
mod release_profiles;
mod simple;
mod tags;

pub use auto_tagging::{AutoTagRow, AutoTaggingRepository};
pub use config::{ConfigRepository, ConfigRow};
pub use crud::{json_value, Entity, Repository, SqlValue};
pub use custom_formats::{CustomFormatRepository, CustomFormatRow, SpecificationRow};
pub use delay_profiles::{DelayProfileRepository, DelayProfileRow, DEFAULT_DELAY_PROFILE_ID};
pub use naming_config::{NamingConfigRepository, NamingConfigRow};
pub use quality_definitions::{
    QualityDefinitionRepository, QualityDefinitionRow, QualityDefinitionSync,
};
pub use quality_profiles::{
    ProfileFormatItemRow, QualityProfileQualityRankRow, QualityProfileRankRepository,
    QualityProfileRepository, QualityProfileRow,
};
pub use release_profiles::{ReleaseProfileRepository, ReleaseProfileRow};
pub use simple::{
    CustomFilterRepository, CustomFilterRow, ImportListExclusionRepository,
    ImportListExclusionRow, RemotePathMappingRepository, RemotePathMappingRow,
    RootFolderRepository, RootFolderRow,
};
pub use tags::{TagDetailsRow, TagRepository, TagRow, TagUsage};
