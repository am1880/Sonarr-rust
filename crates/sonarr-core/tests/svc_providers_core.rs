//! Provider services over an in-memory upstream schema: status back-off,
//! definitions, download client selection, instance caching, ports.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;

use chrono::{SubsecRound, TimeDelta, Utc};
use serde_json::json;
use sonarr_core::app::AppContext;
use sonarr_core::decision::ports::IndexerLookup;
use sonarr_core::ids::IndexerId;
use sonarr_core::models::DownloadProtocol;
use sonarr_core::parsing::ports::IndexerSettingsLookup;
use sonarr_core::services::providers::ports::DbIndexerLookup;
use sonarr_core::services::providers::{
    on_startup, BackoffPolicy, DownloadClientDefinition, DownloadClientExtra,
    DownloadClientService, IndexerDefinition, IndexerExtra, IndexerService, MetadataService,
    ProviderDefinition, ProviderStatusService, SubmittedField, PRIVATE_VALUE,
};
use sonarr_db::{Database, DbKind};

async fn ctx() -> AppContext {
    let db = Database::open_in_memory(DbKind::Main).await.unwrap();
    AppContext::new(db, None, std::env::temp_dir(), reqwest::Client::new())
}

fn sab(name: &str, priority: i32, tags: &[i32]) -> DownloadClientDefinition {
    ProviderDefinition {
        name: name.into(),
        implementation: "Sabnzbd".into(),
        config_contract: "SabnzbdSettings".into(),
        settings: json!({"host": "localhost", "port": 8080, "apiKey": "k", "tvCategory": "tv"}),
        tags: tags.iter().copied().collect(),
        extra: DownloadClientExtra {
            enable: true,
            priority,
            ..Default::default()
        },
        ..Default::default()
    }
}

fn newznab(name: &str) -> IndexerDefinition {
    ProviderDefinition {
        name: name.into(),
        implementation: "Newznab".into(),
        config_contract: "NewznabSettings".into(),
        settings: json!({"baseUrl": "https://nzb.example", "apiPath": "/api", "apiKey": "secret", "categories": [5030], "multiLanguages": [2, -2]}),
        extra: IndexerExtra {
            enable_rss: true,
            ..Default::default()
        },
        ..Default::default()
    }
}

#[tokio::test]
async fn failures_escalate_and_successes_recover() {
    let ctx = ctx().await;
    let status =
        ProviderStatusService::indexers(&ctx).with_start_time(Utc::now() - TimeDelta::hours(1));
    let t0 = Utc::now().trunc_subsecs(0);
    status.record_failure_at(5, None, true, t0).await.unwrap();
    let s = status.status(5).await.unwrap();
    assert_eq!(s.escalation_level, 1);
    assert_eq!(s.initial_failure, Some(t0));
    assert_eq!(s.disabled_till, Some(t0 + TimeDelta::seconds(60)));

    status.record_failure_at(5, None, true, t0).await.unwrap();
    let s = status.status(5).await.unwrap();
    assert_eq!(s.escalation_level, 2);
    assert_eq!(s.disabled_till, Some(t0 + TimeDelta::minutes(5)));
    assert_eq!(status.blocked_providers().await.unwrap().len(), 1);

    // A connection failure does not escalate.
    status.record_connection_failure(5).await.unwrap();
    assert_eq!(status.status(5).await.unwrap().escalation_level, 2);

    status.record_success(5).await.unwrap();
    let s = status.status(5).await.unwrap();
    assert_eq!(s.escalation_level, 1);
    assert_eq!(s.disabled_till, None);
    assert!(status.blocked_providers().await.unwrap().is_empty());

    // Minimum back-off (request limit): escalate until the period covers it.
    status
        .record_failure_at(6, Some(Duration::from_secs(3600)), true, t0)
        .await
        .unwrap();
    let s = status.status(6).await.unwrap();
    assert_eq!(s.escalation_level, 5);
    assert_eq!(s.disabled_till, Some(t0 + TimeDelta::hours(1)));
}

#[tokio::test]
async fn startup_grace_caps_backoff_and_short_policy_waits() {
    let ctx = ctx().await;
    let now = Utc::now();
    let status = ProviderStatusService::indexers(&ctx).with_start_time(now);
    for _ in 0..4 {
        status.record_failure_at(1, None, true, now).await.unwrap();
    }
    let s = status.status(1).await.unwrap();
    // No escalation during start-up, and at most 5 minutes.
    assert_eq!(s.escalation_level, 1);
    assert!(s.disabled_till.unwrap() <= now + TimeDelta::minutes(5));

    // Download clients: 5 minutes grace after the first failure.
    let dc =
        ProviderStatusService::download_clients(&ctx).with_start_time(now - TimeDelta::hours(1));
    dc.record_failure_at(2, None, true, now).await.unwrap();
    dc.record_failure_at(2, None, true, now + TimeDelta::minutes(1))
        .await
        .unwrap();
    let s = dc.status(2).await.unwrap();
    assert_eq!(s.escalation_level, 1);
    assert_eq!(s.disabled_till, None);
    for i in 0..10 {
        dc.record_failure_at(2, None, true, now + TimeDelta::minutes(10 + i))
            .await
            .unwrap();
    }
    assert_eq!(dc.status(2).await.unwrap().escalation_level, 5);
    assert_eq!(BackoffPolicy::SHORT.maximum_escalation_level, 5);
}

#[tokio::test]
async fn reads_rows_in_upstream_stored_format() {
    let ctx = ctx().await;
    sqlx::query(
        "INSERT INTO \"DownloadClients\" (\"Enable\", \"Name\", \"Implementation\", \"Settings\", \"ConfigContract\", \"Priority\", \"RemoveCompletedDownloads\", \"RemoveFailedDownloads\", \"Tags\") \
         VALUES (1, 'qBit', 'QBittorrent', ?, 'QBittorrentSettings', 1, 'false', 1, ?)",
    )
    .bind("{\n  \"host\": \"localhost\",\n  \"port\": 8080,\n  \"username\": \"admin\",\n  \"password\": \"hunter2\",\n  \"tvCategory\": \"tv-sonarr\"\n}")
    .bind("[\n  3\n]")
    .execute(ctx.main_db().pool())
    .await
    .unwrap();
    let svc = DownloadClientService::new(&ctx);
    let all = svc.all().await.unwrap();
    assert_eq!(all.len(), 1);
    let d = &all[0];
    assert_eq!(d.name, "qBit");
    assert!(!d.extra.remove_completed_downloads);
    assert!(d.extra.remove_failed_downloads);
    assert_eq!(d.tags, BTreeSet::from([3]));
    assert_eq!(d.settings["password"], "hunter2");
    let fields = svc.fields(d);
    let password = fields.iter().find(|f| f.name == "password").unwrap();
    assert_eq!(password.value, json!(PRIVATE_VALUE));
    let host = fields.iter().find(|f| f.name == "host").unwrap();
    assert_eq!(host.value, json!("localhost"));

    // A masked secret keeps the stored value.
    let settings = svc.read_settings(
        "QBittorrent",
        &[
            SubmittedField {
                name: "host".into(),
                value: json!("qbit"),
            },
            SubmittedField {
                name: "password".into(),
                value: json!(PRIVATE_VALUE),
            },
        ],
        Some(d),
    );
    assert_eq!(settings["password"], "hunter2");
    assert_eq!(settings["host"], "qbit");
}

#[tokio::test]
async fn selects_clients_by_priority_round_robin_tags_and_status() {
    let ctx = ctx().await;
    let svc = DownloadClientService::new(&ctx);
    let a = svc.create(sab("A", 1, &[])).await.unwrap();
    let b = svc.create(sab("B", 1, &[])).await.unwrap();
    let c = svc.create(sab("C", 2, &[])).await.unwrap();
    let tagged = svc.create(sab("T", 5, &[7])).await.unwrap();
    let none = BTreeSet::new();

    let pick = |svc: &DownloadClientService, tags: BTreeSet<i32>| {
        let svc = DownloadClientService::new(svc.ctx());
        async move {
            svc.get_download_client(DownloadProtocol::Usenet, 0, false, &tags)
                .await
                .unwrap()
                .unwrap()
                .map(|c| c.definition.id)
        }
    };
    assert_eq!(pick(&svc, none.clone()).await, Some(a.id));
    assert_eq!(pick(&svc, none.clone()).await, Some(b.id));
    assert_eq!(pick(&svc, none.clone()).await, Some(a.id));
    // Matching series tags pick the tagged client only.
    assert_eq!(pick(&svc, BTreeSet::from([7])).await, Some(tagged.id));
    assert!(svc
        .get_download_client(DownloadProtocol::Torrent, 0, false, &none)
        .await
        .unwrap()
        .unwrap()
        .is_none());

    // Blocked clients are skipped while others exist.
    let status = ProviderStatusService::download_clients(&ctx)
        .with_start_time(Utc::now() - TimeDelta::hours(1));
    let now = Utc::now();
    for id in [a.id, b.id] {
        status
            .record_failure_at(id, None, true, now - TimeDelta::minutes(10))
            .await
            .unwrap();
        status.record_failure_at(id, None, true, now).await.unwrap();
    }
    assert_eq!(pick(&svc, none.clone()).await, Some(c.id));

    let ordered: Vec<i32> = svc
        .get_download_clients(DownloadProtocol::Usenet, 0, false, &none)
        .await
        .unwrap()
        .unwrap()
        .iter()
        .map(|c| c.definition.id)
        .collect();
    assert_eq!(ordered, vec![c.id]);

    // An indexer pinned to a client gets that client.
    let mut idx = newznab("Pinned");
    idx.extra.download_client_id = c.id;
    let idx = IndexerService::new(&ctx).create(idx).await.unwrap();
    let chosen = svc
        .get_download_client(DownloadProtocol::Usenet, idx.id, true, &none)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(chosen.definition.id, c.id);

    // Resolve by name / id.
    assert_eq!(
        svc.resolve_download_client(None, Some("b"))
            .await
            .unwrap()
            .map(|d| d.id),
        Some(b.id)
    );
    assert!(svc.resolve_download_client(Some(999), None).await.is_err());
}

#[tokio::test]
async fn instances_are_cached_until_the_definition_changes() {
    let ctx = ctx().await;
    let svc = DownloadClientService::new(&ctx);
    let mut d = svc.create(sab("A", 1, &[])).await.unwrap();
    let first = svc.instance(&d).await.unwrap();
    let again = svc.instance(&d).await.unwrap();
    assert!(Arc::ptr_eq(&first, &again));
    d.settings["host"] = json!("other");
    svc.update(&d).await.unwrap();
    let changed = svc.instance(&d).await.unwrap();
    assert!(!Arc::ptr_eq(&first, &changed));
    assert!(Arc::ptr_eq(&changed, &svc.instance(&d).await.unwrap()));
}

#[tokio::test]
async fn indexer_ports_and_rss_position() {
    let ctx = ctx().await;
    let svc = IndexerService::new(&ctx);
    let mut torznab = newznab("Tz");
    torznab.implementation = "Torznab".into();
    torznab.config_contract = "TorznabSettings".into();
    torznab.settings["minimumSeeders"] = json!(4);
    torznab.tags = BTreeSet::from([2]);
    let tz = svc.create(torznab).await.unwrap();
    let nz = svc.create(newznab("Nz")).await.unwrap();

    let lookup = DbIndexerLookup::new(&ctx);
    let info = lookup
        .indexer(IndexerId::from(tz.id))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(info.minimum_seeders, Some(4));
    assert_eq!(info.tags.len(), 1);
    assert_eq!(
        lookup
            .find_indexer_by_name("Nz")
            .await
            .unwrap()
            .unwrap()
            .multi_languages,
        vec![2, -2]
    );
    assert!(lookup
        .blocked_status(IndexerId::from(nz.id))
        .await
        .unwrap()
        .is_none());
    ProviderStatusService::indexers(&ctx)
        .record_failure(nz.id, None)
        .await
        .unwrap();
    assert!(lookup
        .blocked_status(IndexerId::from(nz.id))
        .await
        .unwrap()
        .is_some());

    // Blocked indexers are filtered from RSS.
    let rss: Vec<i32> = svc
        .rss_enabled(true)
        .await
        .unwrap()
        .iter()
        .map(|l| l.definition.id)
        .collect();
    assert_eq!(rss, vec![tz.id]);

    // The RSS position round-trips through IndexerStatus.
    let release = sonarr_indexers::ReleaseInfo {
        title: "Show.S01E01.720p".into(),
        guid: "g1".into(),
        ..Default::default()
    };
    let status = ProviderStatusService::indexers(&ctx);
    status
        .update_rss_sync_status(tz.id, Some(&release))
        .await
        .unwrap();
    let back = status
        .last_rss_sync_release_info(tz.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(back.title, "Show.S01E01.720p");
    assert_eq!(back.guid, "g1");

    // Deleting removes the status row.
    svc.delete(nz.id).await.unwrap();
    assert!(status
        .repository()
        .find_by_provider_id(nz.id)
        .await
        .unwrap()
        .is_none());
}

#[tokio::test]
async fn startup_seeds_metadata_once_and_schema_has_presets() {
    let ctx = ctx().await;
    on_startup(&ctx).await.unwrap();
    on_startup(&ctx).await.unwrap();
    let all = MetadataService::new(&ctx).all().await.unwrap();
    // Upstream v4's five consumers, created in its container order.
    let seeded: Vec<&str> = all.iter().map(|m| m.implementation.as_str()).collect();
    assert_eq!(
        seeded,
        [
            "XbmcMetadata",
            "WdtvMetadata",
            "RoksboxMetadata",
            "PlexMetadata",
            "KometaMetadata"
        ]
    );
    let kodi = all
        .iter()
        .find(|m| m.implementation == "XbmcMetadata")
        .unwrap();
    assert_eq!(kodi.name, "Kodi (XBMC) / Emby");
    assert!(!kodi.extra.enable);
    assert_eq!(kodi.settings["seriesMetadata"], json!(true));

    let templates = IndexerService::new(&ctx).default_definitions();
    assert_eq!(templates.len(), sonarr_indexers::implementations().len());
    let (_, newznab, presets) = templates
        .iter()
        .find(|(i, _, _)| i.implementation == "Newznab")
        .unwrap();
    assert_eq!(newznab.name, "");
    assert!(!presets.is_empty());
}
