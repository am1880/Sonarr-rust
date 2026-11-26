//! API v3 resource types (DTOs) and mappers from `sonarr-core` models.
//!
//! [`generated`] holds one type per schema of upstream's `openapi.json`
//! (regenerate with `tools/gen_dtos.py <upstream checkout> src/resources/generated.rs`
//! followed by `cargo fmt`); everything is re-exported here.
//! `PagingResource<T>` is generic in [`crate::paging`].

pub mod generated;
pub mod mappers;

pub use crate::paging::PagingResource;
pub use generated::*;

#[cfg(test)]
mod snapshot_tests;
