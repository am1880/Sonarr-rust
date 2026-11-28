//! Settings field schemas, as upstream's `SchemaBuilder` builds them from the
//! `[FieldDefinition]` attributes of each settings class (labels and help
//! texts resolved to their English strings, nested settings flattened with a
//! `seedCriteria.` prefix and renumbered).
//!
//! These are plain data: the API crate serialises them into its v3
//! `fields` resources. Select fields whose options come from elsewhere carry
//! either a `select_options_provider_action` (asked from the indexer, e.g.
//! `newznabCategories`) or a `select_options_converter` (filled by the
//! caller, e.g. `RealLanguageFieldConverter` with the language list).

use serde_json::Value;

/// Upstream `FieldType` (serialised camelCase, e.g. `"textbox"`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FieldType {
    #[default]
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
    /// The wire name (`FieldType.ToString().FirstCharToLower()`).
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

/// Upstream `PrivacyLevel` (serialised camelCase, e.g. `"apiKey"`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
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

    /// Values upstream replaces with `********` in API responses.
    pub fn is_secret(self) -> bool {
        matches!(self, PrivacyLevel::Password | PrivacyLevel::ApiKey)
    }
}

/// Upstream's mask for secret field values.
pub const PRIVATE_VALUE: &str = "********";

/// One option of a select field (upstream `SelectOption`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelectOption {
    pub value: i32,
    pub name: String,
    pub order: i32,
    pub hint: Option<String>,
}

/// One settings field (upstream `Sonarr.Http.ClientSchema.Field`).
#[derive(Debug, Clone, PartialEq)]
pub struct FieldSchema {
    pub order: i32,
    /// camelCase path, e.g. `"baseUrl"` or `"seedCriteria.seedRatio"`.
    pub name: String,
    pub label: &'static str,
    pub unit: Option<&'static str>,
    pub help_text: Option<&'static str>,
    pub help_text_warning: Option<&'static str>,
    pub help_link: Option<&'static str>,
    pub field_type: FieldType,
    pub advanced: bool,
    /// Static options (enum-backed selects).
    pub select_options: Option<Vec<SelectOption>>,
    /// Upstream `SelectOptionsProviderAction`: options come from the
    /// indexer's `RequestAction` (e.g. `"newznabCategories"`).
    pub select_options_provider_action: Option<&'static str>,
    /// Upstream `ISelectOptionsConverter` the caller resolves (only
    /// `"RealLanguageFieldConverter"`: every language but Unknown).
    pub select_options_converter: Option<&'static str>,
    pub section: Option<&'static str>,
    /// `"hidden"` / `"hiddenIfNotSet"` (absent when visible).
    pub hidden: Option<&'static str>,
    pub privacy: PrivacyLevel,
    pub placeholder: Option<&'static str>,
    /// Number fields backed by a floating point property.
    pub is_float: bool,
    /// The field's value (secret values masked with [`PRIVATE_VALUE`]).
    pub value: Value,
}

// ---------------------------------------------------------------------------
// Static field definitions
// ---------------------------------------------------------------------------

#[derive(Clone, Copy)]
enum Options {
    None,
    Static(&'static [(i32, &'static str, i32)]),
    Provider(&'static str),
    Converter(&'static str),
}

#[derive(Clone, Copy)]
struct FieldDef {
    /// PascalCase property name.
    property: &'static str,
    label: &'static str,
    help_text: Option<&'static str>,
    unit: Option<&'static str>,
    field_type: FieldType,
    advanced: bool,
    options: Options,
    privacy: PrivacyLevel,
    is_float: bool,
    /// A nested settings object (`SeedCriteria`).
    nested: Option<&'static [FieldDef]>,
}

const fn field(property: &'static str, label: &'static str) -> FieldDef {
    FieldDef {
        property,
        label,
        help_text: None,
        unit: None,
        field_type: FieldType::Textbox,
        advanced: false,
        options: Options::None,
        privacy: PrivacyLevel::Normal,
        is_float: false,
        nested: None,
    }
}

impl FieldDef {
    const fn help(mut self, text: &'static str) -> Self {
        self.help_text = Some(text);
        self
    }

    const fn ty(mut self, field_type: FieldType) -> Self {
        self.field_type = field_type;
        self
    }

    const fn advanced(mut self) -> Self {
        self.advanced = true;
        self
    }

    const fn privacy(mut self, privacy: PrivacyLevel) -> Self {
        self.privacy = privacy;
        self
    }

    const fn options(mut self, options: Options) -> Self {
        self.options = options;
        self.field_type = FieldType::Select;
        self
    }

    const fn unit(mut self, unit: &'static str) -> Self {
        self.unit = Some(unit);
        self
    }

    const fn float(mut self) -> Self {
        self.is_float = true;
        self
    }

    const fn nested(property: &'static str, fields: &'static [FieldDef]) -> Self {
        let mut f = field(property, "");
        f.nested = Some(fields);
        f
    }
}

const LANGUAGES: Options = Options::Converter("RealLanguageFieldConverter");
const NEWZNAB_CATEGORIES: Options = Options::Provider("newznabCategories");

/// `FailDownloads` (`[FieldOption]` order is the source line number).
const FAIL_DOWNLOADS: &[(i32, &str, i32)] = &[
    (0, "Executables", 7),
    (1, "Potentially Dangerous", 10),
    (2, "User Defined Extensions", 13),
];
const SEASON_PACK_SEED_GOAL: &[(i32, &str, i32)] = &[
    (0, "Use Standard Goals", 7),
    (1, "Use Season Pack Goals", 9),
];
const HDBITS_CATEGORIES: &[(i32, &str, i32)] = &[
    (1, "Movie", 82),
    (2, "TV", 84),
    (3, "Documentary", 86),
    (4, "Music", 88),
    (5, "Sport", 90),
    (6, "Audio Track", 92),
    (7, "XXX", 94),
    (8, "Misc/Demo", 96),
];
const HDBITS_CODECS: &[(i32, &str, i32)] = &[
    (1, "H.264", 102),
    (2, "MPEG-2", 104),
    (3, "VC-1", 106),
    (4, "XviD", 108),
    (5, "HEVC", 110),
];
const HDBITS_MEDIUMS: &[(i32, &str, i32)] = &[
    (1, "Blu-ray/HD DVD", 116),
    (3, "Encode", 118),
    (4, "Capture", 120),
    (5, "Remux", 122),
    (6, "WEB-DL", 124),
];
const FILELIST_CATEGORIES: &[(i32, &str, i32)] = &[
    (24, "Anime", 94),
    (15, "Animation", 96),
    (27, "TV 4K", 98),
    (21, "TV HD", 100),
    (23, "TV SD", 102),
    (13, "Sport", 104),
    (28, "RO Dubbed", 106),
];

const API_KEY: FieldDef = field("ApiKey", "API Key").privacy(PrivacyLevel::ApiKey);
const API_URL: FieldDef = field("BaseUrl", "API URL")
    .advanced()
    .help("Do not change this unless you know what you're doing. Since your API key will be sent to that host.");
const USERNAME: FieldDef = field("Username", "Username").privacy(PrivacyLevel::UserName);
const ANIME_STANDARD_FORMAT_SEARCH: FieldDef =
    field("AnimeStandardFormatSearch", "Anime Standard Format Search")
        .ty(FieldType::Checkbox)
        .help("Also search for anime using the standard numbering");
const ADDITIONAL_PARAMETERS: FieldDef = field("AdditionalParameters", "Additional Parameters")
    .advanced()
    .help("Please note if you change the category you will have to add required/restricted rules about the subgroups to avoid foreign language releases.");
const MULTI_LANGUAGES: FieldDef = field("MultiLanguages", "Multi Languages")
    .options(LANGUAGES)
    .advanced()
    .help("What languages are normally in a multi release on this indexer?");
const FAIL_DOWNLOADS_FIELD: FieldDef = field("FailDownloads", "Fail Downloads")
    .options(Options::Static(FAIL_DOWNLOADS))
    .advanced()
    .help("While processing completed downloads Sonarr will treat these selected filetypes as failed downloads. Set 'Additional Rejected File Extensions' in Media Management settings");
const MINIMUM_SEEDERS: FieldDef = field("MinimumSeeders", "Minimum Seeders")
    .ty(FieldType::Number)
    .advanced()
    .help("Minimum number of seeders required.");
const REJECT_BLOCKLISTED: FieldDef = field(
    "RejectBlocklistedTorrentHashesWhileGrabbing",
    "Reject Blocklisted Torrent Hashes While Grabbing",
)
.ty(FieldType::Checkbox)
.advanced()
.help("If a torrent is blocked by hash it may not properly be rejected during RSS/Search for some indexers, enabling this will allow it to be rejected after the torrent is grabbed, but before it is sent to the client.");
const REJECT_BLOCKED_EXTENSIONS: FieldDef = field(
    "RejectTorrentFilesWithBlockedExtensionsWhileGrabbing",
    "Reject Torrent Files with Blocked Extensions",
)
.ty(FieldType::Checkbox)
.help("Also apply 'Fail Downloads' setting when grabbing torrent files. This will reject torrents that contain any blocked extension regardless of a valid media file being present.");

/// Upstream `SeedCriteriaSettings`.
const SEED_CRITERIA_FIELDS: &[FieldDef] = &[
    field("SeedRatio", "Seed Ratio")
        .ty(FieldType::Number)
        .float()
        .help("The ratio a torrent should reach before stopping, empty uses the download client's default. Ratio should be at least 1.0 and follow the indexers rules"),
    field("SeedTime", "Seed Time")
        .ty(FieldType::Number)
        .advanced()
        .unit("minutes")
        .help("The time a torrent should be seeded before stopping, empty uses the download client's default"),
    field("SeasonPackSeedGoal", "Seeding Goal for Season Packs")
        .options(Options::Static(SEASON_PACK_SEED_GOAL))
        .help("Choose whether to use different seeding goals for season packs"),
    field("SeasonPackSeedRatio", "Season Pack Seed Ratio")
        .ty(FieldType::Number)
        .float()
        .help("The ratio a season pack torrent should reach before stopping, empty uses the download client's default. Ratio should be at least 1.0 and follow the indexers rules"),
    field("SeasonPackSeedTime", "Season Pack Seed Time")
        .ty(FieldType::Number)
        .advanced()
        .unit("minutes")
        .help("The time a season pack torrent should be seeded before stopping, empty uses the download client's default"),
];
const SEED_CRITERIA: FieldDef = FieldDef::nested("SeedCriteria", SEED_CRITERIA_FIELDS);

const NEWZNAB_BASE: [FieldDef; 9] = [
    field("BaseUrl", "URL"),
    field("ApiPath", "API Path")
        .advanced()
        .help("Path to the api, usually /api"),
    API_KEY,
    field("Categories", "Categories")
        .options(NEWZNAB_CATEGORIES)
        .help("Drop down list, leave blank to disable standard/daily shows"),
    field("AnimeCategories", "Anime Categories")
        .options(NEWZNAB_CATEGORIES)
        .help("Drop down list, leave blank to disable anime"),
    ANIME_STANDARD_FORMAT_SEARCH,
    ADDITIONAL_PARAMETERS,
    MULTI_LANGUAGES,
    FAIL_DOWNLOADS_FIELD,
];

const NEWZNAB: &[FieldDef] = &NEWZNAB_BASE;

const TORZNAB: &[FieldDef] = &[
    NEWZNAB_BASE[0],
    NEWZNAB_BASE[1],
    NEWZNAB_BASE[2],
    NEWZNAB_BASE[3],
    NEWZNAB_BASE[4],
    NEWZNAB_BASE[5],
    NEWZNAB_BASE[6],
    NEWZNAB_BASE[7],
    NEWZNAB_BASE[8],
    MINIMUM_SEEDERS,
    SEED_CRITERIA,
    REJECT_BLOCKLISTED,
    REJECT_BLOCKED_EXTENSIONS,
];

const TORRENT_RSS: &[FieldDef] = &[
    field("BaseUrl", "RSS URL"),
    field("Cookie", "Cookie").help("If your site requires a login cookie to access the rss, you'll have to retrieve it via a browser."),
    field("AllowZeroSize", "Allow Zero Size")
        .ty(FieldType::Checkbox)
        .help("Enabling this will allow you to use feeds that don't specify release size, but be careful, size related checks will not be performed."),
    MINIMUM_SEEDERS,
    SEED_CRITERIA,
    REJECT_BLOCKLISTED,
    REJECT_BLOCKED_EXTENSIONS,
    MULTI_LANGUAGES,
    FAIL_DOWNLOADS_FIELD,
];

const NYAA: &[FieldDef] = &[
    field("BaseUrl", "Website URL"),
    ANIME_STANDARD_FORMAT_SEARCH,
    ADDITIONAL_PARAMETERS,
    MINIMUM_SEEDERS,
    SEED_CRITERIA,
    REJECT_BLOCKLISTED,
    REJECT_BLOCKED_EXTENSIONS,
    MULTI_LANGUAGES,
    FAIL_DOWNLOADS_FIELD,
];

const IPTORRENTS: &[FieldDef] = &[
    field("BaseUrl", "Feed URL").help("The full RSS feed url generated by IPTorrents, using only the categories you selected (HD, SD, x264, etc ...)"),
    MINIMUM_SEEDERS,
    SEED_CRITERIA,
    REJECT_BLOCKLISTED,
    REJECT_BLOCKED_EXTENSIONS,
    MULTI_LANGUAGES,
    FAIL_DOWNLOADS_FIELD,
];

const TORRENTLEECH: &[FieldDef] = &[
    field("BaseUrl", "Website URL"),
    API_KEY,
    MINIMUM_SEEDERS,
    SEED_CRITERIA,
    REJECT_BLOCKLISTED,
    REJECT_BLOCKED_EXTENSIONS,
    MULTI_LANGUAGES,
    FAIL_DOWNLOADS_FIELD,
];

const FANZUB: &[FieldDef] = &[
    field("BaseUrl", "RSS URL").help("Enter to URL to an Fanzub compatible RSS feed"),
    ANIME_STANDARD_FORMAT_SEARCH,
    MULTI_LANGUAGES,
    FAIL_DOWNLOADS_FIELD,
];

const BROADCASTHENET: &[FieldDef] = &[
    API_URL,
    API_KEY,
    MINIMUM_SEEDERS,
    SEED_CRITERIA,
    REJECT_BLOCKLISTED,
    REJECT_BLOCKED_EXTENSIONS,
    MULTI_LANGUAGES,
    FAIL_DOWNLOADS_FIELD,
];

const HDBITS: &[FieldDef] = &[
    API_URL,
    USERNAME,
    API_KEY,
    field("Categories", "Categories")
        .options(Options::Static(HDBITS_CATEGORIES))
        .help("If unspecified, all options are used."),
    field("Codecs", "Codecs")
        .options(Options::Static(HDBITS_CODECS))
        .advanced()
        .help("If unspecified, all options are used."),
    field("Mediums", "Mediums")
        .options(Options::Static(HDBITS_MEDIUMS))
        .advanced()
        .help("If unspecified, all options are used."),
    MINIMUM_SEEDERS,
    SEED_CRITERIA,
    REJECT_BLOCKLISTED,
    REJECT_BLOCKED_EXTENSIONS,
    MULTI_LANGUAGES,
    FAIL_DOWNLOADS_FIELD,
];

const FILELIST: &[FieldDef] = &[
    USERNAME,
    field("Passkey", "Passkey").privacy(PrivacyLevel::ApiKey),
    MULTI_LANGUAGES,
    API_URL,
    field("Categories", "Categories")
        .options(Options::Static(FILELIST_CATEGORIES))
        .help("Drop down list, leave blank to disable standard/daily shows"),
    field("AnimeCategories", "Anime Categories")
        .options(Options::Static(FILELIST_CATEGORIES))
        .help("Drop down list, leave blank to disable anime"),
    MINIMUM_SEEDERS,
    SEED_CRITERIA,
    REJECT_BLOCKLISTED,
    REJECT_BLOCKED_EXTENSIONS,
    FAIL_DOWNLOADS_FIELD,
];

fn definitions(implementation: &str) -> Option<&'static [FieldDef]> {
    Some(match implementation {
        "Newznab" => NEWZNAB,
        "Torznab" => TORZNAB,
        "TorrentRssIndexer" => TORRENT_RSS,
        "Nyaa" => NYAA,
        "IPTorrents" => IPTORRENTS,
        "Torrentleech" => TORRENTLEECH,
        "Fanzub" => FANZUB,
        "BroadcastheNet" => BROADCASTHENET,
        "HDBits" => HDBITS,
        "FileList" => FILELIST,
        _ => return None,
    })
}

/// Upstream `GetCamelCaseName`.
fn camel_case(property: &str) -> String {
    let mut chars = property.chars();
    match chars.next() {
        Some(first) => first.to_lowercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// Upstream `SchemaBuilder.GetSelectOptions` for an enum: ordered by the
/// `[FieldOption]` order, hint `"(value)"`.
fn select_options(options: &[(i32, &str, i32)]) -> Vec<SelectOption> {
    let mut out: Vec<SelectOption> = options
        .iter()
        .map(|(value, name, order)| SelectOption {
            value: *value,
            name: (*name).to_string(),
            order: *order,
            hint: Some(format!("({value})")),
        })
        .collect();
    out.sort_by_key(|o| o.order);
    out
}

fn flatten(defs: &[FieldDef], prefix: &str, settings: &Value, out: &mut Vec<FieldSchema>) {
    for def in defs {
        let name = format!("{prefix}{}", camel_case(def.property));
        let value = settings
            .get(camel_case(def.property))
            .cloned()
            .unwrap_or(Value::Null);
        if let Some(nested) = def.nested {
            flatten(nested, &format!("{name}."), &value, out);
            continue;
        }
        let (select_options, provider, converter) = match def.options {
            Options::None => (None, None, None),
            Options::Static(o) => (Some(select_options(o)), None, None),
            Options::Provider(action) => (None, Some(action), None),
            Options::Converter(c) => (None, None, Some(c)),
        };
        let value = match value {
            Value::String(s) if def.privacy.is_secret() && !s.is_empty() => {
                Value::String(PRIVATE_VALUE.to_string())
            }
            other => other,
        };
        out.push(FieldSchema {
            order: 0,
            name,
            label: def.label,
            unit: def.unit,
            help_text: def.help_text,
            help_text_warning: None,
            help_link: None,
            field_type: def.field_type,
            advanced: def.advanced,
            select_options,
            select_options_provider_action: provider,
            select_options_converter: converter,
            section: None,
            hidden: None,
            privacy: def.privacy,
            placeholder: None,
            is_float: def.is_float,
            value,
        });
    }
}

/// The settings fields of `implementation` (an upstream
/// `Indexers.Implementation` name) with the values of `settings` (stored
/// settings JSON), secrets masked. Empty for unknown implementations.
pub fn settings_fields(implementation: &str, settings: &Value) -> Vec<FieldSchema> {
    let Some(defs) = definitions(implementation) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    flatten(defs, "", settings, &mut out);
    for (i, f) in out.iter_mut().enumerate() {
        f.order = i32::try_from(i).unwrap_or(i32::MAX);
    }
    out
}

/// The settings fields of `implementation` with upstream's default values
/// (upstream `SchemaBuilder.ToSchema(new TSettings())`).
pub fn settings_schema(implementation: &str) -> Vec<FieldSchema> {
    let defaults = crate::registry::default_settings(implementation).unwrap_or(Value::Null);
    settings_fields(implementation, &defaults)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn newznab_schema_matches_upstream() {
        let fields = settings_schema("Newznab");
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "baseUrl",
                "apiPath",
                "apiKey",
                "categories",
                "animeCategories",
                "animeStandardFormatSearch",
                "additionalParameters",
                "multiLanguages",
                "failDownloads"
            ]
        );
        assert_eq!(fields[1].value, Value::String("/api".into()));
        assert!(fields[1].advanced);
        assert_eq!(fields[2].privacy, PrivacyLevel::ApiKey);
        assert_eq!(fields[3].field_type.as_str(), "select");
        assert_eq!(
            fields[3].select_options_provider_action,
            Some("newznabCategories")
        );
        assert_eq!(fields[3].value, serde_json::json!([5030, 5040]));
        assert_eq!(fields[8].value, serde_json::json!([0, 1]));
        let fail = fields[8].select_options.as_ref().unwrap();
        assert_eq!(fail[1].name, "Potentially Dangerous");
        assert_eq!(fail[1].hint.as_deref(), Some("(1)"));
        assert!(fields.iter().enumerate().all(|(i, f)| f.order == i as i32));
    }

    #[test]
    fn nested_seed_criteria_is_flattened_and_renumbered() {
        let fields = settings_schema("Torznab");
        assert_eq!(fields.len(), 9 + 1 + 5 + 2);
        assert_eq!(fields[9].name, "minimumSeeders");
        assert_eq!(fields[9].value, serde_json::json!(1));
        assert_eq!(fields[10].name, "seedCriteria.seedRatio");
        assert!(fields[10].is_float);
        assert_eq!(fields[11].unit, Some("minutes"));
        assert_eq!(fields[12].name, "seedCriteria.seasonPackSeedGoal");
        assert_eq!(fields[12].select_options.as_ref().map(Vec::len), Some(2));
        assert_eq!(fields[16].order, 16);
    }

    #[test]
    fn every_implementation_has_a_schema_and_secrets_are_masked() {
        for info in crate::registry::implementations() {
            assert!(
                !settings_schema(info.implementation).is_empty(),
                "{}",
                info.implementation
            );
        }
        let fields = settings_fields(
            "HDBits",
            &serde_json::json!({"username": "me", "apiKey": "secret"}),
        );
        let key = fields.iter().find(|f| f.name == "apiKey").unwrap();
        assert_eq!(key.value, Value::String(PRIVATE_VALUE.into()));
        let user = fields.iter().find(|f| f.name == "username").unwrap();
        assert_eq!(user.value, Value::String("me".into()));
        assert!(settings_schema("Nope").is_empty());
    }
}
