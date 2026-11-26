//! Port of upstream `SharedFolderResolverFixture.cs` and
//! `SerialNumberProviderFixture.cs` against a mocked DiskStation.

mod download_station_common;

use download_station_common::*;
use sonarr_download::download_station::TorrentDownloadStation;

fn subject(ds: &Ds) -> TorrentDownloadStation {
    TorrentDownloadStation::new(ds.settings()).unwrap()
}

// -- SharedFolderResolverFixture ------------------------------------------

#[tokio::test]
async fn should_throw_when_cannot_resolve_shared_folder() {
    let ds = start(false).await;
    assert!(subject(&ds)
        .remap_to_full_path("/unknownFolder", "SERIALNUMBER")
        .await
        .is_err());
}

#[tokio::test]
async fn should_return_valid_sharedfolder() {
    let ds = start(false).await;
    let mapping = subject(&ds)
        .remap_to_full_path("/shared", "abc")
        .await
        .unwrap();
    assert_eq!(mapping, PHYSICAL_PATH);
    assert_eq!(
        ds.requests_to("SYNO.FileStation.List", "getinfo")
            .await
            .len(),
        1
    );
}

#[tokio::test]
async fn should_cache_mapping() {
    let ds = start(false).await;
    let s = subject(&ds);
    s.remap_to_full_path("/shared", "abc").await.unwrap();
    s.remap_to_full_path("/shared", "abc").await.unwrap();
    assert_eq!(
        ds.requests_to("SYNO.FileStation.List", "getinfo")
            .await
            .len(),
        1
    );
}

#[tokio::test]
async fn should_remap_subfolder() {
    let ds = start(false).await;
    let mapping = subject(&ds)
        .remap_to_full_path("/shared/sub", "abc")
        .await
        .unwrap();
    assert_eq!(mapping, format!("{PHYSICAL_PATH}/sub"));
}

#[tokio::test]
async fn requests_real_path_of_shared_folder() {
    let ds = start(false).await;
    subject(&ds)
        .remap_to_full_path("/shared/a/b", "abc")
        .await
        .unwrap();
    let reqs = ds.requests_to("SYNO.FileStation.List", "getinfo").await;
    let q: Vec<(String, String)> = reqs[0].url.query_pairs().into_owned().collect();
    assert!(q.contains(&("path".into(), "[\"/shared\"]".into())));
    assert!(q.contains(&("additional".into(), "[\"real_path\"]".into())));
    assert!(q.contains(&("version".into(), "2".into())));
    assert!(q.contains(&("_sid".into(), SID.into())));
}

// -- SerialNumberProviderFixture ------------------------------------------

#[tokio::test]
async fn should_return_hashedserialnumber() {
    let ds = start(false).await;
    wiremock::Mock::given(wiremock::matchers::method("GET"))
        .and(wiremock::matchers::query_param("api", "SYNO.DSM.Info"))
        .respond_with(ok(serde_json::json!({ "serial": "serial" })))
        .mount(&ds.server)
        .await;
    let serial = subject(&ds).serial_number().await.unwrap();
    // This hash should remain the same for 'serial'.
    assert_eq!(serial, "50DE66B735D30738618568294742FCF1DFA52A47");
    assert_eq!(ds.requests_to("SYNO.DSM.Info", "getinfo").await.len(), 1);
}

#[tokio::test]
async fn should_cache_serialnumber() {
    let ds = start(false).await;
    ds.given_serial_number().await;
    let s = subject(&ds);
    let serial1 = s.serial_number().await.unwrap();
    let serial2 = s.serial_number().await.unwrap();
    assert_eq!(serial1, serial2);
    assert_eq!(ds.requests_to("SYNO.DSM.Info", "getinfo").await.len(), 1);
}

#[tokio::test]
async fn should_throw_if_serial_number_unavailable() {
    let ds = start(false).await;
    ds.given_serial_number_unavailable().await;
    assert!(subject(&ds).serial_number().await.is_err());
}
