//! Port of upstream `VuzeTests/VuzeFixture.cs`, run against a fake
//! Transmission RPC endpoint.

mod transmission_support;

use std::time::Duration;

use serde_json::json;
use sonarr_download::{DownloadClientItem, DownloadItemStatus, DownloadProtocol};
use transmission_support::*;

const K: Kind = Kind::Vuze;

fn verify(item: &DownloadClientItem, status: DownloadItemStatus) {
    assert_eq!(item.client_info.protocol, DownloadProtocol::Torrent);
    assert_eq!(item.client_info.type_name, "Vuze");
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
    verify(&f.single_item().await, DownloadItemStatus::Downloading);
}

#[tokio::test]
async fn failed_item_should_have_required_properties() {
    let f = Fixture::new(K).await;
    f.given_torrents(vec![failed()]);
    verify(&f.single_item().await, DownloadItemStatus::Warning);
}

#[tokio::test]
async fn completed_download_should_have_required_properties() {
    let f = Fixture::new(K).await;
    f.prepare_completed(CompletedOpts {
        stopped: true,
        ratio_limit: Some(0.5),
        ..Default::default()
    });
    let item = f.single_item().await;
    verify(&item, DownloadItemStatus::Completed);
    assert!(item.can_be_removed);
    assert!(item.can_move_files);
}

#[tokio::test]
async fn magnet_download_should_not_return_the_item() {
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
async fn download_with_category_should_force_directory() {
    let mut f = Fixture::new(K).await;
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
async fn download_with_category_should_not_have_double_slashes() {
    let mut f = Fixture::new(K).await;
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
    assert_eq!(
        f.subject()
            .download(&release)
            .await
            .unwrap()
            .expect("download id"),
        MAGNET_HASH
    );
}

use DownloadItemStatus::{Completed as C, Downloading as D, Queued as Q};

#[tokio::test]
async fn get_items_should_return_queued_item_as_download_item_status() {
    for (api_status, expected) in [(0, D), (1, D), (2, D), (3, Q), (4, D), (5, D), (6, D)] {
        let f = Fixture::new(K).await;
        let mut t = queued();
        t["status"] = json!(api_status);
        f.given_torrents(vec![t]);
        assert_eq!(
            f.single_item().await.status,
            expected,
            "api status {api_status}"
        );
    }
}

#[tokio::test]
async fn get_items_should_return_downloading_item_as_download_item_status() {
    for (api_status, expected) in [(3, Q), (4, D), (6, D)] {
        let f = Fixture::new(K).await;
        let mut t = downloading();
        t["status"] = json!(api_status);
        f.given_torrents(vec![t]);
        assert_eq!(
            f.single_item().await.status,
            expected,
            "api status {api_status}"
        );
    }
}

#[tokio::test]
async fn get_items_should_return_completed_item_as_download_item_status() {
    for (api_status, expected) in [(0, C), (1, D), (2, D), (3, Q), (5, C), (6, C)] {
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
    d["downloadDir"] = json!(format!("C:/Downloads/Finished/transmission/{TITLE}"));
    f.given_torrents(vec![d]);
    let items = f.items().await;
    assert_eq!(items.len(), 1);
    assert_eq!(
        items[0].output_path.as_deref(),
        Some(format!(r"C:\Downloads\Finished\transmission\{TITLE}").as_str())
    );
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
async fn should_only_check_protocol_version_number() {
    for version in ["14", "15", "20"] {
        let f = Fixture::new(K).await;
        f.given_protocol_version(version);
        assert!(f.is_valid().await, "{version}: {:?}", f.validate().await);
    }
}

#[tokio::test]
async fn should_fail_with_unsupported_protocol_version() {
    for version in ["", "10", "foo"] {
        let f = Fixture::new(K).await;
        f.given_protocol_version(version);
        assert!(!f.is_valid().await, "{version}");
        assert!(f.subject().test().await.is_err());
    }
}

#[tokio::test]
async fn should_not_allow_category_and_directory() {
    let mut f = Fixture::new(K).await;
    f.given_tv_category();
    f.given_tv_directory();
    assert!(!f.is_valid().await);
}

#[tokio::test]
async fn should_have_correct_output_directory_for_multifile_torrents() {
    let f = Fixture::new(K).await;
    let mut d = downloading();
    d["downloadDir"] = json!(format!("C:/Downloads/{TITLE}"));
    f.given_torrents(vec![d]);
    let items = f.items().await;
    assert_eq!(items.len(), 1);
    assert_eq!(
        items[0].output_path.as_deref(),
        Some(format!(r"C:\Downloads\{TITLE}").as_str())
    );
}

#[tokio::test]
async fn should_have_correct_output_directory_for_singlefile_torrents() {
    let f = Fixture::new(K).await;
    let file_name = format!("{TITLE}.mkv");
    let mut d = downloading();
    d["name"] = json!(file_name);
    d["downloadDir"] = json!("C:/Downloads");
    f.given_torrents(vec![d]);
    let items = f.items().await;
    assert_eq!(items.len(), 1);
    assert_eq!(
        items[0].output_path.as_deref(),
        Some(format!(r"C:\Downloads\{file_name}").as_str())
    );
}

#[tokio::test]
async fn remove_item_should_keep_hash_case() {
    let f = Fixture::new(K).await;
    let item = DownloadClientItem {
        download_id: "ABCDEF".to_string(),
        ..Default::default()
    };
    f.subject().remove_item(&item, false).await.unwrap();
    let rpc = &f.rpcs("torrent-remove")[0];
    assert_eq!(rpc.arguments["ids"], json!(["ABCDEF"]));
    assert_eq!(rpc.arguments["delete-local-data"], json!(false));
}

#[tokio::test]
async fn should_not_query_client_version() {
    let f = Fixture::new(K).await;
    f.given_client_version("not a version");
    f.given_torrents(vec![downloading()]);
    // Vuze never uses labels, so the client version is irrelevant.
    f.items().await;
    f.subject().get_status().await.unwrap();
}
