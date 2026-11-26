//! Database-backed application services, one module per feature area.
//!
//! Each maps `sonarr_db` rows to domain models and implements the port
//! traits the pure logic modules define.

pub mod activity;
pub mod auth;
pub mod commands;
pub mod episodes;
pub mod providers;
pub mod series;
pub mod settings;
