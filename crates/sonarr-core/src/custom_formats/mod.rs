//! Custom formats, ported from upstream `NzbDrone.Core/CustomFormats`:
//! specification types and matching (`Specifications/*`,
//! `SpecificationMatchesGroup`), `CustomFormatInput`, the pure part of
//! `CustomFormatCalculationService`, upstream's stored specification JSON
//! (`CustomFormatSpecificationListConverter`) and the API field schema
//! (`CustomFormatSpecificationSchema` + `SchemaBuilder`).
//!
//! Typical use:
//!
//! ```ignore
//! let input = CustomFormatInput::from_remote_episode(&remote, remote.release.size);
//! let (formats, score) = parse_and_score(&input, &all_formats, &profile);
//! ```

mod calculation;
mod input;
mod regex;
mod schema;
mod specification;

pub use calculation::{
    compare_names, custom_format_score, format_ids, format_matches, parse_and_score,
    parse_custom_formats, specification_groups, validate_custom_format,
    validate_custom_format_name_unique, SpecificationMatchesGroup,
};
pub use input::{
    history_data_values, parse_indexer_flags, parse_release_type, CustomFormatInput,
    SourceTitleRelease,
};
pub use regex::RegexPattern;
pub use schema::{
    builtin_presets, fields, from_schema, schema_templates, to_schema, Field, SelectOption,
    SpecificationSchema,
};
pub use specification::{
    implementation_templates, Specification, SpecificationError, SpecificationKind,
    ValidationFailure, IMPLEMENTATIONS, INFO_LINK,
};
