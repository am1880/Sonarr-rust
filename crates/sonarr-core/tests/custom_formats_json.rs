//! Round-trips of upstream's stored specification JSON
//! (`CustomFormatSpecificationListConverter`, column
//! `CustomFormats.Specifications`).

use pretty_assertions::assert_eq;
use serde_json::{json, Value};
use sonarr_core::custom_formats::{RegexPattern, Specification, SpecificationKind};
use sonarr_core::models::CustomFormat;

/// Stored JSON as upstream writes it (indented, camelCase, read-only
/// `order` / `implementationName` / `infoLink` included).
const STORED: &str = r#"[
  {
    "type": "ReleaseTitleSpecification",
    "body": {
      "order": 1,
      "implementationName": "Release Title",
      "infoLink": "https://wiki.servarr.com/sonarr/settings#custom-formats-2",
      "value": "\\b(x|h)\\.?265\\b|(?<!\\w)HEVC",
      "name": "x265",
      "negate": false,
      "required": true
    }
  },
  {
    "type": "ReleaseGroupSpecification",
    "body": {
      "order": 9,
      "implementationName": "Release Group",
      "infoLink": "https://wiki.servarr.com/sonarr/settings#custom-formats-2",
      "value": "^(SPARKS|NTb)$",
      "name": "Groups",
      "negate": true,
      "required": false
    }
  },
  {
    "type": "LanguageSpecification",
    "body": {
      "order": 3,
      "implementationName": "Language",
      "infoLink": "https://wiki.servarr.com/sonarr/settings#custom-formats-2",
      "value": -2,
      "exceptLanguage": true,
      "name": "Not Original",
      "negate": false,
      "required": false
    }
  },
  {
    "type": "IndexerFlagSpecification",
    "body": {
      "order": 4,
      "implementationName": "Indexer Flag",
      "infoLink": "https://wiki.servarr.com/sonarr/settings#custom-formats-2",
      "value": 8,
      "name": "Internal",
      "negate": false,
      "required": false
    }
  },
  {
    "type": "SourceSpecification",
    "body": {
      "order": 5,
      "implementationName": "Source",
      "infoLink": "https://wiki.servarr.com/sonarr/settings#custom-formats-2",
      "value": 6,
      "name": "Bluray",
      "negate": false,
      "required": false
    }
  },
  {
    "type": "ResolutionSpecification",
    "body": {
      "order": 6,
      "implementationName": "Resolution",
      "infoLink": "https://wiki.servarr.com/sonarr/settings#custom-formats-2",
      "value": 2160,
      "name": "2160p",
      "negate": false,
      "required": true
    }
  },
  {
    "type": "SizeSpecification",
    "body": {
      "order": 8,
      "implementationName": "Size",
      "infoLink": "https://wiki.servarr.com/sonarr/settings#custom-formats-2",
      "min": 1.5,
      "max": 20,
      "name": "Size",
      "negate": false,
      "required": false
    }
  },
  {
    "type": "ReleaseTypeSpecification",
    "body": {
      "order": 10,
      "implementationName": "Release Type",
      "infoLink": "https://wiki.servarr.com/sonarr/settings#custom-formats-2",
      "value": 3,
      "name": "Season Pack",
      "negate": false,
      "required": false
    }
  }
]"#;

fn expected() -> Vec<Specification> {
    let spec = |name: &str, negate, required, kind| Specification {
        name: name.into(),
        negate,
        required,
        kind,
    };
    vec![
        spec(
            "x265",
            false,
            true,
            SpecificationKind::ReleaseTitle {
                value: RegexPattern::new(r"\b(x|h)\.?265\b|(?<!\w)HEVC"),
            },
        ),
        spec(
            "Groups",
            true,
            false,
            SpecificationKind::ReleaseGroup {
                value: RegexPattern::new("^(SPARKS|NTb)$"),
            },
        ),
        spec(
            "Not Original",
            false,
            false,
            SpecificationKind::Language {
                value: -2,
                except_language: true,
            },
        ),
        spec(
            "Internal",
            false,
            false,
            SpecificationKind::IndexerFlag { value: 8 },
        ),
        spec(
            "Bluray",
            false,
            false,
            SpecificationKind::Source { value: 6 },
        ),
        spec(
            "2160p",
            false,
            true,
            SpecificationKind::Resolution { value: 2160 },
        ),
        spec(
            "Size",
            false,
            false,
            SpecificationKind::Size {
                min: 1.5,
                max: 20.0,
            },
        ),
        spec(
            "Season Pack",
            false,
            false,
            SpecificationKind::ReleaseType { value: 3 },
        ),
    ]
}

#[test]
fn reads_upstream_stored_json() {
    let specs: Vec<Specification> = serde_json::from_str(STORED).unwrap();
    assert_eq!(specs, expected());
}

#[test]
fn writes_upstream_stored_json() {
    let written = serde_json::to_value(expected()).unwrap();
    let upstream: Value = serde_json::from_str(STORED).unwrap();
    assert_eq!(written, upstream);
}

#[test]
fn round_trips_through_text() {
    let specs: Vec<Specification> = serde_json::from_str(STORED).unwrap();
    let text = serde_json::to_string_pretty(&specs).unwrap();
    let again: Vec<Specification> = serde_json::from_str(&text).unwrap();
    assert_eq!(again, specs);
    assert_eq!(
        serde_json::from_str::<Value>(&text).unwrap(),
        serde_json::from_str::<Value>(STORED).unwrap()
    );
}

#[test]
fn writes_type_before_body_and_upstream_body_order() {
    // Upstream's reader expects the "type" property before "body".
    let text = serde_json::to_string(&expected()[0]).unwrap();
    assert_eq!(
        text,
        r#"{"type":"ReleaseTitleSpecification","body":{"order":1,"implementationName":"Release Title","infoLink":"https://wiki.servarr.com/sonarr/settings#custom-formats-2","value":"\\b(x|h)\\.?265\\b|(?<!\\w)HEVC","name":"x265","negate":false,"required":true}}"#
    );
}

#[test]
fn reads_minimal_and_case_insensitive_bodies() {
    // Migration 171 wrote bodies without infoLink; property names are
    // case-insensitive upstream.
    let json = json!([
        {"type": "ReleaseTitleSpecification", "body": {"order": 1, "implementationName": "Release Title", "name": "Proper", "value": "\\bproper\\b", "required": false, "negate": false}},
        {"Type": "LanguageSpecification", "Body": {"Name": "French", "Value": 2, "Negate": true}}
    ]);
    let specs: Vec<Specification> = serde_json::from_value(json).unwrap();
    assert_eq!(specs[0].name, "Proper");
    assert_eq!(
        specs[0].kind,
        SpecificationKind::ReleaseTitle {
            value: RegexPattern::new(r"\bproper\b")
        }
    );
    assert!(specs[1].negate);
    assert_eq!(
        specs[1].kind,
        SpecificationKind::Language {
            value: 2,
            except_language: false
        }
    );
}

#[test]
fn unknown_type_is_preserved() {
    let json = json!({"type": "FutureSpecification", "body": {"order": 42, "implementationName": "Future", "infoLink": "x", "value": [1, 2], "name": "f", "negate": true, "required": false}});
    let spec: Specification = serde_json::from_value(json.clone()).unwrap();
    assert!(matches!(spec.kind, SpecificationKind::Unknown { .. }));
    assert_eq!(spec.kind.order(), 42);
    assert!(spec.negate);
    assert_eq!(serde_json::to_value(&spec).unwrap(), json);
    // Never matches, even negated.
    assert!(!spec.is_satisfied_by(&Default::default()));
    assert_eq!(spec.validate().len(), 1);
}

#[test]
fn rejects_malformed_json() {
    assert!(serde_json::from_value::<Specification>(json!({"body": {}})).is_err());
    assert!(serde_json::from_value::<Specification>(json!({"type": "SizeSpecification"})).is_err());
    assert!(serde_json::from_value::<Specification>(
        json!({"type": "SourceSpecification", "body": {"value": "six"}})
    )
    .is_err());
    assert!(serde_json::from_value::<Specification>(json!([1])).is_err());
}

#[test]
fn invalid_regex_round_trips() {
    let json = json!({"type": "ReleaseTitleSpecification", "body": {"order": 1, "implementationName": "Release Title", "infoLink": "https://wiki.servarr.com/sonarr/settings#custom-formats-2", "value": "(broken", "name": "b", "negate": false, "required": false}});
    let spec: Specification = serde_json::from_value(json.clone()).unwrap();
    assert_eq!(serde_json::to_value(&spec).unwrap(), json);
}

#[test]
fn custom_format_model_round_trips() {
    let json = json!({
        "id": 3,
        "name": "HEVC",
        "includeCustomFormatWhenRenaming": true,
        "specifications": serde_json::from_str::<Value>(STORED).unwrap()
    });
    let format: CustomFormat = serde_json::from_value(json.clone()).unwrap();
    assert_eq!(format.specifications.len(), 8);
    assert_eq!(serde_json::to_value(&format).unwrap(), json);
}
