//! `CustomFormatCalculationService` matching, input builders, scoring and
//! the API field schema.

use std::borrow::Cow;
use std::collections::HashMap;

use pretty_assertions::assert_eq;
use serde_json::{json, Value};
use sonarr_core::custom_formats::{
    custom_format_score, format_matches, from_schema, history_data_values, parse_and_score,
    parse_custom_formats, parse_indexer_flags, parse_release_type, schema_templates, to_schema,
    validate_custom_format, validate_custom_format_name_unique, CustomFormatInput, Field,
    RegexPattern, SourceTitleRelease, Specification, SpecificationKind, SpecificationSchema,
};
use sonarr_core::ids::CustomFormatId;
use sonarr_core::models::{
    CustomFormat, EpisodeFile, IndexerFlags, Language, LocalEpisode, ParsedEpisodeInfo,
    ProfileFormatItem, Quality, QualityModel, QualityProfile, ReleaseInfo, ReleaseType,
    RemoteEpisode, Series,
};

fn title(name: &str, pattern: &str) -> Specification {
    Specification::new(
        name,
        SpecificationKind::ReleaseTitle {
            value: RegexPattern::new(pattern),
        },
    )
}

fn required(mut spec: Specification) -> Specification {
    spec.required = true;
    spec
}

fn format(id: i32, name: &str, specs: Vec<Specification>) -> CustomFormat {
    CustomFormat {
        id: CustomFormatId(id),
        name: name.into(),
        include_custom_format_when_renaming: false,
        specifications: specs,
    }
}

fn input(title: &str, quality: Quality) -> CustomFormatInput<'static> {
    CustomFormatInput {
        episode_info: Some(Cow::Owned(ParsedEpisodeInfo {
            release_title: title.into(),
            quality: QualityModel {
                quality,
                ..Default::default()
            },
            ..Default::default()
        })),
        ..Default::default()
    }
}

#[test]
fn one_match_per_type_group_is_enough() {
    let f = format(1, "codec", vec![title("a", "x264"), title("b", "x265")]);
    assert!(format_matches(
        &f,
        &input("S01E01.x265", Quality::HDTV_720P)
    ));
    assert!(!format_matches(
        &f,
        &input("S01E01.xvid", Quality::HDTV_720P)
    ));
}

#[test]
fn every_type_group_must_match() {
    let f = format(
        1,
        "2160p x265",
        vec![
            title("x265", "x265"),
            Specification::new("2160", SpecificationKind::Resolution { value: 2160 }),
        ],
    );
    assert!(format_matches(
        &f,
        &input("S01E01.x265", Quality::WEBDL_2160P)
    ));
    assert!(!format_matches(
        &f,
        &input("S01E01.x265", Quality::WEBDL_1080P)
    ));
    assert!(!format_matches(
        &f,
        &input("S01E01.x264", Quality::WEBDL_2160P)
    ));
}

#[test]
fn required_spec_in_group_must_match() {
    let f = format(
        1,
        "f",
        vec![required(title("web", "web")), title("x265", "x265")],
    );
    assert!(!format_matches(
        &f,
        &input("S01E01.x265", Quality::HDTV_720P)
    ));
    assert!(format_matches(
        &f,
        &input("S01E01.WEB.x265", Quality::HDTV_720P)
    ));
    assert!(format_matches(&f, &input("S01E01.WEB", Quality::HDTV_720P)));
}

#[test]
fn negated_required_spec() {
    let mut not_web = required(title("not web", "web"));
    not_web.negate = true;
    let f = format(1, "f", vec![not_web, title("x265", "x265")]);
    assert!(format_matches(
        &f,
        &input("S01E01.x265", Quality::HDTV_720P)
    ));
    assert!(!format_matches(
        &f,
        &input("S01E01.WEB.x265", Quality::HDTV_720P)
    ));
}

#[test]
fn format_without_specifications_matches() {
    let f = format(1, "empty", vec![]);
    assert!(format_matches(&f, &CustomFormatInput::default()));
}

#[test]
fn results_are_sorted_by_name() {
    let all = vec![
        format(1, "zeta", vec![title("a", "a")]),
        format(2, "Beta", vec![title("a", "a")]),
        format(3, "alpha", vec![title("a", "a")]),
        format(4, "nope", vec![title("a", "nothing")]),
    ];
    let names: Vec<String> = parse_custom_formats(&input("a", Quality::SDTV), &all)
        .into_iter()
        .map(|f| f.name)
        .collect();
    assert_eq!(names, ["alpha", "Beta", "zeta"]);
}

fn profile() -> QualityProfile {
    QualityProfile {
        format_items: vec![
            ProfileFormatItem {
                format: CustomFormatId(1),
                score: 10,
            },
            ProfileFormatItem {
                format: CustomFormatId(2),
                score: -3,
            },
        ],
        ..Default::default()
    }
}

#[test]
fn scoring_uses_profile_format_items() {
    let all = vec![
        format(1, "english", vec![title("a", "english")]),
        format(2, "spanish", vec![title("a", "spanish")]),
        format(3, "unscored", vec![title("a", "english")]),
    ];
    let (formats, score) =
        parse_and_score(&input("English.Spanish", Quality::DVD), &all, &profile());
    assert_eq!(formats.len(), 3);
    assert_eq!(score, 7);
    assert_eq!(custom_format_score(&profile(), &formats[..1]), 10);
}

#[test]
fn remote_episode_input() {
    let series = Series {
        title: "Series".into(),
        original_language: Language::ENGLISH,
        ..Default::default()
    };
    let remote = RemoteEpisode {
        release: ReleaseInfo {
            title: "Series.S01.1080p-Grp".into(),
            indexer_flags: IndexerFlags::FREELEECH,
            ..Default::default()
        },
        parsed_episode_info: ParsedEpisodeInfo {
            release_title: "Series.S01.1080p-Grp".into(),
            season_numbers: vec![1],
            full_season: true,
            ..Default::default()
        },
        series: Some(series),
        languages: vec![Language::ENGLISH],
        ..Default::default()
    };
    let input = CustomFormatInput::from_remote_episode(&remote, 1234);
    assert_eq!(input.size, 1234);
    assert_eq!(input.indexer_flags, IndexerFlags::FREELEECH);
    assert_eq!(
        input.release_type,
        remote.parsed_episode_info.release_type()
    );
    assert_eq!(&*input.languages, &[Language::ENGLISH]);
    assert!(input.filename.is_none());
    let original = Specification::new(
        "orig",
        SpecificationKind::Language {
            value: Language::ORIGINAL.id,
            except_language: false,
        },
    );
    assert!(original.is_satisfied_by(&input));
}

#[test]
fn episode_file_input_prefers_scene_name() {
    let series = Series {
        title: "Series".into(),
        ..Default::default()
    };
    let mut file = EpisodeFile {
        relative_path: "Season 1/Series - S01E01 - Pilot.mkv".into(),
        original_file_path: Some(
            "/downloads/Series.S01E01.ORIGINAL-Grp/Series.S01E01.Original.mkv".into(),
        ),
        scene_name: Some("Series.S01E01.1080p.SCENE-Grp".into()),
        release_group: Some("Grp".into()),
        size: 42,
        quality: QualityModel {
            quality: Quality::WEBDL_1080P,
            ..Default::default()
        },
        languages: vec![Language::FRENCH],
        release_type: ReleaseType::SingleEpisode,
        ..Default::default()
    };
    let i = CustomFormatInput::from_episode_file(&file, &series);
    let info = i.episode_info.as_deref().unwrap();
    assert_eq!(info.release_title, "Series.S01E01.1080p.SCENE-Grp");
    assert_eq!(info.series_title, "Series");
    assert_eq!(info.release_group.as_deref(), Some("Grp"));
    assert_eq!(info.quality.quality, Quality::WEBDL_1080P);
    assert_eq!(i.filename.as_deref(), Some("Series - S01E01 - Pilot.mkv"));
    assert_eq!(i.size, 42);
    assert_eq!(i.release_type, ReleaseType::SingleEpisode);

    file.scene_name = Some("  ".into());
    let i = CustomFormatInput::from_episode_file(&file, &series);
    assert_eq!(
        i.episode_info.as_deref().unwrap().release_title,
        "Series.S01E01.Original.mkv"
    );

    file.original_file_path = None;
    let i = CustomFormatInput::from_episode_file(&file, &series);
    assert_eq!(
        i.episode_info.as_deref().unwrap().release_title,
        "Series - S01E01 - Pilot.mkv"
    );

    // Release-title specs see the renamed file name too.
    let all = vec![format(1, "pilot", vec![title("p", "pilot")])];
    assert_eq!(parse_custom_formats(&i, &all).len(), 1);
}

#[test]
fn local_episode_input() {
    let local = LocalEpisode {
        path: "/downloads/The.Office.S03E115.DVDRip.Spanish.XviD-OSiTV.avi".into(),
        series: Some(Series {
            title: "The Office".into(),
            ..Default::default()
        }),
        languages: vec![Language::SPANISH],
        size: 7,
        ..Default::default()
    };
    let english_name = "The.Office.S03E115.DVDRip.English.XviD-OSiTV.avi";
    let i = CustomFormatInput::from_local_episode(&local, english_name);
    let info = i.episode_info.as_deref().unwrap();
    assert_eq!(
        info.release_title,
        "The.Office.S03E115.DVDRip.Spanish.XviD-OSiTV.avi"
    );
    assert_eq!(info.series_title, "The Office");
    assert_eq!(i.filename.as_deref(), Some(english_name));

    let all = vec![
        format(1, "HasEnglish", vec![title("e", "English")]),
        format(2, "HasSpanish", vec![title("s", "Spanish")]),
    ];
    let names: Vec<_> = parse_custom_formats(&i, &all)
        .into_iter()
        .map(|f| f.name)
        .collect();
    assert_eq!(names, ["HasEnglish", "HasSpanish"]);
}

#[test]
fn source_title_input_for_blocklist_and_history() {
    let series = Series {
        title: "Series".into(),
        ..Default::default()
    };
    let parsed = ParsedEpisodeInfo {
        release_title: "Series.S01E01.720p.HDTV-Grp".into(),
        release_group: Some("Grp".into()),
        ..Default::default()
    };
    let languages = [Language::ENGLISH];
    let release = SourceTitleRelease {
        source_title: "Series.S01E01.720p.HDTV-Grp",
        parsed: Some(&parsed),
        quality: QualityModel {
            quality: Quality::HDTV_720P,
            ..Default::default()
        },
        languages: &languages,
        size: 99,
        indexer_flags: IndexerFlags::INTERNAL,
        release_type: ReleaseType::SingleEpisode,
    };
    let i = CustomFormatInput::from_source_title(&release, &series);
    let info = i.episode_info.as_deref().unwrap();
    assert_eq!(info.release_group.as_deref(), Some("Grp"));
    assert_eq!(info.quality.quality, Quality::HDTV_720P);
    assert_eq!(i.indexer_flags, IndexerFlags::INTERNAL);

    let unparsed = SourceTitleRelease {
        source_title: "garbage title",
        parsed: None,
        ..release
    };
    let i = CustomFormatInput::from_source_title(&unparsed, &series);
    let info = i.episode_info.as_deref().unwrap();
    assert_eq!(info.release_title, "garbage title");
    assert_eq!(info.release_group, None);
}

#[test]
fn history_data_parsing() {
    let data: HashMap<String, String> = [
        ("size", "123456"),
        ("indexerFlags", "Freeleech, internal"),
        ("releaseType", "SeasonPack"),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_owned(), v.to_owned()))
    .collect();
    let (size, flags, release_type) = history_data_values(&data);
    assert_eq!(size, 123456);
    assert_eq!(flags.bits(), 9);
    assert_eq!(release_type, ReleaseType::SeasonPack);

    let (size, flags, release_type) = history_data_values(&HashMap::new());
    assert_eq!(
        (size, flags, release_type),
        (0, IndexerFlags::NONE, ReleaseType::Unknown)
    );

    assert_eq!(parse_indexer_flags("0"), Some(IndexerFlags(0)));
    assert_eq!(parse_indexer_flags("Bogus"), None);
    assert_eq!(parse_release_type("4"), Some(ReleaseType::MultiSeasonPack));
    assert_eq!(parse_release_type("seasonpack"), None);
}

#[test]
fn custom_format_validation() {
    let ok = format(1, "ok", vec![title("x", "x")]);
    assert!(validate_custom_format(&ok).is_empty());

    let empty = format(1, "", vec![]);
    let messages: Vec<String> = validate_custom_format(&empty)
        .into_iter()
        .map(|f| f.error_message)
        .collect();
    assert!(messages.contains(&"Must contain at least one Condition".to_owned()));
    assert!(messages.contains(&"'Name' must not be empty.".to_owned()));

    let blank_condition = format(1, "f", vec![title(" ", "x"), title("b", "")]);
    let messages: Vec<String> = validate_custom_format(&blank_condition)
        .into_iter()
        .map(|f| f.error_message)
        .collect();
    assert_eq!(
        messages,
        [
            "Condition name(s) cannot be empty or consist of only spaces",
            "Regex Pattern must not be empty"
        ]
    );

    let all = vec![format(2, "ok", vec![])];
    assert!(validate_custom_format_name_unique(&ok, &all).is_some());
    assert!(validate_custom_format_name_unique(&format(2, "ok", vec![]), &all).is_none());
}

// ---- Field schema ----

#[test]
fn release_title_schema() {
    let schema = to_schema(&title("x265", "x265"));
    assert_eq!(
        serde_json::to_value(&schema).unwrap(),
        json!({
            "name": "x265",
            "implementation": "ReleaseTitleSpecification",
            "implementationName": "Release Title",
            "infoLink": "https://wiki.servarr.com/sonarr/settings#custom-formats-2",
            "negate": false,
            "required": false,
            "fields": [{
                "order": 0,
                "name": "value",
                "label": "Regular Expression",
                "helpText": "Custom Format RegEx is Case Insensitive",
                "value": "x265",
                "type": "textbox",
                "advanced": false,
                "privacy": "normal",
                "isFloat": false
            }]
        })
    );
}

#[test]
fn size_and_language_schema_fields() {
    let size = to_schema(&Specification::new(
        "s",
        SpecificationKind::Size { min: 1.0, max: 2.5 },
    ));
    let f: Vec<(String, i32, Value, bool, Option<String>)> = size
        .fields
        .iter()
        .map(|f| {
            (
                f.name.clone(),
                f.order,
                f.value.clone(),
                f.is_float,
                f.unit.clone(),
            )
        })
        .collect();
    assert_eq!(
        f,
        [
            ("min".into(), 0, json!(1), true, Some("GB".into())),
            ("max".into(), 1, json!(2.5), true, Some("GB".into()))
        ]
    );

    let lang = to_schema(&Specification::new(
        "l",
        SpecificationKind::Language {
            value: 2,
            except_language: true,
        },
    ));
    assert_eq!(lang.fields[0].field_type, "select");
    let options = lang.fields[0].select_options.as_ref().unwrap();
    assert_eq!(options[0].name, "Original");
    assert_eq!(options[0].value, -2);
    assert_eq!(options[1].name, "Unknown");
    assert_eq!(options[2].name, "Arabic");
    assert_eq!(options.len(), 55);
    assert_eq!(lang.fields[1].name, "exceptLanguage");
    assert_eq!(lang.fields[1].field_type, "checkbox");
    assert_eq!(lang.fields[1].value, json!(true));
}

#[test]
fn enum_select_options() {
    let rt = to_schema(&Specification::new(
        "r",
        SpecificationKind::ReleaseType { value: 1 },
    ));
    let options = serde_json::to_value(rt.fields[0].select_options.as_ref().unwrap()).unwrap();
    assert_eq!(
        options,
        json!([
            {"value": 0, "name": "Unknown", "order": 0},
            {"value": 1, "name": "Single Episode", "order": 9, "hint": "(1)"},
            {"value": 2, "name": "Multi-Episode", "order": 12, "hint": "(2)"},
            {"value": 3, "name": "Season Pack", "order": 15, "hint": "(3)"},
            {"value": 4, "name": "Multi-Season Pack", "order": 18, "hint": "(4)"}
        ])
    );

    let res = to_schema(&Specification::new(
        "r",
        SpecificationKind::Resolution { value: 0 },
    ));
    let names: Vec<_> = res.fields[0]
        .select_options
        .as_ref()
        .unwrap()
        .iter()
        .map(|o| o.name.as_str())
        .collect();
    assert_eq!(
        names,
        ["Unknown", "R360p", "R480p", "R540p", "R576p", "R720p", "R1080p", "R2160p"]
    );

    let src = to_schema(&Specification::new(
        "s",
        SpecificationKind::Source { value: 5 },
    ));
    assert_eq!(
        src.fields[0].select_options.as_ref().unwrap()[5].name,
        "DVD"
    );

    let flag = to_schema(&Specification::new(
        "f",
        SpecificationKind::IndexerFlag { value: 1 },
    ));
    let flags = flag.fields[0].select_options.as_ref().unwrap();
    assert_eq!(flags.len(), 9);
    assert_eq!((flags[0].value, flags[0].name.as_str()), (1, "Freeleech"));
    assert_eq!((flags[8].value, flags[8].name.as_str()), (256, "Subtitles"));
}

#[test]
fn templates_are_ordered_with_presets() {
    let existing = vec![format(5, "Mine", vec![title("cond", "abc")])];
    let templates = schema_templates(&existing);
    let impls: Vec<_> = templates
        .iter()
        .map(|t| t.implementation.as_str())
        .collect();
    assert_eq!(
        impls,
        [
            "ReleaseTitleSpecification",
            "LanguageSpecification",
            "IndexerFlagSpecification",
            "SourceSpecification",
            "ResolutionSpecification",
            "SizeSpecification",
            "ReleaseGroupSpecification",
            "ReleaseTypeSpecification"
        ]
    );
    let title_template = &templates[0];
    assert_eq!(title_template.name, None);
    assert!(title_template.fields[0].value.is_null());
    let presets = title_template.presets.as_ref().unwrap();
    assert_eq!(presets.len(), 7);
    assert_eq!(presets[0].name.as_deref(), Some("x264"));
    assert_eq!(presets[6].name.as_deref(), Some("Mine: cond"));
    assert!(templates[1].presets.as_ref().unwrap().is_empty());
    // Template JSON omits the null name and value.
    let v = serde_json::to_value(title_template).unwrap();
    assert!(v.get("name").is_none());
    assert!(v["fields"][0].get("value").is_none());
}

#[test]
fn read_from_schema() {
    let spec = Specification {
        name: "Size".into(),
        negate: true,
        required: true,
        kind: SpecificationKind::Size { min: 1.0, max: 5.5 },
    };
    assert_eq!(from_schema(&to_schema(&spec)).unwrap(), spec);
    for kind in [
        SpecificationKind::ReleaseTitle {
            value: RegexPattern::new("a"),
        },
        SpecificationKind::ReleaseGroup {
            value: RegexPattern::new("b"),
        },
        SpecificationKind::Language {
            value: 3,
            except_language: true,
        },
        SpecificationKind::IndexerFlag { value: 8 },
        SpecificationKind::Source { value: 2 },
        SpecificationKind::Resolution { value: 720 },
        SpecificationKind::ReleaseType { value: 4 },
    ] {
        let spec = Specification::new("n", kind);
        assert_eq!(from_schema(&to_schema(&spec)).unwrap(), spec);
    }

    // Values as the frontend may send them: numbers as strings, commas.
    let schema = SpecificationSchema {
        name: Some("s".into()),
        implementation: "SizeSpecification".into(),
        fields: vec![
            Field {
                name: "min".into(),
                value: json!("1,5"),
                ..Default::default()
            },
            Field {
                name: "max".into(),
                value: json!(null),
                ..Default::default()
            },
        ],
        ..Default::default()
    };
    assert_eq!(
        from_schema(&schema).unwrap().kind,
        SpecificationKind::Size { min: 1.5, max: 0.0 }
    );
    let schema = SpecificationSchema {
        implementation: "SourceSpecification".into(),
        fields: vec![Field {
            name: "value".into(),
            value: json!("6"),
            ..Default::default()
        }],
        ..Default::default()
    };
    assert_eq!(
        from_schema(&schema).unwrap().kind,
        SpecificationKind::Source { value: 6 }
    );

    let bad = SpecificationSchema {
        implementation: "NopeSpecification".into(),
        ..Default::default()
    };
    assert_eq!(
        from_schema(&bad).unwrap_err().to_string(),
        "NopeSpecification is not a valid specification implementation"
    );
}

#[test]
fn schema_deserialises_from_api_json() {
    let schema: SpecificationSchema = serde_json::from_value(json!({
        "name": "French",
        "implementation": "LanguageSpecification",
        "implementationName": "Language",
        "negate": false,
        "required": true,
        "fields": [
            {"order": 0, "name": "value", "value": 2, "type": "select"},
            {"order": 1, "name": "exceptLanguage", "value": false, "type": "checkbox"}
        ]
    }))
    .unwrap();
    let spec = from_schema(&schema).unwrap();
    assert!(spec.required);
    assert_eq!(
        spec.kind,
        SpecificationKind::Language {
            value: 2,
            except_language: false
        }
    );
}
