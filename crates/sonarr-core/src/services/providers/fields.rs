//! Provider settings fields: one shape for the schemas of every provider
//! crate (upstream `Sonarr.Http.ClientSchema.Field`), plus upstream
//! `SchemaBuilder.ToSchema` (values, secret masking) and
//! `SchemaBuilder.ReadFromSchema` (settings from submitted fields).

use serde_json::{Map, Value};

/// The mask upstream shows instead of a set password / API key.
pub const PRIVATE_VALUE: &str = "********";

/// A select option (upstream `SelectOption`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldSelectOption {
    pub value: i32,
    pub name: String,
    pub order: i32,
    pub hint: Option<String>,
}

/// One settings field (upstream `Field`). `field_type` and `privacy` are
/// the camelCase wire names (`"textbox"`, `"apiKey"`).
#[derive(Debug, Clone, PartialEq)]
pub struct ProviderField {
    pub order: i32,
    /// camelCase property path, e.g. `"baseUrl"` or `"seedCriteria.seedRatio"`.
    pub name: String,
    pub label: Option<String>,
    pub unit: Option<String>,
    pub help_text: Option<String>,
    pub help_text_warning: Option<String>,
    pub help_link: Option<String>,
    pub value: Value,
    pub field_type: String,
    pub advanced: bool,
    pub select_options: Option<Vec<FieldSelectOption>>,
    pub select_options_provider_action: Option<String>,
    pub section: Option<String>,
    pub hidden: Option<String>,
    pub privacy: String,
    pub placeholder: Option<String>,
    pub is_float: bool,
}

impl ProviderField {
    /// Whether upstream masks this field's value (`Password` / `ApiKey`
    /// privacy).
    pub fn is_secret(&self) -> bool {
        self.privacy == "password" || self.privacy == "apiKey"
    }
}

/// The real languages (every language but Unknown) as select options, for
/// fields using upstream's `RealLanguageFieldConverter`.
fn real_language_options() -> Vec<FieldSelectOption> {
    let mut all: Vec<&crate::Language> = crate::Language::all()
        .iter()
        .filter(|l| l.id != 0)
        .collect();
    all.sort_by(|a, b| (a.id > 0).cmp(&(b.id > 0)).then_with(|| a.name.cmp(b.name)));
    all.into_iter()
        .map(|l| FieldSelectOption {
            value: l.id,
            name: l.name.to_string(),
            order: 0,
            hint: None,
        })
        .collect()
}

fn opt(s: Option<&str>) -> Option<String> {
    s.map(str::to_string)
}

/// Converts an indexer crate field.
pub fn from_indexer(f: sonarr_indexers::FieldSchema) -> ProviderField {
    let select_options = match (f.select_options, f.select_options_converter) {
        (Some(options), _) => Some(
            options
                .into_iter()
                .map(|o| FieldSelectOption {
                    value: o.value,
                    name: o.name,
                    order: o.order,
                    hint: o.hint,
                })
                .collect(),
        ),
        (None, Some("RealLanguageFieldConverter")) => Some(real_language_options()),
        (None, _) => None,
    };
    ProviderField {
        order: f.order,
        name: f.name,
        label: Some(f.label.to_string()),
        unit: opt(f.unit),
        help_text: opt(f.help_text),
        help_text_warning: opt(f.help_text_warning),
        help_link: opt(f.help_link),
        value: f.value,
        field_type: f.field_type.as_str().to_string(),
        advanced: f.advanced,
        select_options,
        select_options_provider_action: opt(f.select_options_provider_action),
        section: opt(f.section),
        hidden: opt(f.hidden),
        privacy: f.privacy.as_str().to_string(),
        placeholder: opt(f.placeholder),
        is_float: f.is_float,
    }
}

/// Converts a download client crate field.
pub fn from_download(f: sonarr_download::FieldSchema) -> ProviderField {
    let select_options = if f.select_options.is_empty() {
        None
    } else {
        Some(
            f.select_options
                .iter()
                .map(|o| FieldSelectOption {
                    value: o.value,
                    name: o.name.to_string(),
                    order: o.order,
                    hint: opt(o.hint),
                })
                .collect(),
        )
    };
    ProviderField {
        order: f.order,
        name: f.name.to_string(),
        label: Some(f.label.to_string()),
        unit: opt(f.unit),
        help_text: opt(f.help_text),
        help_text_warning: opt(f.help_text_warning),
        help_link: opt(f.help_link),
        value: f.value,
        field_type: f.field_type.as_str().to_string(),
        advanced: f.advanced,
        select_options,
        select_options_provider_action: opt(f.select_options_provider_action),
        section: opt(f.section),
        hidden: opt(f.hidden),
        privacy: f.privacy.as_str().to_string(),
        placeholder: opt(f.placeholder),
        is_float: f.is_float,
    }
}

/// Converts a notification crate field.
pub fn from_notify(f: sonarr_notify::FieldSchema) -> ProviderField {
    let select_options = if f.select_options.is_empty() {
        None
    } else {
        Some(
            f.select_options
                .into_iter()
                .map(|o| FieldSelectOption {
                    value: o.value,
                    name: o.name,
                    order: o.order,
                    hint: o.hint,
                })
                .collect(),
        )
    };
    ProviderField {
        order: f.order,
        name: f.name,
        label: f.label,
        unit: f.unit,
        help_text: f.help_text,
        help_text_warning: f.help_text_warning,
        help_link: f.help_link,
        value: f.value,
        field_type: f.field_type.as_str().to_string(),
        advanced: f.advanced,
        select_options,
        select_options_provider_action: f.select_options_provider_action,
        section: f.section,
        hidden: f.hidden,
        privacy: f.privacy.as_str().to_string(),
        placeholder: f.placeholder,
        is_float: f.is_float,
    }
}

/// The value at camelCase `path` (`"a.b"`) in `settings`, matching keys
/// case-insensitively as upstream's JSON reader does.
pub fn get_path<'a>(settings: &'a Value, path: &str) -> Option<&'a Value> {
    let mut current = settings;
    for part in path.split('.') {
        let obj = current.as_object()?;
        current = match obj.get(part) {
            Some(v) => v,
            None => obj
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(part))
                .map(|(_, v)| v)?,
        };
    }
    Some(current)
}

fn set_path(settings: &mut Value, path: &str, value: Value) {
    if !settings.is_object() {
        *settings = Value::Object(Map::new());
    }
    let mut current = settings;
    let mut parts = path.split('.').peekable();
    while let Some(part) = parts.next() {
        let Some(obj) = current.as_object_mut() else {
            return;
        };
        let key = obj
            .keys()
            .find(|k| k.eq_ignore_ascii_case(part))
            .cloned()
            .unwrap_or_else(|| part.to_string());
        if parts.peek().is_none() {
            obj.insert(key, value);
            return;
        }
        let entry = obj.entry(key).or_insert_with(|| Value::Object(Map::new()));
        if !entry.is_object() {
            *entry = Value::Object(Map::new());
        }
        current = entry;
    }
}

/// Fills each field's value from `settings` and masks set secrets
/// (upstream `SchemaBuilder.ToSchema`).
pub fn with_values(mut fields: Vec<ProviderField>, settings: &Value) -> Vec<ProviderField> {
    for field in &mut fields {
        field.value = get_path(settings, &field.name)
            .cloned()
            .unwrap_or(Value::Null);
        mask(field);
    }
    fields.sort_by_key(|f| f.order);
    fields
}

/// Replaces a set secret value with [`PRIVATE_VALUE`].
pub fn mask(field: &mut ProviderField) {
    let set = match &field.value {
        Value::Null => false,
        Value::String(s) => !s.is_empty(),
        _ => true,
    };
    if set && field.is_secret() {
        field.value = Value::String(PRIVATE_VALUE.to_string());
    }
}

/// Coerces a submitted value towards the type of the default value, as
/// upstream's per-type field setters do (numbers and booleans sent as
/// strings, comma-separated integer lists).
fn coerce(value: Value, default: Option<&Value>) -> Value {
    match (default, value) {
        (Some(Value::Number(_)), Value::String(s)) => {
            let t = s.trim();
            if let Ok(i) = t.parse::<i64>() {
                Value::from(i)
            } else if let Ok(f) = t.parse::<f64>() {
                serde_json::Number::from_f64(f)
                    .map(Value::Number)
                    .unwrap_or(Value::Null)
            } else {
                Value::String(s)
            }
        }
        (Some(Value::Bool(_)), Value::String(s)) => match s.trim().to_ascii_lowercase().as_str() {
            "true" => Value::Bool(true),
            "false" => Value::Bool(false),
            _ => Value::String(s),
        },
        (Some(Value::Array(d)), Value::String(s)) => {
            let numeric = d.first().is_none_or(Value::is_number);
            let parts = s.split(',').map(str::trim).filter(|p| !p.is_empty());
            if numeric {
                Value::Array(
                    parts
                        .filter_map(|p| p.parse::<i64>().ok())
                        .map(Value::from)
                        .collect(),
                )
            } else {
                Value::Array(parts.map(|p| Value::String(p.to_string())).collect())
            }
        }
        (Some(Value::Array(_)), Value::Null) => Value::Array(Vec::new()),
        (Some(d @ (Value::Number(_) | Value::Bool(_))), Value::Null) => d.clone(),
        (_, v) => v,
    }
}

/// The settings document as upstream stores it: System.Text.Json with
/// `DefaultIgnoreCondition = WhenWritingNull` (`ProviderRepository`) omits
/// every property whose value is null, at any depth (array elements are
/// kept).
pub fn stored_settings(settings: &Value) -> Value {
    fn strip(value: &Value) -> Value {
        match value {
            Value::Object(map) => Value::Object(
                map.iter()
                    .filter(|(_, v)| !v.is_null())
                    .map(|(k, v)| (k.clone(), strip(v)))
                    .collect(),
            ),
            Value::Array(items) => Value::Array(items.iter().map(strip).collect()),
            other => other.clone(),
        }
    }
    strip(settings)
}

/// `settings` as a save from the UI would rebuild it (upstream deserialises
/// the stored JSON into the settings class, so keys it does not model and
/// null-vs-missing make no difference): the default settings overwritten
/// with each schema field's value, nulls dropped.
pub fn normalized_settings(
    schema: &[ProviderField],
    defaults: Option<&Value>,
    settings: &Value,
) -> Value {
    if schema.is_empty() {
        return stored_settings(settings);
    }
    let submitted: Vec<SubmittedField> = schema
        .iter()
        .map(|f| SubmittedField {
            name: f.name.clone(),
            value: get_path(settings, &f.name).cloned().unwrap_or(Value::Null),
        })
        .collect();
    stored_settings(&read_from_schema(schema, defaults, &submitted, None))
}

/// A submitted field: its name and value.
#[derive(Debug, Clone, PartialEq)]
pub struct SubmittedField {
    pub name: String,
    pub value: Value,
}

/// Upstream `SchemaBuilder.ReadFromSchema`: the settings document built
/// from the implementation's default settings, overwritten with the
/// submitted value of every schema field. A submitted [`PRIVATE_VALUE`]
/// for a secret field keeps the value in `existing`.
///
/// For an implementation without a schema (unknown here), the existing
/// settings are kept as they are so nothing is lost.
pub fn read_from_schema(
    schema: &[ProviderField],
    defaults: Option<&Value>,
    submitted: &[SubmittedField],
    existing: Option<&Value>,
) -> Value {
    if schema.is_empty() {
        return existing
            .cloned()
            .or_else(|| defaults.cloned())
            .unwrap_or(Value::Object(Map::new()));
    }
    let mut settings = defaults.cloned().unwrap_or(Value::Object(Map::new()));
    for field in schema {
        let Some(sub) = submitted.iter().find(|s| s.name == field.name) else {
            continue;
        };
        let default = defaults.and_then(|d| get_path(d, &field.name));
        let is_mask = sub.value.as_str() == Some(PRIVATE_VALUE);
        let value = if field.is_secret() && is_mask {
            match existing {
                Some(existing) => get_path(existing, &field.name)
                    .cloned()
                    .unwrap_or(Value::Null),
                None => sub.value.clone(),
            }
        } else {
            coerce(sub.value.clone(), default)
        };
        set_path(&mut settings, &field.name, value);
    }
    settings
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn field(name: &str, privacy: &str) -> ProviderField {
        ProviderField {
            order: 0,
            name: name.into(),
            label: None,
            unit: None,
            help_text: None,
            help_text_warning: None,
            help_link: None,
            value: Value::Null,
            field_type: "textbox".into(),
            advanced: false,
            select_options: None,
            select_options_provider_action: None,
            section: None,
            hidden: None,
            privacy: privacy.into(),
            placeholder: None,
            is_float: false,
        }
    }

    #[test]
    fn reads_nested_masked_and_coerced_values() {
        let schema = vec![
            field("apiKey", "apiKey"),
            field("seedCriteria.seedRatio", "normal"),
            field("categories", "normal"),
            field("port", "normal"),
        ];
        let defaults = json!({"apiKey": "", "seedCriteria": {"seedRatio": null}, "categories": [1], "port": 80, "hidden": 3});
        let submitted = vec![
            SubmittedField {
                name: "apiKey".into(),
                value: json!(PRIVATE_VALUE),
            },
            SubmittedField {
                name: "seedCriteria.seedRatio".into(),
                value: json!(1.5),
            },
            SubmittedField {
                name: "categories".into(),
                value: json!("5030, 5040"),
            },
            SubmittedField {
                name: "port".into(),
                value: json!("8080"),
            },
        ];
        let existing = json!({"apiKey": "secret"});
        let s = read_from_schema(&schema, Some(&defaults), &submitted, Some(&existing));
        assert_eq!(
            s,
            json!({"apiKey": "secret", "seedCriteria": {"seedRatio": 1.5}, "categories": [5030, 5040], "port": 8080, "hidden": 3})
        );
        let shown = with_values(schema, &s);
        assert_eq!(shown[0].value, json!(PRIVATE_VALUE));
        assert_eq!(shown[1].value, json!(1.5));
    }
}
