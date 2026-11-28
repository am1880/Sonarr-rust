//! Database-backed application services, one module per feature area.
//!
//! Each maps `sonarr_db` rows to domain models and implements the port
//! traits the pure logic modules define.

pub mod activity;
pub mod auth;
pub mod commands;
pub mod episodes;
pub mod extras;
pub mod import_lists;
pub mod imports;
pub mod library;
pub mod maintenance;
pub mod providers;
pub mod releases;
pub mod scene_mappings;
pub mod series;
pub mod settings;
