//! Tests for config.xml resolution against upstream samples.

use super::*;
use pretty_assertions::assert_eq;

type TestResult = Result<(), Box<dyn std::error::Error>>;

const API_KEY: &str = "0123456789abcdef0123456789abcdef";

/// A config.xml as a current upstream (v4, docker) install writes it.
const UPSTREAM_DEFAULT: &str = r#"<Config>
  <BindAddress>*</BindAddress>
  <Port>8989</Port>
  <SslPort>9898</SslPort>
  <EnableSsl>False</EnableSsl>
  <LaunchBrowser>True</LaunchBrowser>
  <ApiKey>0123456789abcdef0123456789abcdef</ApiKey>
  <AuthenticationMethod>Forms</AuthenticationMethod>
  <AuthenticationRequired>Enabled</AuthenticationRequired>
  <AllowedHosts></AllowedHosts>
  <Branch>main</Branch>
  <LogLevel>info</LogLevel>
  <SslCertPath></SslCertPath>
  <SslKeyPath></SslKeyPath>
  <SslCertPassword></SslCertPassword>
  <UrlBase></UrlBase>
  <TrustedNetworks></TrustedNetworks>
  <InstanceName>Sonarr</InstanceName>
  <UpdateMechanism>Docker</UpdateMechanism>
</Config>"#;

/// An older install behind a reverse proxy, with keys we do not know about.
const UPSTREAM_URL_BASE_FORMS: &str = r#"<?xml version="1.0" encoding="utf-8" standalone="yes"?>
<Config>
  <LogLevel>Debug</LogLevel>
  <Port>8989</Port>
  <UrlBase>/sonarr/</UrlBase>
  <BindAddress>*</BindAddress>
  <SslPort>9898</SslPort>
  <EnableSsl>False</EnableSsl>
  <ApiKey>0123456789abcdef0123456789abcdef</ApiKey>
  <AuthenticationMethod>Forms</AuthenticationMethod>
  <AuthenticationRequired>DisabledForLocalAddresses</AuthenticationRequired>
  <Branch>Develop</Branch>
  <LaunchBrowser>False</LaunchBrowser>
  <UpdateMechanism>Docker</UpdateMechanism>
  <InstanceName>Sonarr 4K</InstanceName>
  <AnalyticsEnabled>False</AnalyticsEnabled>
  <SomeFutureSetting>keep me</SomeFutureSetting>
</Config>
"#;

fn env(pairs: &[(&str, &str)]) -> Env {
    Env::from_pairs(pairs.iter().copied())
}

fn write_config(contents: &str) -> Result<(tempfile::TempDir, PathBuf), std::io::Error> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("config.xml");
    std::fs::write(&path, contents)?;
    Ok((dir, path))
}

fn resolve_str(xml: &str, env: &Env) -> Result<(AppConfig, ConfigDocument, bool), ConfigError> {
    let mut doc = ConfigDocument::parse(xml, Path::new("config.xml"))?;
    let (config, changed) = resolve(&mut doc, &env.sonarr_overrides())?;
    Ok((config, doc, changed))
}

#[test]
fn reads_upstream_default_config() -> TestResult {
    let (c, _, changed) = resolve_str(UPSTREAM_DEFAULT, &Env::default())?;
    assert!(!changed, "a complete upstream file needs no additions");
    assert_eq!(c.bind_address, "*");
    assert_eq!(c.port, 8989);
    assert_eq!(c.ssl_port, 9898);
    assert!(!c.enable_ssl);
    assert!(c.launch_browser);
    assert_eq!(c.api_key.expose(), API_KEY);
    assert_eq!(c.authentication_method, AuthenticationType::Forms);
    assert_eq!(
        c.authentication_required,
        AuthenticationRequiredType::Enabled
    );
    assert_eq!(c.branch, "main");
    assert_eq!(c.log_level, LogLevel::Info);
    assert_eq!(c.console_log_level, None);
    assert_eq!(c.effective_console_log_level(), LogLevel::Info);
    assert_eq!(c.url_base, "");
    assert_eq!(c.instance_name, "Sonarr");
    assert_eq!(c.update_mechanism, UpdateMechanism::Docker);
    // Defaults of keys upstream does not persist.
    assert!(c.analytics_enabled);
    assert!(c.log_db_enabled);
    assert_eq!(c.theme, "auto");
    assert_eq!(c.log_rotate, 50);
    assert_eq!(c.log_size_limit, 1);
    assert_eq!(c.syslog_port, 514);
    assert_eq!(c.syslog_level, LogLevel::Info);
    assert_eq!(c.oidc_scopes, "openid profile email");
    assert_eq!(c.profiler_position, "bottom-right");
    assert_eq!(c.console_log_format, ConsoleLogFormat::Standard);
    assert!(!c.update_automatically);
    assert_eq!(c.postgres.port, 5432);
    assert_eq!(c.postgres.main_db, "sonarr-main");
    assert_eq!(c.postgres.log_db, "sonarr-log");
    assert!(!c.postgres.is_configured());
    Ok(())
}

#[test]
fn reads_url_base_and_forms_auth_config() -> TestResult {
    let (c, doc, changed) = resolve_str(UPSTREAM_URL_BASE_FORMS, &Env::default())?;
    assert_eq!(c.url_base, "/sonarr");
    assert_eq!(c.authentication_method, AuthenticationType::Forms);
    assert_eq!(
        c.authentication_required,
        AuthenticationRequiredType::DisabledForLocalAddresses
    );
    assert_eq!(c.branch, "develop", "file branch is lowercased");
    assert_eq!(c.log_level, LogLevel::Debug);
    assert!(!c.launch_browser);
    assert!(!c.analytics_enabled);
    assert_eq!(c.instance_name, "Sonarr 4K");
    // Keys added since this file was written get persisted, like upstream.
    assert!(changed);
    for key in [
        "AllowedHosts",
        "SslCertPath",
        "SslKeyPath",
        "SslCertPassword",
        "TrustedNetworks",
    ] {
        assert_eq!(doc.get(key), Some(""), "{key}");
    }
    assert_eq!(doc.get("SomeFutureSetting"), Some("keep me"));
    Ok(())
}

#[test]
fn url_base_normalisation() {
    assert_eq!(normalize_url_base(""), "");
    assert_eq!(normalize_url_base("/"), "");
    assert_eq!(normalize_url_base("//"), "");
    assert_eq!(normalize_url_base("sonarr"), "/sonarr");
    assert_eq!(normalize_url_base("/sonarr/"), "/sonarr");
    assert_eq!(normalize_url_base("a/b/"), "/a/b");
    assert_eq!(normalize_url_base("  "), "");
}

#[test]
fn auth_methods_are_kept_as_upstream_v4() -> TestResult {
    for (stored, expected) in [
        ("None", AuthenticationType::None),
        ("Basic", AuthenticationType::Basic),
        ("basic", AuthenticationType::Basic),
        ("1", AuthenticationType::Basic),
        ("External", AuthenticationType::External),
    ] {
        let xml = format!("<Config><ApiKey>{API_KEY}</ApiKey><AuthenticationMethod>{stored}</AuthenticationMethod></Config>");
        let (c, doc, _) = resolve_str(&xml, &Env::default())?;
        assert_eq!(c.authentication_method, expected, "{stored}");
        assert_eq!(doc.get("AuthenticationMethod"), Some(stored));
    }

    // A missing method defaults to None and is persisted.
    let (c, doc, changed) = resolve_str(
        &format!("<Config><ApiKey>{API_KEY}</ApiKey></Config>"),
        &Env::default(),
    )?;
    assert_eq!(c.authentication_method, AuthenticationType::None);
    assert_eq!(doc.get("AuthenticationMethod"), Some("None"));
    assert!(changed);

    let (_dir, path) = write_config(&format!(
        "<Config><ApiKey>{API_KEY}</ApiKey><AuthenticationEnabled>True</AuthenticationEnabled><AuthenticationMethod>None</AuthenticationMethod></Config>"
    ))?;
    let file = ConfigFile::load(&path, &Env::default())?;
    assert_eq!(
        file.config().authentication_method,
        AuthenticationType::Basic
    );
    let reread = std::fs::read_to_string(&path)?;
    assert!(reread.contains("<AuthenticationMethod>Basic</AuthenticationMethod>"));
    assert!(
        !reread.contains("AuthenticationEnabled"),
        "legacy key removed after migration"
    );
    Ok(())
}

#[test]
fn ssl_without_certificate_is_disabled_on_startup() -> TestResult {
    let (_dir, path) = write_config(&format!(
        "<Config><ApiKey>{API_KEY}</ApiKey><EnableSsl>True</EnableSsl><SslCertHash>ABCD</SslCertHash><SslCertPath>/c.pfx</SslCertPath></Config>"
    ))?;
    let file = ConfigFile::load(&path, &Env::default())?;
    assert!(!file.config().enable_ssl);
    assert_eq!(file.document().get("EnableSsl"), Some("False"));
    assert!(!file.document().contains("SslCertHash"));

    let (_dir, path) = write_config(&format!(
        "<Config><ApiKey>{API_KEY}</ApiKey><EnableSsl>True</EnableSsl><SslCertPath>/c.pfx</SslCertPath></Config>"
    ))?;
    assert!(
        ConfigFile::load(&path, &Env::default())?
            .config()
            .enable_ssl
    );
    Ok(())
}

#[test]
fn environment_overrides_win_and_are_not_persisted() -> TestResult {
    let (_dir, path) = write_config(UPSTREAM_DEFAULT)?;
    let env = env(&[
        ("SONARR__SERVER__PORT", "9000"),
        ("SONARR__SERVER__URLBASE", "tv/"),
        ("SONARR__SERVER__BINDADDRESS", "127.0.0.1"),
        ("SONARR__SERVER__ENABLESSL", "false"),
        ("SONARR__AUTH__APIKEY", "fedcba9876543210fedcba9876543210"),
        ("SONARR__AUTH__METHOD", "External"),
        ("SONARR__AUTH__REQUIRED", "DisabledForLocalhost"),
        ("SONARR__LOG__LEVEL", "Trace"),
        ("SONARR__LOG__DBENABLED", "False"),
        ("SONARR__APP__INSTANCENAME", "Sonarr Anime"),
        ("SONARR__APP__THEME", "dark"),
        ("SONARR__UPDATE__BRANCH", "Develop"),
        ("SONARR__UPDATE__MECHANISM", "BuiltIn"),
        ("SONARR__POSTGRES__HOST", "db"),
        ("SONARR__POSTGRES__PASSWORD", "hunter2"),
        ("SONARR__AUTH__INITIALUSERNAME", "admin"),
    ]);
    let file = ConfigFile::load(&path, &env)?;
    let c = file.config();
    assert_eq!(c.port, 9000);
    assert_eq!(c.url_base, "/tv");
    assert_eq!(c.bind_address, "127.0.0.1");
    assert_eq!(c.api_key.expose(), "fedcba9876543210fedcba9876543210");
    assert_eq!(c.authentication_method, AuthenticationType::External);
    assert_eq!(
        c.authentication_required,
        AuthenticationRequiredType::DisabledForLocalhost
    );
    assert_eq!(c.log_level, LogLevel::Trace);
    assert_eq!(c.effective_console_log_level(), LogLevel::Info);
    assert!(!c.log_db_enabled);
    assert_eq!(c.instance_name, "Sonarr Anime");
    assert_eq!(c.theme, "dark");
    assert_eq!(
        c.branch, "Develop",
        "overrides are not lowercased (upstream quirk)"
    );
    assert_eq!(c.update_mechanism, UpdateMechanism::BuiltIn);
    assert!(c.postgres.is_configured());
    assert_eq!(c.postgres.password.expose(), "hunter2");
    assert_eq!(c.initial_username.as_deref(), Some("admin"));
    assert!(
        !format!("{c:?}").contains("hunter2"),
        "Debug must not leak secrets"
    );
    assert!(
        !format!("{c:?}").contains("fedcba98"),
        "Debug must not leak the API key"
    );

    // The file itself is untouched.
    assert_eq!(std::fs::read_to_string(&path)?, UPSTREAM_DEFAULT);
    Ok(())
}

#[test]
fn invalid_enum_override_falls_back_to_file_but_invalid_numbers_fail() -> TestResult {
    let (c, _, _) = resolve_str(
        UPSTREAM_DEFAULT,
        &env(&[
            ("SONARR__AUTH__METHOD", "bogus"),
            ("SONARR__AUTH__REQUIRED", "nope"),
        ]),
    )?;
    assert_eq!(c.authentication_method, AuthenticationType::Forms);
    assert_eq!(
        c.authentication_required,
        AuthenticationRequiredType::Enabled
    );

    // `Basic` and `None` via the environment are taken as they are (v4).
    let (c, _, _) = resolve_str(UPSTREAM_DEFAULT, &env(&[("SONARR__AUTH__METHOD", "Basic")]))?;
    assert_eq!(c.authentication_method, AuthenticationType::Basic);
    let (c, _, _) = resolve_str(UPSTREAM_DEFAULT, &env(&[("SONARR__AUTH__METHOD", "None")]))?;
    assert_eq!(c.authentication_method, AuthenticationType::None);
    // SONARR__AUTH__ENABLED=true forces Basic (v4).
    let (c, _, _) = resolve_str(
        UPSTREAM_DEFAULT,
        &env(&[
            ("SONARR__AUTH__ENABLED", "true"),
            ("SONARR__AUTH__METHOD", "External"),
        ]),
    )?;
    assert_eq!(c.authentication_method, AuthenticationType::Basic);

    let err = resolve_str(UPSTREAM_DEFAULT, &env(&[("SONARR__SERVER__PORT", "http")])).err();
    assert!(
        matches!(err, Some(ConfigError::InvalidEnvValue { ref name, .. }) if name == "SONARR__SERVER__PORT")
    );
    let err = resolve_str(UPSTREAM_DEFAULT, &env(&[("SONARR__SERVER__PORT", "70000")])).err();
    assert!(matches!(err, Some(ConfigError::InvalidEnvValue { .. })));
    Ok(())
}

#[test]
fn empty_api_key_override_is_ignored() -> TestResult {
    let (c, _, _) = resolve_str(UPSTREAM_DEFAULT, &env(&[("SONARR__AUTH__APIKEY", "")]))?;
    assert_eq!(c.api_key.expose(), API_KEY);
    Ok(())
}

#[test]
fn creates_missing_config_like_upstream() -> TestResult {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("config.xml");
    let file = ConfigFile::load(&path, &Env::default())?;
    let key = file.config().api_key.expose().to_string();
    assert_eq!(key.len(), 32);
    assert!(key
        .chars()
        .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()));

    let expected = format!(
        "<Config>
  <BindAddress>*</BindAddress>
  <Port>8989</Port>
  <SslPort>9898</SslPort>
  <EnableSsl>False</EnableSsl>
  <LaunchBrowser>True</LaunchBrowser>
  <ApiKey>{key}</ApiKey>
  <AuthenticationMethod>None</AuthenticationMethod>
  <AuthenticationRequired>Enabled</AuthenticationRequired>
  <AllowedHosts></AllowedHosts>
  <Branch>main</Branch>
  <LogLevel>debug</LogLevel>
  <SslCertPath></SslCertPath>
  <SslKeyPath></SslKeyPath>
  <SslCertPassword></SslCertPassword>
  <UrlBase></UrlBase>
  <TrustedNetworks></TrustedNetworks>
  <InstanceName>Sonarr</InstanceName>
</Config>"
    );
    assert_eq!(std::fs::read_to_string(&path)?, expected);

    // Reloading keeps the key and does not rewrite the file.
    let again = ConfigFile::load(&path, &Env::default())?;
    assert_eq!(again.config().api_key.expose(), key);
    assert_eq!(std::fs::read_to_string(&path)?, expected);
    Ok(())
}

#[test]
fn env_overrides_on_a_fresh_file_are_not_written() -> TestResult {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("config.xml");
    let file = ConfigFile::load(&path, &env(&[("SONARR__SERVER__PORT", "1234")]))?;
    assert_eq!(file.config().port, 1234);
    assert!(!file.document().contains("Port"));
    Ok(())
}

#[test]
fn blank_api_key_is_generated_and_persisted() -> TestResult {
    let (_dir, path) = write_config("<Config><ApiKey>  </ApiKey><Port>8989</Port></Config>")?;
    let file = ConfigFile::load(&path, &Env::default())?;
    let key = file.config().api_key.expose().to_string();
    assert_eq!(key.len(), 32);
    assert!(std::fs::read_to_string(&path)?.contains(&format!("<ApiKey>{key}</ApiKey>")));
    Ok(())
}

#[test]
fn round_trip_preserves_unknown_keys_and_api_key() -> TestResult {
    let (_dir, path) = write_config(UPSTREAM_URL_BASE_FORMS)?;
    let mut file = ConfigFile::load(&path, &Env::default())?;
    assert_eq!(file.config().api_key.expose(), API_KEY);

    let changed = file.save_values([
        ("port", "8990"),
        ("urlBase", "/series"),
        ("apiKey", "ffffffffffffffffffffffffffffffff"),
        ("instanceName", "Sonarr 4K"),
    ])?;
    assert!(changed);
    assert_eq!(file.config().port, 8990);
    assert_eq!(file.config().url_base, "/series");
    assert_eq!(
        file.config().api_key.expose(),
        API_KEY,
        "ApiKey is never saved this way"
    );

    let reread = ConfigFile::load(&path, &Env::default())?;
    assert_eq!(reread.config().port, 8990);
    assert_eq!(reread.config().api_key.expose(), API_KEY);
    assert_eq!(reread.document().get("SomeFutureSetting"), Some("keep me"));
    // Original key order is kept; the edited value is in place.
    let keys: Vec<_> = reread.document().keys().take(3).collect();
    assert_eq!(keys, ["LogLevel", "Port", "UrlBase"]);

    // Nothing to change → no write.
    assert!(!file.save_values([("port", "8990")])?);
    Ok(())
}

#[test]
fn save_values_validates_before_writing() -> TestResult {
    let (_dir, path) = write_config(UPSTREAM_DEFAULT)?;
    let mut file = ConfigFile::load(&path, &Env::default())?;
    assert!(matches!(
        file.save_values([("port", "not-a-port")]),
        Err(ConfigError::InvalidValue { key: "Port", .. })
    ));
    assert!(matches!(
        file.save_values([("NoSuchSetting", "1")]),
        Err(ConfigError::UnknownSetting(_))
    ));
    assert_eq!(std::fs::read_to_string(&path)?, UPSTREAM_DEFAULT);
    assert_eq!(file.config().port, 8989);
    Ok(())
}

#[test]
fn reset_api_key_changes_and_persists_key() -> TestResult {
    let (_dir, path) = write_config(UPSTREAM_DEFAULT)?;
    let mut file = ConfigFile::load(&path, &Env::default())?;
    let new_key = file.reset_api_key()?.expose().to_string();
    assert_ne!(new_key, API_KEY);
    assert_eq!(
        ConfigFile::load(&path, &Env::default())?
            .config()
            .api_key
            .expose(),
        new_key
    );
    Ok(())
}

#[test]
fn instance_name_must_contain_app_name() -> TestResult {
    let xml = |name: &str| {
        format!("<Config><ApiKey>{API_KEY}</ApiKey><InstanceName>{name}</InstanceName></Config>")
    };
    for (name, expected) in [
        ("Sonarr", "Sonarr"),
        ("Sonarr 4K", "Sonarr 4K"),
        ("Anime Sonarr", "Anime Sonarr"),
        ("My TV", "Sonarr"),
        ("sonarr", "Sonarr"),
    ] {
        assert_eq!(
            resolve_str(&xml(name), &Env::default())?.0.instance_name,
            expected
        );
    }
    Ok(())
}

#[test]
fn log_settings() -> TestResult {
    let xml = format!(
        "<Config><ApiKey>{API_KEY}</ApiKey><LogLevel>Warn</LogLevel><LogSizeLimit>50</LogSizeLimit><ConsoleLogLevel>Trace</ConsoleLogLevel></Config>"
    );
    let (c, _, _) = resolve_str(&xml, &Env::default())?;
    assert_eq!(c.log_level, LogLevel::Warn);
    assert_eq!(c.log_size_limit, 10);
    assert_eq!(c.console_log_level, Some(LogLevel::Trace));
    assert_eq!(
        c.syslog_level,
        LogLevel::Warn,
        "syslog level defaults to the log level"
    );

    let xml = format!("<Config><ApiKey>{API_KEY}</ApiKey><LogLevel>error</LogLevel></Config>");
    let (c, _, _) = resolve_str(&xml, &Env::default())?;
    assert_eq!(c.effective_console_log_level(), LogLevel::Error);

    let (c, _, _) = resolve_str(UPSTREAM_DEFAULT, &env(&[("SONARR__LOG__SIZELIMIT", "-3")]))?;
    assert_eq!(c.log_size_limit, 0);
    Ok(())
}

#[test]
fn invalid_file_values_are_errors() {
    for xml in [
        "<Config><Port>abc</Port></Config>",
        "<Config><EnableSsl>yes</EnableSsl></Config>",
        "<Config><AuthenticationRequired>Sometimes</AuthenticationRequired></Config>",
        "<Config><LogLevel>loud</LogLevel></Config>",
    ] {
        assert!(
            matches!(
                resolve_str(xml, &Env::default()),
                Err(ConfigError::InvalidValue { .. })
            ),
            "{xml}"
        );
    }
}

#[test]
fn empty_config_file_is_an_error() -> TestResult {
    let (_dir, path) = write_config("")?;
    assert!(matches!(
        ConfigFile::load(&path, &Env::default()),
        Err(ConfigError::InvalidConfigFile { .. })
    ));
    Ok(())
}

#[test]
fn load_resolves_folder_from_args_and_creates_it() -> TestResult {
    let dir = tempfile::tempdir()?;
    let data = dir.path().join("config");
    let parsed = StartupArgs::try_parse_upstream([
        "sonarr",
        "-nobrowser",
        &format!("-data={}", data.display()),
    ])?;
    let loaded = load(&parsed.args, &Env::default())?;
    assert_eq!(loaded.folders.app_data(), data);
    assert!(data.join("config.xml").is_file());
    assert!(
        !loaded.launch_browser(),
        "-nobrowser wins over LaunchBrowser=True"
    );
    assert!(loaded.file.config().launch_browser);
    Ok(())
}

#[test]
fn upstream_dictionary_contains_every_setting_once() -> TestResult {
    let (c, _, _) = resolve_str(UPSTREAM_DEFAULT, &Env::default())?;
    let dict = c.to_upstream_dictionary();
    let mut names: Vec<_> = dict.iter().map(|(n, _)| *n).collect();
    let total = names.len();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), total);
    assert!(dict.contains(&("EnableSsl", "False".to_string())));
    assert!(dict.contains(&("AuthenticationRequired", "Enabled".to_string())));
    Ok(())
}
