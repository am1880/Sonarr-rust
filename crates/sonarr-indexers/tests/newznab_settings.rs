//! Port of upstream `NewznabSettingFixture`.

use sonarr_indexers::common::is_valid;
use sonarr_indexers::newznab::NewznabSettings;

fn settings(url: Option<&str>) -> NewznabSettings {
    NewznabSettings {
        api_key: String::new(),
        base_url: url.unwrap_or_default().to_string(),
        ..Default::default()
    }
}

#[test]
fn requires_apikey() {
    for url in ["http://nzbs.org", "http:///www.nzbplanet.net"] {
        let failures = settings(Some(url)).validate();
        assert!(!is_valid(&failures), "{url}");
        assert!(
            failures.iter().any(|f| f.property_name == "ApiKey"),
            "{url}: {failures:?}"
        );
    }
}

#[test]
fn invalid_url_should_not_apikey() {
    for url in [Some(""), Some("  "), None] {
        let failures = settings(url).validate();
        assert!(!is_valid(&failures), "{url:?}");
        assert!(
            !failures.iter().any(|f| f.property_name == "ApiKey"),
            "{url:?}"
        );
        assert!(
            failures.iter().any(|f| f.property_name == "BaseUrl"),
            "{url:?}"
        );
    }
}

#[test]
fn doesnt_requires_apikey() {
    let failures = settings(Some("http://nzbs2.org")).validate();
    assert!(is_valid(&failures), "{failures:?}");
}

#[test]
fn null_json_values_use_defaults() {
    let s: NewznabSettings = serde_json::from_str(
        r#"{"baseUrl":null,"apiKey":null,"categories":null,"animeCategories":[5070]}"#,
    )
    .unwrap();
    assert_eq!(s.base_url, "");
    assert_eq!(s.api_path, "/api");
    assert!(s.categories.is_empty());
    assert_eq!(s.anime_categories, vec![5070]);
}
