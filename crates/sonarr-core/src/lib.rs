//! Sonarr domain logic: series, episodes, profiles, the decision engine,
//! import and rename.
//!
//! Shared definitions owned by the foundation: [`ids`] (id newtypes),
//! [`models`] (domain types ported from upstream) and [`serde_helpers`].
//! Feature modules ([`naming`], [`custom_formats`], [`decision`], [`disk`],
//! [`media_files`]) are each owned by one implementer.

#[macro_use]
mod macros;

pub mod app;
pub mod ids;
pub mod models;
pub mod serde_helpers;

pub mod custom_formats;
pub mod decision;
pub mod disk;
pub mod media_files;
pub mod naming;
pub mod parsing;
pub mod services;
pub mod tv;

pub use sonarr_parser::{Language, Quality, QualityModel, QualitySource, Revision};
