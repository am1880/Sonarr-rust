//! API-facing field schema of specifications, as upstream's
//! `CustomFormatSpecificationSchema` + `SchemaBuilder` (Sonarr.Http
//! `ClientSchema`) produce it, plus the reverse `ReadFromSchema`.
//!
//! Plain data: the API crate owns the wire resources and may serialise
//! these directly (serde derives use upstream's camelCase names and omit
//! nulls, like the API's `WhenWritingNull`).

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sonarr_parser::Language;

use super::input::{INDEXER_FLAG_NAMES, RELEASE_TYPE_NAMES};
use super::regex::RegexPattern;
use super::specification::{
    double_value, implementation_templates, Specification, SpecificationError, SpecificationKind,
    QUALITY_SOURCES, RESOLUTIONS,
};
use crate::models::CustomFormat;

/// An option of a select field (`SelectOption`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SelectOption {
    pub value: i32,
    pub name: String,
    pub order: i32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
}

/// A settings field (`Sonarr.Http.ClientSchema.Field`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Field {
    pub order: i32,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub help_text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub help_text_warning: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub help_link: Option<String>,
    #[serde(skip_serializing_if = "Value::is_null")]
    pub value: Value,
    /// `FieldType` in camelCase: `textbox`, `number`, `checkbox`, `select`.
    #[serde(rename = "type")]
    pub field_type: String,
    pub advanced: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub select_options: Option<Vec<SelectOption>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub select_options_provider_action: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub section: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hidden: Option<String>,
    /// `PrivacyLevel` in camelCase; always `normal` for specifications.
    pub privacy: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub placeholder: Option<String>,
    pub is_float: bool,
}

/// `CustomFormatSpecificationSchema` (id is never set, so omitted).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SpecificationSchema {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub implementation: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub implementation_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub info_link: Option<String>,
    pub negate: bool,
    pub required: bool,
    pub fields: Vec<Field>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub presets: Option<Vec<SpecificationSchema>>,
}

/// English strings of the localisation keys used by specification fields
/// (upstream `Localization/Core/en.json`).
fn localize(key: &str) -> String {
    match key {
        "CustomFormatsSpecificationRegularExpression" => "Regular Expression",
        "CustomFormatsSpecificationRegularExpressionHelpText" => {
            "Custom Format RegEx is Case Insensitive"
        }
        "CustomFormatsSpecificationLanguage" => "Language",
        "CustomFormatsSpecificationExceptLanguage" => "Except Language",
        "CustomFormatsSpecificationExceptLanguageHelpText" => {
            "Matches if any language other than the selected language is present"
        }
        "CustomFormatsSpecificationFlag" => "Flag",
        "CustomFormatsSpecificationSource" => "Source",
        "CustomFormatsSpecificationResolution" => "Resolution",
        "CustomFormatsSpecificationMinimumSize" => "Minimum Size",
        "CustomFormatsSpecificationMinimumSizeHelpText" => "Release must be greater than this size",
        "CustomFormatsSpecificationMaximumSize" => "Maximum Size",
        "CustomFormatsSpecificationMaximumSizeHelpText" => {
            "Release must be less than or equal to this size"
        }
        "ReleaseType" => "Release Type",
        other => other,
    }
    .to_owned()
}

fn base_field(order: i32, name: &str, label_key: &str, field_type: &str, value: Value) -> Field {
    Field {
        order,
        name: name.to_owned(),
        label: Some(localize(label_key)),
        value,
        field_type: field_type.to_owned(),
        privacy: "normal".to_owned(),
        ..Default::default()
    }
}

/// Select options of a plain enum without `FieldOption` attributes:
/// name = member name, order = value, sorted by order.
fn enum_options(members: &[(i32, &str)]) -> Vec<SelectOption> {
    let mut options: Vec<SelectOption> = members
        .iter()
        .map(|(value, name)| SelectOption {
            value: *value,
            name: name.replace('_', " "),
            order: *value,
            hint: None,
        })
        .collect();
    options.sort_by_key(|o| o.order);
    options
}

/// `ReleaseType` select options: `Unknown` has no `FieldOption` (order =
/// value); the others carry labels, a hint `(value)` and their attribute's
/// caller line number as order.
fn release_type_options() -> Vec<SelectOption> {
    let labelled = [
        (1, "Single Episode", 9),
        (2, "Multi-Episode", 12),
        (3, "Season Pack", 15),
        (4, "Multi-Season Pack", 18),
    ];
    let mut options = vec![SelectOption {
        value: 0,
        name: RELEASE_TYPE_NAMES[0].1.to_owned(),
        order: 0,
        hint: None,
    }];
    options.extend(labelled.iter().map(|(value, label, order)| SelectOption {
        value: *value,
        name: (*label).to_owned(),
        order: *order,
        hint: Some(format!("({value})")),
    }));
    options.sort_by_key(|o| o.order);
    options
}

/// `LanguageFieldConverter`: ids <= 0 first, then by name.
fn language_options() -> Vec<SelectOption> {
    let mut langs: Vec<Language> = Language::all().to_vec();
    langs.sort_by(|a, b| (a.id > 0).cmp(&(b.id > 0)).then_with(|| a.name.cmp(b.name)));
    langs
        .into_iter()
        .map(|l| SelectOption {
            value: l.id,
            name: l.name.to_owned(),
            order: 0,
            hint: None,
        })
        .collect()
}

fn regex_value(pattern: &RegexPattern) -> Value {
    // Upstream's default (null) pattern is omitted from the field.
    if pattern.as_str().is_empty() {
        Value::Null
    } else {
        Value::from(pattern.as_str())
    }
}

/// `SchemaBuilder.ToSchema(spec)`: the specification's settings fields,
/// numbered from 0.
pub fn fields(kind: &SpecificationKind) -> Vec<Field> {
    let select = |label: &str, value: i32, options: Vec<SelectOption>| {
        let mut f = base_field(0, "value", label, "select", Value::from(value));
        f.select_options = Some(options);
        f
    };
    match kind {
        SpecificationKind::ReleaseTitle { value } | SpecificationKind::ReleaseGroup { value } => {
            let mut f = base_field(
                0,
                "value",
                "CustomFormatsSpecificationRegularExpression",
                "textbox",
                regex_value(value),
            );
            f.help_text = Some(localize(
                "CustomFormatsSpecificationRegularExpressionHelpText",
            ));
            vec![f]
        }
        SpecificationKind::Language {
            value,
            except_language,
        } => {
            let lang = select(
                "CustomFormatsSpecificationLanguage",
                *value,
                language_options(),
            );
            let mut except = base_field(
                1,
                "exceptLanguage",
                "CustomFormatsSpecificationExceptLanguage",
                "checkbox",
                Value::from(*except_language),
            );
            except.help_text = Some(localize("CustomFormatsSpecificationExceptLanguageHelpText"));
            vec![lang, except]
        }
        SpecificationKind::IndexerFlag { value } => vec![select(
            "CustomFormatsSpecificationFlag",
            *value,
            enum_options(&INDEXER_FLAG_NAMES),
        )],
        SpecificationKind::Source { value } => vec![select(
            "CustomFormatsSpecificationSource",
            *value,
            enum_options(&QUALITY_SOURCES),
        )],
        SpecificationKind::Resolution { value } => vec![select(
            "CustomFormatsSpecificationResolution",
            *value,
            enum_options(&RESOLUTIONS),
        )],
        SpecificationKind::ReleaseType { value } => {
            vec![select("ReleaseType", *value, release_type_options())]
        }
        SpecificationKind::Size { min, max } => {
            let mut min_f = base_field(
                0,
                "min",
                "CustomFormatsSpecificationMinimumSize",
                "number",
                double_value(*min),
            );
            min_f.help_text = Some(localize("CustomFormatsSpecificationMinimumSizeHelpText"));
            min_f.unit = Some("GB".into());
            min_f.is_float = true;
            let mut max_f = base_field(
                1,
                "max",
                "CustomFormatsSpecificationMaximumSize",
                "number",
                double_value(*max),
            );
            max_f.help_text = Some(localize("CustomFormatsSpecificationMaximumSizeHelpText"));
            max_f.unit = Some("GB".into());
            max_f.is_float = true;
            vec![min_f, max_f]
        }
        SpecificationKind::Unknown { .. } => Vec::new(),
    }
}

/// `CustomFormatSpecificationSchemaMapper.ToSchema`.
pub fn to_schema(spec: &Specification) -> SpecificationSchema {
    SpecificationSchema {
        name: (!spec.name.is_empty()).then(|| spec.name.clone()),
        implementation: spec.kind.type_name().to_owned(),
        implementation_name: Some(spec.kind.implementation_name().to_owned()),
        info_link: Some(spec.kind.info_link().to_owned()),
        negate: spec.negate,
        required: spec.required,
        fields: fields(&spec.kind),
        presets: None,
    }
}

/// `CustomFormatResourceMapper.MapSpecification`: builds a specification
/// from its API form (`SchemaBuilder.ReadFromSchema`). Fields are matched
/// by name; missing fields keep their defaults.
pub fn from_schema(schema: &SpecificationSchema) -> Result<Specification, SpecificationError> {
    let mut kind = SpecificationKind::default_for(&schema.implementation)
        .ok_or_else(|| SpecificationError::UnknownImplementation(schema.implementation.clone()))?;
    let field = |name: &str| {
        schema
            .fields
            .iter()
            .find(|f| f.name == name)
            .map(|f| &f.value)
    };

    match &mut kind {
        SpecificationKind::ReleaseTitle { value } | SpecificationKind::ReleaseGroup { value } => {
            if let Some(v) = field("value") {
                *value = RegexPattern::new(read_string_field("value", v)?);
            }
        }
        SpecificationKind::Language {
            value,
            except_language,
        } => {
            if let Some(v) = field("value") {
                *value = read_int_field(v);
            }
            if let Some(v) = field("exceptLanguage") {
                *except_language = read_bool_field("exceptLanguage", v)?;
            }
        }
        SpecificationKind::IndexerFlag { value }
        | SpecificationKind::Source { value }
        | SpecificationKind::Resolution { value }
        | SpecificationKind::ReleaseType { value } => {
            if let Some(v) = field("value") {
                *value = read_int_field(v);
            }
        }
        SpecificationKind::Size { min, max } => {
            if let Some(v) = field("min") {
                *min = read_double_field(v);
            }
            if let Some(v) = field("max") {
                *max = read_double_field(v);
            }
        }
        SpecificationKind::Unknown { .. } => {}
    }

    Ok(Specification {
        name: schema.name.clone().unwrap_or_default(),
        negate: schema.negate,
        required: schema.required,
        kind,
    })
}

/// The text .NET's `JsonElement.ToString()` gives for a value.
fn element_text(v: &Value) -> Option<String> {
    match v {
        Value::Null => None,
        Value::String(s) => Some(s.clone()),
        Value::Bool(true) => Some("True".into()),
        Value::Bool(false) => Some("False".into()),
        other => Some(other.to_string()),
    }
}

/// `int` converter: `ParseInt32() ?? 0` (`int.TryParse`).
fn read_int_field(v: &Value) -> i32 {
    element_text(v)
        .and_then(|s| s.trim().parse::<i32>().ok())
        .unwrap_or(0)
}

/// `double` converter: `ParseDouble() ?? 0.0` (`,` read as `.`).
fn read_double_field(v: &Value) -> f64 {
    element_text(v)
        .and_then(|s| s.replace(',', ".").trim().parse::<f64>().ok())
        .filter(|d| d.is_finite())
        .unwrap_or(0.0)
}

/// `bool` fields are JSON-deserialised; null sets the default.
fn read_bool_field(name: &str, v: &Value) -> Result<bool, SpecificationError> {
    match v {
        Value::Null => Ok(false),
        Value::Bool(b) => Ok(*b),
        _ => Err(SpecificationError::InvalidFieldValue {
            field: name.to_owned(),
            reason: "expected a boolean".into(),
        }),
    }
}

/// `string` fields are JSON-deserialised; null leaves no pattern.
fn read_string_field(name: &str, v: &Value) -> Result<String, SpecificationError> {
    match v {
        Value::Null => Ok(String::new()),
        Value::String(s) => Ok(s.clone()),
        _ => Err(SpecificationError::InvalidFieldValue {
            field: name.to_owned(),
            reason: "expected a string".into(),
        }),
    }
}

/// Upstream's built-in presets (`CustomFormatController.GetPresets`,
/// before the existing formats' conditions).
pub fn builtin_presets() -> Vec<Specification> {
    [
        ("x264", r"(x|h)\.?264"),
        ("x265", r"(((x|h)\.?265)|(HEVC))"),
        ("Simple Hardcoded Subs", r"subs?"),
        (
            "Hardcoded Subs",
            r"\b(?<hcsub>(\w+SUBS?)\b)|(?<hc>(HC|SUBBED))\b",
        ),
        (
            "Surround Sound",
            r"DTS.?(HD|ES|X(?!\D))|TRUEHD|ATMOS|DD(\+|P).?([5-9])|EAC3.?([5-9])",
        ),
        ("Preferred Words", r"\b(SPARKS|Framestor)\b"),
    ]
    .into_iter()
    .map(|(name, pattern)| {
        Specification::new(
            name,
            SpecificationKind::ReleaseTitle {
                value: RegexPattern::new(pattern),
            },
        )
    })
    .collect()
}

/// `GET /api/v3/customformat/schema` (`CustomFormatController.GetTemplates`):
/// one default template per implementation, ordered by `Order`, each with
/// its presets (the built-ins plus every existing format's conditions,
/// renamed `"{format}: {condition}"`).
pub fn schema_templates(existing_formats: &[CustomFormat]) -> Vec<SpecificationSchema> {
    let mut presets = builtin_presets();
    for format in existing_formats {
        for spec in &format.specifications {
            let mut preset = spec.clone();
            preset.name = format!("{}: {}", format.name, preset.name);
            presets.push(preset);
        }
    }

    implementation_templates()
        .iter()
        .map(|template| {
            let mut schema = to_schema(template);
            schema.presets = Some(
                presets
                    .iter()
                    .filter(|p| p.kind.type_name() == schema.implementation)
                    .map(to_schema)
                    .collect(),
            );
            schema
        })
        .collect()
}
