//! `AutoTagging/AutoTaggingService.cs` over `AutoTagging`, with the
//! auto-tagging specification types (`AutoTagging/Specifications/*`): their
//! stored JSON, API field schema (`SchemaBuilder.ToSchema` /
//! `ReadFromSchema`) and validation. Matching series against rules belongs
//! to the series area.

use std::collections::BTreeSet;

use serde_json::{Map, Value};
use sonarr_db::repositories::profiles::{AutoTagRow, AutoTaggingRepository, SpecificationRow};
use sonarr_parser::Language;

use super::{publish, SettingsError, SettingsResult};
use crate::app::{AppContext, ResourceAction};
use crate::custom_formats::{Field, SelectOption, ValidationFailure};
use crate::ids::{AutoTaggingId, TagId};

/// The specification implementations and their settings.
#[derive(Debug, Clone, PartialEq)]
pub enum AutoTaggingSpecificationKind {
    Genre {
        value: Vec<String>,
    },
    Monitored,
    OriginalLanguage {
        value: i32,
    },
    QualityProfile {
        value: i32,
    },
    RootFolder {
        value: String,
    },
    SeriesType {
        value: i32,
    },
    Status {
        status: i32,
    },
    Tag {
        value: i32,
    },
    Year {
        min: i32,
        max: i32,
    },
    /// A type this build does not know; its body is kept as stored.
    Unknown {
        type_name: String,
        body: Map<String, Value>,
    },
}

/// Every implementation upstream registers, in schema order (`Order`,
/// then type name).
pub fn auto_tagging_implementations() -> Vec<AutoTaggingSpecificationKind> {
    use AutoTaggingSpecificationKind as K;
    vec![
        K::Genre { value: Vec::new() },
        K::Monitored,
        K::OriginalLanguage { value: 0 },
        K::QualityProfile { value: 0 },
        K::RootFolder {
            value: String::new(),
        },
        K::Status { status: 0 },
        K::Tag { value: 0 },
        K::Year { min: 0, max: 0 },
        K::SeriesType { value: 0 },
    ]
}

impl AutoTaggingSpecificationKind {
    /// The C# class name (`implementation`).
    pub fn type_name(&self) -> &str {
        match self {
            Self::Genre { .. } => "GenreSpecification",
            Self::Monitored => "MonitoredSpecification",
            Self::OriginalLanguage { .. } => "OriginalLanguageSpecification",
            Self::QualityProfile { .. } => "QualityProfileSpecification",
            Self::RootFolder { .. } => "RootFolderSpecification",
            Self::SeriesType { .. } => "SeriesTypeSpecification",
            Self::Status { .. } => "StatusSpecification",
            Self::Tag { .. } => "TagSpecification",
            Self::Year { .. } => "YearSpecification",
            Self::Unknown { type_name, .. } => type_name,
        }
    }

    /// `ImplementationName`.
    pub fn implementation_name(&self) -> &str {
        match self {
            Self::Genre { .. } => "Genre",
            Self::Monitored => "Monitored",
            Self::OriginalLanguage { .. } => "Original Language",
            Self::QualityProfile { .. } => "Quality Profile",
            Self::RootFolder { .. } => "Root Folder",
            Self::SeriesType { .. } => "Series Type",
            Self::Status { .. } => "Status",
            Self::Tag { .. } => "Tag",
            Self::Year { .. } => "Year",
            Self::Unknown { type_name, .. } => type_name,
        }
    }

    /// `Order`.
    pub fn order(&self) -> i32 {
        match self {
            Self::SeriesType { .. } => 2,
            _ => 1,
        }
    }

    /// The default (empty) specification of an implementation.
    pub fn default_for(implementation: &str) -> Option<Self> {
        auto_tagging_implementations()
            .into_iter()
            .find(|k| k.type_name() == implementation)
    }
}

/// One condition of an auto-tagging rule.
#[derive(Debug, Clone, PartialEq)]
pub struct AutoTagSpecification {
    pub name: String,
    pub negate: bool,
    pub required: bool,
    pub kind: AutoTaggingSpecificationKind,
}

/// An auto-tagging rule (`AutoTag`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct AutoTag {
    pub id: AutoTaggingId,
    pub name: String,
    pub remove_tags_automatically: bool,
    pub tags: BTreeSet<TagId>,
    pub specifications: Vec<AutoTagSpecification>,
}

fn get_ci<'a>(map: &'a Map<String, Value>, key: &str) -> Option<&'a Value> {
    map.iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(key))
        .map(|(_, v)| v)
}

/// The text .NET's `JsonElement.ToString()` gives for a value.
fn element_text(v: &Value) -> Option<String> {
    match v {
        Value::Null => None,
        Value::String(s) => Some(s.clone()),
        Value::Bool(b) => Some(if *b { "True" } else { "False" }.into()),
        other => Some(other.to_string()),
    }
}

fn int_of(v: Option<&Value>) -> i32 {
    v.and_then(element_text)
        .and_then(|s| s.trim().parse::<i32>().ok())
        .unwrap_or(0)
}

fn string_of(v: Option<&Value>) -> String {
    v.and_then(element_text).unwrap_or_default()
}

/// `IEnumerable<string>`: a string array, or a comma-separated string.
fn strings_of(v: Option<&Value>) -> Vec<String> {
    match v {
        Some(Value::Array(items)) => items.iter().filter_map(element_text).collect(),
        Some(Value::String(s)) => s
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect(),
        _ => Vec::new(),
    }
}

fn bool_of(v: Option<&Value>) -> bool {
    matches!(v, Some(Value::Bool(true)))
}

impl AutoTagSpecification {
    /// Reads the stored `{type, body}` wrapper (properties case-insensitive).
    pub fn from_stored(type_name: &str, body: &Value) -> Self {
        let empty = Map::new();
        let body = body.as_object().unwrap_or(&empty);
        let value = get_ci(body, "value");
        use AutoTaggingSpecificationKind as K;
        let kind = match type_name {
            "GenreSpecification" => K::Genre {
                value: strings_of(value),
            },
            "MonitoredSpecification" => K::Monitored,
            "OriginalLanguageSpecification" => K::OriginalLanguage {
                value: int_of(value),
            },
            "QualityProfileSpecification" => K::QualityProfile {
                value: int_of(value),
            },
            "RootFolderSpecification" => K::RootFolder {
                value: string_of(value),
            },
            "SeriesTypeSpecification" => K::SeriesType {
                value: int_of(value),
            },
            "StatusSpecification" => K::Status {
                status: int_of(get_ci(body, "status")),
            },
            "TagSpecification" => K::Tag {
                value: int_of(value),
            },
            "YearSpecification" => K::Year {
                min: int_of(get_ci(body, "min")),
                max: int_of(get_ci(body, "max")),
            },
            other => K::Unknown {
                type_name: other.to_owned(),
                body: body.clone(),
            },
        };
        Self {
            name: string_of(get_ci(body, "name")),
            negate: bool_of(get_ci(body, "negate")),
            required: bool_of(get_ci(body, "required")),
            kind,
        }
    }

    /// The stored body (upstream serialises the runtime type: its
    /// settings, `order`, `implementationName`, `name`, `negate`,
    /// `required`).
    pub fn to_stored_body(&self) -> Value {
        use AutoTaggingSpecificationKind as K;
        let mut body = Map::new();
        if let K::Unknown { body: stored, .. } = &self.kind {
            body.extend(stored.clone());
        } else {
            body.insert("order".into(), Value::from(self.kind.order()));
            body.insert(
                "implementationName".into(),
                Value::from(self.kind.implementation_name()),
            );
            for (name, value) in self.field_values() {
                body.insert(name.into(), value);
            }
        }
        body.insert("name".into(), Value::from(self.name.as_str()));
        body.insert("negate".into(), Value::from(self.negate));
        body.insert("required".into(), Value::from(self.required));
        Value::Object(body)
    }

    fn field_values(&self) -> Vec<(&'static str, Value)> {
        use AutoTaggingSpecificationKind as K;
        match &self.kind {
            K::Genre { value } => vec![("value", Value::from(value.clone()))],
            K::Monitored | K::Unknown { .. } => Vec::new(),
            K::OriginalLanguage { value }
            | K::QualityProfile { value }
            | K::SeriesType { value }
            | K::Tag { value } => vec![("value", Value::from(*value))],
            K::RootFolder { value } => vec![("value", Value::from(value.as_str()))],
            K::Status { status } => vec![("status", Value::from(*status))],
            K::Year { min, max } => vec![("min", Value::from(*min)), ("max", Value::from(*max))],
        }
    }

    /// `SchemaBuilder.ToSchema(spec)` fields (0-based `order`, as a real
    /// Sonarr 4.0.20 reports them).
    pub fn fields(&self) -> Vec<Field> {
        use AutoTaggingSpecificationKind as K;
        let field = |order: i32, name: &str, label: &str, field_type: &str, value: Value| Field {
            order,
            name: name.to_owned(),
            label: Some(label.to_owned()),
            value,
            field_type: field_type.to_owned(),
            privacy: "normal".to_owned(),
            ..Default::default()
        };
        let enum_options = |members: &[(&str, i32)]| {
            let mut options: Vec<SelectOption> = members
                .iter()
                .map(|(name, value)| SelectOption {
                    value: *value,
                    name: (*name).to_owned(),
                    order: *value,
                    hint: None,
                })
                .collect();
            options.sort_by_key(|o| o.order);
            options
        };
        match &self.kind {
            K::Genre { value } => vec![field(
                0,
                "value",
                "Genre(s)",
                "tag",
                Value::from(value.clone()),
            )],
            K::Monitored | K::Unknown { .. } => Vec::new(),
            K::OriginalLanguage { value } => {
                let mut languages: Vec<&Language> =
                    Language::all().iter().filter(|l| l.id >= 0).collect();
                languages.sort_by(|a, b| (a.id > 0).cmp(&(b.id > 0)).then(a.name.cmp(b.name)));
                let mut f = field(0, "value", "Language", "select", Value::from(*value));
                f.select_options = Some(
                    languages
                        .into_iter()
                        .map(|l| SelectOption {
                            value: l.id,
                            name: l.name.to_owned(),
                            order: 0,
                            hint: None,
                        })
                        .collect(),
                );
                vec![f]
            }
            K::QualityProfile { value } => vec![field(
                0,
                "value",
                "Quality Profile",
                "qualityProfile",
                Value::from(*value),
            )],
            K::RootFolder { value } => vec![field(
                0,
                "value",
                "Root Folder",
                "rootFolder",
                Value::from(value.as_str()),
            )],
            K::SeriesType { value } => {
                let mut f = field(0, "value", "Series Type", "select", Value::from(*value));
                f.select_options =
                    Some(enum_options(&[("Standard", 0), ("Daily", 1), ("Anime", 2)]));
                vec![f]
            }
            K::Status { status } => {
                let mut f = field(0, "status", "Status", "select", Value::from(*status));
                f.select_options = Some(enum_options(&[
                    ("Deleted", -1),
                    ("Continuing", 0),
                    ("Ended", 1),
                    ("Upcoming", 2),
                ]));
                vec![f]
            }
            K::Tag { value } => vec![field(0, "value", "Tag", "seriesTag", Value::from(*value))],
            K::Year { min, max } => vec![
                field(0, "min", "Minimum Year", "number", Value::from(*min)),
                field(1, "max", "Maximum Year", "number", Value::from(*max)),
            ],
        }
    }

    /// `ReadFromSchema`: a specification of `implementation` from API
    /// fields (matched by name; missing fields keep their defaults).
    pub fn from_fields(
        implementation: &str,
        name: String,
        negate: bool,
        required: bool,
        fields: &[Field],
    ) -> SettingsResult<Self> {
        let kind = AutoTaggingSpecificationKind::default_for(implementation).ok_or_else(|| {
            SettingsError::Invalid(format!(
                "{implementation} is not a valid specification implementation"
            ))
        })?;
        let get = |n: &str| fields.iter().find(|f| f.name == n).map(|f| &f.value);
        use AutoTaggingSpecificationKind as K;
        let kind = match kind {
            K::Genre { .. } => K::Genre {
                value: strings_of(get("value")),
            },
            K::OriginalLanguage { .. } => K::OriginalLanguage {
                value: int_of(get("value")),
            },
            K::QualityProfile { .. } => K::QualityProfile {
                value: int_of(get("value")),
            },
            K::RootFolder { .. } => K::RootFolder {
                value: string_of(get("value")),
            },
            K::SeriesType { .. } => K::SeriesType {
                value: int_of(get("value")),
            },
            K::Status { .. } => K::Status {
                status: int_of(get("status")),
            },
            K::Tag { .. } => K::Tag {
                value: int_of(get("value")),
            },
            K::Year { .. } => K::Year {
                min: int_of(get("min")),
                max: int_of(get("max")),
            },
            other => other,
        };
        Ok(Self {
            name,
            negate,
            required,
            kind,
        })
    }

    /// The specification's own validator (`Validate()`).
    pub fn validate(&self) -> Vec<ValidationFailure> {
        use AutoTaggingSpecificationKind as K;
        let fail = |p: &str, m: String| ValidationFailure {
            property_name: p.to_owned(),
            error_message: m,
        };
        let mut out = Vec::new();
        match &self.kind {
            K::Genre { value } if value.is_empty() => {
                out.push(fail("Value", "'Value' must not be empty.".into()));
            }
            K::OriginalLanguage { value } if *value < 0 => out.push(fail(
                "Value",
                "'Value' must be greater than or equal to '0'.".into(),
            )),
            K::QualityProfile { value } | K::Tag { value } if *value <= 0 => {
                out.push(fail("Value", "'Value' must be greater than '0'.".into()));
            }
            K::RootFolder { value }
                if !crate::disk::path_ext::is_path_valid(
                    value,
                    crate::disk::PathValidation::CurrentOs,
                ) =>
            {
                out.push(fail("Value", format!("Invalid Path: '{value}'")));
            }
            K::SeriesType { value } if !(0..=2).contains(value) => out.push(fail(
                "Value",
                format!("'Value' has a range of values which does not include '{value}'."),
            )),
            K::Year { min, max } => {
                if *min == 0 {
                    out.push(fail("Min", "'Min' must not be empty.".into()));
                }
                if *min <= 0 {
                    out.push(fail("Min", "'Min' must be greater than '0'.".into()));
                }
                if *max == 0 {
                    out.push(fail("Max", "'Max' must not be empty.".into()));
                }
                if max < min {
                    out.push(fail(
                        "Max",
                        format!("'Max' must be greater than or equal to '{min}'."),
                    ));
                }
            }
            _ => {}
        }
        out
    }
}

fn row_to_model(row: AutoTagRow) -> AutoTag {
    AutoTag {
        id: AutoTaggingId::new(row.id),
        name: row.name,
        remove_tags_automatically: row.remove_tags_automatically,
        tags: row.tags.into_iter().map(TagId::new).collect(),
        specifications: row
            .specifications
            .iter()
            .map(|s| AutoTagSpecification::from_stored(&s.type_name, &s.body))
            .collect(),
    }
}

fn model_to_row(t: &AutoTag) -> AutoTagRow {
    AutoTagRow {
        id: t.id.get(),
        name: t.name.clone(),
        remove_tags_automatically: t.remove_tags_automatically,
        tags: t.tags.iter().map(|t| t.get()).collect(),
        specifications: t
            .specifications
            .iter()
            .map(|s| SpecificationRow {
                type_name: s.kind.type_name().to_owned(),
                body: s.to_stored_body(),
            })
            .collect(),
    }
}

/// Upstream `AutoTaggingService`.
#[derive(Debug, Clone)]
pub struct AutoTaggingService {
    ctx: AppContext,
    repo: AutoTaggingRepository,
}

impl AutoTaggingService {
    pub fn new(ctx: &AppContext) -> Self {
        Self {
            ctx: ctx.clone(),
            repo: AutoTaggingRepository::new(ctx.main_db().pool()),
        }
    }

    pub async fn all(&self) -> SettingsResult<Vec<AutoTag>> {
        Ok(self
            .repo
            .all()
            .await?
            .into_iter()
            .map(row_to_model)
            .collect())
    }

    pub async fn get(&self, id: AutoTaggingId) -> SettingsResult<AutoTag> {
        Ok(row_to_model(self.repo.get(id.get()).await?))
    }

    pub async fn insert(&self, tag: &AutoTag) -> SettingsResult<AutoTag> {
        let mut row = model_to_row(tag);
        row.id = 0;
        let saved = row_to_model(self.repo.insert(row).await?);
        publish(&self.ctx, "autotagging", ResourceAction::Created, None);
        Ok(saved)
    }

    pub async fn update(&self, tag: &AutoTag) -> SettingsResult<()> {
        self.repo.update(&model_to_row(tag)).await?;
        publish(&self.ctx, "autotagging", ResourceAction::Updated, None);
        Ok(())
    }

    pub async fn delete(&self, id: AutoTaggingId) -> SettingsResult<()> {
        self.repo.delete(id.get()).await?;
        publish(&self.ctx, "autotagging", ResourceAction::Deleted, None);
        Ok(())
    }
}
