//! Provider tables (indexers, download clients, notifications, import lists,
//! metadata) and their status tables, import list items, commands, scheduled
//! tasks, users and OIDC logouts in `sonarr.db`, plus `Logs` and
//! `UpdateHistory` in `logs.db`.
//!
//! Every repository is a [`Repository<Row>`](Repository) offering upstream's
//! `BasicRepository` CRUD (`all`, `find`, `get`, `get_many`, `insert`,
//! `insert_many`, `update`, `update_many`, `upsert`, `set_fields`,
//! `delete`, `delete_many`, `count`, `purge`, `get_paged`, ...) plus the
//! methods of the matching upstream repository class. Rows are plain structs
//! with upstream's columns; upstream integer enums are `i32` (values in the
//! field docs and the `*_status`/`*_type` constant modules), provider
//! settings, command bodies and release infos are `serde_json::Value`
//! documents owned by the crates that define their shape.
//!
//! JSON is written like upstream's System.Text.Json converters (indented,
//! default escaping; [`to_upstream_json`]) and date-times, time spans and
//! booleans through [`crate::encoding`].

pub mod base;
mod commands;
mod definitions;
mod import_list_items;
mod logs;
mod status;
mod users;

pub use base::{to_upstream_json, Page, PagingSpec, Repository, SortDirection, Table};
pub use commands::{
    command_priority, command_result, command_status, command_trigger, CommandRepository,
    CommandRow, ScheduledTaskRepository, ScheduledTaskRow,
};
pub use definitions::{
    DownloadClientRepository, DownloadClientRow, ImportListRepository, ImportListRow,
    IndexerRepository, IndexerRow, MetadataRepository, MetadataRow, NotificationRepository,
    NotificationRow,
};
pub use import_list_items::{ImportListItemRepository, ImportListItemRow};
pub use logs::{
    levels_for_filter, update_history_event_type, LogRepository, LogRow, UpdateHistoryRepository,
    UpdateHistoryRow, LOG_LEVELS,
};
pub use status::{
    DownloadClientStatusRepository, DownloadClientStatusRow, ImportListStatusRepository,
    ImportListStatusRow, IndexerStatusRepository, IndexerStatusRow, NotificationStatusRepository,
    NotificationStatusRow, ProviderStatusTable,
};
pub use users::{OidcLogoutRepository, OidcLogoutRow, UserRepository, UserRow};
