//! Port of upstream `TransmissionTests/TransmissionFixture.cs`, run against
//! a fake Transmission RPC endpoint.

mod transmission_support;

use std::time::Duration;

use serde_json::json;
use sonarr_download::{
    DownloadClient, DownloadClientError, DownloadClientItem, DownloadItemStatus, DownloadProtocol,
    TorrentSeedConfiguration,
};
use transmission_support::*;

const K: Kind = Kind::Transmission;

pub fn verify(item: &DownloadClientItem, status: DownloadItemStatus) {
    assert_eq!(item.client_info.protocol, DownloadProtocol::Torrent);
    assert!(!item.download_id.is_empty());
    assert!(!item.title.is_empty());
    assert_eq!(item.status, status);
    match status {
        DownloadItemStatus::Queued | DownloadItemStatus::Downloading => {
            assert_ne!(item.remaining_size, 0)
        }
        DownloadItemStatus::Completed => {
            assert_eq!(item.remaining_size, 0);
            assert_eq!(item.remaining_time, Some(Duration::ZERO));
        }
        _ => {}
    }
}

#[tokio::test]
async fn queued_item_should_have_required_properties() {
    let f = Fixture::new(K).await;
    f.given_torrents(vec![queued()]);
    verify(&f.single_item().await, DownloadItemStatus::Queued);
}

#[tokio::test]
async fn downloading_item_should_have_required_properties() {
    let f = Fixture::new(K).await;
    f.given_torrents(vec![downloading()]);
    let item = f.single_item().await;
    verify(&item, DownloadItemStatus::Downloading);
    assert_eq!(item.client_info.type_name, "Transmission");
    assert_eq!(item.download_id, "HASH");
    assert_eq!(
        item.output_path.as_deref(),
        Some(format!("somepath/{TITLE}").as_str())
    );
}

#[tokio::test]
async fn failed_item_should_have_required_properties() {
    let f = Fixture::new(K).await;
    f.given_torrents(vec![failed()]);
    let item = f.single_item().await;
    verify(&item, DownloadItemStatus::Warning);
    assert_eq!(
        item.message.as_deref(),
        Some("Transmission is reporting an error: Error")
    );
}

#[tokio::test]
async fn completed_download_should_have_required_properties() {
    let f = Fixture::new(K).await;
    f.prepare_completed(CompletedOpts::default());
    let item = f.single_item().await;
    verify(&item, DownloadItemStatus::Completed);
    assert!(!item.can_be_removed);
    assert!(!item.can_move_files);
    assert_eq!(item.seed_ratio, Some(0.9));
}

#[tokio::test]
async fn magnet_download_should_be_returned_as_queued() {
    let f = Fixture::new(K).await;
    f.given_torrents(vec![magnet()]);
    assert_eq!(f.single_item().await.status, DownloadItemStatus::Queued);
}

#[tokio::test]
async fn download_should_return_unique_id() {
    let f = Fixture::new(K).await;
    f.given_successful_download();
    let id = f
        .subject()
        .download(&f.release())
        .await
        .unwrap()
        .expect("download id");
    assert_eq!(id, TORRENT_HASH);
    let add = &f.rpcs("torrent-add")[0];
    assert!(add.arguments["metainfo"]
        .as_str()
        .is_some_and(|m| !m.is_empty()));
    assert_eq!(add.arguments["paused"], json!(false));
    assert!(add
        .authorization
        .as_deref()
        .is_some_and(|a| a.starts_with("Basic ")));
}

#[tokio::test]
async fn download_with_tv_directory_should_force_directory() {
    let mut f = Fixture::new(K).await;
    f.given_tv_directory();
    f.given_successful_download();
    f.subject()
        .download(&f.release())
        .await
        .unwrap()
        .expect("download id");
    assert_eq!(
        f.added_download_dir().as_deref(),
        Some("C:/Downloads/Finished/sonarr")
    );
}

#[tokio::test]
async fn download_with_category_on_v3_should_force_directory() {
    let mut f = Fixture::new(K).await;
    f.given_client_version("3.0.6");
    f.given_tv_category();
    f.given_successful_download();
    f.subject()
        .download(&f.release())
        .await
        .unwrap()
        .expect("download id");
    assert_eq!(
        f.added_download_dir().as_deref(),
        Some("C:/Downloads/Finished/transmission/sonarr")
    );
}

#[tokio::test]
async fn should_not_allow_category_and_directory_on_v3() {
    let mut f = Fixture::new(K).await;
    f.given_client_version("3.0.6");
    f.given_tv_category();
    f.given_tv_directory();
    assert!(!f.is_valid().await);
    assert!(f.subject().test().await.is_err());
}

#[tokio::test]
async fn should_allow_category_and_directory_on_v4() {
    let mut f = Fixture::new(K).await;
    f.given_tv_category();
    f.given_tv_directory();
    assert!(f.is_valid().await, "{:?}", f.validate().await);
    f.subject().test().await.unwrap();
}

#[tokio::test]
async fn download_with_category_on_v4_should_not_force_directory() {
    let mut f = Fixture::new(K).await;
    f.given_tv_category();
    f.given_successful_download();
    f.subject()
        .download(&f.release())
        .await
        .unwrap()
        .expect("download id");
    assert_eq!(f.added_download_dir(), None);
    assert_eq!(
        f.rpcs("torrent-add")[0].arguments["labels"],
        json!(["sonarr"])
    );
}

#[tokio::test]
async fn download_with_directory_and_category_on_v4_should_use_directory() {
    let mut f = Fixture::new(K).await;
    f.given_tv_directory();
    f.given_tv_category();
    f.given_successful_download();
    f.subject()
        .download(&f.release())
        .await
        .unwrap()
        .expect("download id");
    assert_eq!(
        f.added_download_dir().as_deref(),
        Some("C:/Downloads/Finished/sonarr")
    );
}

#[tokio::test]
async fn download_with_category_on_v3_should_not_have_double_slashes() {
    let mut f = Fixture::new(K).await;
    f.given_client_version("3.0.6");
    f.given_tv_category();
    f.given_successful_download();
    f.state().config.insert(
        "download-dir".into(),
        json!("C:/Downloads/Finished/transmission/"),
    );
    f.subject()
        .download(&f.release())
        .await
        .unwrap()
        .expect("download id");
    assert_eq!(
        f.added_download_dir().as_deref(),
        Some("C:/Downloads/Finished/transmission/sonarr")
    );
}

#[tokio::test]
async fn download_without_tv_directory_and_category_should_use_default() {
    let f = Fixture::new(K).await;
    f.given_successful_download();
    f.subject()
        .download(&f.release())
        .await
        .unwrap()
        .expect("download id");
    assert_eq!(f.added_download_dir(), None);
}

#[tokio::test]
async fn download_should_get_hash_from_magnet_url() {
    let f = Fixture::new(K).await;
    f.given_successful_download();
    let mut release = f.release();
    release.download_url = Some(MAGNET.to_string());
    let id = f
        .subject()
        .download(&release)
        .await
        .unwrap()
        .expect("download id");
    assert_eq!(id, MAGNET_HASH);
    assert_eq!(
        f.rpcs("torrent-add")[0].arguments["filename"],
        json!(MAGNET)
    );
}

#[tokio::test]
async fn download_should_set_seed_limits_and_priority() {
    let mut f = Fixture::new(K).await;
    f.settings.older_tv_priority = 1;
    f.given_successful_download();
    let mut release = f.release();
    release.download_url = Some(MAGNET.to_string());
    release.seed_configuration = Some(TorrentSeedConfiguration {
        ratio: Some(1.5),
        seed_time: Some(Duration::from_secs(90 * 60)),
    });
    f.subject()
        .download(&release)
        .await
        .unwrap()
        .expect("download id");

    let set = &f.rpcs("torrent-set")[0].arguments;
    assert_eq!(set["ids"], json!([MAGNET_HASH]));
    assert_eq!(set["seedRatioLimit"], json!(1.5));
    assert_eq!(set["seedRatioMode"], json!(1));
    assert_eq!(set["seedIdleLimit"], json!(90));
    assert_eq!(set["seedIdleMode"], json!(1));
    assert_eq!(
        f.rpcs("queue-move-top")[0].arguments["ids"],
        json!([MAGNET_HASH])
    );
}

#[tokio::test]
async fn download_should_not_set_seed_limits_without_configuration() {
    let f = Fixture::new(K).await;
    f.given_successful_download();
    f.subject()
        .download(&f.release())
        .await
        .unwrap()
        .expect("download id");
    assert!(f.rpcs("torrent-set").is_empty());
    assert!(f.rpcs("queue-move-top").is_empty());
}

async fn assert_status(t: serde_json::Value, cases: &[(i64, DownloadItemStatus)]) {
    for (api_status, expected) in cases {
        let f = Fixture::new(K).await;
        let mut t = t.clone();
        t["status"] = json!(api_status);
        f.given_torrents(vec![t]);
        assert_eq!(
            f.single_item().await.status,
            *expected,
            "api status {api_status}"
        );
    }
}

use DownloadItemStatus::{Completed as C, Downloading as D, Queued as Q};

#[tokio::test]
async fn get_items_should_return_queued_item_as_download_item_status() {
    assert_status(
        queued(),
        &[(0, D), (1, D), (2, D), (3, Q), (4, D), (5, D), (6, D)],
    )
    .await;
}

#[tokio::test]
async fn get_items_should_return_downloading_item_as_download_item_status() {
    assert_status(downloading(), &[(3, Q), (4, D), (6, D)]).await;
}

#[tokio::test]
async fn get_items_should_return_completed_item_as_download_item_status() {
    for (api_status, expected) in [(0, C), (1, D), (2, D), (3, C), (5, C), (6, C)] {
        let f = Fixture::new(K).await;
        f.prepare_completed(CompletedOpts::default());
        f.state().torrents[0]["status"] = json!(api_status);
        let item = f.single_item().await;
        assert_eq!(item.status, expected, "api status {api_status}");
        assert!(!item.can_be_removed);
        assert!(!item.can_move_files);
    }
}

#[tokio::test]
async fn should_return_status_with_outputdirs() {
    let f = Fixture::new(K).await;
    let status = f.subject().get_status().await.unwrap();
    assert!(status.is_localhost);
    assert_eq!(
        status.output_root_folders,
        vec![r"C:\Downloads\Finished\transmission".to_string()]
    );
}

#[tokio::test]
async fn should_exclude_items_not_in_category() {
    let mut f = Fixture::new(K).await;
    f.given_tv_category();
    let mut d = downloading();
    d["downloadDir"] = json!("C:/Downloads/Finished/transmission/sonarr");
    f.given_torrents(vec![d, queued()]);
    let items = f.items().await;
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].status, DownloadItemStatus::Downloading);
}

#[tokio::test]
async fn should_match_items_by_label_on_v4() {
    let mut f = Fixture::new(K).await;
    f.given_tv_category();
    let mut labelled = downloading();
    labelled["labels"] = json!(["Sonarr"]);
    let mut other = queued();
    other["labels"] = json!(["radarr"]);
    other["downloadDir"] = json!("C:/Downloads/Finished/transmission/sonarr");
    f.given_torrents(vec![labelled, other]);
    let items = f.items().await;
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].status, DownloadItemStatus::Downloading);
}

#[tokio::test]
async fn should_exclude_items_not_in_tv_directory() {
    let mut f = Fixture::new(K).await;
    f.given_tv_directory();
    let mut d = downloading();
    d["downloadDir"] = json!("C:/Downloads/Finished/sonarr/subdir");
    f.given_torrents(vec![d, queued()]);
    let items = f.items().await;
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].status, DownloadItemStatus::Downloading);
}

#[tokio::test]
async fn should_fix_forward_slashes() {
    let f = Fixture::new(K).await;
    let mut d = downloading();
    d["downloadDir"] = json!("C:/Downloads/Finished/transmission");
    f.given_torrents(vec![d]);
    let items = f.items().await;
    assert_eq!(items.len(), 1);
    assert_eq!(
        items[0].output_path.as_deref(),
        Some(format!(r"C:\Downloads\Finished\transmission\{TITLE}").as_str())
    );
}

#[tokio::test]
async fn should_replace_colons_in_output_path() {
    let f = Fixture::new(K).await;
    let mut d = downloading();
    d["downloadDir"] = json!("/downloads");
    d["name"] = json!("Show: Name");
    f.given_torrents(vec![d]);
    assert_eq!(
        f.single_item().await.output_path.as_deref(),
        Some("/downloads/Show_ Name")
    );
}

#[tokio::test]
async fn should_only_check_version_number() {
    for version in ["2.84 ()", "2.84+ ()", "2.84 (other info)", "2.84 (2.84)"] {
        let f = Fixture::new(K).await;
        f.given_client_version(version);
        assert!(f.is_valid().await, "{version}: {:?}", f.validate().await);
    }
}

#[tokio::test]
async fn should_fail_on_old_version() {
    let f = Fixture::new(K).await;
    f.given_client_version("2.30 (14000)");
    assert!(!f.is_valid().await);
}

#[tokio::test]
async fn should_ignore_negative_eta() {
    for eta in [-1, -2] {
        let f = Fixture::new(K).await;
        f.prepare_completed(CompletedOpts::default());
        f.state().torrents[0]["eta"] = json!(eta);
        assert_eq!(f.single_item().await.remaining_time, None, "eta {eta}");
    }
}

#[tokio::test]
async fn should_support_long_values_for_eta_in_seconds() {
    let f = Fixture::new(K).await;
    let mut d = downloading();
    d["eta"] = json!(2_147_483_648_i64);
    f.given_torrents(vec![d]);
    assert_eq!(
        f.single_item().await.remaining_time,
        Some(Duration::from_secs(2_147_483_648))
    );
}

#[tokio::test]
async fn should_support_long_values_for_eta_in_milliseconds() {
    let f = Fixture::new(K).await;
    let mut d = downloading();
    d["eta"] = json!(2_147_483_648_000_i64);
    f.given_torrents(vec![d]);
    assert_eq!(
        f.single_item().await.remaining_time,
        Some(Duration::from_millis(2_147_483_648_000))
    );
}

async fn assert_removal(
    global: (Option<f64>, Option<i64>),
    o: CompletedOpts,
    removable: bool,
    movable: bool,
) {
    let f = Fixture::new(K).await;
    f.given_global_seed_limits(global.0, global.1);
    f.prepare_completed(o);
    let item = f.single_item().await;
    assert_eq!(item.can_be_removed, removable, "can_be_removed");
    assert_eq!(item.can_move_files, movable, "can_move_files");
}

fn opts(stopped: bool, ratio: f64) -> CompletedOpts {
    CompletedOpts {
        stopped,
        ratio,
        ..Default::default()
    }
}

#[tokio::test]
async fn should_not_be_removable_and_should_not_allow_move_files_if_max_ratio_reached_and_not_stopped(
) {
    assert_removal((Some(1.0), None), opts(false, 1.0), false, false).await;
}

#[tokio::test]
async fn should_not_be_removable_and_should_not_allow_move_files_if_max_ratio_is_not_set() {
    assert_removal((None, None), opts(true, 1.0), false, false).await;
}

#[tokio::test]
async fn should_be_removable_and_should_allow_move_files_if_max_ratio_reached_and_paused() {
    assert_removal((Some(1.0), None), opts(true, 1.0), true, true).await;
}

#[tokio::test]
async fn should_be_removable_and_should_allow_move_files_if_overridden_max_ratio_reached_and_paused(
) {
    let o = CompletedOpts {
        ratio_limit: Some(0.8),
        ..opts(true, 1.0)
    };
    assert_removal((Some(2.0), None), o, true, true).await;
}

#[tokio::test]
async fn should_not_be_removable_if_overridden_max_ratio_not_reached_and_paused() {
    let o = CompletedOpts {
        ratio_limit: Some(0.8),
        ..opts(true, 0.5)
    };
    assert_removal((Some(0.2), None), o, false, false).await;
}

#[tokio::test]
async fn should_not_be_removable_and_should_not_allow_move_files_if_max_idletime_reached_and_not_paused(
) {
    let o = CompletedOpts {
        seeding_time: 30,
        ..opts(false, 2.0)
    };
    assert_removal((None, Some(20)), o, false, false).await;
}

#[tokio::test]
async fn should_be_removable_and_should_allow_move_files_if_max_idletime_reached_and_paused() {
    let o = CompletedOpts {
        seeding_time: 20,
        ..opts(true, 2.0)
    };
    assert_removal((None, Some(20)), o, true, true).await;
}

#[tokio::test]
async fn should_be_removable_and_should_allow_move_files_if_overridden_max_idletime_reached_and_paused(
) {
    let o = CompletedOpts {
        seeding_time: 20,
        idle_limit: Some(10),
        ..opts(true, 2.0)
    };
    assert_removal((None, Some(40)), o, true, true).await;
}

#[tokio::test]
async fn should_be_removable_and_should_not_allow_move_files_if_overridden_max_idletime_reached_and_not_paused(
) {
    let o = CompletedOpts {
        seeding_time: 20,
        idle_limit: Some(10),
        ..opts(false, 2.0)
    };
    assert_removal((None, Some(40)), o, true, false).await;
}

#[tokio::test]
async fn should_not_be_removable_if_overridden_max_idletime_not_reached_and_paused() {
    let o = CompletedOpts {
        seeding_time: 30,
        idle_limit: Some(40),
        ..opts(true, 2.0)
    };
    assert_removal((None, Some(20)), o, false, false).await;
}

#[tokio::test]
async fn should_not_be_removable_if_max_idletime_reached_but_ratio_not_and_not_paused() {
    let o = CompletedOpts {
        seeding_time: 30,
        ..opts(false, 1.0)
    };
    assert_removal((Some(2.0), Some(20)), o, false, false).await;
}

#[tokio::test]
async fn should_be_removable_and_should_allow_move_files_if_max_idletime_configured_and_paused() {
    let o = CompletedOpts {
        seeding_time: 30,
        ..opts(true, 1.0)
    };
    assert_removal((Some(2.0), Some(20)), o, true, true).await;
}

#[tokio::test]
async fn should_reuse_session_id_and_renew_it_on_conflict() {
    let f = Fixture::new(K).await;
    f.given_torrents(vec![downloading()]);
    let subject = f.subject();
    subject.get_items().await.unwrap();
    subject.get_items().await.unwrap();
    assert_eq!(f.state().handshakes, 1, "session id is cached");

    f.state().session_id = "renewed".to_string();
    subject.get_items().await.unwrap();
    // One 409 on the stale id, one on the handshake request.
    assert_eq!(f.state().handshakes, 3);
}

#[tokio::test]
async fn should_report_rpc_failures() {
    let f = Fixture::new(K).await;
    let server = wiremock::MockServer::start().await;
    wiremock::Mock::given(wiremock::matchers::any())
        .respond_with(
            wiremock::ResponseTemplate::new(409).insert_header("X-Transmission-Session-Id", "s"),
        )
        .up_to_n_times(1)
        .mount(&server)
        .await;
    wiremock::Mock::given(wiremock::matchers::any())
        .respond_with(
            wiremock::ResponseTemplate::new(200)
                .set_body_json(json!({ "result": "no such method" })),
        )
        .mount(&server)
        .await;
    let mut settings = f.settings.clone();
    settings.port = server.address().port();
    let subject = sonarr_download::transmission::Transmission::new(settings).unwrap();
    match subject.get_items().await {
        Err(DownloadClientError::Other(msg)) => assert_eq!(msg, "no such method"),
        other => panic!("unexpected {other:?}"),
    }
}

#[tokio::test]
async fn should_fail_authentication_on_unauthorized() {
    let f = Fixture::new(K).await;
    let server = wiremock::MockServer::start().await;
    wiremock::Mock::given(wiremock::matchers::any())
        .respond_with(wiremock::ResponseTemplate::new(401))
        .mount(&server)
        .await;
    let mut settings = f.settings.clone();
    settings.port = server.address().port();
    let subject = sonarr_download::transmission::Transmission::new(settings).unwrap();
    assert!(matches!(
        subject.get_items().await,
        Err(DownloadClientError::Auth(_))
    ));
    let failures = subject.validate().await;
    assert_eq!(failures[0].property_name, "Username");
}

#[tokio::test]
async fn remove_item_should_lowercase_hash() {
    let f = Fixture::new(K).await;
    let item = DownloadClientItem {
        download_id: "ABCDEF".to_string(),
        ..Default::default()
    };
    f.subject().remove_item(&item, true).await.unwrap();
    let rpc = &f.rpcs("torrent-remove")[0];
    assert_eq!(rpc.arguments["ids"], json!(["abcdef"]));
    assert_eq!(rpc.arguments["delete-local-data"], json!(true));
}

#[tokio::test]
async fn mark_item_as_imported_should_swap_labels() {
    let mut f = Fixture::new(K).await;
    f.given_tv_category();
    f.settings.tv_imported_category = Some("sonarr-imported".to_string());
    let mut t = completed(K);
    t["hashString"] = json!("abcdef");
    t["labels"] = json!(["sonarr", "other"]);
    f.given_torrents(vec![t]);
    let item = DownloadClientItem {
        download_id: "ABCDEF".to_string(),
        ..Default::default()
    };
    f.subject().mark_item_as_imported(&item).await.unwrap();
    let set = &f.rpcs("torrent-set")[0].arguments;
    assert_eq!(set["ids"], json!(["abcdef"]));
    assert_eq!(set["labels"], json!(["other", "sonarr-imported"]));
}

#[tokio::test]
async fn mark_item_as_imported_is_not_supported_before_v4() {
    let mut f = Fixture::new(K).await;
    f.given_client_version("3.00 (bb6b5a062e)");
    f.settings.tv_imported_category = Some("done".to_string());
    let item = DownloadClientItem::default();
    assert!(f.subject().mark_item_as_imported(&item).await.is_err());
}

/// Real-client finding (Transmission 4.0 in Docker): a wrong URL base makes
/// Transmission answer `301 -> /transmission/web/`; upstream reports the
/// redirect, not an authentication failure.
#[tokio::test]
async fn wrong_url_base_reports_the_redirect() {
    use wiremock::matchers::path;
    use wiremock::{Mock, MockServer, ResponseTemplate};
    let server = MockServer::start().await;
    Mock::given(path("/bad/rpc"))
        .respond_with(ResponseTemplate::new(301).insert_header("Location", "/transmission/web/"))
        .mount(&server)
        .await;
    Mock::given(path("/transmission/web/"))
        .respond_with(ResponseTemplate::new(200).set_body_string("<html></html>"))
        .mount(&server)
        .await;
    let settings = sonarr_download::transmission::TransmissionSettings {
        host: "127.0.0.1".to_string(),
        port: server.address().port(),
        url_base: Some("/bad/".to_string()),
        ..Default::default()
    };
    let failures = sonarr_download::transmission::Transmission::new(settings)
        .unwrap()
        .validate()
        .await;
    assert_eq!(failures.len(), 1, "{failures:?}");
    assert_ne!(failures[0].message, "Authentication Failure");
    assert!(
        failures[0]
            .message
            .contains("Remote site redirected to /transmission/web/"),
        "{failures:?}"
    );
}
