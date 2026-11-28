//! Settings schemas: each settings field described as upstream's
//! `SchemaBuilder.ToSchema` would from the `[FieldDefinition]` attributes
//! (order, name, label, help text, type, advanced, privacy, select options)
//! with the value taken from the default (or stored) settings. These are
//! plain data structs; the API crate maps them to its `Field` resource.

mod data;

use serde_json::Value;

use crate::registry::{default_settings, find_implementation};

/// Upstream `FieldType` (serialised lower-camel-case, e.g. `"textbox"`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FieldType {
    Textbox,
    Number,
    Password,
    Checkbox,
    Select,
    Path,
    FilePath,
    Tag,
    Action,
    Url,
    Captcha,
    OAuth,
    Device,
    TagSelect,
    RootFolder,
    QualityProfile,
    SeriesTag,
    KeyValueList,
}

impl FieldType {
    /// The wire name (`fieldAttribute.Type.ToString().FirstCharToLower()`).
    pub fn as_str(self) -> &'static str {
        match self {
            FieldType::Textbox => "textbox",
            FieldType::Number => "number",
            FieldType::Password => "password",
            FieldType::Checkbox => "checkbox",
            FieldType::Select => "select",
            FieldType::Path => "path",
            FieldType::FilePath => "filePath",
            FieldType::Tag => "tag",
            FieldType::Action => "action",
            FieldType::Url => "url",
            FieldType::Captcha => "captcha",
            FieldType::OAuth => "oAuth",
            FieldType::Device => "device",
            FieldType::TagSelect => "tagSelect",
            FieldType::RootFolder => "rootFolder",
            FieldType::QualityProfile => "qualityProfile",
            FieldType::SeriesTag => "seriesTag",
            FieldType::KeyValueList => "keyValueList",
        }
    }
}

/// Upstream `PrivacyLevel` (serialised lower-camel-case).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum PrivacyLevel {
    #[default]
    Normal,
    Password,
    ApiKey,
    UserName,
}

impl PrivacyLevel {
    pub fn as_str(self) -> &'static str {
        match self {
            PrivacyLevel::Normal => "normal",
            PrivacyLevel::Password => "password",
            PrivacyLevel::ApiKey => "apiKey",
            PrivacyLevel::UserName => "userName",
        }
    }

    /// Whether `ToSchema` masks the value (`"********"`).
    pub fn is_secret(self) -> bool {
        matches!(self, PrivacyLevel::Password | PrivacyLevel::ApiKey)
    }
}

/// One select option (upstream `SelectOption`, from an enum's
/// `[FieldOption]` attributes).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SelectOption {
    pub value: i32,
    pub name: &'static str,
    pub order: i32,
    pub hint: Option<&'static str>,
}

/// The static half of a field (generated from upstream in `data.rs`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FieldDef {
    pub order: i32,
    pub name: &'static str,
    pub label: &'static str,
    pub label_key: &'static str,
    pub unit: Option<&'static str>,
    pub help_text: Option<&'static str>,
    pub help_text_key: Option<&'static str>,
    pub help_text_warning: Option<&'static str>,
    pub help_link: Option<&'static str>,
    pub field_type: FieldType,
    pub advanced: bool,
    pub privacy: PrivacyLevel,
    pub hidden: Option<&'static str>,
    pub placeholder: Option<&'static str>,
    pub section: Option<&'static str>,
    pub is_float: bool,
    pub select_options: &'static [SelectOption],
    pub select_options_provider_action: Option<&'static str>,
}

/// A settings field as upstream's API `Field` resource describes it.
#[derive(Debug, Clone, PartialEq)]
pub struct FieldSchema {
    /// 0-based, renumbered like `SchemaBuilder.GetFieldMappings`.
    pub order: i32,
    /// camelCase settings property name (the key in the settings JSON).
    pub name: &'static str,
    /// English label, as upstream's localisation produces it.
    pub label: &'static str,
    /// The localisation key the label comes from.
    pub label_key: &'static str,
    pub unit: Option<&'static str>,
    /// English help text (tokens such as `{clientName}` substituted).
    pub help_text: Option<&'static str>,
    pub help_text_key: Option<&'static str>,
    pub help_text_warning: Option<&'static str>,
    pub help_link: Option<&'static str>,
    pub field_type: FieldType,
    pub advanced: bool,
    pub privacy: PrivacyLevel,
    /// `"hidden"` / `"hiddenIfNotSet"`, `None` when visible.
    pub hidden: Option<&'static str>,
    pub placeholder: Option<&'static str>,
    pub section: Option<&'static str>,
    /// A `number` field backed by a `double`.
    pub is_float: bool,
    /// For `select` fields backed by an enum.
    pub select_options: &'static [SelectOption],
    pub select_options_provider_action: Option<&'static str>,
    /// The field's value (`Null` when unset).
    pub value: Value,
}

impl FieldSchema {
    fn from_def(def: &FieldDef, value: Value) -> Self {
        Self {
            order: def.order,
            name: def.name,
            label: def.label,
            label_key: def.label_key,
            unit: def.unit,
            help_text: def.help_text,
            help_text_key: def.help_text_key,
            help_text_warning: def.help_text_warning,
            help_link: def.help_link,
            field_type: def.field_type,
            advanced: def.advanced,
            privacy: def.privacy,
            hidden: def.hidden,
            placeholder: def.placeholder,
            section: def.section,
            is_float: def.is_float,
            select_options: def.select_options,
            select_options_provider_action: def.select_options_provider_action,
            value,
        }
    }
}

/// The value upstream's `ToSchema` shows for a secret that is set.
pub const PRIVATE_VALUE: &str = "********";

/// The field definitions of a config contract (settings class name).
pub(crate) fn contract_fields(config_contract: &str) -> &'static [FieldDef] {
    match config_contract {
        "SabnzbdSettings" => data::SABNZBD,
        "NzbgetSettings" => data::NZBGET,
        "UsenetBlackholeSettings" => data::USENET_BLACKHOLE,
        "TorrentBlackholeSettings" => data::TORRENT_BLACKHOLE,
        "QBittorrentSettings" => data::QBITTORRENT,
        "TransmissionSettings" => data::TRANSMISSION,
        "DelugeSettings" => data::DELUGE,
        "RTorrentSettings" => data::RTORRENT,
        "UTorrentSettings" => data::UTORRENT,
        "FloodSettings" => data::FLOOD,
        "Aria2Settings" => data::ARIA2,
        "DownloadStationSettings" => data::DOWNLOAD_STATION,
        "HadoukenSettings" => data::HADOUKEN,
        "NzbVortexSettings" => data::NZB_VORTEX,
        "PneumaticSettings" => data::PNEUMATIC,
        "FreeboxDownloadSettings" => data::FREEBOX_DOWNLOAD,
        _ => &[],
    }
}

/// The settings fields of an implementation (e.g. `"QBittorrent"`) with
/// their default values, as in upstream's `/downloadclient/schema`. Empty
/// for an unknown implementation.
pub fn settings_schema(implementation: &str) -> Vec<FieldSchema> {
    let defaults = default_settings(implementation).unwrap_or(Value::Null);
    fields_with_values(implementation, &defaults, false)
}

/// The settings fields of a stored client with its values, secrets masked
/// as upstream's `SchemaBuilder.ToSchema` does (`"********"` for a set
/// password or API key). Fields missing from `settings_json` are `Null`.
pub fn settings_fields(implementation: &str, settings_json: &Value) -> Vec<FieldSchema> {
    fields_with_values(implementation, settings_json, true)
}

fn fields_with_values(implementation: &str, settings: &Value, mask: bool) -> Vec<FieldSchema> {
    let Some(info) = find_implementation(implementation) else {
        return Vec::new();
    };
    contract_fields(info.config_contract)
        .iter()
        .map(|def| {
            let mut value = settings.get(def.name).cloned().unwrap_or(Value::Null);
            let set = !(value.is_null() || value.as_str() == Some(""));
            if mask && set && def.privacy.is_secret() {
                value = Value::String(PRIVATE_VALUE.to_string());
            }
            FieldSchema::from_def(def, value)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::implementations;

    #[test]
    fn every_implementation_has_a_schema_matching_its_settings_json() {
        for info in implementations() {
            let schema = settings_schema(info.implementation);
            assert!(!schema.is_empty(), "{}", info.implementation);
            let defaults = default_settings(info.implementation).unwrap();
            for (i, field) in schema.iter().enumerate() {
                assert_eq!(field.order, i as i32);
                assert!(
                    defaults.get(field.name).is_some(),
                    "{}: settings JSON has no '{}'",
                    info.implementation,
                    field.name
                );
                if field.field_type == FieldType::Select {
                    assert!(
                        !field.select_options.is_empty(),
                        "{} {}",
                        info.implementation,
                        field.name
                    );
                }
            }
        }
    }

    #[test]
    fn qbittorrent_schema_matches_upstream() {
        let schema = settings_schema("QBittorrent");
        let names: Vec<&str> = schema.iter().map(|f| f.name).collect();
        assert_eq!(
            names,
            [
                "host",
                "port",
                "useSsl",
                "urlBase",
                "apiKey",
                "username",
                "password",
                "tvCategory",
                "tvImportedCategory",
                "recentTvPriority",
                "olderTvPriority",
                "initialState",
                "sequentialOrder",
                "firstAndLast",
                "contentLayout",
                "addSeriesTags",
                "seedTimeType"
            ]
        );
        let host = &schema[0];
        assert_eq!(host.label, "Host");
        assert_eq!(host.field_type.as_str(), "textbox");
        assert_eq!(host.value, Value::String("localhost".into()));
        assert_eq!(schema[1].value, Value::from(8080));

        let url_base = &schema[3];
        assert_eq!(url_base.label, "URL Base");
        assert_eq!(
            url_base.help_text,
            Some(
                "Adds a prefix to the qBittorrent url, such as http://[host]:[port]/[urlBase]/api"
            )
        );

        let password = &schema[6];
        assert_eq!(password.field_type, FieldType::Password);
        assert_eq!(password.privacy, PrivacyLevel::Password);
        assert_eq!(schema[4].privacy.as_str(), "apiKey");

        let state = &schema[11];
        assert_eq!(state.field_type, FieldType::Select);
        let options: Vec<(i32, &str)> = state
            .select_options
            .iter()
            .map(|o| (o.value, o.name))
            .collect();
        assert_eq!(
            options,
            [(0, "Started"), (1, "Force Started"), (2, "Stopped")]
        );
        assert_eq!(state.select_options[0].hint, Some("(0)"));
    }

    #[test]
    fn stored_values_mask_secrets() {
        let stored = serde_json::json!({
            "host": "qbit",
            "port": 8081,
            "password": "secret",
            "apiKey": ""
        });
        let fields = settings_fields("QBittorrent", &stored);
        let get = |name: &str| fields.iter().find(|f| f.name == name).unwrap();
        assert_eq!(get("host").value, Value::String("qbit".into()));
        assert_eq!(get("password").value, Value::String(PRIVATE_VALUE.into()));
        assert_eq!(get("apiKey").value, Value::String(String::new()));
        assert_eq!(get("tvCategory").value, Value::Null);
        assert!(settings_schema("Unknown").is_empty());
    }

    #[test]
    fn select_option_hints_and_types() {
        let flood = settings_schema("Flood");
        let tags = flood.iter().find(|f| f.name == "additionalTags").unwrap();
        assert_eq!(tags.select_options[0].hint, Some("big-buck-bunny"));
        assert_eq!(
            flood.iter().find(|f| f.name == "tags").unwrap().field_type,
            FieldType::Tag
        );
        let sab = settings_schema("Sabnzbd");
        let priority = sab.iter().find(|f| f.name == "recentTvPriority").unwrap();
        assert_eq!(priority.select_options[0].name, "Default");
        assert_eq!(priority.select_options[0].value, -100);
    }
}
