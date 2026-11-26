//! `UserService` against `Users` rows in upstream's storage formats.
//!
//! The fixture hashes were computed independently (Python `hashlib.pbkdf2_hmac`
//! / `hashlib.sha256`), exactly as upstream's `UserService` stores them.

use sonarr_core::services::auth::{password, HostDbSettings, UserService};
use sonarr_db::repositories::providers::{UserRepository, UserRow};
use sonarr_db::{Database, DbKind};

/// base64 of bytes 0..16.
const SALT: &str = "AAECAwQFBgcICQoLDA0ODw==";
/// PBKDF2-HMAC-SHA512("Pa55w0rd!", SALT, 10000, 32 bytes) — upstream v4.
const HASH_10000: &str = "aOoGMbsrC14ZmR8BFxI2/e/MJKAxViZY2Ongceo1alY=";
/// Same with 1000 iterations (any stored count is honoured).
const HASH_1000: &str = "Exp2v7pnuHp8rLOXezg/VGUfIMWmrsPQneY3OES74AA=";
/// SHA256("legacy-pass") hex — rows from before salted hashes.
const LEGACY: &str = "c4ebc632c03529cf9f121d07055ee260606f7907540be42424cd2af15a0bf342";

async fn db_with(row: UserRow) -> (Database, UserRepository) {
    let db = Database::open_in_memory(DbKind::Main).await.unwrap();
    let repo = UserRepository::new(db.pool());
    let mut row = row;
    repo.insert(&mut row).await.unwrap();
    (db, repo)
}

fn row(password: &str, salt: Option<&str>, iterations: Option<i32>) -> UserRow {
    UserRow {
        id: 0,
        identifier: "6f1b5d1e-3a1b-4a51-9a7e-0c6a1f0b2d3e".into(),
        username: "admin".into(),
        password: password.into(),
        salt: salt.map(str::to_string),
        iterations,
    }
}

#[tokio::test]
async fn upstream_pbkdf2_rows_verify() {
    for (hash, iterations) in [(HASH_10000, 10_000), (HASH_1000, 1000)] {
        let (db, repo) = db_with(row(hash, Some(SALT), Some(iterations))).await;
        let users = UserService::new(&db);
        let user = users
            .find_user_by_credentials("Admin", "Pa55w0rd!")
            .await
            .unwrap()
            .expect("password matches");
        assert_eq!(user.username, "admin");
        assert_eq!(user.identifier, "6f1b5d1e-3a1b-4a51-9a7e-0c6a1f0b2d3e");
        assert!(users
            .find_user_by_credentials("admin", "pa55w0rd!")
            .await
            .unwrap()
            .is_none());
        assert!(users
            .find_user_by_credentials("other", "Pa55w0rd!")
            .await
            .unwrap()
            .is_none());
        assert!(users
            .find_user_by_credentials("admin", " ")
            .await
            .unwrap()
            .is_none());
        // v4 does not re-hash salted rows.
        let stored = repo.all().await.unwrap().remove(0);
        assert_eq!(stored.password, hash);
        assert_eq!(stored.iterations, Some(iterations));
    }
}

#[tokio::test]
async fn legacy_sha256_rows_verify_and_are_upgraded() {
    let (db, repo) = db_with(row(LEGACY, None, None)).await;
    let users = UserService::new(&db);
    assert!(users
        .find_user_by_credentials("admin", "wrong")
        .await
        .unwrap()
        .is_none());
    assert_eq!(repo.all().await.unwrap()[0].password, LEGACY);

    assert!(users
        .find_user_by_credentials("admin", "legacy-pass")
        .await
        .unwrap()
        .is_some());
    let upgraded = repo.all().await.unwrap().remove(0);
    assert_ne!(upgraded.password, LEGACY);
    assert_eq!(upgraded.iterations, Some(password::ITERATIONS));
    assert_eq!(
        password::verify(
            &upgraded.password,
            upgraded.salt.as_deref(),
            upgraded.iterations,
            "legacy-pass"
        ),
        password::PasswordMatch::Salted
    );
    // Still logs in after the upgrade.
    assert!(users
        .find_user_by_credentials("admin", "legacy-pass")
        .await
        .unwrap()
        .is_some());
}

#[tokio::test]
async fn add_and_upsert() {
    let db = Database::open_in_memory(DbKind::Main).await.unwrap();
    let users = UserService::new(&db);
    assert!(users.find_user().await.unwrap().is_none());
    assert!(users.upsert("Nobody", None).await.unwrap().is_none());

    let created = users.upsert("Admin", Some("one")).await.unwrap().unwrap();
    assert_eq!(created.username, "admin");
    assert!(created.has_password);
    assert_eq!(created.identifier.len(), 36);
    assert!(users
        .find_by_identifier(&created.identifier.to_uppercase())
        .await
        .unwrap()
        .is_some());

    // Rename keeping the password (`********` placeholder from the API).
    let renamed = users.upsert("Boss", None).await.unwrap().unwrap();
    assert_eq!(renamed.username, "boss");
    assert_eq!(renamed.identifier, created.identifier);
    assert!(users
        .find_user_by_credentials("boss", "one")
        .await
        .unwrap()
        .is_some());

    users.upsert("boss", Some("two")).await.unwrap();
    assert!(users
        .find_user_by_credentials("boss", "one")
        .await
        .unwrap()
        .is_none());
    assert!(users
        .find_user_by_credentials("BOSS", "two")
        .await
        .unwrap()
        .is_some());
}

#[tokio::test]
async fn host_db_settings_defaults_and_save() {
    let db = Database::open_in_memory(DbKind::Main).await.unwrap();
    let s = HostDbSettings::new(&db);
    let v = s.load().await.unwrap();
    assert_eq!(v["ProxyPort"], "8080");
    assert_eq!(v["BackupFolder"], "Backups");
    assert_eq!(v["ProxyBypassLocalAddresses"], "True");
    assert_eq!(v["CertificateValidation"], "Enabled");

    let mut changes = std::collections::BTreeMap::new();
    changes.insert("ProxyPort".to_string(), "3128".to_string());
    changes.insert("BackupInterval".to_string(), "7".to_string());
    changes.insert("Unrelated".to_string(), "x".to_string());
    assert!(s.save(&changes).await.unwrap());
    assert!(
        !s.save(&changes).await.unwrap(),
        "unchanged values are not written"
    );
    let v = s.load().await.unwrap();
    assert_eq!(v["ProxyPort"], "3128");
    let raw: Vec<(String, String)> = sqlx::query_as(
        "SELECT \"Key\", \"Value\" FROM \"Config\" WHERE \"Key\" LIKE 'proxy%' OR \"Key\" LIKE 'backup%'",
    )
    .fetch_all(db.pool())
    .await
    .unwrap();
    assert_eq!(raw, vec![("proxyport".to_string(), "3128".to_string())]);
}
