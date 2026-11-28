//! The notification dispatcher (upstream `NotificationService`): message
//! texts, connection selection (flags, tags, upgrades, health warnings),
//! status recording and failure isolation with a recording double, and a
//! real webhook against a mock server.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use chrono::{TimeZone, Utc};
use serde_json::{json, Value};
use sonarr_core::app::AppContext;
use sonarr_core::ids::{EpisodeFileId, EpisodeId, SeriesId, TagId};
use sonarr_core::models::{
    DeletedEpisodeFile, Episode, EpisodeFile, GrabbedReleaseInfo, LocalEpisode, Quality,
    QualityModel, ReleaseInfo, RemoteEpisode, Revision, Series, SeriesType,
};
use sonarr_core::services::maintenance::health::{failed, HealthCheckResult};
use sonarr_core::services::maintenance::notifications::*;
use sonarr_core::services::providers::{
    LiveNotification, NotificationDefinition, NotificationExtra, NotificationService,
    ProviderDefinition, ProviderStatusService,
};
use sonarr_core::tv::episode_service::DeleteMediaFileReason;
use sonarr_db::repositories::profiles::{TagRepository, TagRow};
use sonarr_db::{Database, DbKind};
use sonarr_notify::{
    DownloadMessage, EpisodeDeleteMessage, GrabMessage, HealthCheck, ImportCompleteMessage,
    ManualInteractionRequiredMessage, Notification, NotificationEvent, NotifyError,
    SeriesDeleteMessage,
};

async fn context() -> (AppContext, tempfile::TempDir) {
    let db = Database::open_in_memory(DbKind::Main).await.unwrap();
    let dir = tempfile::tempdir().unwrap();
    let ctx = AppContext::new(db, None, dir.path(), reqwest::Client::new());
    (ctx, dir)
}

// ---- the recording double -------------------------------------------------------

#[derive(Default)]
struct Recorder {
    calls: Mutex<Vec<(String, Value)>>,
    fail: bool,
}

impl Recorder {
    fn record<T: serde::Serialize>(&self, event: &str, message: &T) -> Result<(), NotifyError> {
        self.calls
            .lock()
            .unwrap()
            .push((event.to_string(), serde_json::to_value(message).unwrap()));
        if self.fail {
            Err(NotifyError::Validation(Vec::new()))
        } else {
            Ok(())
        }
    }

    fn calls(&self) -> Vec<(String, Value)> {
        self.calls.lock().unwrap().clone()
    }
}

#[async_trait]
impl Notification for Recorder {
    fn name(&self) -> &str {
        "Recorder"
    }
    fn link(&self) -> &str {
        ""
    }
    async fn test(&self) -> Result<(), NotifyError> {
        Ok(())
    }
    async fn process_queue(&self) -> Result<(), NotifyError> {
        self.calls
            .lock()
            .unwrap()
            .push(("process_queue".into(), Value::Null));
        Ok(())
    }
    async fn on_grab(&self, m: &GrabMessage) -> Result<(), NotifyError> {
        self.record("grab", m)
    }
    async fn on_download(&self, m: &DownloadMessage) -> Result<(), NotifyError> {
        self.record("download", m)
    }
    async fn on_import_complete(&self, m: &ImportCompleteMessage) -> Result<(), NotifyError> {
        self.record("import_complete", m)
    }
    async fn on_series_delete(&self, m: &SeriesDeleteMessage) -> Result<(), NotifyError> {
        self.record("series_delete", m)
    }
    async fn on_episode_file_delete(&self, m: &EpisodeDeleteMessage) -> Result<(), NotifyError> {
        self.record("episode_file_delete", m)
    }
    async fn on_health_issue(&self, c: &HealthCheck) -> Result<(), NotifyError> {
        self.record("health_issue", c)
    }
    async fn on_health_restored(&self, c: &HealthCheck) -> Result<(), NotifyError> {
        self.record("health_restored", c)
    }
    async fn on_manual_interaction_required(
        &self,
        m: &ManualInteractionRequiredMessage,
    ) -> Result<(), NotifyError> {
        self.record("manual", m)
    }
}

struct Fixed(Vec<LiveNotification>);

#[async_trait]
impl NotificationSource for Fixed {
    async fn enabled(&self, _: &AppContext, event: NotificationEvent) -> Vec<LiveNotification> {
        self.0
            .iter()
            .filter(|l| l.definition.extra.is_enabled_for(event))
            .cloned()
            .collect()
    }
    async fn available(&self, _: &AppContext) -> Vec<LiveNotification> {
        self.0.clone()
    }
}

fn live(
    id: i32,
    tags: &[i32],
    extra: NotificationExtra,
    recorder: Arc<Recorder>,
) -> LiveNotification {
    LiveNotification {
        definition: ProviderDefinition {
            id,
            name: format!("Connection{id}"),
            implementation: "Webhook".into(),
            config_contract: "WebhookSettings".into(),
            tags: tags.iter().copied().collect(),
            extra,
            ..Default::default()
        },
        notification: recorder,
    }
}

fn all_events() -> NotificationExtra {
    NotificationExtra {
        on_grab: true,
        on_download: true,
        on_upgrade: true,
        on_import_complete: true,
        on_rename: true,
        on_series_add: true,
        on_series_delete: true,
        on_episode_file_delete: true,
        on_episode_file_delete_for_upgrade: true,
        on_health_issue: true,
        include_health_warnings: true,
        on_health_restored: true,
        on_application_update: true,
        on_manual_interaction_required: true,
    }
}

// ---- domain fixtures ---------------------------------------------------------------

fn series(series_type: SeriesType, tags: &[i32]) -> Series {
    Series {
        id: SeriesId::new(7),
        tvdb_id: 12345,
        title: "Series Title".into(),
        title_slug: "series-title".into(),
        path: "/tv/Series Title".into(),
        year: 2020,
        series_type,
        tags: tags.iter().map(|t| TagId::new(*t)).collect(),
        ..Default::default()
    }
}

fn episode(id: i32, number: i32, title: &str) -> Episode {
    Episode {
        id: EpisodeId::new(id),
        series_id: SeriesId::new(7),
        season_number: 1,
        episode_number: number,
        title: title.into(),
        air_date: Some("2024-01-31".into()),
        episode_file_id: EpisodeFileId::new(70),
        ..Default::default()
    }
}

fn quality(q: Quality, version: i32) -> QualityModel {
    QualityModel::new(q, Revision::new(version, 0, false))
}

fn remote(series: Series, episodes: Vec<Episode>, q: QualityModel) -> RemoteEpisode {
    let mut r = RemoteEpisode {
        release: ReleaseInfo {
            title: "Series.Title.S01E02.720p.HDTV-GRP".into(),
            indexer: "Indexer".into(),
            size: 1_000_000,
            publish_date: Utc.with_ymd_and_hms(2024, 1, 31, 12, 0, 0).unwrap(),
            ..Default::default()
        },
        series: Some(series),
        episodes,
        ..Default::default()
    };
    r.parsed_episode_info.quality = q;
    r.parsed_episode_info.release_group = Some("GRP".into());
    r
}

fn file(q: QualityModel) -> EpisodeFile {
    EpisodeFile {
        id: EpisodeFileId::new(70),
        series_id: SeriesId::new(7),
        season_number: 1,
        relative_path: "Season 01/Series Title - S01E02.mkv".into(),
        size: 900_000,
        date_added: Utc.with_ymd_and_hms(2024, 2, 1, 8, 0, 0).unwrap(),
        quality: q,
        release_group: Some("GRP".into()),
        ..Default::default()
    }
}

// ---- message texts -----------------------------------------------------------------

#[test]
fn message_texts_match_upstream() {
    let s = series(SeriesType::Standard, &[]);
    let hdtv = quality(Quality::HDTV_720P, 1);
    assert_eq!(
        episode_message(&s, &[episode(1, 2, "Episode Title")], &hdtv),
        "Series Title - 1x02 - Episode Title [HDTV-720p]"
    );
    assert_eq!(
        episode_message(&s, &[episode(1, 1, "One"), episode(2, 2, "Two")], &hdtv),
        "Series Title - 1x01x02 - One + Two [HDTV-720p]"
    );
    assert_eq!(
        episode_message(
            &s,
            &[episode(1, 2, "Episode Title")],
            &quality(Quality::HDTV_720P, 2)
        ),
        "Series Title - 1x02 - Episode Title [HDTV-720p Proper]"
    );
    let anime = series(SeriesType::Anime, &[]);
    assert_eq!(
        quality_string(&anime, &quality(Quality::WEBDL_1080P, 2)),
        "WEBDL-1080p v2"
    );
    let daily = series(SeriesType::Daily, &[]);
    assert_eq!(
        episode_message(&daily, &[episode(1, 2, "Episode Title")], &hdtv),
        "Series Title - 2024-01-31 - Episode Title [HDTV-720p]"
    );
    assert_eq!(
        full_season_message(&s, 3, &hdtv),
        "Series Title - Season 3 [HDTV-720p]"
    );
    assert_eq!(
        series_delete_texts("Series Title", true),
        (
            "Series Title - Series removed and all files were deleted".to_string(),
            "Series removed and all files were deleted".to_string()
        )
    );
    assert_eq!(
        series_delete_texts("Series Title", false).1,
        "Series removed, files were not deleted"
    );
}

// ---- selection and status -----------------------------------------------------------

#[tokio::test]
async fn grab_goes_to_enabled_connections_with_matching_tags() {
    let (ctx, _d) = context().await;
    TagRepository::new(ctx.main_db().pool())
        .insert(TagRow::new("hd"))
        .await
        .unwrap();
    let untagged = Arc::new(Recorder::default());
    let tagged = Arc::new(Recorder::default());
    let other_tag = Arc::new(Recorder::default());
    let no_grab = Arc::new(Recorder::default());
    let dispatcher = NotificationDispatcher::new(&ctx).with_source(Arc::new(Fixed(vec![
        live(1, &[], all_events(), untagged.clone()),
        live(2, &[1], all_events(), tagged.clone()),
        live(3, &[99], all_events(), other_tag.clone()),
        live(
            4,
            &[],
            NotificationExtra {
                on_grab: false,
                ..all_events()
            },
            no_grab.clone(),
        ),
    ])));
    let s = series(SeriesType::Standard, &[1]);
    dispatcher
        .on_grab(&GrabInput {
            remote_episode: remote(
                s,
                vec![episode(1, 2, "Episode Title")],
                quality(Quality::HDTV_720P, 1),
            ),
            download_client: Some(DownloadClientRef {
                name: "SAB".into(),
                type_name: "SABnzbd".into(),
            }),
            download_id: Some("SABnzbd_nzo_1".into()),
        })
        .await;
    assert_eq!(untagged.calls().len(), 1);
    assert_eq!(tagged.calls().len(), 1);
    assert!(other_tag.calls().is_empty());
    assert!(no_grab.calls().is_empty());
    let (event, m) = &untagged.calls()[0];
    assert_eq!(event, "grab");
    assert_eq!(
        m["message"],
        "Series Title - 1x02 - Episode Title [HDTV-720p]"
    );
    assert_eq!(m["series"]["tags"], json!(["hd"]));
    assert_eq!(m["series"]["rootFolderPath"], "/tv");
    assert_eq!(m["release"]["releaseGroup"], "GRP");
    assert_eq!(m["downloadClient"]["typeName"], "SABnzbd");
    assert_eq!(m["downloadId"], "SABnzbd_nzo_1");
}

#[tokio::test]
async fn failures_are_recorded_and_do_not_stop_the_others() {
    let (ctx, _d) = context().await;
    let failing = Arc::new(Recorder {
        fail: true,
        ..Default::default()
    });
    let working = Arc::new(Recorder::default());
    let dispatcher = NotificationDispatcher::new(&ctx).with_source(Arc::new(Fixed(vec![
        live(11, &[], all_events(), failing.clone()),
        live(12, &[], all_events(), working.clone()),
    ])));
    let s = series(SeriesType::Standard, &[]);
    dispatcher
        .on_grab(&GrabInput {
            remote_episode: remote(s, vec![episode(1, 2, "T")], quality(Quality::HDTV_720P, 1)),
            ..Default::default()
        })
        .await;
    assert_eq!(failing.calls().len(), 1);
    assert_eq!(working.calls().len(), 1);
    let status = ProviderStatusService::notifications(&ctx);
    assert_eq!(status.status(11).await.unwrap().escalation_level, 1);
    assert_eq!(status.status(12).await.unwrap().escalation_level, 0);
}

#[tokio::test]
async fn upgrades_need_on_upgrade_and_new_downloads_only() {
    let (ctx, _d) = context().await;
    let with_upgrade = Arc::new(Recorder::default());
    let without_upgrade = Arc::new(Recorder::default());
    let dispatcher = NotificationDispatcher::new(&ctx).with_source(Arc::new(Fixed(vec![
        live(1, &[], all_events(), with_upgrade.clone()),
        live(
            2,
            &[],
            NotificationExtra {
                on_upgrade: false,
                ..all_events()
            },
            without_upgrade.clone(),
        ),
    ])));
    let s = series(SeriesType::Standard, &[]);
    let eps = vec![episode(1, 2, "Episode Title")];
    let q = quality(Quality::WEBDL_1080P, 1);
    let mut input = DownloadInput {
        episode_info: LocalEpisode {
            path: "/downloads/Series.Title.S01E02.mkv".into(),
            series: Some(s.clone()),
            episodes: eps.clone(),
            quality: q,
            ..Default::default()
        },
        imported_file: file(q),
        old_files: Vec::new(),
        new_download: true,
        download_client: None,
        download_id: None,
    };
    dispatcher.on_download(&input).await;
    assert_eq!(with_upgrade.calls().len(), 1);
    assert_eq!(without_upgrade.calls().len(), 1);
    let m = &with_upgrade.calls()[0].1;
    assert_eq!(
        m["episodeFile"]["path"],
        "/tv/Series Title/Season 01/Series Title - S01E02.mkv"
    );
    assert_eq!(m["episodeFile"]["episodeIds"], json!([1]));
    assert_eq!(m["sourcePath"], "/downloads/Series.Title.S01E02.mkv");

    input.old_files = vec![DeletedEpisodeFile {
        episode_file: file(quality(Quality::HDTV_720P, 1)),
        recycle_bin_path: Some("/recycle/old.mkv".into()),
    }];
    dispatcher.on_download(&input).await;
    assert_eq!(with_upgrade.calls().len(), 2);
    assert_eq!(without_upgrade.calls().len(), 1);
    assert_eq!(
        with_upgrade.calls()[1].1["oldFiles"][0]["recycleBinPath"],
        "/recycle/old.mkv"
    );

    input.new_download = false;
    dispatcher.on_download(&input).await;
    assert_eq!(with_upgrade.calls().len(), 2);
}

#[tokio::test]
async fn deletes_health_and_manual_interaction_rules() {
    let (ctx, _d) = context().await;
    let all = Arc::new(Recorder::default());
    let strict = Arc::new(Recorder::default());
    let tagged = Arc::new(Recorder::default());
    let dispatcher = NotificationDispatcher::new(&ctx).with_source(Arc::new(Fixed(vec![
        live(1, &[], all_events(), all.clone()),
        live(
            2,
            &[],
            NotificationExtra {
                include_health_warnings: false,
                on_episode_file_delete_for_upgrade: false,
                ..all_events()
            },
            strict.clone(),
        ),
        live(3, &[5], all_events(), tagged.clone()),
    ])));
    let s = series(SeriesType::Standard, &[]);

    // Episode file deleted for an upgrade: only with the upgrade flag.
    let input = EpisodeFileDeleteInput {
        series: s.clone(),
        episodes: vec![episode(1, 2, "Episode Title")],
        episode_file: file(quality(Quality::HDTV_720P, 1)),
        reason: DeleteMediaFileReason::Upgrade,
    };
    dispatcher.on_episode_file_delete(&input).await;
    assert_eq!(all.calls().len(), 1);
    assert!(strict.calls().is_empty());
    assert_eq!(all.calls()[0].1["reason"], "upgrade");
    assert_eq!(
        all.calls()[0].1["message"],
        "Series Title - 1x02 - Episode Title [HDTV-720p]"
    );
    // Without episodes nothing is sent.
    dispatcher
        .on_episode_file_delete(&EpisodeFileDeleteInput {
            episodes: Vec::new(),
            reason: DeleteMediaFileReason::Manual,
            ..input.clone()
        })
        .await;
    assert_eq!(all.calls().len(), 1);

    // Health: warnings only with IncludeHealthWarnings; errors always.
    let warning = failed(
        "IndexerRssCheck",
        HealthCheckResult::Warning,
        "w".into(),
        None,
    );
    let error = failed(
        "IndexerRssCheck",
        HealthCheckResult::Error,
        "e".into(),
        None,
    );
    dispatcher.on_health_issue(&warning).await;
    assert_eq!(all.calls().len(), 2);
    assert!(strict.calls().is_empty());
    dispatcher.on_health_issue(&error).await;
    dispatcher.on_health_restored(&error).await;
    assert_eq!(strict.calls().len(), 2);
    // Health goes to tagged connections too.
    assert_eq!(tagged.calls().len(), 3);

    // Manual interaction without a series: only untagged connections.
    let before = tagged.calls().len();
    dispatcher
        .on_manual_interaction_required(&ManualInteractionInput {
            remote_episode: None,
            download: TrackedDownloadInput {
                title: "Some.Release.Title".into(),
                status: "warning".into(),
                ..Default::default()
            },
            release: Some(GrabbedReleaseInfo {
                title: "Some.Release.Title".into(),
                indexer: "Indexer".into(),
                size: 10,
                ..Default::default()
            }),
        })
        .await;
    assert_eq!(tagged.calls().len(), before);
    let last = all.calls().last().unwrap().clone();
    assert_eq!(last.0, "manual");
    assert_eq!(last.1["message"], "Some.Release.Title");

    // Series delete: one message per series.
    dispatcher
        .on_series_delete(&SeriesDeleteInput {
            series: vec![
                s.clone(),
                Series {
                    title: "Other".into(),
                    ..s.clone()
                },
            ],
            delete_files: false,
        })
        .await;
    let deletes: Vec<_> = all
        .calls()
        .into_iter()
        .filter(|c| c.0 == "series_delete")
        .collect();
    assert_eq!(deletes.len(), 2);
    assert_eq!(
        deletes[1].1["message"],
        "Other - Series removed, files were not deleted"
    );

    // ProcessQueue reaches every available connection.
    dispatcher.process_queue().await;
    assert_eq!(all.calls().last().unwrap().0, "process_queue");
    assert_eq!(tagged.calls().last().unwrap().0, "process_queue");
}

#[tokio::test]
async fn import_complete_message() {
    let (ctx, _d) = context().await;
    let rec = Arc::new(Recorder::default());
    let dispatcher = NotificationDispatcher::new(&ctx).with_source(Arc::new(Fixed(vec![live(
        1,
        &[],
        all_events(),
        rec.clone(),
    )])));
    let s = series(SeriesType::Standard, &[]);
    let mut parsed = sonarr_parser::ParsedEpisodeInfo {
        full_season: true,
        release_group: Some("GRP".into()),
        ..Default::default()
    };
    parsed.quality = quality(Quality::WEBDL_1080P, 1);
    let mut second = file(parsed.quality);
    second.id = EpisodeFileId::new(71);
    second.relative_path = "Season 01/Series Title - S01E03.mkv".into();
    dispatcher
        .on_import_complete(&ImportCompleteInput {
            series: s,
            episodes: vec![episode(1, 2, "A"), episode(2, 3, "B")],
            episode_files: vec![file(parsed.quality), second],
            parsed_episode_info: parsed,
            source_path: Some("/downloads/Series.Title.S01".into()),
            ..Default::default()
        })
        .await;
    let m = &rec.calls()[0].1;
    assert_eq!(m["message"], "Series Title - Season 1 [WEBDL-1080p]");
    assert_eq!(m["destinationPath"], "/tv/Series Title/Season 01");
    assert_eq!(m["releaseGroup"], "GRP");
    assert_eq!(m["episodeFiles"].as_array().unwrap().len(), 2);
}

// ---- a real webhook --------------------------------------------------------------------

async fn webhook(ctx: &AppContext, url: &str) {
    let d: NotificationDefinition = ProviderDefinition {
        name: "Hook".into(),
        implementation: "Webhook".into(),
        config_contract: "WebhookSettings".into(),
        settings: json!({"url": url, "method": 1}),
        tags: BTreeSet::new(),
        extra: all_events(),
        ..Default::default()
    };
    NotificationService::new(ctx).create(d).await.unwrap();
}

async fn received(server: &wiremock::MockServer) -> Value {
    let requests = server.received_requests().await.unwrap();
    assert_eq!(requests.len(), 1, "one webhook call");
    serde_json::from_slice(&requests[0].body).unwrap()
}

#[tokio::test]
async fn webhook_grab_payload() {
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/hook"))
        .respond_with(ResponseTemplate::new(200))
        .mount(&server)
        .await;
    let (ctx, _d) = context().await;
    webhook(&ctx, &format!("{}/hook", server.uri())).await;
    let s = series(SeriesType::Standard, &[]);
    NotificationDispatcher::new(&ctx)
        .on_grab(&GrabInput {
            remote_episode: remote(
                s,
                vec![episode(1, 2, "Episode Title")],
                quality(Quality::HDTV_720P, 1),
            ),
            download_client: Some(DownloadClientRef {
                name: "SAB".into(),
                type_name: "SABnzbd".into(),
            }),
            download_id: Some("SABnzbd_nzo_1".into()),
        })
        .await;
    insta::assert_json_snapshot!("webhook_grab", received(&server).await);
}

#[tokio::test]
async fn webhook_import_payload() {
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/hook"))
        .respond_with(ResponseTemplate::new(200))
        .mount(&server)
        .await;
    let (ctx, _d) = context().await;
    webhook(&ctx, &format!("{}/hook", server.uri())).await;
    let s = series(SeriesType::Standard, &[]);
    let q = quality(Quality::WEBDL_1080P, 1);
    NotificationDispatcher::new(&ctx)
        .on_download(&DownloadInput {
            episode_info: LocalEpisode {
                path: "/downloads/Series.Title.S01E02.mkv".into(),
                series: Some(s),
                episodes: vec![episode(1, 2, "Episode Title")],
                quality: q,
                release: Some(GrabbedReleaseInfo {
                    title: "Series.Title.S01E02.1080p.WEB-DL-GRP".into(),
                    indexer: "Indexer".into(),
                    size: 1_000_000,
                    ..Default::default()
                }),
                ..Default::default()
            },
            imported_file: file(q),
            old_files: Vec::new(),
            new_download: true,
            download_client: Some(DownloadClientRef {
                name: "SAB".into(),
                type_name: "SABnzbd".into(),
            }),
            download_id: Some("SABnzbd_nzo_1".into()),
        })
        .await;
    insta::assert_json_snapshot!("webhook_import", received(&server).await);
}

#[tokio::test]
async fn webhook_failure_is_recorded() {
    use wiremock::matchers::method;
    use wiremock::{Mock, MockServer, ResponseTemplate};
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&server)
        .await;
    let (ctx, _d) = context().await;
    webhook(&ctx, &format!("{}/hook", server.uri())).await;
    let s = series(SeriesType::Standard, &[]);
    NotificationDispatcher::new(&ctx).on_series_add(&s).await;
    let id = NotificationService::new(&ctx).all().await.unwrap()[0].id;
    let status = ProviderStatusService::notifications(&ctx)
        .status(id)
        .await
        .unwrap();
    assert_eq!(status.escalation_level, 1);
}

/// Real upstream's webhook carries each image's local `/MediaCover/...`
/// URL (with the URL base) beside the remote one; found by diffing our
/// webhook against Sonarr 4.0.20's for the same import.
#[tokio::test]
async fn webhook_series_images_carry_local_urls() {
    use sonarr_core::models::{MediaCover, MediaCoverType};
    use sonarr_core::services::maintenance::host::{set_identity, HostIdentity};
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/hook"))
        .respond_with(ResponseTemplate::new(200))
        .mount(&server)
        .await;
    let (ctx, _d) = context().await;
    set_identity(
        &ctx,
        HostIdentity {
            url_base: "/sonarr".into(),
            ..Default::default()
        },
    );
    webhook(&ctx, &format!("{}/hook", server.uri())).await;
    let mut s = series(SeriesType::Standard, &[]);
    s.images = vec![MediaCover {
        cover_type: MediaCoverType::Poster,
        url: None,
        remote_url: Some("https://artworks.thetvdb.com/poster.jpg".into()),
    }];
    NotificationDispatcher::new(&ctx)
        .on_grab(&GrabInput {
            remote_episode: remote(
                s,
                vec![episode(1, 2, "Episode Title")],
                quality(Quality::HDTV_720P, 1),
            ),
            download_client: None,
            download_id: None,
        })
        .await;
    let body = received(&server).await;
    assert_eq!(
        body["series"]["images"],
        json!([{
            "coverType": "poster",
            "url": "/sonarr/MediaCover/7/poster.jpg",
            "remoteUrl": "https://artworks.thetvdb.com/poster.jpg"
        }])
    );
}
