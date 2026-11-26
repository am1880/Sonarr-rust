//! Port of upstream `Blackhole/ScanWatchFolderFixture.cs`,
//! `UsenetBlackholeFixture.cs` and `TorrentBlackholeFixture.cs`.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use sonarr_download::blackhole::{
    ScanWatchFolder, TorrentBlackhole, TorrentBlackholeSettings, UsenetBlackhole,
    UsenetBlackholeSettings,
};
use sonarr_download::{
    DownloadClient, DownloadClientDefinition, DownloadClientItem, DownloadItemStatus,
    DownloadProtocol, RemoteRelease,
};
use wiremock::matchers::path as url_path;
use wiremock::{Mock, MockServer, ResponseTemplate};

const TITLE: &str = "Droned.S01E01.Pilot.1080p.WEB-DL-DRONE";
const MAGNET: &str = "magnet:?xt=urn:btih:755248817d32b00cc853e633ecdc48e4c21bff15&dn=Series.S05E10.PROPER.HDTV.x264-DEFiNE%5Brartv%5D&tr=http%3A%2F%2Ftracker.trackerfix.com%3A80%2Fannounce&tr=udp%3A%2F%2F9.rarbg.me%3A2710&tr=udp%3A%2F%2F9.rarbg.to%3A2710";
const NZB: &str = r#"<?xml version="1.0"?><nzb xmlns="http://www.newzbin.com/DTD/2003/nzb"><file subject="x"/></nzb>"#;
const TORRENT: &[u8] = b"d8:announce3:foo4:infod4:name3:baree";

struct Dirs {
    _root: tempfile::TempDir,
    completed: PathBuf,
    blackhole: PathBuf,
}

fn dirs() -> Dirs {
    let root = tempfile::tempdir().unwrap();
    let completed = root.path().join("completed");
    let blackhole = root.path().join("blackhole");
    std::fs::create_dir_all(&completed).unwrap();
    std::fs::create_dir_all(&blackhole).unwrap();
    Dirs {
        _root: root,
        completed,
        blackhole,
    }
}

fn given_completed_item(completed: &Path) -> PathBuf {
    let target = completed.join(TITLE);
    std::fs::create_dir_all(&target).unwrap();
    let file = target.join("somefile.mkv");
    std::fs::write(&file, vec![0u8; 1000]).unwrap();
    file
}

fn s(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

// ---- ScanWatchFolderFixture ----

async fn verify_single_item(scanner: &ScanWatchFolder, folder: &Path, status: DownloadItemStatus) {
    let items = scanner
        .get_items(&s(folder), Duration::from_millis(50))
        .await
        .unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].status, status);
}

#[tokio::test]
async fn get_items_should_considered_locked_files_queued() {
    let d = dirs();
    let file = given_completed_item(&d.completed);
    let handle = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&file)
        .unwrap();
    handle.lock().unwrap();
    tokio::time::sleep(Duration::from_millis(60)).await;
    let scanner = ScanWatchFolder::new();
    verify_single_item(&scanner, &d.completed, DownloadItemStatus::Downloading).await;
    // Still downloading once the grace period has passed: the file is locked.
    tokio::time::sleep(Duration::from_millis(60)).await;
    verify_single_item(&scanner, &d.completed, DownloadItemStatus::Downloading).await;
    drop(handle);
}

#[tokio::test]
async fn get_items_should_considered_changing_files_queued() {
    let d = dirs();
    let file = given_completed_item(&d.completed);
    let scanner = ScanWatchFolder::new();
    verify_single_item(&scanner, &d.completed, DownloadItemStatus::Downloading).await;

    // If we keep changing the file every 10ms we should stay Downloading.
    for i in 0..10 {
        std::fs::write(&file, vec![0u8; 1001 + i]).unwrap();
        verify_single_item(&scanner, &d.completed, DownloadItemStatus::Downloading).await;
        tokio::time::sleep(Duration::from_millis(10)).await;
    }

    // Until it remains unchanged for >=50ms.
    tokio::time::sleep(Duration::from_millis(60)).await;
    verify_single_item(&scanner, &d.completed, DownloadItemStatus::Completed).await;
}

#[tokio::test]
async fn get_items_should_not_include_special_subfolders() {
    for name in ["@eaDir", ".@__thumb"] {
        let d = dirs();
        let target = d.completed.join(name);
        std::fs::create_dir_all(&target).unwrap();
        std::fs::write(target.join("somefile.mkv"), b"x").unwrap();
        let items = ScanWatchFolder::new()
            .get_items(&s(&d.completed), Duration::from_millis(50))
            .await
            .unwrap();
        assert!(items.is_empty(), "{name}");
    }
}

#[tokio::test]
async fn get_items_should_include_top_level_video_files() {
    let d = dirs();
    std::fs::write(d.completed.join("Show.S01E01.mkv"), vec![0u8; 10]).unwrap();
    std::fs::write(d.completed.join("notes.txt"), b"x").unwrap();
    let items = ScanWatchFolder::new()
        .get_items(&s(&d.completed), Duration::ZERO)
        .await
        .unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].title, "Show.S01E01.mkv");
    assert_eq!(items[0].total_size, 10);
    assert_eq!(items[0].status, DownloadItemStatus::Completed);
    assert!(items[0].download_id.starts_with("Show.S01E01.mkv_"));
}

// ---- shared client fixtures ----

fn usenet(d: &Dirs) -> UsenetBlackhole {
    UsenetBlackhole::with_http_client(
        UsenetBlackholeSettings {
            nzb_folder: s(&d.blackhole),
            watch_folder: s(&d.completed),
        },
        reqwest::Client::new(),
    )
    .with_scanner(Arc::new(ScanWatchFolder::new()))
}

fn torrent(d: &Dirs, settings: impl FnOnce(&mut TorrentBlackholeSettings)) -> TorrentBlackhole {
    let mut s_ = TorrentBlackholeSettings {
        torrent_folder: s(&d.blackhole),
        watch_folder: s(&d.completed),
        ..Default::default()
    };
    settings(&mut s_);
    TorrentBlackhole::new(s_)
        .unwrap()
        .with_scanner(Arc::new(ScanWatchFolder::new()))
}

fn item_for(path: PathBuf) -> DownloadClientItem {
    DownloadClientItem {
        download_id: format!("_{TITLE}_0"),
        output_path: Some(s(&path)),
        title: TITLE.into(),
        ..Default::default()
    }
}

async fn check_completed(client: &dyn DownloadClient, d: &Dirs, can_move: bool) {
    given_completed_item(&d.completed);
    let items = client.get_items().await.unwrap();
    assert_eq!(items.len(), 1);
    let item = &items[0];
    assert_eq!(item.status, DownloadItemStatus::Completed);
    assert_eq!(item.remaining_size, 0);
    assert_eq!(item.remaining_time, Some(Duration::ZERO));
    assert!(item.can_be_removed);
    assert_eq!(item.can_move_files, can_move);
    assert_eq!(item.category.as_deref(), Some("sonarr"));
    assert_eq!(item.total_size, 1000);
    assert!(!item.download_id.is_empty() && !item.title.is_empty());
    assert_eq!(
        item.output_path.as_deref(),
        Some(s(&d.completed.join(TITLE)).as_str())
    );
}

async fn check_partial(client: &dyn DownloadClient, d: &Dirs) {
    given_completed_item(&d.completed);
    let items = client.get_items().await.unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].status, DownloadItemStatus::Downloading);
    assert!(items[0].remaining_time.is_some_and(|t| t > Duration::ZERO));
}

async fn check_remove(client: &dyn DownloadClient, d: &Dirs) {
    // RemoveItem_should_delete_directory
    given_completed_item(&d.completed);
    let dir = d.completed.join(TITLE);
    client
        .remove_item(&item_for(dir.clone()), true)
        .await
        .unwrap();
    assert!(!dir.exists());

    // RemoveItem_should_delete_file
    let file = d.completed.join("file.mkv");
    std::fs::write(&file, b"x").unwrap();
    client
        .remove_item(&item_for(file.clone()), true)
        .await
        .unwrap();
    assert!(!file.exists());

    // RemoveItem_should_ignore_if_unknown_item
    client
        .remove_item(&item_for(d.completed.join("unknown")), true)
        .await
        .unwrap();
    assert!(d.completed.exists());

    // RemoveItem_should_throw_if_deleteData_is_false
    given_completed_item(&d.completed);
    assert!(client
        .remove_item(&item_for(dir.clone()), false)
        .await
        .is_err());
    assert!(dir.exists());
}

async fn check_status(client: &dyn DownloadClient, d: &Dirs) {
    let status = client.get_status().await.unwrap();
    assert!(status.is_localhost);
    assert_eq!(status.output_root_folders, vec![s(&d.completed)]);
}

async fn serve(server: &MockServer, route: &str, body: &[u8]) {
    Mock::given(url_path(route))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(body.to_vec()))
        .mount(server)
        .await;
}

async fn hits(server: &MockServer, route: &str) -> usize {
    server
        .received_requests()
        .await
        .unwrap_or_default()
        .iter()
        .filter(|r| r.url.path() == route)
        .count()
}

// ---- UsenetBlackholeFixture ----

#[tokio::test]
async fn usenet_completed_download_should_have_required_properties() {
    let d = dirs();
    let c = usenet(&d).with_scan_grace_period(Duration::ZERO);
    check_completed(&c, &d, true).await;
    assert_eq!(
        c.get_items().await.unwrap()[0].client_info.protocol,
        DownloadProtocol::Usenet
    );
}

#[tokio::test]
async fn usenet_partial_download_should_have_required_properties() {
    let d = dirs();
    check_partial(&usenet(&d), &d).await;
}

#[tokio::test]
async fn usenet_download_should_download_file_if_it_doesnt_exist() {
    let d = dirs();
    let server = MockServer::start().await;
    serve(&server, "/release.nzb", NZB.as_bytes()).await;
    let release = RemoteRelease {
        title: TITLE.into(),
        download_url: Some(format!("{}/release.nzb", server.uri())),
        ..Default::default()
    };
    let id = usenet(&d).download(&release).await.unwrap();
    assert_eq!(id, None);
    assert_eq!(hits(&server, "/release.nzb").await, 1);
    assert_eq!(
        std::fs::read(d.blackhole.join(format!("{TITLE}.nzb"))).unwrap(),
        NZB.as_bytes()
    );
}

#[tokio::test]
async fn usenet_download_should_replace_illegal_characters_in_title() {
    let d = dirs();
    let release = RemoteRelease {
        title: "Saturday Night Live - S38E08 - Jeremy Renner/Maroon 5 [SDTV]".into(),
        file_content: Some(NZB.as_bytes().to_vec()),
        ..Default::default()
    };
    usenet(&d).download(&release).await.unwrap();
    assert!(d
        .blackhole
        .join("Saturday Night Live - S38E08 - Jeremy Renner+Maroon 5 [SDTV].nzb")
        .exists());
}

#[tokio::test]
async fn usenet_remove_item() {
    let d = dirs();
    check_remove(&usenet(&d), &d).await;
}

#[tokio::test]
async fn usenet_should_return_status_with_outputdirs() {
    let d = dirs();
    check_status(&usenet(&d), &d).await;
}

#[tokio::test]
async fn usenet_download_ids_use_definition_name() {
    let d = dirs();
    let c = UsenetBlackhole::from_definition(
        DownloadClientDefinition {
            name: "My Blackhole".into(),
            remove_completed_downloads: false,
            ..Default::default()
        },
        UsenetBlackholeSettings {
            nzb_folder: s(&d.blackhole),
            watch_folder: s(&d.completed),
        },
        reqwest::Client::new(),
    )
    .with_scanner(Arc::new(ScanWatchFolder::new()))
    .with_scan_grace_period(Duration::ZERO);
    given_completed_item(&d.completed);
    let item = &c.get_items().await.unwrap()[0];
    assert!(
        item.download_id
            .starts_with(&format!("My Blackhole_{TITLE}_")),
        "{}",
        item.download_id
    );
    assert!(!item.can_be_removed);
}

#[tokio::test]
async fn usenet_test_checks_folders() {
    let d = dirs();
    assert!(usenet(&d).test().await.is_ok());
    let bad = UsenetBlackhole::with_http_client(
        UsenetBlackholeSettings {
            nzb_folder: s(&d.blackhole.join("missing")),
            watch_folder: s(&d.completed),
        },
        reqwest::Client::new(),
    );
    let failures = bad.validate().await;
    assert_eq!(failures.len(), 1);
    assert_eq!(failures[0].property_name, "NzbFolder");
}

// ---- TorrentBlackholeFixture ----

fn torrent_release(server: &MockServer) -> RemoteRelease {
    RemoteRelease {
        title: TITLE.into(),
        protocol: DownloadProtocol::Torrent,
        download_url: Some(format!("{}/release.torrent", server.uri())),
        magnet_url: Some(MAGNET.into()),
        ..Default::default()
    }
}

#[tokio::test]
async fn torrent_completed_download_should_have_required_properties() {
    let d = dirs();
    check_completed(
        &torrent(&d, |_| {}).with_scan_grace_period(Duration::ZERO),
        &d,
        false,
    )
    .await;
}

#[tokio::test]
async fn torrent_partial_download_should_have_required_properties() {
    let d = dirs();
    check_partial(&torrent(&d, |_| {}), &d).await;
}

#[tokio::test]
async fn torrent_download_should_download_file_if_it_doesnt_exist() {
    let d = dirs();
    let server = MockServer::start().await;
    serve(&server, "/release.torrent", TORRENT).await;
    let result = torrent(&d, |_| {})
        .download(&torrent_release(&server))
        .await
        .unwrap();
    // should_return_null_hash
    assert_eq!(result, None);
    assert_eq!(hits(&server, "/release.torrent").await, 1);
    assert_eq!(
        std::fs::read(d.blackhole.join(format!("{TITLE}.torrent"))).unwrap(),
        TORRENT
    );
}

#[tokio::test]
async fn torrent_download_should_save_magnet_if_enabled() {
    for ext in [".magnet", ".url"] {
        let d = dirs();
        let server = MockServer::start().await;
        let mut release = torrent_release(&server);
        release.download_url = None;
        let c = torrent(&d, |s| {
            s.save_magnet_files = true;
            s.magnet_file_extension = ext.into();
        });
        c.download(&release).await.unwrap();
        assert_eq!(hits(&server, "/release.torrent").await, 0);
        assert!(!d.blackhole.join(format!("{TITLE}.torrent")).exists());
        let magnet = d.blackhole.join(format!("{TITLE}{ext}"));
        assert_eq!(std::fs::read_to_string(magnet).unwrap(), MAGNET);
    }
}

#[tokio::test]
async fn torrent_download_should_not_save_magnet_if_disabled() {
    let d = dirs();
    let server = MockServer::start().await;
    let mut release = torrent_release(&server);
    release.download_url = None;
    assert!(torrent(&d, |_| {}).download(&release).await.is_err());
    assert_eq!(hits(&server, "/release.torrent").await, 0);
    assert_eq!(std::fs::read_dir(&d.blackhole).unwrap().count(), 0);
}

#[tokio::test]
async fn torrent_download_should_prefer_torrent_over_magnet() {
    let d = dirs();
    let server = MockServer::start().await;
    serve(&server, "/release.torrent", TORRENT).await;
    torrent(&d, |s| s.save_magnet_files = true)
        .download(&torrent_release(&server))
        .await
        .unwrap();
    assert_eq!(hits(&server, "/release.torrent").await, 1);
    assert!(d.blackhole.join(format!("{TITLE}.torrent")).exists());
    assert!(!d.blackhole.join(format!("{TITLE}.magnet")).exists());
}

#[tokio::test]
async fn torrent_download_should_follow_redirect_to_magnet() {
    let d = dirs();
    let server = MockServer::start().await;
    Mock::given(url_path("/release.torrent"))
        .respond_with(ResponseTemplate::new(302).insert_header("Location", MAGNET))
        .mount(&server)
        .await;
    let mut release = torrent_release(&server);
    release.magnet_url = None;
    torrent(&d, |s| s.save_magnet_files = true)
        .download(&release)
        .await
        .unwrap();
    assert_eq!(
        std::fs::read_to_string(d.blackhole.join(format!("{TITLE}.magnet"))).unwrap(),
        MAGNET
    );
}

#[tokio::test]
async fn torrent_download_should_replace_illegal_characters_in_title() {
    let d = dirs();
    let server = MockServer::start().await;
    serve(&server, "/release.torrent", TORRENT).await;
    let mut release = torrent_release(&server);
    release.title = "Saturday Night Live - S38E08 - Jeremy Renner/Maroon 5 [SDTV]".into();
    torrent(&d, |_| {}).download(&release).await.unwrap();
    assert_eq!(hits(&server, "/release.torrent").await, 1);
    assert!(d
        .blackhole
        .join("Saturday Night Live - S38E08 - Jeremy Renner+Maroon 5 [SDTV].torrent")
        .exists());
}

#[tokio::test]
async fn torrent_download_should_throw_if_magnet_and_torrent_url_does_not_exist() {
    let d = dirs();
    let server = MockServer::start().await;
    let mut release = torrent_release(&server);
    release.download_url = None;
    assert!(torrent(&d, |_| {}).download(&release).await.is_err());
    release.magnet_url = None;
    assert!(torrent(&d, |_| {}).download(&release).await.is_err());
}

#[tokio::test]
async fn torrent_remove_item() {
    let d = dirs();
    check_remove(&torrent(&d, |_| {}), &d).await;
}

#[tokio::test]
async fn torrent_should_return_status_with_outputdirs() {
    let d = dirs();
    check_status(&torrent(&d, |_| {}), &d).await;
}

#[tokio::test]
async fn torrent_can_move_files_when_not_read_only() {
    let d = dirs();
    let c = torrent(&d, |s| s.read_only = false).with_scan_grace_period(Duration::ZERO);
    check_completed(&c, &d, true).await;
}
