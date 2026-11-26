//! Custom format specifications (`CustomFormats/Specifications/*`), their
//! matching and validation, and upstream's stored JSON form
//! (`Datastore/Converters/CustomFormatSpecificationConverter.cs`).

use serde::de::Error as _;
use serde::ser::SerializeMap;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, Value};
use sonarr_parser::Language;

use super::input::{CustomFormatInput, INDEXER_FLAG_NAMES};
use super::regex::RegexPattern;

/// Upstream `CustomFormatSpecificationBase.InfoLink` (no specification
/// overrides it with a different value).
pub const INFO_LINK: &str = "https://wiki.servarr.com/sonarr/settings#custom-formats-2";

/// Upstream `Resolution` enum values (`Parser/QualityParser.cs`).
pub(crate) const RESOLUTIONS: [(i32, &str); 8] = [
    (360, "R360p"),
    (480, "R480p"),
    (540, "R540p"),
    (576, "R576p"),
    (720, "R720p"),
    (1080, "R1080p"),
    (2160, "R2160p"),
    (0, "Unknown"),
];

/// Upstream `QualitySource` enum names, by value.
pub(crate) const QUALITY_SOURCES: [(i32, &str); 8] = [
    (0, "Unknown"),
    (1, "Television"),
    (2, "TelevisionRaw"),
    (3, "Web"),
    (4, "WebRip"),
    (5, "DVD"),
    (6, "Bluray"),
    (7, "BlurayRaw"),
];

/// One condition of a custom format (`ICustomFormatSpecification`).
///
/// (De)serialises to upstream's stored wrapper
/// `{"type": "ReleaseTitleSpecification", "body": {...}}`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Specification {
    pub name: String,
    pub negate: bool,
    pub required: bool,
    pub kind: SpecificationKind,
}

/// The specification implementations and their settings.
#[derive(Debug, Clone, PartialEq)]
pub enum SpecificationKind {
    /// `ReleaseTitleSpecification`: matches the release title or file name.
    ReleaseTitle { value: RegexPattern },
    /// `ReleaseGroupSpecification`.
    ReleaseGroup { value: RegexPattern },
    /// `LanguageSpecification`: `value` is a language id (`-2` = Original).
    Language { value: i32, except_language: bool },
    /// `IndexerFlagSpecification`: `value` is a single `IndexerFlags` bit.
    IndexerFlag { value: i32 },
    /// `SourceSpecification`: `value` is a `QualitySource`.
    Source { value: i32 },
    /// `ResolutionSpecification`: `value` is a `Resolution` (pixels).
    Resolution { value: i32 },
    /// `SizeSpecification`: `min < size <= max`, in GB.
    Size { min: f64, max: f64 },
    /// `ReleaseTypeSpecification`: `value` is a `ReleaseType`.
    ReleaseType { value: i32 },
    /// A type this build does not know, kept verbatim so it round-trips.
    /// Never matches and fails validation (upstream would fail to load it).
    Unknown {
        type_name: String,
        body: Map<String, Value>,
    },
}

impl Default for SpecificationKind {
    fn default() -> Self {
        Self::ReleaseTitle {
            value: RegexPattern::default(),
        }
    }
}

/// Every known implementation, in the order upstream's DI container lists
/// them (alphabetical by class). [`implementation_templates`] sorts by
/// [`SpecificationKind::order`].
pub const IMPLEMENTATIONS: [&str; 8] = [
    "IndexerFlagSpecification",
    "LanguageSpecification",
    "ReleaseGroupSpecification",
    "ReleaseTitleSpecification",
    "ReleaseTypeSpecification",
    "ResolutionSpecification",
    "SizeSpecification",
    "SourceSpecification",
];

/// A default-valued specification of every known implementation, ordered
/// by `Order` (the `/customformat/schema` template list).
pub fn implementation_templates() -> Vec<Specification> {
    let mut specs: Vec<Specification> = IMPLEMENTATIONS
        .iter()
        .filter_map(|name| SpecificationKind::default_for(name))
        .map(|kind| Specification {
            kind,
            ..Default::default()
        })
        .collect();
    specs.sort_by_key(|s| s.kind.order());
    specs
}

impl SpecificationKind {
    /// A default-valued kind for an implementation (class) name.
    pub fn default_for(implementation: &str) -> Option<Self> {
        Some(match implementation {
            "ReleaseTitleSpecification" => Self::ReleaseTitle {
                value: RegexPattern::default(),
            },
            "ReleaseGroupSpecification" => Self::ReleaseGroup {
                value: RegexPattern::default(),
            },
            "LanguageSpecification" => Self::Language {
                value: 0,
                except_language: false,
            },
            "IndexerFlagSpecification" => Self::IndexerFlag { value: 0 },
            "SourceSpecification" => Self::Source { value: 0 },
            "ResolutionSpecification" => Self::Resolution { value: 0 },
            "SizeSpecification" => Self::Size { min: 0.0, max: 0.0 },
            "ReleaseTypeSpecification" => Self::ReleaseType { value: 0 },
            _ => return None,
        })
    }

    /// Upstream class name (`GetType().Name`), the stored `type` and the
    /// API `implementation`.
    pub fn type_name(&self) -> &str {
        match self {
            Self::ReleaseTitle { .. } => "ReleaseTitleSpecification",
            Self::ReleaseGroup { .. } => "ReleaseGroupSpecification",
            Self::Language { .. } => "LanguageSpecification",
            Self::IndexerFlag { .. } => "IndexerFlagSpecification",
            Self::Source { .. } => "SourceSpecification",
            Self::Resolution { .. } => "ResolutionSpecification",
            Self::Size { .. } => "SizeSpecification",
            Self::ReleaseType { .. } => "ReleaseTypeSpecification",
            Self::Unknown { type_name, .. } => type_name,
        }
    }

    /// Upstream `Order`.
    pub fn order(&self) -> i32 {
        match self {
            Self::ReleaseTitle { .. } => 1,
            Self::Language { .. } => 3,
            Self::IndexerFlag { .. } => 4,
            Self::Source { .. } => 5,
            Self::Resolution { .. } => 6,
            Self::Size { .. } => 8,
            Self::ReleaseGroup { .. } => 9,
            Self::ReleaseType { .. } => 10,
            Self::Unknown { body, .. } => body
                .get("order")
                .and_then(Value::as_i64)
                .and_then(|o| i32::try_from(o).ok())
                .unwrap_or(0),
        }
    }

    /// Upstream `ImplementationName`.
    pub fn implementation_name(&self) -> &str {
        match self {
            Self::ReleaseTitle { .. } => "Release Title",
            Self::ReleaseGroup { .. } => "Release Group",
            Self::Language { .. } => "Language",
            Self::IndexerFlag { .. } => "Indexer Flag",
            Self::Source { .. } => "Source",
            Self::Resolution { .. } => "Resolution",
            Self::Size { .. } => "Size",
            Self::ReleaseType { .. } => "Release Type",
            Self::Unknown { body, .. } => body
                .get("implementationName")
                .and_then(Value::as_str)
                .unwrap_or(""),
        }
    }

    /// Upstream `InfoLink`.
    pub fn info_link(&self) -> &str {
        match self {
            Self::Unknown { body, .. } => body
                .get("infoLink")
                .and_then(Value::as_str)
                .unwrap_or(INFO_LINK),
            _ => INFO_LINK,
        }
    }

    /// Whether two kinds are the same implementation (upstream groups
    /// specifications by `GetType()`).
    pub fn same_type(&self, other: &Self) -> bool {
        self.type_name() == other.type_name()
    }
}

/// A validation failure (FluentValidation `ValidationFailure`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidationFailure {
    /// Upstream (PascalCase) property name, e.g. `"Value"`, `"Max"`.
    pub property_name: String,
    pub error_message: String,
}

impl ValidationFailure {
    fn new(property_name: &str, error_message: impl Into<String>) -> Self {
        Self {
            property_name: property_name.to_owned(),
            error_message: error_message.into(),
        }
    }
}

/// Errors reading a specification from its stored or API form.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum SpecificationError {
    #[error("invalid custom format specification JSON: {0}")]
    InvalidJson(String),
    #[error("{0} is not a valid specification implementation")]
    UnknownImplementation(String),
    #[error("invalid value for field '{field}': {reason}")]
    InvalidFieldValue { field: String, reason: String },
}

/// Upstream `double.Gigabytes()`: `Convert.ToInt64(gb * 1024^3)` (rounds
/// half to even; saturates instead of throwing on overflow).
pub(crate) fn gigabytes(gb: f64) -> i64 {
    (gb * 1024.0 * 1024.0 * 1024.0).round_ties_even() as i64
}

impl Specification {
    /// A named specification of `kind`.
    pub fn new(name: impl Into<String>, kind: SpecificationKind) -> Self {
        Self {
            name: name.into(),
            negate: false,
            required: false,
            kind,
        }
    }

    /// Upstream `IsSatisfiedBy`: the match, inverted when `negate`.
    ///
    /// Unknown implementations never match.
    pub fn is_satisfied_by(&self, input: &CustomFormatInput<'_>) -> bool {
        if matches!(self.kind, SpecificationKind::Unknown { .. }) {
            return false;
        }
        // LanguageSpecification overrides IsSatisfiedBy with an explicit
        // negated form, which is equivalent to `!match` because the input
        // languages are never null here.
        self.is_satisfied_by_without_negate(input) != self.negate
    }

    fn is_satisfied_by_without_negate(&self, input: &CustomFormatInput<'_>) -> bool {
        let info = input.episode_info.as_deref();
        match &self.kind {
            SpecificationKind::ReleaseTitle { value } => {
                value.is_match(info.map(|i| i.release_title.as_str()))
                    || value.is_match(input.filename.as_deref())
            }
            SpecificationKind::ReleaseGroup { value } => {
                value.is_match(info.and_then(|i| i.release_group.as_deref()))
            }
            SpecificationKind::Language {
                value,
                except_language,
            } => {
                let compared = match (info, input.series) {
                    (Some(_), Some(series))
                        if *value == Language::ORIGINAL.id
                            && series.original_language != Language::UNKNOWN =>
                    {
                        series.original_language.id
                    }
                    _ => *value,
                };
                if *except_language {
                    input.languages.iter().any(|l| l.id != compared)
                } else {
                    input.languages.iter().any(|l| l.id == compared)
                }
            }
            SpecificationKind::IndexerFlag { value } => {
                input.indexer_flags.bits() & *value == *value
            }
            SpecificationKind::Source { value } => {
                info.map_or(0, |i| i.quality.quality.source as i32) == *value
            }
            SpecificationKind::Resolution { value } => {
                info.map_or(0, |i| i.quality.quality.resolution) == *value
            }
            SpecificationKind::Size { min, max } => {
                input.size > gigabytes(*min) && input.size <= gigabytes(*max)
            }
            SpecificationKind::ReleaseType { value } => input.release_type.as_i32() == *value,
            SpecificationKind::Unknown { .. } => false,
        }
    }

    /// Upstream `Validate()` (the per-specification FluentValidation
    /// validators). Empty when valid.
    pub fn validate(&self) -> Vec<ValidationFailure> {
        let mut failures = Vec::new();
        match &self.kind {
            SpecificationKind::ReleaseTitle { value }
            | SpecificationKind::ReleaseGroup { value } => {
                if value.is_blank() {
                    failures.push(ValidationFailure::new(
                        "Value",
                        "Regex Pattern must not be empty",
                    ));
                } else if let Some(e) = value.error() {
                    // Upstream throws when compiling; report it instead.
                    failures.push(ValidationFailure::new(
                        "Value",
                        format!("Invalid Regex Pattern: {e}"),
                    ));
                }
            }
            SpecificationKind::Language { value, .. } => {
                if Language::find_by_id(*value).is_none() {
                    failures.push(ValidationFailure::new(
                        "Value",
                        format!("Invalid Language condition value: {value}"),
                    ));
                }
            }
            SpecificationKind::IndexerFlag { value } => {
                if *value == 0 {
                    failures.push(ValidationFailure::new(
                        "Value",
                        "'Value' must not be empty.",
                    ));
                }
                if !INDEXER_FLAG_NAMES.iter().any(|(v, _)| v == value) {
                    failures.push(ValidationFailure::new(
                        "Value",
                        format!("Invalid indexer flag condition value: {value}"),
                    ));
                }
            }
            SpecificationKind::Source { value } => {
                if !QUALITY_SOURCES.iter().any(|(v, _)| v == value) {
                    failures.push(ValidationFailure::new(
                        "Value",
                        format!("Invalid source condition value: {value}"),
                    ));
                }
            }
            SpecificationKind::Resolution { value } => {
                if !RESOLUTIONS.iter().any(|(v, _)| v == value) {
                    failures.push(ValidationFailure::new(
                        "Value",
                        format!("Invalid resolution condition value: {value}"),
                    ));
                }
            }
            SpecificationKind::ReleaseType { value } => {
                if sonarr_parser::ReleaseType::from_i32(*value).is_none() {
                    failures.push(ValidationFailure::new(
                        "Value",
                        format!("Invalid release type condition value: {value}"),
                    ));
                }
            }
            SpecificationKind::Size { min, max } => {
                // .NET's Comparer<double> orders NaN below every number.
                if min.is_nan() || *min < 0.0 {
                    failures.push(ValidationFailure::new(
                        "Min",
                        "'Min' must be greater than or equal to '0'.",
                    ));
                }
                let max_gt_min = if max.is_nan() {
                    false
                } else {
                    min.is_nan() || max > min
                };
                if !max_gt_min {
                    failures.push(ValidationFailure::new(
                        "Max",
                        format!("'Max' must be greater than '{}'.", format_double(*min)),
                    ));
                }
                if !max.is_nan() && *max > f64::MAX {
                    failures.push(ValidationFailure::new(
                        "Max",
                        "'Max' must be less than or equal to '1.7976931348623157E+308'.",
                    ));
                }
            }
            SpecificationKind::Unknown { type_name, .. } => {
                failures.push(ValidationFailure::new(
                    "Implementation",
                    format!("{type_name} is not a valid specification implementation"),
                ));
            }
        }
        failures
    }

    /// The stored `body` object's entries, in write order.
    fn body_entries(&self) -> Vec<(String, Value)> {
        let mut entries: Vec<(String, Value)> = Vec::new();
        let kind = &self.kind;
        if let SpecificationKind::Unknown { body, .. } = kind {
            for (k, v) in body {
                if !["name", "negate", "required"].contains(&k.to_ascii_lowercase().as_str()) {
                    entries.push((k.clone(), v.clone()));
                }
            }
        } else {
            entries.push(("order".into(), Value::from(kind.order())));
            entries.push((
                "implementationName".into(),
                Value::from(kind.implementation_name()),
            ));
            entries.push(("infoLink".into(), Value::from(kind.info_link())));
            match kind {
                SpecificationKind::ReleaseTitle { value }
                | SpecificationKind::ReleaseGroup { value } => {
                    entries.push(("value".into(), Value::from(value.as_str())));
                }
                SpecificationKind::Language {
                    value,
                    except_language,
                } => {
                    entries.push(("value".into(), Value::from(*value)));
                    entries.push(("exceptLanguage".into(), Value::from(*except_language)));
                }
                SpecificationKind::IndexerFlag { value }
                | SpecificationKind::Source { value }
                | SpecificationKind::Resolution { value }
                | SpecificationKind::ReleaseType { value } => {
                    entries.push(("value".into(), Value::from(*value)));
                }
                SpecificationKind::Size { min, max } => {
                    entries.push(("min".into(), double_value(*min)));
                    entries.push(("max".into(), double_value(*max)));
                }
                SpecificationKind::Unknown { .. } => {}
            }
        }
        entries.push(("name".into(), Value::from(self.name.as_str())));
        entries.push(("negate".into(), Value::from(self.negate)));
        entries.push(("required".into(), Value::from(self.required)));
        entries
    }

    /// The stored wrapper as a JSON value. Note that `serde_json::Map`
    /// may reorder keys; serialise the [`Specification`] itself to get
    /// upstream's key order (`type` before `body`, which upstream's reader
    /// requires).
    pub fn to_stored_json(&self) -> Value {
        let body: Map<String, Value> = self.body_entries().into_iter().collect();
        let mut wrapper = Map::new();
        wrapper.insert("type".into(), Value::from(self.kind.type_name()));
        wrapper.insert("body".into(), Value::Object(body));
        Value::Object(wrapper)
    }

    /// Reads upstream's stored wrapper `{"type": ..., "body": {...}}`.
    ///
    /// Property names are matched case-insensitively and unknown body
    /// properties ignored (upstream `PropertyNameCaseInsensitive`).
    pub fn from_stored_json(value: &Value) -> Result<Self, SpecificationError> {
        let wrapper = value
            .as_object()
            .ok_or_else(|| invalid("specification wrapper must be an object"))?;
        let type_name = get_ci(wrapper, "type")
            .and_then(Value::as_str)
            .ok_or_else(|| invalid("missing specification 'type'"))?;
        let body = get_ci(wrapper, "body")
            .and_then(Value::as_object)
            .ok_or_else(|| invalid("missing specification 'body' object"))?;
        Self::from_body(type_name, body)
    }

    fn from_body(type_name: &str, body: &Map<String, Value>) -> Result<Self, SpecificationError> {
        let name = match get_ci(body, "name") {
            None | Some(Value::Null) => String::new(),
            Some(Value::String(s)) => s.clone(),
            Some(_) => return Err(invalid("'name' must be a string")),
        };
        let negate = read_bool(body, "negate")?;
        let required = read_bool(body, "required")?;

        let kind = match type_name {
            "ReleaseTitleSpecification" => SpecificationKind::ReleaseTitle {
                value: RegexPattern::new(read_string(body, "value")?),
            },
            "ReleaseGroupSpecification" => SpecificationKind::ReleaseGroup {
                value: RegexPattern::new(read_string(body, "value")?),
            },
            "LanguageSpecification" => SpecificationKind::Language {
                value: read_int(body, "value")?,
                except_language: read_bool(body, "exceptLanguage")?,
            },
            "IndexerFlagSpecification" => SpecificationKind::IndexerFlag {
                value: read_int(body, "value")?,
            },
            "SourceSpecification" => SpecificationKind::Source {
                value: read_int(body, "value")?,
            },
            "ResolutionSpecification" => SpecificationKind::Resolution {
                value: read_int(body, "value")?,
            },
            "SizeSpecification" => SpecificationKind::Size {
                min: read_double(body, "min")?,
                max: read_double(body, "max")?,
            },
            "ReleaseTypeSpecification" => SpecificationKind::ReleaseType {
                value: read_int(body, "value")?,
            },
            other => SpecificationKind::Unknown {
                type_name: other.to_owned(),
                body: body.clone(),
            },
        };
        Ok(Self {
            name,
            negate,
            required,
            kind,
        })
    }
}

fn invalid(msg: &str) -> SpecificationError {
    SpecificationError::InvalidJson(msg.to_owned())
}

fn get_ci<'m>(map: &'m Map<String, Value>, key: &str) -> Option<&'m Value> {
    map.get(key).or_else(|| {
        map.iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(key))
            .map(|(_, v)| v)
    })
}

fn read_bool(map: &Map<String, Value>, key: &str) -> Result<bool, SpecificationError> {
    match get_ci(map, key) {
        None | Some(Value::Null) => Ok(false),
        Some(Value::Bool(b)) => Ok(*b),
        Some(_) => Err(SpecificationError::InvalidJson(format!(
            "'{key}' must be a boolean"
        ))),
    }
}

fn read_string(map: &Map<String, Value>, key: &str) -> Result<String, SpecificationError> {
    match get_ci(map, key) {
        None | Some(Value::Null) => Ok(String::new()),
        Some(Value::String(s)) => Ok(s.clone()),
        Some(_) => Err(SpecificationError::InvalidJson(format!(
            "'{key}' must be a string"
        ))),
    }
}

fn read_int(map: &Map<String, Value>, key: &str) -> Result<i32, SpecificationError> {
    match get_ci(map, key) {
        None | Some(Value::Null) => Ok(0),
        Some(v) => v
            .as_i64()
            .and_then(|n| i32::try_from(n).ok())
            .ok_or_else(|| SpecificationError::InvalidJson(format!("'{key}' must be an integer"))),
    }
}

fn read_double(map: &Map<String, Value>, key: &str) -> Result<f64, SpecificationError> {
    match get_ci(map, key) {
        None | Some(Value::Null) => Ok(0.0),
        Some(v) => v
            .as_f64()
            .ok_or_else(|| SpecificationError::InvalidJson(format!("'{key}' must be a number"))),
    }
}

/// A double as .NET writes it: integral values without a fraction
/// (`20`, not `20.0`).
pub(crate) fn double_value(v: f64) -> Value {
    if v.fract() == 0.0 && v.abs() < 9.0e15 {
        Value::from(v as i64)
    } else {
        Value::from(v)
    }
}

/// Formats a double roughly as .NET's `double.ToString()` does for the
/// values that appear in validation messages.
fn format_double(v: f64) -> String {
    if v.is_nan() {
        "NaN".to_owned()
    } else {
        format!("{v}")
    }
}

impl Serialize for Specification {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        struct Body<'a>(&'a [(String, Value)]);
        impl Serialize for Body<'_> {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                let mut map = serializer.serialize_map(Some(self.0.len()))?;
                for (k, v) in self.0 {
                    map.serialize_entry(k, v)?;
                }
                map.end()
            }
        }

        let entries = self.body_entries();
        let mut map = serializer.serialize_map(Some(2))?;
        map.serialize_entry("type", self.kind.type_name())?;
        map.serialize_entry("body", &Body(&entries))?;
        map.end()
    }
}

impl<'de> Deserialize<'de> for Specification {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        Self::from_stored_json(&value).map_err(D::Error::custom)
    }
}
