//! `Users` and `OidcLogouts`.

mod repo_providers_common;

use repo_providers_common::*;
use sonarr_db::repositories::providers::{
    OidcLogoutRepository, OidcLogoutRow, UserRepository, UserRow,
};

fn user() -> UserRow {
    UserRow {
        identifier: "3f2a8c1e-5b7d-4e9a-8c6f-1d2e3f4a5b6c".into(),
        username: "admin".into(),
        password: "m3VzQzHn1Ae2bVGLgrA0fVrPZuYQ5z2KXJ6V9E8m6Qc3Ok2t4k0oB1mN4bGs2B6Y7o0x9W8v7u6t5s4r3q2p1o0==".into(),
        salt: Some("c2FsdHNhbHRzYWx0c2FsdA==".into()),
        iterations: Some(10000),
        ..UserRow::default()
    }
}

#[tokio::test]
async fn user_round_trip_and_lookups() {
    let db = main_db().await;
    let repo = UserRepository::new(db.pool());
    let mut row = user();
    repo.insert(&mut row).await.unwrap();
    assert_eq!(repo.get(row.id).await.unwrap(), row);

    assert_eq!(
        repo.find_by_username("admin").await.unwrap(),
        Some(row.clone())
    );
    // Case-sensitive, as upstream's repository (the service lower-cases).
    assert_eq!(repo.find_by_username("Admin").await.unwrap(), None);

    assert_eq!(
        repo.find_by_identifier("3f2a8c1e-5b7d-4e9a-8c6f-1d2e3f4a5b6c")
            .await
            .unwrap(),
        Some(row.clone())
    );
    assert_eq!(
        repo.find_by_identifier("3F2A8C1E-5B7D-4E9A-8C6F-1D2E3F4A5B6C")
            .await
            .unwrap(),
        Some(row.clone())
    );
    assert_eq!(
        repo.find_by_identifier("00000000-0000-0000-0000-000000000000")
            .await
            .unwrap(),
        None
    );

    row.password = "new".into();
    row.iterations = Some(600_000);
    repo.update(&row).await.unwrap();
    assert_eq!(repo.single_or_default().await.unwrap(), Some(row));
}

#[tokio::test]
async fn reads_upstream_user_rows() {
    let db = main_db().await;
    // A PBKDF2 user as `UserService.SetUserHashedPassword` writes it, and a
    // legacy user with an unsalted SHA256 hex hash.
    exec(
        &db,
        r#"INSERT INTO "Users" ("Identifier", "Username", "Password", "Salt", "Iterations") VALUES
           ('9b1deb4d-3b7d-4bad-9bdd-2b0d7b3dcb6d', 'admin', 'q0m3B7R0Zt8m5HbqNn2V1zv3XxJ9Q4c6pU8yW1aE2fI=', 'YmFzZTY0c2FsdA==', 10000),
           ('1b9d6bcd-bbfd-4b2d-9b5d-ab8dfbbd4bed', 'legacy', '5e884898da28047151d0e56f8dc6292773603d0d6aabbdd62a11ef721d1542d8', NULL, NULL)"#,
    )
    .await;
    let repo = UserRepository::new(db.pool());
    let admin = repo.find_by_username("admin").await.unwrap().unwrap();
    assert_eq!(admin.identifier, "9b1deb4d-3b7d-4bad-9bdd-2b0d7b3dcb6d");
    assert_eq!(admin.salt.as_deref(), Some("YmFzZTY0c2FsdA=="));
    assert_eq!(admin.iterations, Some(10000));
    let legacy = repo
        .find_by_identifier("1b9d6bcd-bbfd-4b2d-9b5d-ab8dfbbd4bed")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(legacy.username, "legacy");
    assert_eq!(legacy.salt, None);
    assert_eq!(legacy.iterations, None);
}

#[tokio::test]
async fn username_is_unique() {
    let db = main_db().await;
    let repo = UserRepository::new(db.pool());
    let mut a = user();
    repo.insert(&mut a).await.unwrap();
    let mut b = user();
    b.identifier = "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee".into();
    assert!(repo.insert(&mut b).await.is_err());
}

#[tokio::test]
async fn oidc_logout_round_trip() {
    let db = main_db().await;
    let repo = OidcLogoutRepository::new(db.pool());
    let mut by_session = OidcLogoutRow {
        session_id: Some("sid-123".into()),
        subject: None,
        timestamp: utc_nanos(2024, 7, 1, 8, 0, 0, 1_000_000),
        ..OidcLogoutRow::default()
    };
    let mut by_subject = OidcLogoutRow {
        session_id: None,
        subject: Some("user@idp".into()),
        timestamp: utc(2024, 7, 1, 9, 0, 0),
        ..OidcLogoutRow::default()
    };
    repo.insert(&mut by_session).await.unwrap();
    repo.insert(&mut by_subject).await.unwrap();
    assert_eq!(
        repo.all().await.unwrap(),
        vec![by_session.clone(), by_subject.clone()]
    );
    assert_eq!(
        raw_text(&db, "OidcLogouts", "Timestamp", by_session.id)
            .await
            .as_deref(),
        Some("2024-07-01 08:00:00.001Z")
    );
    repo.delete(by_session.id).await.unwrap();
    assert_eq!(repo.all().await.unwrap(), vec![by_subject]);
}
